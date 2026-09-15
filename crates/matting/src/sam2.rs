//! SAM2Matting's three graphs and the memory the tracker carries from frame
//! to frame, kept the way SAM 2's video predictor keeps it: the first
//! (prompted) frame's memory for good, the last six frames' memories, and
//! object pointers from the first frame and the last fifteen.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use ort::ep::ExecutionProviderDispatch;
use ort::session::Session;
use ort::value::{Tensor, Value};

/// Memory frames the step graph attends to: the prompted frame and six more.
pub const NUM_MEM: usize = 7;
/// Object pointers it attends to: the prompted frame's and fifteen more.
pub const MAX_PTR: usize = 16;
/// A memory frame's channels; a pointer's width.
pub const MEM_DIM: usize = 64;
pub const HID: usize = 256;
/// Point prompts the first frame takes (fewer are padded).
pub const MAX_POINTS: usize = 6;

/// What a prompt point says, as SAM 2 labels points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// On the person.
    Person = 1,
    /// Off the person.
    Room = 0,
    /// A box around the person: its top-left corner...
    BoxTopLeft = 2,
    /// ...and its bottom-right.
    BoxBottomRight = 3,
}

/// A point prompt on the first frame, in the square's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub mark: Mark,
}

/// The three graph files of one export.
#[derive(Clone, Debug)]
pub struct Files {
    pub encoder: PathBuf,
    pub init: PathBuf,
    pub step: PathBuf,
}

impl Files {
    /// The export's files in `dir`, named as `scripts/matting` writes them.
    pub fn in_dir(dir: &Path) -> Self {
        Self { encoder: dir.join("encoder.onnx"), init: dir.join("init.onnx"), step: dir.join("step.onnx") }
    }
}

/// The sizes that follow from the export's square.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub side: usize,
}

impl Geometry {
    /// The feature grid (a sixteenth of the side): memory frames are this.
    pub fn feat(self) -> usize {
        self.side / 16
    }
    /// The low-resolution mask (a quarter): the first-frame prompt is this.
    pub fn low(self) -> usize {
        self.side / 4
    }
    /// The alpha (half the side).
    pub fn alpha(self) -> usize {
        self.side / 2
    }
    pub fn tokens(self) -> usize {
        self.feat() * self.feat()
    }
    /// One memory frame's length.
    pub fn mem_len(self) -> usize {
        MEM_DIM * self.tokens()
    }
}

/// What a frame leaves behind for the frames after it.
#[derive(Clone)]
struct Remembered {
    /// Frames since the prompted one (which is 0).
    frame: u64,
    maskmem: Vec<f32>,
    obj_ptr: Vec<f32>,
}

/// The step graph's memory inputs, assembled for one frame.
struct Bank {
    mem_feats: Vec<f32>,
    mem_tpos_idx: Vec<i64>,
    mem_valid: Vec<f32>,
    obj_ptrs: Vec<f32>,
    obj_pos_pe: Vec<f32>,
    ptr_valid: Vec<f32>,
}

/// SAM 2's sine encoding of a pointer's distance in time.
fn sine_pe(pos: f32) -> [f32; HID] {
    let half = HID / 2;
    let mut pe = [0f32; HID];
    for i in 0..half {
        let dim_t = 10000f32.powf(2. * ((i / 2) as f32) / half as f32);
        let e = pos / dim_t;
        pe[i] = e.sin();
        pe[half + i] = e.cos();
    }
    pe
}

