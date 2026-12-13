//! The matting engine as the app runs it: a plan of what this machine
//! needs (the runtime and the packs), one engine shared by the process
//! under leases, its thread with a one-frame mailbox, and the two backends
//! behind it: the engine in this process on WebGPU, or the
//! `teams-matting-nv` helper process on TensorRT for RTX.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use anyhow::{Context as _, Result};
use teams_matting::pack::{Pack, MODEL_FP16};
#[cfg(any(test, not(all(target_os = "macos", target_arch = "x86_64"))))]
use teams_matting::pack::{MODEL_FP32, NVIDIA_RUNTIME, OFFICIAL_SEGMENTATION};
#[cfg(all(target_os = "macos", target_arch = "x86_64"))]
use crate::macos;
use teams_matting::{protocol, AlphaFrame};

use super::packs_root;

/// What this machine needs to matte: the runtime and the packs it takes.
#[derive(Clone, Debug)]
pub enum Plan {
    /// The `teams-matting-nv` helper on TensorRT for RTX.
    Nvidia { helper: PathBuf, runtime: Pack, model: Pack },
    /// This process, on WebGPU.
    WebGpu { model: Pack },
    /// The official web client's own segmentation module, in the camera
    /// loop on the CPU (see [`super::official`]): no engine of this kind.
    Official { module: Pack },
    /// Apple's built-in person segmentation, with no downloaded model.
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    Vision,
}

impl Plan {
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    pub fn for_this_machine() -> Self {
        Self::Vision
    }

    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    pub fn tracker() -> Self {
        Self::Vision
    }

    /// The plan for this machine: what the official client itself does.
    #[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
    pub fn for_this_machine() -> Self {
        Plan::Official { module: OFFICIAL_SEGMENTATION }
    }

    /// What mattes when the official module can't be run (its loader has
    /// changed past what is known of it): SAM2Matting, tracked, in the
    /// NVIDIA helper when there's an NVIDIA driver and the helper was built
    /// alongside the app, else on WebGPU.
    #[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
    pub fn tracker() -> Self {
        let nvidia = Path::new("/proc/driver/nvidia/version").exists();
        match (nvidia, helper_binary()) {
            (true, Some(helper)) => Plan::Nvidia { helper, runtime: NVIDIA_RUNTIME, model: MODEL_FP32 },
            (true, None) => {
                log::info!("background: an NVIDIA driver but no teams-matting-nv beside the app; matting on WebGPU");
                Self::webgpu()
            }
            _ => Self::webgpu(),
        }
    }

    fn webgpu() -> Self {
        Plan::WebGpu { model: MODEL_FP16 }
    }

    /// The weights.
    pub fn model(&self) -> Option<Pack> {
        match self {
            Plan::Nvidia { model, .. } | Plan::WebGpu { model } => Some(*model),
            Plan::Official { module } => Some(*module),
            #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
            Plan::Vision => None,
        }
    }

    /// The packs, whether fetched or not (the runtime first).
    pub fn packs(&self) -> Vec<Pack> {
        match self {
            Plan::Nvidia { runtime, model, .. } => vec![*runtime, *model],
            Plan::WebGpu { model } => vec![*model],
            Plan::Official { module } => vec![*module],
            #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
            Plan::Vision => vec![],
        }
    }

    /// The packs still to fetch.
    pub fn missing(&self) -> Vec<Pack> {
        let root = packs_root();
        self.packs().into_iter().filter(|p| !p.ready(&root)).collect()
    }

    pub fn ready(&self) -> bool {
        self.missing().is_empty()
    }

    fn name(&self) -> &'static str {
        match self {
            Plan::Nvidia { .. } => "NVIDIA helper",
            Plan::WebGpu { .. } => "WebGPU",
            Plan::Official { .. } => "the official module",
            #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
            Plan::Vision => "Apple Vision",
        }
    }
}

/// The helper next to the app's own executable (or, for a development
/// build, in the release profile's directory beside this one, where
/// `cargo build -p teams-matting-nv --release` puts it), or where
/// `TEAMS_MATTING_NV` points.
#[cfg(not(all(target_os = "macos", target_arch = "x86_64")))]
fn helper_binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("TEAMS_MATTING_NV") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [dir.join("teams-matting-nv"), dir.join("../release/teams-matting-nv")].into_iter().find(|p| p.is_file())
}

