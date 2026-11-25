//! SAM2Matting's graphs and the memory the tracker carries from frame to
//! frame, with SAMURAI's two changes to SAM 2's tracking (Yang et al.,
//! "Adapting Segment Anything Model for Zero-Shot Visual Tracking with
//! Motion-Aware Memory", training-free): the candidate mask is chosen by a
//! Kalman filter's view of the person's motion as well as SAM's own
//! confidence, and a frame's memory is admitted only when its mask was
//! confident and the object present, so a bad frame never steers the
//! frames after it. The first (prompted) frame's memory is kept for good,
//! object pointers come from the first frame and the last fifteen.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use ort::ep::ExecutionProviderDispatch;
use ort::session::Session;
use ort::value::{Tensor, Value};

use crate::kalman::{self, Track};

/// Memory frames the step graph attends to: the prompted frame and six more.
pub const NUM_MEM: usize = 7;
/// Object pointers it attends to: the prompted frame's and fifteen more.
pub const MAX_PTR: usize = 16;
/// A memory frame's channels; a pointer's width.
pub const MEM_DIM: usize = 64;
/// SAM 2's hidden width: a feature vector's, an object pointer's.
pub const HID: usize = 256;
/// Point prompts the first frame takes (fewer are padded).
pub const MAX_POINTS: usize = 6;
/// SAM's candidate masks a frame.
pub const CANDIDATES: usize = 3;
/// SAMURAI's settings (its SAM2.1-Tiny configuration): frames of agreement
/// before the motion model is trusted, the confidence below which the
/// track restarts, the motion score's weight against SAM's confidence, and
/// the confidence and object score a frame needs to enter the memory.
const STABLE_FRAMES: u32 = 15;
const STABLE_IOU: f32 = 0.3;
const KF_WEIGHT: f32 = 0.25;
const MEMORY_IOU: f32 = 0.5;
const MEMORY_OBJECT: f32 = 0.0;
/// SAMURAI's object-presence threshold on the score logit (SAM 2's is 0);
/// the graphs blank the masks below it.
pub const MIN_OBJECT_SCORE: f32 = -1.0;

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

/// The four graph files of one export.
#[derive(Clone, Debug)]
pub struct Files {
    pub encoder: PathBuf,
    pub init: PathBuf,
    /// Memory attention and SAM's decoder: the candidate masks with their
    /// scores, boxes and tokens.
    pub decode: PathBuf,
    /// The chosen candidate's memory, pointer and alpha.
    pub commit: PathBuf,
}

