//! The camera's background effects, as the official client has them: the
//! caller is matted out of each frame and the room behind them blurred or
//! replaced by a picture, before the frame is previewed and encoded, so
//! what the others see is what the pre-join preview shows.
//!
//! The matting is SAM2Matting on the GPU (see the `teams-matting` crate):
//! in this process on ONNX Runtime's WebGPU provider, or, on an NVIDIA
//! card with the TensorRT for RTX runtime fetched, in the `teams-matting-nv`
//! helper process. Either way it runs on its own thread with a one-frame
//! mailbox: the camera thread hands it the latest frame and composites with
//! the latest alpha it has, so the camera's rate never waits on the model.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use teams_matting::pack::{Pack, MODEL_FP16, MODEL_FP32, NVIDIA_RUNTIME};
use teams_matting::{frame, protocol};

/// What is done with the room behind the caller.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "path", rename_all = "snake_case")]
pub enum Background {
    /// The camera as it is.
    #[default]
    Off,
    /// The room blurred, the caller sharp.
    Blur,
    /// A picture of the user's choosing in place of the room.
    Image(PathBuf),
}

impl Background {
    /// What the picker calls the choice.
    pub fn label(&self) -> String {
        match self {
            Background::Off => "None".into(),
            Background::Blur => "Blur".into(),
            Background::Image(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Picture".into()),
        }
    }
}

/// The blur runs on the frame shrunk by this; a box blur of `BLUR_RADIUS`
/// there, three times over (near a Gaussian), spreads to the scale of the
/// official client's blur when brought back up.
const BLUR_SHRINK: usize = 4;
const BLUR_RADIUS: usize = 6;

/// Where the packs live: the app's data directory, under `matting`.
pub fn packs_root() -> PathBuf {
    crate::store::data_dir().join("matting")
}

/// Where the matting runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// The `teams-matting-nv` helper on TensorRT for RTX.
    Nvidia,
    /// This process, on WebGPU.
    WebGpu,
}

/// What this machine needs to matte: the backend and the packs it takes.
#[derive(Clone, Debug)]
pub struct Plan {
    pub backend: Backend,
    pub model: Pack,
    pub runtime: Option<Pack>,
    pub helper: Option<PathBuf>,
}

impl Plan {
    /// The plan for this machine: the NVIDIA helper when there's an NVIDIA
    /// driver and the helper was built alongside the app, else WebGPU.
    pub fn for_this_machine() -> Self {
        let nvidia = Path::new("/proc/driver/nvidia/version").exists();
        match (nvidia, helper_binary()) {
            (true, Some(helper)) => Self { backend: Backend::Nvidia, model: MODEL_FP32, runtime: Some(NVIDIA_RUNTIME), helper: Some(helper) },
            (true, None) => {
                log::info!("background: an NVIDIA driver but no teams-matting-nv beside the app; matting on WebGPU");
                Self::webgpu()
            }
            _ => Self::webgpu(),
        }
    }

    fn webgpu() -> Self {
        Self { backend: Backend::WebGpu, model: MODEL_FP16, runtime: None, helper: None }
    }

    /// The packs, whether fetched or not.
    pub fn packs(&self) -> Vec<Pack> {
        self.runtime.iter().chain(std::iter::once(&self.model)).copied().collect()
    }

    /// The packs still to fetch.
    pub fn missing(&self) -> Vec<Pack> {
        let root = packs_root();
        self.packs().into_iter().filter(|p| !p.ready(&root)).collect()
    }

    pub fn ready(&self) -> bool {
        self.missing().is_empty()
    }
}

/// The helper next to the app's own executable (or, for a development
/// build, in the release profile's directory beside this one, where
/// `cargo build -p teams-matting-nv --release` puts it), or where
/// `TEAMS_MATTING_NV` points.
fn helper_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TEAMS_MATTING_NV") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("teams-matting-nv"), dir.join("../release/teams-matting-nv")].into_iter().find(|p| p.is_file())
}

/// One frame's alpha, at the model's square.
pub struct AlphaFrame {
    pub side: usize,
    pub data: Vec<f32>,
    pub present: bool,
}