/// The bank for `frame`, from the prompted frame's memory and the recent
/// frames' (most recent last). The prompted frame takes the first slot of
/// each list; then the frames 1..6 back fill memory slots and the frames
/// 1..15 back fill pointer slots, each slot's time index and validity set
/// as SAM 2's predictor computes them.
fn bank(frame: u64, cond: &Remembered, recent: &VecDeque<Remembered>, g: Geometry) -> Bank {
    let mem_len = g.mem_len();
    let mut b = Bank {
        mem_feats: vec![0.; NUM_MEM * mem_len],
        mem_tpos_idx: vec![0; NUM_MEM],
        mem_valid: vec![0.; NUM_MEM],
        obj_ptrs: vec![0.; MAX_PTR * HID],
        obj_pos_pe: vec![0.; MAX_PTR * HID],
        ptr_valid: vec![0.; MAX_PTR],
    };
    let back = |d: u64| recent.iter().rev().find(|r| r.frame + d == frame);
    b.mem_feats[..mem_len].copy_from_slice(&cond.maskmem);
    b.mem_tpos_idx[0] = (NUM_MEM - 1) as i64;
    b.mem_valid[0] = 1.;
    let mut slot = 1;
    for d in 1..NUM_MEM as u64 {
        if let Some(r) = back(d) {
            b.mem_feats[slot * mem_len..(slot + 1) * mem_len].copy_from_slice(&r.maskmem);
            b.mem_tpos_idx[slot] = d as i64 - 1;
            b.mem_valid[slot] = 1.;
            slot += 1;
        }
    }
    let span = (MAX_PTR - 1) as f32;
    b.obj_ptrs[..HID].copy_from_slice(&cond.obj_ptr);
    b.obj_pos_pe[..HID].copy_from_slice(&sine_pe(frame as f32 / span));
    b.ptr_valid[0] = 1.;
    let mut slot = 1;
    for d in 1..MAX_PTR as u64 {
        if let Some(r) = back(d) {
            b.obj_ptrs[slot * HID..(slot + 1) * HID].copy_from_slice(&r.obj_ptr);
            b.obj_pos_pe[slot * HID..(slot + 1) * HID].copy_from_slice(&sine_pe(d as f32 / span));
            b.ptr_valid[slot] = 1.;
            slot += 1;
        }
    }
    b
}

/// One frame's result.
pub struct Step {
    /// `alpha` by `alpha` (see [`Geometry::alpha`]), 0 room to 1 person.
    pub alpha: Vec<f32>,
    /// SAM 2's object score: above zero, the person is in view.
    pub score: f32,
}

/// The tracker: the three sessions and what it remembers.
pub struct Tracker {
    geometry: Geometry,
    encoder: Session,
    init: Session,
    step: Session,
    frame: u64,
    cond: Option<Remembered>,
    recent: VecDeque<Remembered>,
}

fn tensor(dims: &[i64], data: Vec<f32>) -> Result<Value> {
    Ok(Tensor::from_array((dims.to_vec(), data)).context("building an input tensor")?.into_dyn())
}

fn tensor_i64(dims: &[i64], data: Vec<i64>) -> Result<Value> {
    Ok(Tensor::from_array((dims.to_vec(), data)).context("building an input tensor")?.into_dyn())
}

fn output(outputs: &ort::session::SessionOutputs, name: &str) -> Result<Vec<f32>> {
    let (_, data) = outputs[name].try_extract_tensor::<f32>().with_context(|| format!("reading the graph's {name}"))?;
    Ok(data.to_vec())
}

/// A session builder on `providers` (the builder's errors carry the builder
/// itself, which is why they don't chain as `anyhow` contexts).
pub fn builder(providers: &[ExecutionProviderDispatch]) -> Result<ort::session::builder::SessionBuilder> {
    Session::builder()
        .map_err(|e| anyhow::anyhow!("a session builder: {e}"))?
        .with_execution_providers(providers)
        .map_err(|e| anyhow::anyhow!("the execution provider: {e}"))
}

/// Where a provider may keep a graph's compiled form (TensorRT for RTX
/// builds an engine for each graph, ten seconds' work a session; ONNX
/// Runtime can write the built engine into an "EP context" model and load
/// that in a moment). `None` compiles every time.
#[derive(Clone, Debug)]
pub struct EngineCache {
    pub dir: PathBuf,
}