impl Files {
    /// The export's files in `dir`, named as `scripts/matting` writes them.
    pub fn in_dir(dir: &Path) -> Self {
        Self { encoder: dir.join("encoder.onnx"), init: dir.join("init.onnx"), decode: dir.join("decode.onnx"), commit: dir.join("commit.onnx") }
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
    pub fn side(self) -> usize {
        self.side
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
    /// SAM's confidence in the chosen mask and the object score: what
    /// SAMURAI admits the frame to the memory by.
    best_iou: f32,
    score: f32,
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

/// The frames SAMURAI lets into the memory for `frame`: of the frames from
/// 2 up to `frame - 1`, those whose chosen mask was confident and object
/// present, the fifteen most recent at most, and `frame - 1` regardless;
/// oldest first. (Frame 1 enters only as `frame - 1`, as in SAMURAI's
/// code.)
fn admitted(frame: u64, recent: &VecDeque<Remembered>) -> Vec<u64> {
    let mut valid: Vec<u64> = Vec::new();
    let mut i = frame.saturating_sub(1);
    while i >= 2 {
        if let Some(r) = recent.iter().find(|r| r.frame == i) {
            if r.best_iou > MEMORY_IOU && r.score > MEMORY_OBJECT {
                valid.insert(0, i);
            }
        }
        if valid.len() >= MAX_PTR - 1 {
            break;
        }
        i -= 1;
    }
    if frame >= 1 && !valid.contains(&(frame - 1)) {
        valid.push(frame - 1);
    }
    valid
}

/// The bank for `frame`, from the prompted frame's memory and the recent
/// frames' (most recent last). The prompted frame takes the first slot of
/// each list; then the six most recent admitted frames (see [`admitted`])
/// fill memory slots, each slot's time index by its rank (the most recent
/// nearest, as SAM 2 encodes it), and the frames 1..15 back fill pointer
/// slots by their distance.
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
    let valid = admitted(frame, recent);
    let mut slot = 1;
    // The last six admitted frames, most recent first (rank 0 nearest).
    for (rank, fr) in valid.iter().rev().take(NUM_MEM - 1).enumerate() {
        if let Some(r) = recent.iter().find(|r| r.frame == *fr) {
            b.mem_feats[slot * mem_len..(slot + 1) * mem_len].copy_from_slice(&r.maskmem);
            b.mem_tpos_idx[slot] = rank as i64;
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
    /// SAM 2's object score: above [`MIN_OBJECT_SCORE`], the person is in view.
    pub score: f32,
    /// How well the chosen mask covers the guide (its IoU with it), when
    /// one was given; 1 otherwise.
    pub fit: f32,
}

/// How much better another candidate must fit the guide than the one
/// chosen last frame to take over: the three are the object at three
/// granularities, and two of them fitting alike must not alternate.
const FIT_MARGIN: f32 = 0.05;

/// The candidate whose mask overlaps `guide` most, and that overlap:
/// `masks` are [`CANDIDATES`] logit planes of `low` by `low`, `guide` a
/// probability plane of the same size. SAM's three candidates are the
/// object at three granularities (a face, the head and shoulders, the
/// whole person); its own confidence tells them apart no better than
/// chance, so the person segmentation says which is the person. `last`,
/// the choice a frame ago, is kept unless another fits better by
/// [`FIT_MARGIN`].
pub fn fit_guide(masks: &[f32], low: usize, guide: &[f32], last: Option<usize>) -> (usize, f32) {
    let per = low * low;
    let fits: Vec<f32> = (0..CANDIDATES)
        .map(|c| {
            let mask = &masks[c * per..(c + 1) * per];
            let (mut inter, mut union) = (0usize, 0usize);
            for (m, g) in mask.iter().zip(guide) {
                let (a, b) = (*m > 0., *g > 0.5);
                inter += usize::from(a && b);
                union += usize::from(a || b);
            }
            if union == 0 { 0. } else { inter as f32 / union as f32 }
        })
        .collect();
    let best = (0..CANDIDATES).fold(0, |b, c| if fits[c] > fits[b] { c } else { b });
    match last {
        Some(l) if l < CANDIDATES && fits[best] - fits[l] < FIT_MARGIN => (l, fits[l]),
        _ => (best, fits[best]),
    }
}

/// SAMURAI's choice among SAM's candidate masks: SAM's own confidence
/// until a motion model of the person's box has agreed with it for
/// [`STABLE_FRAMES`] frames, then a blend of that confidence with each
/// candidate's overlap with the box the model predicts. The model restarts
/// when the chosen mask's confidence falls under [`STABLE_IOU`].
#[derive(Default)]
pub struct Chooser {
    track: Option<Track>,
    /// Frames in a row the motion model has agreed with SAM.
    stable: u32,
}

impl Chooser {
    pub fn reset(&mut self) {
        self.track = None;
        self.stable = 0;
    }

    /// The index of the candidate to keep, given SAM's confidences and the
    /// candidates' boxes.
    pub fn choose(&mut self, ious: &[f32], boxes: &[kalman::Rect]) -> usize {
        let argmax = |v: &[f32]| v.iter().enumerate().fold(0, |b, (i, x)| if *x > v[b] { i } else { b });
        match self.track.as_mut() {
            None => {
                let best = argmax(ious);
                self.track = Some(Track::initiate(kalman::xyxy_to_xyah(boxes[best])));
                self.stable = 1;
                best
            }
            Some(track) if self.stable < STABLE_FRAMES => {
                track.predict();
                let best = argmax(ious);
                if ious[best] > STABLE_IOU {
                    track.update(kalman::xyxy_to_xyah(boxes[best]));
                    self.stable += 1;
                } else {
                    self.reset();
                }
                best
            }
            Some(track) => {
                track.predict();
                let predicted = track.predicted();
                let weighted: Vec<f32> = ious.iter().zip(boxes).map(|(iou, b)| KF_WEIGHT * kalman::iou(predicted, *b) as f32 + (1. - KF_WEIGHT) * iou).collect();
                let best = argmax(&weighted);
                if ious[best] < STABLE_IOU {
                    self.reset();
                } else {
                    track.update(kalman::xyxy_to_xyah(boxes[best]));
                }
                best
            }
        }
    }
}

/// The tracker: the sessions and what it remembers.
pub struct Tracker {
    geometry: Geometry,
    encoder: Session,
    init: Session,
    decode: Session,
    commit: Session,
    frame: u64,
    cond: Option<Remembered>,
    recent: VecDeque<Remembered>,
    chooser: Chooser,
    /// The candidate chosen a frame ago, for the guide's hysteresis.
    last_choice: Option<usize>,
}

/// A frame's features from the encoder, for more than one object to be
/// looked for in the one frame (see [`Tracker::features`]).
pub struct Features {
    f0: Vec<f32>,
    f1: Vec<f32>,
    f2: Vec<f32>,
}

/// One object's track, apart from the tracker's own: its prompted
/// frame's memory and the recent frames'. Several can be followed on one
/// tracker, a frame's features made once for them all (see
/// [`Tracker::start_object`], [`Tracker::next_object`]).
#[derive(Default)]
pub struct Object {
    frame: u64,
    cond: Option<Remembered>,
    recent: VecDeque<Remembered>,
    chooser: Chooser,
    last_choice: Option<usize>,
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
        anyhow::ensure!(side.is_multiple_of(16) && side >= 64, "the side must be a multiple of 16");
        let started = std::time::Instant::now();
        let encoder = session(&files.encoder, providers, cache)?;
        let init = session(&files.init, providers, cache)?;
        let decode = session(&files.decode, providers, cache)?;
        let commit = session(&files.commit, providers, cache)?;
        log::info!("matting: SAM2Matting graphs ready at {side} in {:.1} s", started.elapsed().as_secs_f32());
        Ok(Self { geometry: Geometry { side }, encoder, init, decode, commit, frame: 0, cond: None, recent: VecDeque::new(), chooser: Chooser::default(), last_choice: None })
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
        self.chooser.reset();
        self.last_choice = None;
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
        let (f0, f1, f2) = self.encode(image)?;
        self.start_in(Features { f0, f1, f2 }, image, points)
    }

    /// The features of `image` (the encoder's tensor), for the objects
    /// started or followed in it.
    pub fn features(&mut self, image: &[f32]) -> Result<Features> {
        let (f0, f1, f2) = self.encode(image)?;
        Ok(Features { f0, f1, f2 })
    }

    /// Put `object`'s track in the tracker's place, and the tracker's in
    /// its: the tracker's own steps then work on the object.
    fn swap(&mut self, object: &mut Object) {
        std::mem::swap(&mut self.frame, &mut object.frame);
        std::mem::swap(&mut self.cond, &mut object.cond);
        std::mem::swap(&mut self.recent, &mut object.recent);
        std::mem::swap(&mut self.chooser, &mut object.chooser);
        std::mem::swap(&mut self.last_choice, &mut object.last_choice);
    }

    /// Start a track of its own on what `points` name in the frame
    /// `features` are of (see [`Self::start`]): the track and the object's
    /// alpha. The tracker's own track is left as it was.
    pub fn start_object(&mut self, features: &Features, image: &[f32], points: &[Point]) -> Result<(Object, Vec<f32>)> {
        let mut object = Object::default();
        self.swap(&mut object);
        let alpha = self.start_in(Features { f0: features.f0.clone(), f1: features.f1.clone(), f2: features.f2.clone() }, image, points);
        self.swap(&mut object);
        Ok((object, alpha?))
    }

    /// `object` in the next frame, which `features` are of (see
    /// [`Self::next`]; the choice among candidates is SAMURAI's).
    pub fn next_object(&mut self, features: &Features, image: &[f32], object: &mut Object) -> Result<Step> {
        self.swap(object);
        let step = self.next_in(Features { f0: features.f0.clone(), f1: features.f1.clone(), f2: features.f2.clone() }, image, None);
        self.swap(object);
        step
    }

    fn start_in(&mut self, features: Features, image: &[f32], points: &[Point]) -> Result<Vec<f32>> {
        anyhow::ensure!(!points.is_empty() && points.len() <= MAX_POINTS, "between 1 and {MAX_POINTS} points");
        let Features { f0, f1, f2 } = features;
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
        self.cond = Some(Remembered { frame: 0, maskmem, obj_ptr, best_iou: 1., score: 10. });
        self.recent.clear();
        self.chooser.reset();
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
        self.next(&image, None)?;
        self.reset();
        Ok(())
    }

    /// The next frame of the person being tracked.
    /// The next frame: `guide`, when given, is a person probability plane
    /// of `low` by `low` (see [`Geometry::low`]) that picks among SAM's
    /// candidates ([`fit_guide`]); without one, the choice is SAMURAI's.
    pub fn next(&mut self, image: &[f32], guide: Option<&[f32]>) -> Result<Step> {
        anyhow::ensure!(self.cond.is_some(), "no prompted frame: start the tracker first");
        let started = std::time::Instant::now();
        let (f0, f1, f2) = self.encode(image)?;
        if (self.frame + 1).is_multiple_of(60) {
            log::debug!("matting: frame {}: encoder {:.1} ms", self.frame + 1, started.elapsed().as_secs_f32() * 1000.);
        }
        self.next_in(Features { f0, f1, f2 }, image, guide)
    }

    fn next_in(&mut self, features: Features, image: &[f32], guide: Option<&[f32]>) -> Result<Step> {
        let cond = self.cond.clone().context("no prompted frame: start the tracker first")?;
        let g = self.geometry;
        let Features { f0, f1, f2 } = features;
        let started = std::time::Instant::now();
        self.frame += 1;
        let frame = self.frame;
        let b = bank(frame, &cond, &self.recent, g);
        let banked = started.elapsed();
        let feat = g.feat() as i64;
        let mut inputs = self.feature_inputs(f0.clone(), f1.clone(), f2.clone(), image)?;
        // The decoder has no use for the image; the commit does.
        inputs.retain(|(name, _)| name != "image");
        inputs.extend([
            ("mem_feats".to_string(), tensor(&[NUM_MEM as i64, MEM_DIM as i64, feat, feat], b.mem_feats)?),
            ("mem_tpos_idx".to_string(), tensor_i64(&[NUM_MEM as i64], b.mem_tpos_idx)?),
            ("mem_valid".to_string(), tensor(&[NUM_MEM as i64], b.mem_valid)?),
            ("obj_ptrs".to_string(), tensor(&[MAX_PTR as i64, HID as i64], b.obj_ptrs)?),
            ("obj_pos_pe".to_string(), tensor(&[MAX_PTR as i64, HID as i64], b.obj_pos_pe)?),
            ("ptr_valid".to_string(), tensor(&[MAX_PTR as i64], b.ptr_valid)?),
        ]);
        let (masks, ious, tokens, score, boxes) = {
            let out = self.decode.run(inputs).context("running a frame's decoder")?;
            (output(&out, "masks")?, output(&out, "ious")?, output(&out, "tokens")?, output(&out, "object_score")?, output(&out, "boxes")?)
        };
        let score = score.first().copied().unwrap_or(0.);
        let boxes: Vec<kalman::Rect> = boxes.as_chunks::<4>().0.iter().map(|b| b.map(f64::from)).collect();
        anyhow::ensure!(ious.len() == CANDIDATES && boxes.len() == CANDIDATES, "the decoder gave {} candidates", ious.len());
        let low = g.low();
        let (best, fit) = match guide {
            Some(guide) => fit_guide(&masks, low, guide, self.last_choice),
            None => (self.chooser.choose(&ious, &boxes), 1.),
        };
        self.last_choice = Some(best);
        let per_mask = low * low;
        let mask = masks[best * per_mask..(best + 1) * per_mask].to_vec();
        let token = tokens[best * HID..(best + 1) * HID].to_vec();
        let inputs = {
            let mut v = self.feature_inputs(f0, f1, f2, image)?;
            v.push(("mask".to_string(), tensor(&[1, 1, low as i64, low as i64], mask)?));
            v.push(("token".to_string(), tensor(&[1, HID as i64], token)?));
            v.push(("object_score".to_string(), tensor(&[1, 1], vec![score])?));
            v
        };
        let out = self.commit.run(inputs).context("committing a frame")?;
        let (maskmem, obj_ptr, alpha) = (output(&out, "maskmem")?, output(&out, "obj_ptr")?, output(&out, "alpha")?);
        drop(out);
        if frame.is_multiple_of(60) {
            log::debug!("matting: frame {frame}: bank {:.1} ms, decode+commit {:.1} ms; chose {best} of {:?}", banked.as_secs_f32() * 1000., (started.elapsed() - banked).as_secs_f32() * 1000., ious);
        }
        self.recent.push_back(Remembered { frame, maskmem, obj_ptr, best_iou: ious[best], score });
        // Kept: the last fifteen frames (the pointers' reach) and whatever
        // the next frame's memory would admit, however far back a run of
        // doubtful frames (an occlusion) has pushed the confident ones.
        let keep: std::collections::HashSet<u64> = admitted(frame + 1, &self.recent).into_iter().collect();
        self.recent.retain(|r| frame + 1 - r.frame <= (MAX_PTR - 1) as u64 || keep.contains(&r.frame));
        Ok(Step { alpha, score, fit })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remembered(frame: u64, g: Geometry) -> Remembered {
        Remembered { frame, maskmem: vec![frame as f32; g.mem_len()], obj_ptr: vec![frame as f32 + 0.5; HID], best_iou: 0.9, score: 5. }
    }

    #[test]
    fn a_frame_with_a_doubtful_mask_is_skipped_in_the_memory_but_the_last_never_is() {
        let g = Geometry { side: 64 };
        let cond = remembered(0, g);
        let mut recent: VecDeque<_> = (1..=9).map(|f| remembered(f, g)).collect();
        recent[6].best_iou = 0.2; // frame 7: SAM wasn't sure
        recent[4].score = -0.5; // frame 5: the object had gone
        assert_eq!(admitted(10, &recent), vec![2, 3, 4, 6, 8, 9]);
        let b = bank(10, &cond, &recent, g);
        let m = g.mem_len();
        assert_eq!(&b.mem_feats[m..m + 1], &[9.]);
        assert_eq!(&b.mem_feats[2 * m..2 * m + 1], &[8.]);
        assert_eq!(&b.mem_feats[3 * m..3 * m + 1], &[6.], "frame 7 is skipped");
        assert_eq!(&b.mem_feats[4 * m..4 * m + 1], &[4.], "frame 5 is skipped");
        assert_eq!(b.mem_tpos_idx, vec![6, 0, 1, 2, 3, 4, 5]);
        // The last frame is admitted even when doubtful.
        recent[8].best_iou = 0.1;
        assert_eq!(admitted(10, &recent), vec![2, 3, 4, 6, 8, 9]);
        // Frame 1 only ever enters as the last frame.
        let recent: VecDeque<_> = [remembered(1, g)].into();
        assert_eq!(admitted(2, &recent), vec![1]);
        let recent: VecDeque<_> = [remembered(1, g), remembered(2, g)].into();
        assert_eq!(admitted(3, &recent), vec![2]);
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
    fn the_guide_picks_the_candidate_that_is_the_person() {
        // 4x4 planes: candidate 0 the top row, 1 the top half, 2 the whole square.
        let low = 4;
        let mut masks = vec![-1.; 3 * 16];
        masks[0..4].fill(1.);
        masks[16..24].fill(1.);
        masks[32..48].fill(1.);
        let mut guide = vec![0.; 16];
        guide[..12].fill(0.9); // the person is the top three rows
        let (best, fit) = fit_guide(&masks, low, &guide, None);
        assert_eq!(best, 2);
        assert!((fit - 0.75).abs() < 1e-6);
        // Last frame's choice stays while another fits no better than the margin.
        let mut close = guide.clone();
        close[8..12].fill(0.); // now the top half: candidates 1 and 2 fit 1.0 and 0.5
        assert_eq!(fit_guide(&masks, low, &close, Some(2)).0, 1, "a clear winner takes over");
        guide[12..16].fill(0.9); // the whole square: candidate 2 fits 1.0, 1 fits 0.5
        assert_eq!(fit_guide(&masks, low, &guide, Some(1)).0, 2);
        let mut even = vec![0.; 16];
        even[..10].fill(0.9); // 1 fits 0.8, 2 fits 0.625: 2 keeps its place? no: 0.8 - 0.625 > margin
        assert_eq!(fit_guide(&masks, low, &even, Some(2)).0, 1);
    }

    #[test]
    fn the_chooser_trusts_sam_first_then_the_motion_model() {
        let mut c = Chooser::default();
        let boxes = [[100., 100., 200., 300.], [120., 100., 180., 200.], [0., 0., 0., 0.]];
        // First frame: SAM's best, the model started on its box.
        assert_eq!(c.choose(&[0.6, 0.9, 0.1], &boxes), 1);
        assert_eq!(c.stable, 1);
        // Not yet stable: SAM's best still; a doubtful frame restarts the model.
        assert_eq!(c.choose(&[0.9, 0.5, 0.1], &boxes), 0);
        assert_eq!(c.stable, 2);
        assert_eq!(c.choose(&[0.2, 0.1, 0.1], &boxes), 0);
        assert!(c.track.is_none() && c.stable == 0);
        // Fifteen agreeing frames on the first box, then the model votes.
        for _ in 0..STABLE_FRAMES {
            assert_eq!(c.choose(&[0.9, 0.5, 0.1], &boxes), 0);
        }
        assert_eq!(c.stable, STABLE_FRAMES);
        // SAM slightly prefers the small box now, but the model's box is
        // the big one: the motion score tips it.
        let chosen = c.choose(&[0.80, 0.84, 0.1], &boxes);
        assert_eq!(chosen, 0);
        // An empty candidate never wins on motion (its overlap is zero).
        assert_ne!(c.choose(&[0.5, 0.5, 0.55], &boxes), 2);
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