#[derive(Default)]
struct Mailbox {
    /// The latest frame handed in, not yet taken.
    frame: Option<Vec<u8>>,
    /// Forget the person before the next frame (a new camera).
    reset: bool,
    stop: bool,
}

/// The matting kept for the process: loading the model takes seconds (the
/// NVIDIA helper about eight), so the one engine serves the pre-join
/// preview and then the call, and outlives a camera restart by a moment.
/// It lives while any [`MattingLease`] does; [`LINGER`] after the last is
/// dropped, a reaper lets it go.
static SHARED: Mutex<Option<Arc<Matting>>> = Mutex::new(None);
/// How long an unused engine is kept before it is let go.
const LINGER: std::time::Duration = std::time::Duration::from_secs(20);

/// A hold on the process's engine (see [`Matting::shared`]). Dropping it
/// arms the reaper; the engine itself is dropped on the reaper's thread,
/// never on the dropper's (a join on the model thread, and for the NVIDIA
/// helper a wait on its process).
pub struct MattingLease(Arc<Matting>);

impl std::ops::Deref for MattingLease {
    type Target = Matting;
    fn deref(&self) -> &Matting {
        &self.0
    }
}

impl Drop for MattingLease {
    fn drop(&mut self) {
        Matting::release_later();
    }
}

/// Where the process's matting engine stands, for the camera tile to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MattingStatus {
    /// No engine: the background is off.
    Off,
    /// Loading the model (seconds; the NVIDIA helper's first run longer).
    Loading,
    /// Alphas are coming.
    Ready,
    /// The engine stopped (the log says why); frames go out as they are.
    Failed,
}

pub fn matting_status() -> MattingStatus {
    let slot = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    match slot.as_ref() {
        None => MattingStatus::Off,
        Some(m) if !m.alive() => MattingStatus::Failed,
        Some(m) if m.latest().is_some() => MattingStatus::Ready,
        Some(_) => MattingStatus::Loading,
    }
}

/// The matting on its own thread.
pub struct Matting {
    inbox: Arc<(Mutex<Mailbox>, Condvar)>,
    latest: Arc<Mutex<Option<Arc<AlphaFrame>>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    side: usize,
}

impl Matting {
    /// A lease on the process's engine, started under `plan` if it isn't
    /// running (or has stopped).
    pub fn shared(plan: Plan) -> MattingLease {
        let mut slot = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = slot.as_ref().filter(|m| m.alive()) {
            return MattingLease(m.clone());
        }
        let m = Arc::new(Matting::start(plan));
        *slot = Some(m.clone());
        MattingLease(m)
    }

    /// Start the process's engine ahead of the camera (the pre-join screen
    /// opening with a background chosen), so it is ready when the camera
    /// is; the lease keeps it while the pre-join screen is up.
    pub fn warm() -> Option<MattingLease> {
        let plan = Plan::for_this_machine();
        plan.ready().then(|| Matting::shared(plan))
    }

    /// Let the process's engine go after [`LINGER`], unless a lease has
    /// been taken again by then. The drop happens here, on this thread.
    fn release_later() {
        std::thread::Builder::new()
            .name("teams-matting-linger".into())
            .spawn(|| {
                std::thread::sleep(LINGER);
                let idle = {
                    let mut slot = SHARED.lock().unwrap_or_else(|e| e.into_inner());
                    match slot.as_ref() {
                        Some(m) if Arc::strong_count(m) == 1 => slot.take(),
                        _ => None,
                    }
                };
                if idle.is_some() {
                    log::info!("background: the matting engine has been idle for {}s; letting it go", LINGER.as_secs());
                    drop(idle);
                }
            })
            .ok();
    }