impl EngineCache {
    /// The compiled model for `path`, named after the file and its size and
    /// modification time, so a replaced model file gets a new engine.
    fn compiled_for(&self, path: &Path) -> PathBuf {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "model".into());
        let (len, mtime) = path
            .metadata()
            .map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)))
            .unwrap_or((0, 0));
        self.dir.join(format!("{stem}-{len}-{mtime}_ctx.onnx"))
    }
}

/// A session for `path` on `providers`, its shapes fixed; with a `cache`,
/// from the compiled form if one is there, else compiled and written for
/// next time.
pub fn session(path: &Path, providers: &[ExecutionProviderDispatch], cache: Option<&EngineCache>) -> Result<Session> {
    if let Some(cache) = cache {
        let compiled = cache.compiled_for(path);
        if compiled.is_file() {
            let started = std::time::Instant::now();
            match builder(providers)?.commit_from_file(&compiled) {
                Ok(s) => {
                    log::info!("matting: {} loaded from its compiled form in {:.1} s", path.display(), started.elapsed().as_secs_f32());
                    return Ok(s);
                }
                Err(e) => {
                    log::warn!("matting: the compiled {} didn't load ({e}); compiling afresh", compiled.display());
                    let _ = std::fs::remove_file(&compiled);
                }
            }
        }
        let _ = std::fs::create_dir_all(&cache.dir);
        let started = std::time::Instant::now();
        let session = builder(providers)?
            .with_config_entry("ep.context_enable", "1")
            .map_err(|e| anyhow::anyhow!("ep.context_enable: {e}"))?
            .with_config_entry("ep.context_file_path", compiled.to_string_lossy())
            .map_err(|e| anyhow::anyhow!("ep.context_file_path: {e}"))?
            .with_config_entry("ep.context_embed_mode", "1")
            .map_err(|e| anyhow::anyhow!("ep.context_embed_mode: {e}"))?
            .commit_from_file(path)
            .with_context(|| format!("loading {}", path.display()))?;
        log::info!("matting: {} compiled in {:.1} s{}", path.display(), started.elapsed().as_secs_f32(), if compiled.is_file() { ", kept for next time" } else { "" });
        return Ok(session);
    }
    builder(providers)?.commit_from_file(path).with_context(|| format!("loading {}", path.display()))
}

impl Tracker {
    /// Load the export in `files` (for the `side` it was exported at) on the
    /// execution providers, first that works.
    pub fn load(files: &Files, side: usize, providers: &[ExecutionProviderDispatch], cache: Option<&EngineCache>) -> Result<Self> {
        anyhow::ensure!(side % 16 == 0 && side >= 64, "the side must be a multiple of 16");
        let started = std::time::Instant::now();
        let encoder = session(&files.encoder, providers, cache)?;
        let init = session(&files.init, providers, cache)?;
        let step = session(&files.step, providers, cache)?;
        log::info!("matting: SAM2Matting graphs ready at {side} in {:.1} s", started.elapsed().as_secs_f32());
        Ok(Self { geometry: Geometry { side }, encoder, init, step, frame: 0, cond: None, recent: VecDeque::new() })
    }

    pub fn geometry(&self) -> Geometry {
        self.geometry
    }

    /// Whether a person is being tracked (a prompted frame exists).
    pub fn started(&self) -> bool {
        self.cond.is_some()
    }

    /// Forget the person; the next frame must be prompted again.
    pub fn reset(&mut self) {
        self.frame = 0;
        self.cond = None;
        self.recent.clear();
    }

    fn encode(&mut self, image: &[f32]) -> Result<(Vec<f32>, Vec<f32>, Vec<f32>)> {
        let s = self.geometry.side as i64;
        anyhow::ensure!(image.len() == 3 * (s * s) as usize, "the frame isn't {s}x{s}");
        let out = self.encoder.run(vec![("image".to_string(), tensor(&[1, 3, s, s], image.to_vec())?)]).context("running the encoder")?;
        Ok((output(&out, "feat0")?, output(&out, "feat1")?, output(&out, "feat2")?))
    }