/// An alpha and the frame it was made from: the number [`Matting::submit`]
/// gave that frame, so whoever lays the alpha in lays it over that frame
/// and not a later one (the person has moved by then, and the matte trails
/// behind them).
pub struct Matted {
    pub frame: u64,
    pub alpha: AlphaFrame,
}

/// The numbers frames are handed in under, one run for the process: two
/// camera loops on the one engine never take each other's alpha for theirs.
static NEXT_FRAME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Default)]
struct Mailbox {
    /// The latest frame handed in, not yet taken, and its number.
    frame: Option<(u64, Vec<u8>)>,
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
#[repr(u8)]
pub enum MattingStatus {
    /// No engine: the background is off.
    Off = 0,
    /// Loading the model (seconds; the NVIDIA helper's first run longer).
    Loading,
    /// Alphas are coming.
    Ready,
    /// The engine stopped (the log says why); the room alone goes out.
    Failed,
}

pub fn matting_status() -> MattingStatus {
    let official = super::official::status();
    if official != MattingStatus::Off {
        return official;
    }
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
    latest: Arc<Mutex<Option<Arc<Matted>>>>,
    /// Taken by whoever joins it: the drop, or [`Matting::shutdown`].
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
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
        // (The official module has no engine to warm: it loads in half a
        // second, in the camera loop's own effect.)
        (plan.ready() && !matches!(plan, Plan::Official { .. })).then(|| Matting::shared(plan))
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

    /// Stop the process's engine, whatever leases are out, and wait for
    /// it: for the way out of the process. A return from `main` with the
    /// model thread mid-inference tears the GPU driver down under it (a
    /// segfault at exit, seen on Dawn's Vulkan); the join here lets the
    /// frame in flight finish and the sessions close first.
    pub fn shutdown() {
        let taken = SHARED.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(m) = taken {
            m.stop();
        }
    }

    /// Whether the matting thread is still running (it stops on an error).
    fn alive(&self) -> bool {
        self.thread.lock().map(|t| t.as_ref().is_some_and(|t| !t.is_finished())).unwrap_or(false)
    }

    /// Tell the thread to stop and wait for it (once; later calls find it gone).
    fn stop(&self) {
        let (lock, cv) = &*self.inbox;
        if let Ok(mut m) = lock.lock() {
            m.stop = true;
            cv.notify_all();
        }
        let handle = self.thread.lock().ok().and_then(|mut t| t.take());
        if let Some(t) = handle {
            let _ = t.join();
        }
    }

    /// Start matting under `plan` (whose packs must be fetched). Frames
    /// handed in before the model is loaded are dropped.
    fn start(plan: Plan) -> Self {
        Self::start_with(move || backend_for(&plan))
    }

    /// Start matting on the backend `make` gives (made on the matting
    /// thread: loading a model takes seconds).
    fn start_with(make: impl FnOnce() -> Result<(Box<dyn Backend>, &'static str)> + Send + 'static) -> Self {
        let inbox: Arc<(Mutex<Mailbox>, Condvar)> = Default::default();
        let latest: Arc<Mutex<Option<Arc<Matted>>>> = Default::default();
        let (inbox2, latest2) = (inbox.clone(), latest.clone());
        let thread = std::thread::Builder::new()
            .name("teams-matting".into())
            .spawn(move || {
                if let Err(e) = make().and_then(|(backend, name)| matting_thread(backend, name, &inbox2, &latest2)) {
                    log::warn!("background: matting stopped ({e:#}); with a background on, the room alone goes out");
                    // No alpha from a dead engine: the last one must not go
                    // on compositing over a moving person.
                    if let Ok(mut l) = latest2.lock() {
                        *l = None;
                    }
                }
            })
            .ok();
        Self { inbox, latest, thread: Mutex::new(thread), side: teams_matting::SIDE }
    }

    /// The square frames are taken at.
    pub fn side(&self) -> usize {
        self.side
    }

    /// Hand in the latest frame (`side` by `side` RGB); an earlier one not
    /// yet taken is dropped, and never gets an alpha. The number is the
    /// frame's, which its alpha comes back under ([`Matted::frame`]).
    pub fn submit(&self, rgb_square: Vec<u8>) -> u64 {
        let number = NEXT_FRAME.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (lock, cv) = &*self.inbox;
        if let Ok(mut m) = lock.lock() {
            m.frame = Some((number, rgb_square));
            cv.notify_one();
        }
        number
    }

    /// The latest alpha, if any yet, and the frame it is of.
    pub fn latest(&self) -> Option<Arc<Matted>> {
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
        self.stop();
    }
}

#[cfg(test)]
impl MattingLease {
    /// An engine of the test's own on `backend`, apart from the process's.
    pub(super) fn of(backend: impl Backend + Send + 'static) -> Self {
        Self(Arc::new(Matting::start_with(move || Ok((Box::new(backend) as Box<dyn Backend>, "test")))))
    }
}

/// What the mailbox hands the matting thread.
enum Job {
    Frame(u64, Vec<u8>),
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
        if let Some((number, f)) = m.frame.take() {
            return Some(Job::Frame(number, f));
        }
        m = cv.wait(m).ok()?;
    }
}

/// Where the frames go: an engine in this process or the helper's.
pub(super) trait Backend {
    fn alpha(&mut self, rgb_square: &[u8]) -> Result<AlphaFrame>;
    fn reset(&mut self) -> Result<()>;
}

/// The backend `plan` names, loaded, and what the log calls it.
fn backend_for(plan: &Plan) -> Result<(Box<dyn Backend>, &'static str)> {
    Ok(match plan {
        Plan::Nvidia { helper, runtime, model } => match Helper::start(helper, *runtime, *model) {
            Ok(h) => (Box::new(h), plan.name()),
            Err(e) => {
                log::warn!("background: the NVIDIA helper didn't start ({e:#}); matting on WebGPU instead");
                let fallback = Plan::webgpu();
                anyhow::ensure!(fallback.ready(), "the WebGPU weights aren't fetched either");
                (Box::new(Local::start(fallback.model().context("WebGPU plan has no model")?)?), fallback.name())
            }
        },
        Plan::WebGpu { model } => (Box::new(Local::start(*model)?), plan.name()),
        Plan::Official { .. } => anyhow::bail!("the official module runs in the camera loop, not on the matting thread"),
        #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
        Plan::Vision => (Box::new(Helper::spawn(macos::helper().arg("segment"), "Apple Vision")?), plan.name()),
    })
}

fn matting_thread(mut backend: Box<dyn Backend>, name: &str, inbox: &(Mutex<Mailbox>, Condvar), latest: &Mutex<Option<Arc<Matted>>>) -> Result<()> {
    let (mut frames, mut spent, mut reported) = (0u32, 0f32, Instant::now());
    while let Some(job) = next_job(inbox) {
        let (number, frame) = match job {
            Job::Frame(number, f) => (number, f),
            Job::Reset => {
                backend.reset()?;
                // Here, after any frame that was in flight: an alpha of the
                // old camera can't land on the new one.
                if let Ok(mut l) = latest.lock() {
                    *l = None;
                }
                continue;
            }
        };
        let started = Instant::now();
        let alpha = backend.alpha(&frame)?;
        if let Ok(mut l) = latest.lock() {
            *l = Some(Arc::new(Matted { frame: number, alpha }));
        }
        frames += 1;
        spent += started.elapsed().as_secs_f32() * 1000.;
        if reported.elapsed().as_secs() >= 10 {
            log::info!("background: matting {:.1} ms a frame over {frames} frames ({name})", spent / frames.max(1) as f32);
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
    fn start(model: Pack) -> Result<Self> {
        #[cfg(all(windows, target_env = "gnu"))]
        {
            let dll = std::env::current_exe()?.with_file_name("onnxruntime.dll");
            ort::init_from(&dll).with_context(|| format!("WebGPU matting needs ONNX Runtime beside the app at {}", dll.display()))?.with_name("teams-matting").commit();
        }
        #[cfg(not(all(windows, target_env = "gnu")))]
        teams_matting::init_runtime();
        let providers = vec![ort::ep::WebGPU::default().build().error_on_failure()];
        Ok(Self { engine: teams_matting::Engine::load(&model.dir(&packs_root()), teams_matting::SIDE, &providers, None)? })
    }
}

impl Backend for Local {
    fn alpha(&mut self, rgb_square: &[u8]) -> Result<AlphaFrame> {
        Ok(self.engine.alpha(rgb_square)?.to_owned())
    }

    fn reset(&mut self) -> Result<()> {
        self.engine.reset();
        Ok(())
    }
}

/// A matting helper using the frame/alpha pipe protocol.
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
    fn start(helper: &Path, runtime: Pack, model: Pack) -> Result<Self> {
        let root = packs_root();
        let cache = crate::store::cache_dir().join("matting-nv");
        let mut command = std::process::Command::new(helper);
        command
            .arg("--models")
            .arg(model.dir(&root))
            .arg("--runtime")
            .arg(runtime.dir(&root))
            .arg("--cache")
            .arg(&cache)
            .arg("--side")
            .arg(teams_matting::SIDE.to_string());
        Self::spawn(&mut command, "NVIDIA")
    }

    fn spawn(command: &mut std::process::Command, name: &'static str) -> Result<Self> {
        let mut child = command
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .with_context(|| format!("starting the {name} background helper"))?;
        // Its log lines become ours.
        if let Some(stderr) = child.stderr.take() {
            std::thread::Builder::new()
                .name("teams-matting-helper-log".into())
                .spawn(move || {
                    use std::io::BufRead as _;
                    for line in std::io::BufReader::new(stderr).lines().map_while(Result::ok) {
                        log::info!("matting {name}: {line}");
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
            log::info!("background: the {name} helper is ready in {:.1} s (alpha at {alpha_side})", started.elapsed().as_secs_f32());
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

impl Backend for Helper {
    fn alpha(&mut self, rgb_square: &[u8]) -> Result<AlphaFrame> {
        let stdin = self.stdin.as_mut().context("the helper's input is closed")?;
        protocol::write_frame(stdin, self.side, rgb_square).context("sending a frame to the helper")?;
        let (side, present) = protocol::read_alpha(&mut self.stdout, &mut self.alpha, &mut self.scratch).context("reading the helper's alpha")?;
        Ok(AlphaFrame { side: side as usize, data: std::mem::take(&mut self.alpha), present })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    #[test]
    fn intel_backgrounds_use_vision_without_downloads() {
        let plan = Plan::for_this_machine();
        assert!(matches!(plan, Plan::Vision));
        assert!(plan.packs().is_empty());
        assert!(plan.model().is_none());
        assert!(plan.ready());
    }

    #[test]
    fn a_plan_lists_its_packs_with_the_model_last() {
        let plan = Plan::webgpu();
        assert_eq!(plan.packs().len(), 1);
        assert_eq!(plan.model().expect("WebGPU model").id, MODEL_FP16.id);
        let plan = Plan::Nvidia { helper: "/nonexistent".into(), runtime: NVIDIA_RUNTIME, model: MODEL_FP32 };
        let ids: Vec<&str> = plan.packs().iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![NVIDIA_RUNTIME.id, MODEL_FP32.id]);
        assert_eq!(plan.name(), "NVIDIA helper");
    }

    #[test]
    fn the_mailbox_keeps_only_the_latest_frame_resets_first_and_stops() {
        let inbox: (Mutex<Mailbox>, Condvar) = Default::default();
        inbox.0.lock().unwrap().frame = Some((1, vec![1]));
        inbox.0.lock().unwrap().frame = Some((2, vec![2]));
        inbox.0.lock().unwrap().reset = true;
        assert!(matches!(next_job(&inbox), Some(Job::Reset)));
        assert!(matches!(next_job(&inbox), Some(Job::Frame(2, f)) if f == vec![2]));
        inbox.0.lock().unwrap().stop = true;
        assert!(next_job(&inbox).is_none());
    }
}