    /// Whether the matting thread is still running (it stops on an error).
    fn alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Start matting under `plan` (whose packs must be fetched). Frames
    /// handed in before the model is loaded are dropped.
    pub fn start(plan: Plan) -> Self {
        let inbox: Arc<(Mutex<Mailbox>, Condvar)> = Default::default();
        let latest: Arc<Mutex<Option<Arc<AlphaFrame>>>> = Default::default();
        let (inbox2, latest2) = (inbox.clone(), latest.clone());
        let thread = std::thread::Builder::new()
            .name("teams-matting".into())
            .spawn(move || {
                if let Err(e) = matting_thread(plan, &inbox2, &latest2) {
                    log::warn!("background: matting stopped ({e:#}); with a background on, the room alone goes out");
                    // No alpha from a dead engine: the last one must not go
                    // on compositing over a moving person.
                    if let Ok(mut l) = latest2.lock() {
                        *l = None;
                    }
                }
            })
            .ok();
        Self { inbox, latest, thread, side: teams_matting::SIDE }
    }

    /// The square frames are taken at.
    pub fn side(&self) -> usize {
        self.side
    }

    /// Hand in the latest frame (`side` by `side` RGB); an earlier one not
    /// yet taken is dropped.
    pub fn submit(&self, rgb_square: Vec<u8>) {
        let (lock, cv) = &*self.inbox;
        if let Ok(mut m) = lock.lock() {
            m.frame = Some(rgb_square);
            cv.notify_one();
        }
    }

    /// The latest alpha, if any yet.
    pub fn latest(&self) -> Option<Arc<AlphaFrame>> {
        self.latest.lock().ok().and_then(|l| l.clone())
    }

    /// Forget the person and the last alpha: a new camera is starting.
    pub fn reset(&self) {
        let (lock, cv) = &*self.inbox;
        if let Ok(mut m) = lock.lock() {
            m.reset = true;
            m.frame = None;
            cv.notify_one();
        }
        if let Ok(mut l) = self.latest.lock() {
            *l = None;
        }
    }
}