    fn feature_inputs(&self, f0: Vec<f32>, f1: Vec<f32>, f2: Vec<f32>, image: &[f32]) -> Result<Vec<(String, Value)>> {
        let g = self.geometry;
        let (s, low, feat) = (g.side as i64, g.low() as i64, g.feat() as i64);
        Ok(vec![
            ("feat0".to_string(), tensor(&[1, 32, low, low], f0)?),
            ("feat1".to_string(), tensor(&[1, 64, low / 2, low / 2], f1)?),
            ("feat2".to_string(), tensor(&[1, HID as i64, feat, feat], f2)?),
            ("image".to_string(), tensor(&[1, 3, s, s], image.to_vec())?),
        ])
    }

    /// Start tracking from `image` (the encoder's tensor, see
    /// [`crate::frame::normalise`]) and `points` on (and off) the person,
    /// at most [`MAX_POINTS`]: SAM 2's decoder makes the object they name
    /// the person, at its own extent.
    pub fn start(&mut self, image: &[f32], points: &[Point]) -> Result<Vec<f32>> {
        anyhow::ensure!(!points.is_empty() && points.len() <= MAX_POINTS, "between 1 and {MAX_POINTS} points");
        let (f0, f1, f2) = self.encode(image)?;
        let mut coords = vec![0f32; MAX_POINTS * 2];
        let mut labels = vec![-1i32; MAX_POINTS];
        for (i, p) in points.iter().enumerate() {
            coords[i * 2] = p.x;
            coords[i * 2 + 1] = p.y;
            labels[i] = p.mark as i32;
        }
        let mut inputs = self.feature_inputs(f0, f1, f2, image)?;
        inputs.push(("point_coords".to_string(), tensor(&[1, MAX_POINTS as i64, 2], coords)?));
        inputs.push(("point_labels".to_string(), Tensor::from_array((vec![1i64, MAX_POINTS as i64], labels)).context("the point labels")?.into_dyn()));
        let out = self.init.run(inputs).context("running the first frame")?;
        let (maskmem, obj_ptr, alpha) = (output(&out, "maskmem")?, output(&out, "obj_ptr")?, output(&out, "alpha")?);
        drop(out);
        self.frame = 0;
        self.cond = Some(Remembered { frame: 0, maskmem, obj_ptr });
        self.recent.clear();
        Ok(alpha)
    }

    /// Run each graph once on an empty frame, so a provider's first-run
    /// work (kernels compiled on first use) is paid before the camera's
    /// first frame rather than on it. Leaves the tracker reset.
    pub fn warm_up(&mut self) -> Result<()> {
        let g = self.geometry;
        let image = vec![0f32; 3 * g.side * g.side];
        let centre = (g.side / 2) as f32;
        self.start(&image, &[Point { x: centre, y: centre, mark: Mark::Person }])?;
        self.next(&image)?;
        self.reset();
        Ok(())
    }