impl Drop for Matting {
    fn drop(&mut self) {
        let (lock, cv) = &*self.inbox;
        if let Ok(mut m) = lock.lock() {
            m.stop = true;
            cv.notify_all();
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What the mailbox hands the matting thread.
enum Job {
    Frame(Vec<u8>),
    Reset,
}

/// The next job handed in, or `None` to stop.
fn next_job(inbox: &(Mutex<Mailbox>, Condvar)) -> Option<Job> {
    let (lock, cv) = inbox;
    let mut m = lock.lock().ok()?;
    loop {
        if m.stop {
            return None;
        }
        if std::mem::take(&mut m.reset) {
            return Some(Job::Reset);
        }
        if let Some(f) = m.frame.take() {
            return Some(Job::Frame(f));
        }
        m = cv.wait(m).ok()?;
    }
}

trait Matter {
    fn alpha(&mut self, rgb_square: &[u8]) -> Result<AlphaFrame>;
    fn reset(&mut self) -> Result<()>;
}

fn matting_thread(plan: Plan, inbox: &(Mutex<Mailbox>, Condvar), latest: &Mutex<Option<Arc<AlphaFrame>>>) -> Result<()> {
    let (mut matter, backend): (Box<dyn Matter>, Backend) = match plan.backend {
        Backend::Nvidia => match Helper::start(&plan) {
            Ok(h) => (Box::new(h), Backend::Nvidia),
            Err(e) => {
                log::warn!("background: the NVIDIA helper didn't start ({e:#}); matting on WebGPU instead");
                let fallback = Plan::webgpu();
                anyhow::ensure!(fallback.ready(), "the WebGPU weights aren't fetched either");
                (Box::new(Local::start(&fallback)?), Backend::WebGpu)
            }
        },
        Backend::WebGpu => (Box::new(Local::start(&plan)?), Backend::WebGpu),
    };
    let (mut frames, mut spent, mut reported) = (0u32, 0f32, Instant::now());
    while let Some(job) = next_job(inbox) {
        let frame = match job {
            Job::Frame(f) => f,
            Job::Reset => {
                matter.reset()?;
                // Here, after any frame that was in flight: an alpha of the
                // old camera can't land on the new one.
                if let Ok(mut l) = latest.lock() {
                    *l = None;
                }
                continue;
            }
        };
        let started = Instant::now();
        let alpha = matter.alpha(&frame)?;
        if let Ok(mut l) = latest.lock() {
            *l = Some(Arc::new(alpha));
        }
        frames += 1;
        spent += started.elapsed().as_secs_f32() * 1000.;
        if reported.elapsed().as_secs() >= 10 {
            log::info!("background: matting {:.1} ms a frame over {frames} frames ({backend:?})", spent / frames.max(1) as f32);
            frames = 0;
            spent = 0.;
            reported = Instant::now();
        }
    }
    Ok(())
}

/// The engine in this process, on WebGPU.
struct Local {
    engine: teams_matting::Engine,
}

impl Local {
    fn start(plan: &Plan) -> Result<Self> {
        teams_matting::init_runtime();
        let dir = plan.model.dir(&packs_root());
        let providers = vec![ort::ep::WebGPU::default().build().error_on_failure()];
        let tracker = teams_matting::sam2::Tracker::load(&teams_matting::sam2::Files::in_dir(&dir), teams_matting::SIDE, &providers, None)?;
        let prompt = teams_matting::prompt::Prompt::load(&providers, None)?;
        let mut engine = teams_matting::Engine::new(tracker, prompt);
        engine.warm_up()?;
        Ok(Self { engine })
    }
}

impl Matter for Local {
    fn alpha(&mut self, rgb_square: &[u8]) -> Result<AlphaFrame> {
        let a = self.engine.alpha(rgb_square)?;
        Ok(AlphaFrame { side: a.side, data: a.data.to_vec(), present: a.present })
    }

    fn reset(&mut self) -> Result<()> {
        self.engine.reset();
        Ok(())
    }
}

/// The `teams-matting-nv` helper process.
struct Helper {
    child: std::process::Child,
    /// Its input; taken back and closed to end it.
    stdin: Option<std::io::BufWriter<std::process::ChildStdin>>,
    stdout: std::io::BufReader<std::process::ChildStdout>,
    side: u32,
    alpha: Vec<f32>,
    scratch: Vec<u8>,
}

impl Helper {
    fn start(plan: &Plan) -> Result<Self> {
        let helper = plan.helper.clone().context("no helper binary")?;
        let runtime = plan.runtime.context("no runtime pack")?;
        let root = packs_root();
        let cache = crate::store::cache_dir().join("matting-nv");
        let mut child = std::process::Command::new(&helper)
            .arg("--models")
            .arg(plan.model.dir(&root))
            .arg("--runtime")
            .arg(runtime.dir(&root))
            .arg("--cache")
            .arg(&cache)
            .arg("--side")
            .arg(teams_matting::SIDE.to_string())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .with_context(|| format!("starting {}", helper.display()))?;
        // Its log lines become ours.
        if let Some(stderr) = child.stderr.take() {
            std::thread::Builder::new()
                .name("teams-matting-nv-log".into())
                .spawn(move || {
                    use std::io::BufRead as _;
                    for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                        log::info!("matting-nv: {line}");
                    }
                })
                .ok();
        }
        let started = Instant::now();
        let ready = (|| -> Result<(std::io::BufWriter<std::process::ChildStdin>, std::io::BufReader<std::process::ChildStdout>, u32)> {
            let stdin = std::io::BufWriter::with_capacity(1 << 20, child.stdin.take().context("the helper's input")?);
            let mut stdout = std::io::BufReader::with_capacity(1 << 20, child.stdout.take().context("the helper's output")?);
            let (side, alpha_side) = protocol::read_hello(&mut stdout).context("waiting for the helper to load")?;
            anyhow::ensure!(side as usize == teams_matting::SIDE, "the helper runs at {side}, not {}", teams_matting::SIDE);
            log::info!("background: the NVIDIA helper is ready in {:.1} s (alpha at {alpha_side})", started.elapsed().as_secs_f32());
            Ok((stdin, stdout, side))
        })();
        let (stdin, stdout, side) = match ready {
            Ok(r) => r,
            Err(e) => {
                // A helper that didn't come up is reaped, not left as a zombie.
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        Ok(Self { child, stdin: Some(stdin), stdout, side, alpha: Vec::new(), scratch: Vec::new() })
    }
}

impl Matter for Helper {
    fn alpha(&mut self, rgb_square: &[u8]) -> Result<AlphaFrame> {
        let stdin = self.stdin.as_mut().context("the helper's input is closed")?;
        protocol::write_frame(stdin, self.side, rgb_square).context("sending a frame to the helper")?;
        let (side, present) = protocol::read_alpha(&mut self.stdout, &mut self.alpha, &mut self.scratch).context("reading the helper's alpha")?;
        Ok(AlphaFrame { side: side as usize, data: self.alpha.clone(), present })
    }

    fn reset(&mut self) -> Result<()> {
        let stdin = self.stdin.as_mut().context("the helper's input is closed")?;
        protocol::write_reset(stdin).context("resetting the helper")
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // Closing its input ends its loop; give it a moment, then make sure.
        drop(self.stdin.take());
        let deadline = Instant::now() + std::time::Duration::from_millis(500);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A picture for the background, fitted to the frame once per frame size
/// (covering it, cropped at the middle).
struct Picture {
    source: image::RgbImage,
    fitted: Option<(usize, usize, Vec<u8>)>,
}

impl Picture {
    fn load(path: &Path) -> Result<Self> {
        let source = image::open(path).with_context(|| format!("opening {}", path.display()))?.to_rgb8();
        Ok(Self { source, fitted: None })
    }

    fn fitted(&mut self, w: usize, h: usize) -> &[u8] {
        if self.fitted.as_ref().is_none_or(|(fw, fh, _)| (*fw, *fh) != (w, h)) {
            let (sw, sh) = (self.source.width() as f32, self.source.height() as f32);
            let scale = (w as f32 / sw).max(h as f32 / sh);
            let (rw, rh) = ((sw * scale).ceil() as u32, (sh * scale).ceil() as u32);
            let resized = image::imageops::resize(&self.source, rw.max(w as u32), rh.max(h as u32), image::imageops::FilterType::Triangle);
            let (x0, y0) = ((resized.width() as usize - w) / 2, (resized.height() as usize - h) / 2);
            let cropped = image::imageops::crop_imm(&resized, x0 as u32, y0 as u32, w as u32, h as u32).to_image();
            self.fitted = Some((w, h, cropped.into_raw()));
        }
        &self.fitted.as_ref().expect("fitted just now").2
    }
}

/// The room blurred: the frame shrunk and box-blurred three times over,
/// kept small (the compositor brings it up as it lays it in).
#[derive(Default)]
struct Blur {
    small: Vec<f32>,
    scratch: Vec<f32>,
}

impl Blur {
    /// The blurred frame at a [`BLUR_SHRINK`]th of `w` by `h`: the plane
    /// and its size.
    fn small(&mut self, rgb: &[u8], w: usize, h: usize) -> (&[f32], usize, usize) {
        let (sw, sh) = ((w / BLUR_SHRINK).max(1), (h / BLUR_SHRINK).max(1));
        self.small.clear();
        self.small.resize(sw * sh * 3, 0.);
        for sy in 0..sh {
            for sx in 0..sw {
                let (mut sum, mut n) = ([0f32; 3], 0f32);
                for y in sy * BLUR_SHRINK..((sy + 1) * BLUR_SHRINK).min(h) {
                    for x in sx * BLUR_SHRINK..((sx + 1) * BLUR_SHRINK).min(w) {
                        let i = (y * w + x) * 3;
                        sum[0] += f32::from(rgb[i]);
                        sum[1] += f32::from(rgb[i + 1]);
                        sum[2] += f32::from(rgb[i + 2]);
                        n += 1.;
                    }
                }
                let o = (sy * sw + sx) * 3;
                for c in 0..3 {
                    self.small[o + c] = sum[c] / n.max(1.);
                }
            }
        }
        self.scratch.clear();
        self.scratch.resize(sw * sh * 3, 0.);
        for _ in 0..3 {
            box_blur_rows(&self.small, &mut self.scratch, sw, sh, BLUR_RADIUS);
            box_blur_cols(&self.scratch, &mut self.small, sw, sh, BLUR_RADIUS);
        }
        (&self.small, sw, sh)
    }
}

/// A running-sum box blur along each row of an RGB float image.
fn box_blur_rows(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    for y in 0..h {
        for c in 0..3 {
            let at = |x: usize| src[(y * w + x.min(w - 1)) * 3 + c];
            let mut sum: f32 = (0..=r).map(at).sum::<f32>() + at(0) * r as f32;
            let span = (2 * r + 1) as f32;
            for x in 0..w {
                dst[(y * w + x) * 3 + c] = sum / span;
                let leaving = if x >= r { at(x - r) } else { at(0) };
                sum += at(x + r + 1) - leaving;
            }
        }
    }
}

/// The same down each column.
fn box_blur_cols(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    for x in 0..w {
        for c in 0..3 {
            let at = |y: usize| src[(y.min(h - 1) * w + x) * 3 + c];
            let mut sum: f32 = (0..=r).map(at).sum::<f32>() + at(0) * r as f32;
            let span = (2 * r + 1) as f32;
            for y in 0..h {
                dst[(y * w + x) * 3 + c] = sum / span;
                let leaving = if y >= r { at(y - r) } else { at(0) };
                sum += at(y + r + 1) - leaving;
            }
        }
    }
}

/// The effect a camera loop applies to each frame it captures.
pub struct BackgroundEffect {
    /// What was asked for (what [`Self::background`] reports, and what a
    /// caller compares its wish against).
    requested: Background,
    /// What is in effect: the request, or what it fell back to (blur for
    /// an unreadable picture; off without the weights).
    background: Background,
    matting: Option<MattingLease>,
    picture: Option<Picture>,
    blur: Blur,
    square: Vec<u8>,
    /// For the log: frames and time spent compositing, since the last report.
    frames: u32,
    spent: f32,
    reported: Instant,
}

impl BackgroundEffect {
    /// Ready to apply `background`; when its weights aren't fetched or its
    /// picture can't be read, the effect is off and the reason logged (the
    /// call goes on).
    pub fn new(background: Background) -> Self {
        let mut effect = Self {
            requested: Background::Off,
            background: Background::Off,
            matting: None,
            picture: None,
            blur: Blur::default(),
            square: Vec::new(),
            frames: 0,
            spent: 0.,
            reported: Instant::now(),
        };
        effect.set(background);
        effect
    }

    /// Change what is done with the room, on the fly: the model stays
    /// loaded across a switch between blur and a picture, and is started
    /// (shared with the process) when the effect comes on.
    pub fn set(&mut self, background: Background) {
        if background == self.requested {
            return;
        }
        self.requested = background.clone();
        if background == Background::Off {
            self.background = Background::Off;
            self.picture = None;
            self.matting = None;
            return;
        }
        self.picture = None;
        let background = match &background {
            Background::Image(path) => match Picture::load(path) {
                Ok(p) => {
                    self.picture = Some(p);
                    background
                }
                Err(e) => {
                    log::warn!("background: the picture can't be used, blurring instead: {e:#}");
                    Background::Blur
                }
            },
            _ => background,
        };
        if self.matting.is_none() {
            let plan = Plan::for_this_machine();
            if !plan.ready() {
                log::warn!("background: the matting weights aren't fetched; the camera goes out as it is");
                self.background = Background::Off;
                self.picture = None;
                return;
            }
            let matting = Matting::shared(plan);
            // A fresh camera: whatever it followed before is gone.
            matting.reset();
            self.matting = Some(matting);
        }
        self.background = background;
    }

    /// What was asked for (a fallback in effect doesn't change it, so a
    /// caller comparing its wish against this doesn't ask again each frame).
    pub fn background(&self) -> &Background {
        &self.requested
    }

    pub fn is_on(&self) -> bool {
        self.background != Background::Off
    }

    /// Whether the model has produced an alpha yet (frames before that go
    /// out as room alone).
    pub fn ready(&self) -> bool {
        self.matting.as_ref().is_some_and(|m| m.latest().is_some())
    }

    /// Apply the effect to the frame in place.
    pub fn apply(&mut self, rgb: &mut [u8], w: usize, h: usize) {
        let Some(matting) = self.matting.as_ref() else { return };
        if w == 0 || h == 0 || rgb.len() < w * h * 3 {
            return;
        }
        let started = Instant::now();
        frame::squash(rgb, w, h, matting.side(), &mut self.square);
        matting.submit(std::mem::take(&mut self.square));
        // Until the model has spoken (loading, or a fresh camera), the
        // frame is all room: nothing of the real background ever goes out
        // with the effect on, and the caller appears with the first alpha.
        let alpha = matting.latest();
        let room = match (&self.background, self.picture.as_mut()) {
            (Background::Image(_), Some(picture)) => Room::Picture(picture.fitted(w, h)),
            _ => {
                let (small, sw, sh) = self.blur.small(rgb, w, h);
                Room::Blurred(small, sw, sh)
            }
        };
        let alpha_plane = alpha.as_ref().filter(|a| a.present).map(|a| (a.data.as_slice(), a.side));
        composite(rgb, w, h, alpha_plane, room);
        self.frames += 1;
        self.spent += started.elapsed().as_secs_f32() * 1000.;
        if self.reported.elapsed().as_secs() >= 10 {
            log::info!("background: {:?} at {}x{}, compositing {:.1} ms a frame over {} frames", self.background, w, h, self.spent / self.frames.max(1) as f32, self.frames);
            self.frames = 0;
            self.spent = 0.;
            self.reported = Instant::now();
        }
    }
}

/// What replaces the room: a picture at the frame's size, or the frame's
/// own blur at a fraction of it (brought up as it is laid in).
#[derive(Clone, Copy)]
enum Room<'a> {
    Picture(&'a [u8]),
    /// The blurred frame at `w` by `h` (see [`Blur::small`]).
    Blurred(&'a [f32], usize, usize),
}

/// Lay the room in where the alpha isn't the person (a person absent is
/// all room), the rows shared out over the cores: one pass reads the alpha
/// (bilinear from its square) and the room (bilinear from the blur's small
/// frame) and writes the pixel.
fn composite(rgb: &mut [u8], w: usize, h: usize, alpha: Option<(&[f32], usize)>, room: Room<'_>) {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8);
    let rows_per = h.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (chunk, rows) in rgb[..w * h * 3].chunks_mut(rows_per * w * 3).enumerate() {
            let y0 = chunk * rows_per;
            scope.spawn(move || composite_rows(rows, w, h, y0, alpha, room));
        }
    });
}

fn composite_rows(rows: &mut [u8], w: usize, h: usize, y0: usize, alpha: Option<(&[f32], usize)>, room: Room<'_>) {
    let bilinear = |plane: &[f32], pw: usize, ph: usize, channels: usize, fx: f32, fy: f32, c: usize| -> f32 {
        let fx = fx.clamp(0., (pw - 1) as f32);
        let fy = fy.clamp(0., (ph - 1) as f32);
        let (x0, tx) = (fx.floor() as usize, fx.fract());
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let (x1, y1) = ((x0 + 1).min(pw - 1), (y0 + 1).min(ph - 1));
        let at = |x: usize, y: usize| plane[(y * pw + x) * channels + c];
        let top = at(x0, y0) * (1. - tx) + at(x1, y0) * tx;
        let bottom = at(x0, y1) * (1. - tx) + at(x1, y1) * tx;
        top * (1. - ty) + bottom * ty
    };
    for (dy, row) in rows.chunks_exact_mut(w * 3).enumerate() {
        let y = y0 + dy;
        for (x, px) in row.chunks_exact_mut(3).enumerate() {
            let m = match alpha {
                Some((plane, side)) => {
                    let fx = (x as f32 + 0.5) * side as f32 / w as f32 - 0.5;
                    let fy = (y as f32 + 0.5) * side as f32 / h as f32 - 0.5;
                    bilinear(plane, side, side, 1, fx, fy, 0).clamp(0., 1.)
                }
                None => 0.,
            };
            if m >= 0.995 {
                continue;
            }
            for c in 0..3 {
                let r = match room {
                    Room::Picture(p) => f32::from(p[(y * w + x) * 3 + c]),
                    Room::Blurred(small, sw, sh) => {
                        let fx = (x as f32 + 0.5) / BLUR_SHRINK as f32 - 0.5;
                        let fy = (y as f32 + 0.5) / BLUR_SHRINK as f32 - 0.5;
                        bilinear(small, sw, sh, 3, fx, fy, c)
                    }
                };
                px[c] = (f32::from(px[c]) * m + r * (1. - m)).round().clamp(0., 255.) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_keeps_a_flat_frame_flat_and_softens_an_edge() {
        let (w, h) = (64usize, 48usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in w / 2..w {
                let o = (y * w + x) * 3;
                rgb[o..o + 3].copy_from_slice(&[200, 200, 200]);
            }
        }
        let mut blur = Blur::default();
        let (small, sw, sh) = blur.small(&rgb, w, h);
        let mid = small[(sh / 2 * sw + sw / 2) * 3];
        assert!(mid > 40. && mid < 160., "the edge is blended, got {mid}");
        let flat = vec![90u8; w * h * 3];
        let (small, _, _) = blur.small(&flat, w, h);
        assert!(small.iter().all(|&v| (88.0..=92.0).contains(&v)));
    }

    #[test]
    fn compositing_keeps_the_person_and_lays_the_room_in_elsewhere() {
        let (w, h) = (8usize, 4usize);
        let mut rgb = vec![10u8; w * h * 3];
        let picture = vec![200u8; w * h * 3];
        // Alpha square 2x2: left half person.
        let alpha = [1., 0., 1., 0.];
        composite(&mut rgb, w, h, Some((&alpha, 2)), Room::Picture(&picture));
        assert_eq!(rgb[0], 10, "the person's pixel is kept");
        assert_eq!(rgb[(w - 1) * 3], 200, "the room's pixel is the picture");
        // No person at all: all picture.
        let mut rgb = vec![10u8; w * h * 3];
        composite(&mut rgb, w, h, None, Room::Picture(&picture));
        assert!(rgb.iter().all(|&v| v == 200));
        // A blurred room from a 2x1 small plane over an 8x4 frame.
        let small = vec![100., 100., 100., 100., 100., 100.];
        let mut rgb = vec![10u8; w * h * 3];
        composite(&mut rgb, w, h, None, Room::Blurred(&small, 2, 1));
        assert!(rgb.iter().all(|&v| v == 100));
    }

    #[test]
    fn backgrounds_have_labels_and_round_trip() {
        assert_eq!(Background::Blur.label(), "Blur");
        assert_eq!(Background::Image("/tmp/beach.jpg".into()).label(), "beach.jpg");
        let json = serde_json::to_string(&Background::Image("/tmp/beach.jpg".into())).unwrap();
        assert_eq!(serde_json::from_str::<Background>(&json).unwrap(), Background::Image("/tmp/beach.jpg".into()));
        assert_eq!(serde_json::from_str::<Background>(r#"{"kind":"off"}"#).unwrap(), Background::Off);
    }

    #[test]
    fn a_plan_lists_its_packs_with_the_model_last() {
        let plan = Plan::webgpu();
        assert_eq!(plan.backend, Backend::WebGpu);
        assert_eq!(plan.packs().len(), 1);
        let plan = Plan { backend: Backend::Nvidia, model: MODEL_FP32, runtime: Some(NVIDIA_RUNTIME), helper: None };
        let ids: Vec<&str> = plan.packs().iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![NVIDIA_RUNTIME.id, MODEL_FP32.id]);
    }

    #[test]
    fn the_mailbox_keeps_only_the_latest_frame_resets_first_and_stops() {
        let inbox: (Mutex<Mailbox>, Condvar) = Default::default();
        inbox.0.lock().unwrap().frame = Some(vec![1]);
        inbox.0.lock().unwrap().frame = Some(vec![2]);
        inbox.0.lock().unwrap().reset = true;
        assert!(matches!(next_job(&inbox), Some(Job::Reset)));
        assert!(matches!(next_job(&inbox), Some(Job::Frame(f)) if f == vec![2]));
        inbox.0.lock().unwrap().stop = true;
        assert!(next_job(&inbox).is_none());
    }
}