    /// The next frame of the person being tracked.
    pub fn next(&mut self, image: &[f32]) -> Result<Step> {
        let cond = self.cond.clone().context("no prompted frame: start the tracker first")?;
        let g = self.geometry;
        let started = std::time::Instant::now();
        let (f0, f1, f2) = self.encode(image)?;
        let encoded = started.elapsed();
        self.frame += 1;
        let frame = self.frame;
        let b = bank(frame, &cond, &self.recent, g);
        let banked = started.elapsed();
        let feat = g.feat() as i64;
        let mut inputs = self.feature_inputs(f0, f1, f2, image)?;
        inputs.extend([
            ("mem_feats".to_string(), tensor(&[NUM_MEM as i64, MEM_DIM as i64, feat, feat], b.mem_feats)?),
            ("mem_tpos_idx".to_string(), tensor_i64(&[NUM_MEM as i64], b.mem_tpos_idx)?),
            ("mem_valid".to_string(), tensor(&[NUM_MEM as i64], b.mem_valid)?),
            ("obj_ptrs".to_string(), tensor(&[MAX_PTR as i64, HID as i64], b.obj_ptrs)?),
            ("obj_pos_pe".to_string(), tensor(&[MAX_PTR as i64, HID as i64], b.obj_pos_pe)?),
            ("ptr_valid".to_string(), tensor(&[MAX_PTR as i64], b.ptr_valid)?),
        ]);
        let out = self.step.run(inputs).context("running a frame")?;
        let (maskmem, obj_ptr, alpha) = (output(&out, "maskmem")?, output(&out, "obj_ptr")?, output(&out, "alpha")?);
        let score = output(&out, "object_score")?.first().copied().unwrap_or(0.);
        drop(out);
        if frame % 60 == 0 {
            log::debug!(
                "matting: frame {frame}: encoder {:.1} ms, bank {:.1} ms, step {:.1} ms",
                encoded.as_secs_f32() * 1000.,
                (banked - encoded).as_secs_f32() * 1000.,
                (started.elapsed() - banked).as_secs_f32() * 1000.
            );
        }
        self.recent.push_back(Remembered { frame, maskmem, obj_ptr });
        while self.recent.len() > MAX_PTR - 1 {
            self.recent.pop_front();
        }
        Ok(Step { alpha, score })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remembered(frame: u64, g: Geometry) -> Remembered {
        Remembered { frame, maskmem: vec![frame as f32; g.mem_len()], obj_ptr: vec![frame as f32 + 0.5; HID] }
    }

    #[test]
    fn the_bank_holds_the_prompted_frame_then_the_recent_ones_by_distance() {
        let g = Geometry { side: 64 };
        let cond = remembered(0, g);
        let recent: VecDeque<_> = (1..=9).map(|f| remembered(f, g)).collect();
        let b = bank(10, &cond, &recent, g);
        // Memory: the prompted frame (index 6), then frames 9..4 back 1..6.
        assert_eq!(b.mem_valid, vec![1.; NUM_MEM]);
        assert_eq!(b.mem_tpos_idx, vec![6, 0, 1, 2, 3, 4, 5]);
        let m = g.mem_len();
        assert_eq!(b.mem_feats[0], 0.);
        assert_eq!(b.mem_feats[m], 9.);
        assert_eq!(b.mem_feats[6 * m], 4.);
        // Pointers: the prompted frame then the nine recent ones; the rest empty.
        assert_eq!(&b.ptr_valid[..10], &[1.; 10]);
        assert_eq!(&b.ptr_valid[10..], &[0.; 6]);
        assert_eq!(b.obj_ptrs[HID], 9.5);
        assert_eq!(b.obj_ptrs[9 * HID], 1.5);
        assert_eq!(b.obj_pos_pe[..HID], sine_pe(10. / 15.));
        assert_eq!(b.obj_pos_pe[HID..2 * HID], sine_pe(1. / 15.));
    }

    #[test]
    fn early_frames_leave_slots_empty() {
        let g = Geometry { side: 64 };
        let cond = remembered(0, g);
        let recent: VecDeque<_> = [remembered(1, g)].into();
        let b = bank(2, &cond, &recent, g);
        assert_eq!(b.mem_valid, vec![1., 1., 0., 0., 0., 0., 0.]);
        assert_eq!(b.mem_tpos_idx[1], 0);
        assert_eq!(b.ptr_valid[..3], [1., 1., 0.]);
    }

    #[test]
    fn the_sine_encoding_matches_sam2s() {
        let pe = sine_pe(0.);
        assert!(pe[..HID / 2].iter().all(|v| *v == 0.));
        assert!(pe[HID / 2..].iter().all(|v| *v == 1.));
        let pe = sine_pe(1.);
        assert!((pe[0] - 1f32.sin()).abs() < 1e-6);
        assert!((pe[HID / 2] - 1f32.cos()).abs() < 1e-6);
    }
}
