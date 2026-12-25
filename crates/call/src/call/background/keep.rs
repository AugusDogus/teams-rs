//! Things kept with the caller: a microphone in front of them, say, which
//! the official segmentation takes for the room (it knows people and
//! nothing else) and blurs. The official client has nothing like it.
//!
//! A preview asks for a look ([`keep_look`]): the camera's picture as it
//! is, before the room is blurred or replaced (it is shown to the user
//! alone, never sent), and the things SAM 2 finds in it, each outlined
//! from a point of a grid laid over the picture. The preview draws them
//! for the user to choose from; one picked ([`keep_pick`], or
//! [`keep_pick_at`] for a point no outline covers) is followed from frame
//! to frame from then on, each thing a track of its own on the one
//! tracker (the `teams-matting` crate's, on the GPU), and the outlines
//! together are added to the caller's mask before the room is laid in
//! (see [`super::official`]).
//!
//! The tracker runs on a thread of its own with a one-frame mailbox, as the
//! matting does: the camera loop hands it a frame a few times a second and
//! takes the latest outline, so the camera never waits for it. A thing kept
//! mostly stands still, and where it moves its outline is a moment behind.
//! The thread loads the model when there is something to do and lets it go
//! when nothing has come for a while; what is kept stays kept.

use std::any::Any;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use teams_matting::pack::MODEL_FP16;
use teams_matting::refine::{grey, Refiner};
use teams_matting::sam2::{Features, Files, Mark, Object, Point, Tracker, MIN_OBJECT_SCORE};
use teams_matting::{engine, frame};

use super::packs_root;

/// The least time between two frames handed to the tracker while what
/// is kept is moving, or has not been seen to stand still.
const EVERY: Duration = Duration::from_millis(150);
/// And while it stands still, as a thing on a desk mostly does: a frame
/// takes the tracker over 100 ms of the GPU (117 on an RTX 3070 Ti).
const AT_REST: Duration = Duration::from_millis(600);
/// An outline that shares less than this with the one before has moved.
const MOVED: f32 = 0.92;
/// How long the model is kept with nothing to do.
const LINGER: Duration = Duration::from_secs(20);
/// The most of a frame an outline may cover and still be kept: past it
/// the point is on the room (a wall, the desk) and keeping that would
/// show what the background is there to hide.
const MOST: f32 = 0.2;
/// The least of a frame a thing covers: under it, nothing was there.
const LEAST: f32 = 0.0008;
/// The least of a frame a thing a look offers covers: under it, a speck
/// (a point on one can still pick it).
const SPECK: f32 = 0.004;
/// The grid of points a look outlines from, across and down the picture.
const GRID: (usize, usize) = (10, 6);
/// Two outlines that share this much (of their union) are one thing.
const SAME: f32 = 0.7;
/// A thing found this much inside the caller's own mask is the caller.
const CALLER: f32 = 0.6;
/// The most things kept at once: each is followed in every frame.
pub const KEPT_MOST: usize = 6;

/// Where the keeping stands, for a preview to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum KeepStatus {
    /// Nothing is kept.
    Off = 0,
    /// The model is loading.
    Loading,
    /// A look at the picture is being made.
    Looking,
    /// What is kept is outlined and in the picture.
    Following,
    /// Nothing of what is kept is in view.
    Lost,
    /// The model could not be run (the log says why).
    Failed,
}

/// The camera's picture as it is, and the things found in it, for a
/// preview to offer.
pub struct Look {
    /// Which picture it is of: what [`keep_pick`] is told.
    pub scene: u64,
    /// Changes whenever anything of it does.
    pub number: u64,
    pub width: usize,
    pub height: usize,
    /// The picture, three bytes a pixel.
    pub rgb: Arc<Vec<u8>>,
    /// The side of each thing's alpha: a square laid over the whole picture.
    pub side: usize,
    pub things: Vec<LookThing>,
    /// The whole picture has been gone over.
    pub done: bool,
    /// Why the last pick was not taken, if it was not.
    pub note: Option<&'static str>,
}

pub struct LookThing {
    /// 0 the room to 1 the thing.
    pub alpha: Arc<Vec<f32>>,
    pub kept: bool,
}

/// One thing's track, as its outliner knows it.
pub(super) type Thing = Box<dyn Any + Send>;

/// Outlines what points are on in a frame, and follows each in later ones.
pub(super) trait Outliner {
    /// Take a frame in (squashed to the model's square): what
    /// [`Self::start`] and [`Self::next`] then work on.
    fn look(&mut self, square: &[u8]) -> Result<()>;
    /// The thing `at` (0..1 across and down the frame) is on: its track
    /// and its alpha.
    fn start(&mut self, at: (f32, f32)) -> Result<(Thing, Vec<f32>)>;
    /// `thing` in the frame now taken in; `None` when it is not in view.
    fn next(&mut self, thing: &mut Thing) -> Result<Option<Vec<f32>>>;
    /// The alpha's side.
    fn side(&self) -> usize;
}

/// SAM 2 on WebGPU, from the tracker's weights.
struct Felix {
    tracker: Tracker,
    image: Vec<f32>,
    features: Option<Features>,
}

impl Felix {
    fn load() -> Result<Box<dyn Outliner>> {
        teams_matting::init_runtime();
        let providers = vec![ort::ep::WebGPU::default().build().error_on_failure()];
        let mut tracker = Tracker::load(&Files::in_dir(&MODEL_FP16.dir(&packs_root())), teams_matting::SIDE, &providers, None)?;
        tracker.warm_up()?;
        Ok(Box::new(Self { tracker, image: Vec::new(), features: None }))
    }
}

impl Outliner for Felix {
    fn look(&mut self, square: &[u8]) -> Result<()> {
        frame::normalise(square, self.tracker.geometry().side(), &mut self.image);
        self.features = Some(self.tracker.features(&self.image)?);
        Ok(())
    }

    fn start(&mut self, at: (f32, f32)) -> Result<(Thing, Vec<f32>)> {
        let side = self.tracker.geometry().side() as f32;
        let features = self.features.as_ref().context("no frame was taken in")?;
        let (object, alpha) = self.tracker.start_object(features, &self.image, &[Point { x: at.0 * side, y: at.1 * side, mark: Mark::Person }])?;
        Ok((Box::new(object), alpha))
    }

    fn next(&mut self, thing: &mut Thing) -> Result<Option<Vec<f32>>> {
        let features = self.features.as_ref().context("no frame was taken in")?;
        let object = thing.downcast_mut::<Object>().context("a track that is not this tracker's")?;
        let step = self.tracker.next_object(features, &self.image, object)?;
        Ok((step.score > MIN_OBJECT_SCORE).then_some(step.alpha))
    }

    fn side(&self) -> usize {
        self.tracker.geometry().alpha()
    }
}

/// A thing kept: its track and its latest outline.
struct Kept {
    id: u64,
    thing: Thing,
    alpha: Vec<f32>,
    present: bool,
}

/// A thing found in a look.
struct Found {
    /// The point it was outlined from.
    at: (f32, f32),
    alpha: Arc<Vec<f32>>,
    /// The kept thing it is, if it is kept.
    kept: Option<u64>,
}

/// The picture a look is of, and what was found in it so far.
struct Scene {
    id: u64,
    square: Vec<u8>,
    rgb: Arc<Vec<u8>>,
    width: usize,
    height: usize,
    found: Vec<Found>,
    done: bool,
    note: Option<&'static str>,
}

/// The camera's picture for a look, from a camera loop.
pub(super) struct Still {
    rgb: Vec<u8>,
    width: usize,
    height: usize,
    /// The caller's own mask for it (a byte a pixel), when there is one.
    caller: Option<Vec<u8>>,
}

enum Ask {
    /// Keep the thing of this number in the scene, or let it go if kept.
    Thing(u64, usize),
    /// Keep what is at this point of the scene.
    At(u64, f32, f32),
    Clear,
    /// The look is over.
    Close,
}

enum Job {
    Ask(Ask),
    Still(Still),
    Frame(Vec<u8>),
}

#[derive(Default)]
struct Inbox {
    /// A look was asked for, and no camera loop has handed its picture in.
    wanted: bool,
    still: Option<Still>,
    asks: VecDeque<Ask>,
    /// The latest frame handed in, not yet taken.
    frame: Option<Vec<u8>>,
    /// The tracker's thread is up (loading, or waiting for work).
    running: bool,
    /// The model failed: not tried again until a look is asked for.
    failed: bool,
    stop: bool,
}

/// The outlines of what is kept, together, in one frame.
pub(super) struct Outline {
    /// Which outline it is: no two have one number.
    number: u64,
    /// `side` by `side`, 0 room to 1 kept; `None` with nothing in view.
    alpha: Option<Vec<f32>>,
    side: usize,
    /// Whether it is where the outline before it was.
    still: bool,
}

type Make = Box<dyn Fn() -> Result<Box<dyn Outliner>> + Send + Sync>;

/// What is kept and the tracker that follows it.
pub(super) struct Keep {
    inbox: Mutex<Inbox>,
    wake: Condvar,
    /// What is kept, and the look that is open: the tracker's thread's
    /// while it runs, and left here for the next when it goes.
    kept: Mutex<Vec<Kept>>,
    scene: Mutex<Option<Scene>>,
    count: AtomicUsize,
    latest: Mutex<Option<Arc<Outline>>>,
    look: Mutex<Option<Arc<Look>>>,
    status: AtomicU8,
    numbers: AtomicU64,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    make: Make,
    linger: Duration,
}

/// The process's: every camera loop keeps what was picked.
static KEEP: LazyLock<Arc<Keep>> = LazyLock::new(|| Arc::new(Keep::new(Box::new(Felix::load), LINGER)));

/// Whether the tracker's weights are on this machine: without them nothing
/// can be kept, and no preview offers it.
pub fn keep_fetched() -> bool {
    MODEL_FP16.ready(&packs_root())
}

/// Ask for a look at the camera's picture: a running camera loop with a
/// background on hands its next frame in, and [`keep_looked`] has it, and
/// then the things found in it as they are found.
pub fn keep_look() {
    KEEP.want_look();
}

/// The look, as far as it has got.
pub fn keep_looked() -> Option<Arc<Look>> {
    KEEP.look.lock().ok().and_then(|look| look.clone())
}

/// Keep thing `index` of the look of `scene` with the caller, or let it
/// go if it is kept.
pub fn keep_pick(scene: u64, index: usize) {
    KEEP.ask(Ask::Thing(scene, index));
}

/// Keep what is at (`x`, `y`) of the look of `scene` (each 0..1, across
/// and down the picture).
pub fn keep_pick_at(scene: u64, x: f32, y: f32) {
    KEEP.ask(Ask::At(scene, x.clamp(0., 1.), y.clamp(0., 1.)));
}

/// The look is over: its picture is let go.
pub fn keep_close() {
    KEEP.close();
}

/// Keep nothing but the caller again.
pub fn keep_clear() {
    KEEP.ask(Ask::Clear);
}

/// How many things are kept, and where the keeping stands.
pub fn keep_state() -> (usize, KeepStatus) {
    (KEEP.count(), KEEP.status())
}

/// Stop the tracker and wait for it, on the way out of the process (see
/// [`super::Matting::shutdown`] for why).
pub fn keep_shutdown() {
    KEEP.shutdown();
}

/// How much of their union two alphas share.
fn shared(a: &[f32], b: &[f32]) -> f32 {
    let (mut both, mut either) = (0f32, 0f32);
    for (a, b) in a.iter().zip(b) {
        both += a.min(*b);
        either += a.max(*b);
    }
    both / either.max(1e-6)
}

impl Keep {
    fn new(make: Make, linger: Duration) -> Self {
        Self {
            inbox: Mutex::default(),
            wake: Condvar::new(),
            kept: Mutex::default(),
            scene: Mutex::default(),
            count: AtomicUsize::new(0),
            latest: Mutex::default(),
            look: Mutex::default(),
            status: AtomicU8::new(KeepStatus::Off as u8),
            numbers: AtomicU64::new(1),
            thread: Mutex::default(),
            make,
            linger,
        }
    }

    fn number(&self) -> u64 {
        self.numbers.fetch_add(1, Ordering::Relaxed)
    }

    fn say(&self, status: KeepStatus) {
        self.status.store(status as u8, Ordering::Relaxed);
    }

    fn status(&self) -> KeepStatus {
        match self.status.load(Ordering::Relaxed) {
            1 => KeepStatus::Loading,
            2 => KeepStatus::Looking,
            3 => KeepStatus::Following,
            4 => KeepStatus::Lost,
            5 => KeepStatus::Failed,
            _ => KeepStatus::Off,
        }
    }

    fn count(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }

    fn latest(&self) -> Option<Arc<Outline>> {
        self.latest.lock().ok().and_then(|latest| latest.clone())
    }

    /// The tracker's thread, started if it is not up (and the model has
    /// not failed since the last look was asked for).
    fn run_with(self: &Arc<Self>, inbox: &mut Inbox) {
        if inbox.running || inbox.failed {
            return;
        }
        let keep = self.clone();
        let thread = std::thread::Builder::new().name("teams-keep".into()).spawn(move || keep.run());
        inbox.running = thread.is_ok();
        if let Ok(mut slot) = self.thread.lock() {
            *slot = thread.ok();
        }
    }

    fn want_look(&self) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.wanted = true;
            inbox.failed = false;
        }
        if self.status() == KeepStatus::Off || self.status() == KeepStatus::Failed {
            self.say(KeepStatus::Loading);
        }
    }

    fn wanted(&self) -> bool {
        self.inbox.lock().is_ok_and(|inbox| inbox.wanted)
    }

    /// The picture for the look that was asked for.
    fn still(self: &Arc<Self>, still: Still) {
        let Ok(mut inbox) = self.inbox.lock() else { return };
        if !std::mem::take(&mut inbox.wanted) {
            return;
        }
        inbox.still = Some(still);
        self.run_with(&mut inbox);
        self.wake.notify_one();
    }

    fn ask(self: &Arc<Self>, ask: Ask) {
        let Ok(mut inbox) = self.inbox.lock() else { return };
        // With no tracker up, clearing needs none: the model is not
        // loaded to forget what it was following.
        if matches!(ask, Ask::Clear) && !inbox.running {
            if let Ok(mut kept) = self.kept.lock() {
                kept.clear();
            }
            if let Ok(mut scene) = self.scene.lock() {
                *scene = None;
            }
            if let Ok(mut look) = self.look.lock() {
                *look = None;
            }
            self.count.store(0, Ordering::Relaxed);
            if let Ok(mut latest) = self.latest.lock() {
                *latest = None;
            }
            self.say(KeepStatus::Off);
            return;
        }
        inbox.asks.push_back(ask);
        self.run_with(&mut inbox);
        self.wake.notify_one();
    }

    fn close(&self) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.wanted = false;
            inbox.still = None;
            inbox.asks.push_back(Ask::Close);
        }
        // Gone from the preview at once, whenever the thread gets to it.
        if let Ok(mut look) = self.look.lock() {
            *look = None;
        }
        self.wake.notify_one();
    }

    /// Hand in the latest frame (squashed to the model's square); an
    /// earlier one not yet taken is dropped.
    fn submit(self: &Arc<Self>, square: Vec<u8>) {
        let Ok(mut inbox) = self.inbox.lock() else { return };
        if self.count() == 0 {
            return;
        }
        inbox.frame = Some(square);
        self.run_with(&mut inbox);
        self.wake.notify_one();
    }

    /// The next thing to do, or `None` to stop: told to, or nothing came
    /// for a while.
    fn next_job(&self) -> Option<Job> {
        let mut inbox = self.inbox.lock().ok()?;
        let waiting = Instant::now();
        loop {
            if inbox.stop {
                inbox.running = false;
                return None;
            }
            if let Some(ask) = inbox.asks.pop_front() {
                return Some(Job::Ask(ask));
            }
            if let Some(still) = inbox.still.take() {
                return Some(Job::Still(still));
            }
            if let Some(frame) = inbox.frame.take() {
                return Some(Job::Frame(frame));
            }
            let Some(left) = self.linger.checked_sub(waiting.elapsed()).filter(|left| !left.is_zero()) else {
                log::info!("background: nothing to keep in view for {} s; letting the tracker go", self.linger.as_secs());
                inbox.running = false;
                return None;
            };
            inbox = self.wake.wait_timeout(inbox, left).ok()?.0;
        }
    }

    fn stopping(&self) -> bool {
        self.inbox.lock().map(|inbox| inbox.stop).unwrap_or(true)
    }

    /// The tracker's thread.
    fn run(&self) {
        let started = Instant::now();
        let outcome = (self.make)().and_then(|mut outliner| {
            log::info!("background: the tracker for what is kept with the caller is ready in {:.1} s", started.elapsed().as_secs_f32());
            self.work(outliner.as_mut())
        });
        if let Err(e) = outcome {
            log::warn!("background: nothing can be kept with the caller ({e:#}); what was picked goes with the room. Open the picker again to try once more");
            if let Ok(mut inbox) = self.inbox.lock() {
                inbox.failed = true;
                inbox.frame = None;
                inbox.still = None;
                inbox.asks.clear();
                inbox.running = false;
            }
            // (An ask to close the look may have been among those dropped.)
            if let Ok(mut look) = self.look.lock() {
                *look = None;
            }
            self.say(KeepStatus::Failed);
        }
        // The tracker goes: an outline of some minutes ago is not laid
        // over the next camera's first frames (the thing may have moved,
        // and the room where it was would go out sharp).
        if let Ok(mut latest) = self.latest.lock() {
            *latest = None;
        }
    }

    fn work(&self, outliner: &mut dyn Outliner) -> Result<()> {
        let (mut frames, mut spent, mut reported) = (0u32, 0f32, Instant::now());
        while let Some(job) = self.next_job() {
            // (What is kept and the look are this thread's while it works.)
            let mut kept = self.kept.lock().map_err(|_| anyhow::anyhow!("what is kept was left locked"))?;
            let mut scene = self.scene.lock().map_err(|_| anyhow::anyhow!("the look was left locked"))?;
            match job {
                Job::Ask(ask) => self.answer(outliner, ask, &mut kept, &mut scene)?,
                Job::Still(still) => self.scout(outliner, still, &kept, &mut scene)?,
                Job::Frame(square) if !kept.is_empty() => {
                    let began = Instant::now();
                    self.follow(outliner, &square, &mut kept)?;
                    frames += 1;
                    spent += began.elapsed().as_secs_f32() * 1000.;
                    if reported.elapsed().as_secs() >= 10 {
                        log::info!("background: following {} kept with the caller, {:.0} ms a frame over {frames} frames", kept.len(), spent / frames.max(1) as f32);
                        (frames, spent, reported) = (0, 0., Instant::now());
                    }
                }
                Job::Frame(_) => {}
            }
        }
        Ok(())
    }

    /// The outlines of what is kept, together, for the camera loops; and
    /// the status they make.
    fn publish(&self, kept: &[Kept], side: usize) {
        self.count.store(kept.len(), Ordering::Relaxed);
        // The matting's alpha is sure of people and of little else: a bag
        // comes out at a half where a person would at one. What a look
        // outlines is where it passes a half, so that is what is kept:
        // whole inside the outline, falling away across it.
        let whole = |a: f32| ((a - 0.4) / 0.2).clamp(0., 1.);
        let mut all: Option<Vec<f32>> = None;
        for thing in kept.iter().filter(|thing| thing.present) {
            match all.as_mut() {
                None => all = Some(thing.alpha.iter().map(|a| whole(*a)).collect()),
                Some(all) => all.iter_mut().zip(&thing.alpha).for_each(|(a, b)| *a = a.max(whole(*b))),
            }
        }
        self.say(match (kept.is_empty(), all.is_some()) {
            (true, _) => KeepStatus::Off,
            (false, true) => KeepStatus::Following,
            (false, false) => KeepStatus::Lost,
        });
        if let Ok(mut latest) = self.latest.lock() {
            let still = match (latest.as_ref().and_then(|before| before.alpha.as_ref()), all.as_ref()) {
                (Some(before), Some(now)) => shared(before, now) >= MOVED,
                _ => false,
            };
            *latest = (!kept.is_empty()).then(|| Arc::new(Outline { number: self.number(), alpha: all, side, still }));
        }
    }

    /// The look as it stands, for the preview.
    fn show(&self, scene: &Scene, side: usize) {
        let things = scene.found.iter().map(|found| LookThing { alpha: found.alpha.clone(), kept: found.kept.is_some() }).collect();
        let look = Look { scene: scene.id, number: self.number(), width: scene.width, height: scene.height, rgb: scene.rgb.clone(), side, things, done: scene.done, note: scene.note };
        if let Ok(mut slot) = self.look.lock() {
            *slot = Some(Arc::new(look));
        }
    }

    /// Whether an alpha is a thing: not nothing, and not the room.
    fn a_thing(alpha: &[f32]) -> Result<(), &'static str> {
        match alpha.iter().filter(|a| **a >= 0.5).count() as f32 / alpha.len().max(1) as f32 {
            share if share > MOST => Err("That is the room, not a thing in front of it"),
            share if share < LEAST => Err("Nothing was found there"),
            _ => Ok(()),
        }
    }

    /// A look: the picture shown at once, then gone over a point of the
    /// grid at a time, each thing found shown as it is.
    fn scout(&self, outliner: &mut dyn Outliner, still: Still, kept: &[Kept], scene: &mut Option<Scene>) -> Result<()> {
        let side = outliner.side();
        let (w, h) = (still.width, still.height);
        let mut square = Vec::new();
        frame::squash(&still.rgb, w, h, teams_matting::SIDE, &mut square);
        let caller_at = |x: f32, y: f32| still.caller.as_ref().map_or(0., |caller| f32::from(caller[((y * h as f32) as usize).min(h - 1) * w + ((x * w as f32) as usize).min(w - 1)]) / 255.);
        let mut now = Scene { id: self.number(), square, rgb: Arc::new(still.rgb.clone()), width: w, height: h, found: Vec::new(), done: false, note: None };
        self.say(KeepStatus::Looking);
        self.show(&now, side);
        outliner.look(&now.square).context("taking the picture in for a look")?;
        let cell = |i: usize| ((i % side) as f32 + 0.5, (i / side) as f32 + 0.5);
        'grid: for gy in 0..GRID.1 {
            for gx in 0..GRID.0 {
                if self.stopping() {
                    break 'grid;
                }
                let at = ((gx as f32 + 0.5) / GRID.0 as f32, (gy as f32 + 0.5) / GRID.1 as f32);
                let here = ((at.1 * side as f32) as usize).min(side - 1) * side + ((at.0 * side as f32) as usize).min(side - 1);
                // On the caller, or on a thing found already: nothing new.
                if caller_at(at.0, at.1) > 0.5 || now.found.iter().any(|found| found.alpha[here] >= 0.5) {
                    continue;
                }
                let (_, alpha) = outliner.start(at).context("outlining a thing in the look")?;
                anyhow::ensure!(alpha.len() == side * side, "the tracker's outline is not {side}x{side}");
                if Self::a_thing(&alpha).is_err() || (alpha.iter().filter(|a| **a >= 0.5).count() as f32) < SPECK * alpha.len() as f32 {
                    continue;
                }
                let (mut on_caller, mut all) = (0f32, 0f32);
                for (i, a) in alpha.iter().enumerate().filter(|(_, a)| **a > 0.) {
                    let (x, y) = cell(i);
                    on_caller += a * caller_at(x / side as f32, y / side as f32);
                    all += a;
                }
                if on_caller > CALLER * all || now.found.iter().any(|found| shared(&found.alpha, &alpha) > SAME) {
                    continue;
                }
                let is_kept = kept.iter().find(|thing| thing.present && shared(&thing.alpha, &alpha) > SAME).map(|thing| thing.id);
                now.found.push(Found { at, alpha: Arc::new(alpha), kept: is_kept });
            }
            self.show(&now, side);
        }
        now.done = true;
        self.show(&now, side);
        *scene = Some(now);
        self.publish(kept, side);
        Ok(())
    }

    fn answer(&self, outliner: &mut dyn Outliner, ask: Ask, kept: &mut Vec<Kept>, scene: &mut Option<Scene>) -> Result<()> {
        let side = outliner.side();
        match ask {
            Ask::Close => {
                *scene = None;
                // (One closed while it was being made was shown again since.)
                if let Ok(mut look) = self.look.lock() {
                    *look = None;
                }
                return Ok(());
            }
            Ask::Clear => {
                kept.clear();
                if let Some(scene) = scene.as_mut() {
                    scene.found.iter_mut().for_each(|found| found.kept = None);
                    scene.note = None;
                }
            }
            Ask::Thing(id, index) => {
                let Some(scene) = scene.as_mut().filter(|scene| scene.id == id && index < scene.found.len()) else { return Ok(()) };
                scene.note = None;
                match scene.found[index].kept.take() {
                    Some(was) => kept.retain(|thing| thing.id != was),
                    None if kept.len() >= KEPT_MOST => scene.note = Some("Six things at most can be kept"),
                    None => {
                        outliner.look(&scene.square).context("taking the look's picture in again")?;
                        let (thing, alpha) = outliner.start(scene.found[index].at).context("outlining what was picked")?;
                        let id = self.number();
                        kept.push(Kept { id, thing, alpha, present: true });
                        scene.found[index].kept = Some(id);
                    }
                }
            }
            Ask::At(id, x, y) => {
                let Some(scene) = scene.as_mut().filter(|scene| scene.id == id) else { return Ok(()) };
                scene.note = None;
                if kept.len() >= KEPT_MOST {
                    scene.note = Some("Six things at most can be kept");
                } else {
                    outliner.look(&scene.square).context("taking the look's picture in again")?;
                    let (thing, alpha) = outliner.start((x, y)).context("outlining what was picked")?;
                    match Self::a_thing(&alpha) {
                        Err(why) => scene.note = Some(why),
                        Ok(()) => {
                            let id = self.number();
                            // One of the things found, or a new one beside them.
                            match scene.found.iter_mut().find(|found| shared(&found.alpha, &alpha) > SAME) {
                                Some(found) if found.kept.is_some() => return Ok(()),
                                Some(found) => found.kept = Some(id),
                                None => scene.found.push(Found { at: (x, y), alpha: Arc::new(alpha.clone()), kept: Some(id) }),
                            }
                            kept.push(Kept { id, thing, alpha, present: true });
                        }
                    }
                }
            }
        }
        if let Some(scene) = scene.as_ref() {
            self.show(scene, side);
        }
        self.publish(kept, side);
        Ok(())
    }

    /// What is kept, in a frame from the camera.
    fn follow(&self, outliner: &mut dyn Outliner, square: &[u8], kept: &mut [Kept]) -> Result<()> {
        let side = outliner.side();
        outliner.look(square).context("taking a frame in")?;
        for thing in kept.iter_mut() {
            let alpha = outliner.next(&mut thing.thing).context("following what is kept")?;
            anyhow::ensure!(alpha.as_ref().is_none_or(|alpha| alpha.len() == side * side), "the tracker's outline is not {side}x{side}");
            match alpha.filter(|alpha| Self::a_thing(alpha).is_ok()) {
                // Eased against the outline before it, as the caller's
                // matte is: the edge doesn't flicker.
                Some(alpha) if thing.present && thing.alpha.len() == alpha.len() => engine::steady(&mut thing.alpha, &alpha),
                Some(alpha) => {
                    thing.alpha = alpha;
                    thing.present = true;
                }
                // Out of view, or grown onto the room: not kept this frame.
                None => thing.present = false,
            }
        }
        self.publish(kept, side);
        Ok(())
    }

    fn shutdown(&self) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.stop = true;
        }
        self.wake.notify_all();
        let thread = self.thread.lock().ok().and_then(|mut thread| thread.take());
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}

/// A camera loop's side of it: frames out to the tracker, and its outlines
/// back as a plane at the frame's size for the segmenter.
pub(super) struct Keeper {
    keep: Arc<Keep>,
    square: Vec<u8>,
    sent: Option<Instant>,
    /// The outline the plane last given was made from, and the frame's size.
    given: Option<(u64, usize, usize)>,
    refiner: Refiner,
    /// The frame as the camera took it, for a look that was asked for.
    raw: Option<(Vec<u8>, usize, usize)>,
}

impl Default for Keeper {
    fn default() -> Self {
        Self::of(KEEP.clone())
    }
}

impl Keeper {
    fn of(keep: Arc<Keep>) -> Self {
        Self { keep, square: Vec::new(), sent: None, given: None, refiner: Refiner::default(), raw: None }
    }

    /// Take this frame (`rgb`, `w` by `h`, as the camera took it) into
    /// account. When what the segmenter should keep has changed, it comes
    /// back: a plane of the frame's size (a byte a pixel, 255 kept whole),
    /// or `None` for nothing kept any more.
    pub(super) fn follow(&mut self, rgb: &[u8], w: usize, h: usize) -> Option<Option<Vec<u8>>> {
        if self.keep.wanted() {
            self.raw = Some((rgb[..w * h * 3].to_vec(), w, h));
        }
        if self.keep.count() == 0 {
            self.sent = None;
            return self.given.take().map(|_| None);
        }
        let every = if self.keep.latest().is_some_and(|outline| outline.still) { AT_REST } else { EVERY };
        if self.sent.is_none_or(|sent| sent.elapsed() >= every) {
            frame::squash(rgb, w, h, teams_matting::SIDE, &mut self.square);
            self.keep.submit(self.square.clone());
            self.sent = Some(Instant::now());
        }
        let Some(outline) = self.keep.latest() else {
            return self.given.take().map(|_| None);
        };
        if self.given == Some((outline.number, w, h)) {
            return None;
        }
        self.given = Some((outline.number, w, h));
        Some(outline.alpha.as_ref().map(|alpha| self.plane(alpha, outline.side, rgb, w, h)))
    }

    /// The frame last followed has been segmented: `caller` is the
    /// caller's own mask for it (a byte a pixel), when there is one. A
    /// look that was asked for gets its picture here.
    pub(super) fn looked(&mut self, caller: Option<&[u8]>) {
        if let Some((rgb, width, height)) = self.raw.take() {
            let caller = caller.filter(|caller| caller.len() == width * height).map(<[u8]>::to_vec);
            self.keep.still(Still { rgb, width, height, caller });
        }
    }

    /// `alpha` at the frame's size, its edge brought to the picture's own
    /// (the guided filter the caller's matte had before the official
    /// module): only the part of the frame the outline is in is worked on.
    fn plane(&mut self, alpha: &[f32], side: usize, rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
        let mut plane = vec![0u8; w * h];
        // The outline's box on its own grid, and a little around it for
        // the filter's window.
        let (mut x0, mut y0, mut x1, mut y1) = (side, side, 0, 0);
        for (i, a) in alpha.iter().enumerate() {
            if *a > 0.02 {
                let (x, y) = (i % side, i / side);
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
        if x1 <= x0 || y1 <= y0 {
            return plane;
        }
        const AROUND: usize = 4;
        let (x0, y0) = (x0.saturating_sub(AROUND) * w / side, y0.saturating_sub(AROUND) * h / side);
        let (x1, y1) = (((x1 + AROUND) * w).div_ceil(side).min(w), ((y1 + AROUND) * h).div_ceil(side).min(h));
        self.refiner.fit(alpha, side, rgb, w, h);
        let fitted = self.refiner.coefficients();
        let at = |plane: &[f32], fx: f32, fy: f32| {
            let (fx, fy) = (fx.clamp(0., (side - 1) as f32), fy.clamp(0., (side - 1) as f32));
            let (cx, tx, cy, ty) = (fx as usize, fx.fract(), fy as usize, fy.fract());
            let (nx, ny) = ((cx + 1).min(side - 1), (cy + 1).min(side - 1));
            let top = plane[cy * side + cx] * (1. - tx) + plane[cy * side + nx] * tx;
            let bottom = plane[ny * side + cx] * (1. - tx) + plane[ny * side + nx] * tx;
            top * (1. - ty) + bottom * ty
        };
        for y in y0..y1 {
            let fy = (y as f32 + 0.5) * side as f32 / h as f32 - 0.5;
            for x in x0..x1 {
                let fx = (x as f32 + 0.5) * side as f32 / w as f32 - 0.5;
                let px = &rgb[(y * w + x) * 3..(y * w + x) * 3 + 3];
                let fit = at(fitted.a, fx, fy) * grey(px[0], px[1], px[2]) + at(fitted.b, fx, fy);
                plane[y * w + x] = (fit.clamp(0., 1.) * 255.).round() as u8;
            }
        }
        plane
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_closed_while_it_is_made_is_let_go() {
        struct Slow(Bright);
        impl Outliner for Slow {
            fn look(&mut self, square: &[u8]) -> Result<()> { self.0.look(square) }
            fn start(&mut self, at: (f32, f32)) -> Result<(Thing, Vec<f32>)> {
                std::thread::sleep(Duration::from_millis(5));
                self.0.start(at)
            }
            fn next(&mut self, thing: &mut Thing) -> Result<Option<Vec<f32>>> { self.0.next(thing) }
            fn side(&self) -> usize { self.0.side() }
        }
        let make: Make = Box::new(|| Ok(Box::new(Slow(Bright { side: teams_matting::SIDE / 2, bright: Vec::new(), started: Arc::default() })) as Box<dyn Outliner>));
        let keep = Arc::new(Keep::new(make, Duration::from_secs(5)));
        let mut keeper = Keeper::of(keep.clone());
        let rgb = frame(&[MIC]);
        keep.want_look();
        until("the look did not begin", || { pass(&mut keeper, &rgb); keep.look.lock().unwrap().is_some().then_some(()) });
        keep.close();
        until("the close was not taken", || {
            // Two statements: the thread takes the inbox while it holds the scene.
            let taken = keep.inbox.lock().unwrap().asks.is_empty();
            (taken && keep.scene.lock().unwrap().is_none()).then_some(())
        });
        assert!(keep.look.lock().unwrap().is_none(), "the closed look came back");
        keep.shutdown();
    }

    /// A thing is a patch of the frame that is bright, whole: the one a
    /// point is on, and after that whatever bright patch is where it began.
    struct Bright {
        side: usize,
        bright: Vec<bool>,
        started: Arc<AtomicUsize>,
    }

    impl Bright {
        /// The bright patch that holds `at`, as an alpha; empty in the dark.
        fn patch(&self, at: (f32, f32)) -> Vec<f32> {
            let side = self.side;
            let mut alpha = vec![0f32; side * side];
            let seed = ((at.1 * side as f32) as usize).min(side - 1) * side + ((at.0 * side as f32) as usize).min(side - 1);
            let mut todo = vec![seed];
            while let Some(i) = todo.pop() {
                if !self.bright[i] || alpha[i] > 0. {
                    continue;
                }
                alpha[i] = 1.;
                let (x, y) = (i % side, i / side);
                todo.extend([(x > 0).then(|| i - 1), (x + 1 < side).then(|| i + 1), (y > 0).then(|| i - side), (y + 1 < side).then(|| i + side)].into_iter().flatten());
            }
            alpha
        }
    }

    impl Outliner for Bright {
        fn look(&mut self, square: &[u8]) -> Result<()> {
            let full = teams_matting::SIDE;
            let step = full / self.side;
            self.bright = (0..self.side * self.side).map(|i| square[((i / self.side) * step * full + (i % self.side) * step) * 3] > 128).collect();
            Ok(())
        }

        fn start(&mut self, at: (f32, f32)) -> Result<(Thing, Vec<f32>)> {
            self.started.fetch_add(1, Ordering::Relaxed);
            Ok((Box::new(at), self.patch(at)))
        }

        fn next(&mut self, thing: &mut Thing) -> Result<Option<Vec<f32>>> {
            let at = *thing.downcast_ref::<(f32, f32)>().context("not a thing of this outliner's")?;
            let alpha = self.patch(at);
            Ok(alpha.iter().any(|a| *a > 0.).then_some(alpha))
        }

        fn side(&self) -> usize {
            self.side
        }
    }

    fn keep(linger: Duration) -> (Arc<Keep>, Arc<AtomicUsize>) {
        let started: Arc<AtomicUsize> = Arc::default();
        let made = started.clone();
        let make: Make = Box::new(move || Ok(Box::new(Bright { side: teams_matting::SIDE / 2, bright: Vec::new(), started: made.clone() }) as Box<dyn Outliner>));
        (Arc::new(Keep::new(make, linger)), started)
    }

    const W: usize = 320;
    const H: usize = 180;
    /// Three bright blocks in a dark room: a microphone, a lamp, and the
    /// caller's shirt.
    const MIC: (usize, usize, usize, usize) = (40, 60, 40, 30);
    const LAMP: (usize, usize, usize, usize) = (250, 20, 30, 40);
    const SHIRT: (usize, usize, usize, usize) = (130, 100, 60, 70);

    /// A dark frame with white blocks, each (x, y, width, height).
    fn frame(blocks: &[(usize, usize, usize, usize)]) -> Vec<u8> {
        let mut rgb = vec![20u8; W * H * 3];
        for (bx, by, bw, bh) in blocks {
            for y in *by..by + bh {
                for x in *bx..bx + bw {
                    rgb[(y * W + x) * 3..(y * W + x) * 3 + 3].copy_from_slice(&[255, 255, 255]);
                }
            }
        }
        rgb
    }

    /// The caller's mask: the shirt.
    fn caller() -> Vec<u8> {
        let mut mask = vec![0u8; W * H];
        for y in SHIRT.1..SHIRT.1 + SHIRT.3 {
            mask[y * W + SHIRT.0..y * W + SHIRT.0 + SHIRT.2].fill(255);
        }
        mask
    }

    fn until<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(done) = ready() {
                return done;
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A camera loop's frame: followed, then segmented.
    fn pass(keeper: &mut Keeper, rgb: &[u8]) -> Option<Option<Vec<u8>>> {
        let change = keeper.follow(rgb, W, H);
        keeper.looked(Some(&caller()));
        change
    }

    /// A finished look at the three blocks.
    fn looked(keep: &Arc<Keep>, keeper: &mut Keeper, rgb: &[u8]) -> Arc<Look> {
        keep.want_look();
        until("the look was not made", || {
            pass(keeper, rgb);
            keep.look.lock().unwrap().clone().filter(|look| look.done)
        })
    }

    /// The thing of a look that covers a point of the frame.
    fn thing_at(look: &Look, x: usize, y: usize) -> Option<usize> {
        look.things.iter().position(|thing| thing.alpha[(y * look.side / H) * look.side + x * look.side / W] > 0.5)
    }

    #[test]
    fn a_look_finds_the_things_that_are_not_the_caller_and_a_pick_keeps_one() {
        let (keep, _) = keep(Duration::from_secs(5));
        let mut keeper = Keeper::of(keep.clone());
        let rgb = frame(&[MIC, LAMP, SHIRT]);
        // Nothing asked: nothing to say, and no tracker.
        assert!(pass(&mut keeper, &rgb).is_none());
        assert_eq!(keep.status(), KeepStatus::Off);
        let look = looked(&keep, &mut keeper, &rgb);
        assert_eq!((look.width, look.height, look.rgb.len()), (W, H, W * H * 3));
        assert_eq!(look.things.len(), 2, "the microphone and the lamp, not the shirt");
        let (mic, lamp) = (thing_at(&look, 60, 75).expect("the microphone"), thing_at(&look, 265, 40).expect("the lamp"));
        assert!(thing_at(&look, 160, 135).is_none());
        assert!(look.things.iter().all(|thing| !thing.kept));
        assert_eq!(keep.count(), 0);
        // The microphone is picked: it comes back as a plane, and the look says so.
        keep.ask(Ask::Thing(look.scene, mic));
        let plane = until("no plane for the microphone", || pass(&mut keeper, &rgb).flatten());
        assert_eq!(plane.len(), W * H);
        assert!(plane[75 * W + 60] > 240 && plane[40 * W + 265] == 0 && plane[135 * W + 160] == 0);
        assert_eq!((keep.count(), keep.status()), (1, KeepStatus::Following));
        assert!(keep.look.lock().unwrap().as_ref().unwrap().things[mic].kept);
        // The lamp too: both are in the plane.
        keep.ask(Ask::Thing(look.scene, lamp));
        until("no plane with the lamp", || pass(&mut keeper, &rgb).flatten().filter(|plane| plane[40 * W + 265] > 240 && plane[75 * W + 60] > 240));
        // The microphone picked again is let go.
        keep.ask(Ask::Thing(look.scene, mic));
        until("the microphone was not let go", || pass(&mut keeper, &rgb).flatten().filter(|plane| plane[40 * W + 265] > 240 && plane[75 * W + 60] == 0));
        assert!(!keep.look.lock().unwrap().as_ref().unwrap().things[mic].kept);
        // Cleared: said once.
        keep.ask(Ask::Clear);
        until("the clearing was not said", || pass(&mut keeper, &rgb).filter(Option::is_none));
        assert!(pass(&mut keeper, &rgb).is_none());
        assert_eq!((keep.count(), keep.status()), (0, KeepStatus::Off));
        keep.close();
        assert!(keep.look.lock().unwrap().is_none());
        keep.shutdown();
    }

    #[test]
    fn a_point_picks_what_no_outline_covers_and_the_room_is_refused() {
        let (keep, _) = keep(Duration::from_secs(5));
        let mut keeper = Keeper::of(keep.clone());
        // A wall takes up the left of the picture: over a fifth of it.
        let wall = (0, 0, 100, 180);
        let rgb = frame(&[wall, LAMP]);
        let look = looked(&keep, &mut keeper, &rgb);
        assert_eq!(look.things.len(), 1, "the lamp alone: the wall is the room");
        keep.ask(Ask::At(look.scene, 0.1, 0.5));
        let said = until("the wall was not refused", || keep.look.lock().unwrap().clone().filter(|look| look.note.is_some()));
        assert_eq!(said.note, Some("That is the room, not a thing in front of it"));
        keep.ask(Ask::At(look.scene, 0.5, 0.9));
        until("the dark was not refused", || keep.look.lock().unwrap().clone().filter(|look| look.note == Some("Nothing was found there")));
        assert_eq!(keep.count(), 0);
        // On the lamp: the thing found is the thing kept, not a second one.
        keep.ask(Ask::At(look.scene, 0.83, 0.2));
        let kept = until("the lamp was not kept", || keep.look.lock().unwrap().clone().filter(|look| look.things.iter().any(|thing| thing.kept)));
        assert_eq!((kept.things.len(), kept.note, keep.count()), (1, None, 1));
        keep.shutdown();
    }

    #[test]
    fn a_thing_gone_from_view_is_not_kept_until_it_is_back() {
        let (keep, _) = keep(Duration::from_secs(5));
        let mut keeper = Keeper::of(keep.clone());
        let rgb = frame(&[MIC, LAMP]);
        let look = looked(&keep, &mut keeper, &rgb);
        keep.ask(Ask::Thing(look.scene, thing_at(&look, 60, 75).expect("the microphone")));
        until("no plane for the microphone", || pass(&mut keeper, &rgb).flatten());
        let gone = frame(&[LAMP]);
        until("the microphone was kept though gone", || {
            keeper.sent = None;
            pass(&mut keeper, &gone).filter(Option::is_none)
        });
        assert_eq!((keep.count(), keep.status()), (1, KeepStatus::Lost));
        until("the microphone did not come back", || {
            keeper.sent = None;
            pass(&mut keeper, &rgb).flatten()
        });
        assert_eq!(keep.status(), KeepStatus::Following);
        // Seen twice in one place, it is at rest, and frames go to the
        // tracker less often; moved, they go as often as before.
        until("the microphone was not seen at rest", || {
            keeper.sent = None;
            pass(&mut keeper, &rgb);
            keep.latest().filter(|outline| outline.still)
        });
        let moved = frame(&[(MIC.0 + 6, MIC.1, MIC.2, MIC.3), LAMP]);
        until("the microphone was not seen to move", || {
            keeper.sent = None;
            pass(&mut keeper, &moved);
            keep.latest().filter(|outline| !outline.still && outline.alpha.is_some())
        });
        keep.shutdown();
    }

    #[test]
    fn the_tracker_is_let_go_when_nothing_comes_and_what_is_kept_is_followed_by_the_next() {
        let (keep, started) = keep(Duration::from_millis(50));
        let mut keeper = Keeper::of(keep.clone());
        let rgb = frame(&[MIC, LAMP]);
        let look = looked(&keep, &mut keeper, &rgb);
        keep.ask(Ask::Thing(look.scene, thing_at(&look, 60, 75).expect("the microphone")));
        until("no plane for the microphone", || pass(&mut keeper, &rgb).flatten());
        until("the tracker was not let go", || (!keep.inbox.lock().unwrap().running).then_some(()));
        let outlined = started.load(Ordering::Relaxed);
        until("its outline stayed", || keep.latest().is_none().then_some(()));
        // The next frame starts it again, the microphone still kept and
        // not outlined afresh.
        until("the tracker did not start again", || {
            keeper.sent = None;
            pass(&mut keeper, &rgb);
            keep.latest().filter(|outline| outline.alpha.is_some())
        });
        assert_eq!((keep.count(), started.load(Ordering::Relaxed)), (1, outlined));
        keep.shutdown();
    }

    #[test]
    fn a_model_that_cant_be_run_is_not_tried_again_until_a_look_is_asked_for() {
        let tries = Arc::new(AtomicUsize::new(0));
        let tried = tries.clone();
        let make: Make = Box::new(move || {
            tried.fetch_add(1, Ordering::Relaxed);
            anyhow::bail!("no GPU here")
        });
        let keep = Arc::new(Keep::new(make, Duration::from_secs(5)));
        let mut keeper = Keeper::of(keep.clone());
        let rgb = frame(&[MIC]);
        keep.want_look();
        until("the failure was not said", || {
            pass(&mut keeper, &rgb);
            (keep.status() == KeepStatus::Failed).then_some(())
        });
        keep.ask(Ask::Clear);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(tries.load(Ordering::Relaxed), 1);
        keep.want_look();
        until("the second look was not tried", || {
            pass(&mut keeper, &rgb);
            (tries.load(Ordering::Relaxed) == 2).then_some(())
        });
        keep.shutdown();
    }

    /// The real tracker, on the CPU, over a real picture: `TEAMS_KEEP_MODELS`
    /// names the tracker's graphs' folder, `TEAMS_KEEP_FRAME` a 1280x720
    /// picture as raw RGB, `TEAMS_KEEP_MODULE` the official module's file
    /// (for the caller's mask), and `TEAMS_KEEP_OUT` where the look is
    /// drawn (a PPM: the picture with each thing found outlined).
    #[test]
    #[ignore = "needs the tracker's graphs and a picture: see the comment"]
    fn a_look_at_a_real_picture() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let (w, h) = (1280usize, 720usize);
        let rgb = std::fs::read(var("TEAMS_KEEP_FRAME")).expect("the picture");
        assert_eq!(rgb.len(), w * h * 3);
        let mut segmenter = teams_slimcv::native::track::Segmenter::load(&std::fs::read(var("TEAMS_KEEP_MODULE")).expect("the module")).expect("the port");
        let (mut out, mut mask) = (Vec::new(), Vec::new());
        for _ in 0..8 {
            segmenter.process(&rgb, 3, w, h, &mut out, &mut mask).expect("a frame");
        }
        let models = std::path::PathBuf::from(var("TEAMS_KEEP_MODELS"));
        let make: Make = Box::new(move || {
            teams_matting::init_runtime();
            let tracker = Tracker::load(&Files::in_dir(&models), teams_matting::SIDE, &[], None)?;
            Ok(Box::new(Felix { tracker, image: Vec::new(), features: None }) as Box<dyn Outliner>)
        });
        let keep = Arc::new(Keep::new(make, Duration::from_secs(60)));
        let mut keeper = Keeper::of(keep.clone());
        keep.want_look();
        let began = Instant::now();
        keeper.follow(&rgb, w, h);
        keeper.looked(Some(segmenter.caller()));
        let look = loop {
            assert!(began.elapsed() < Duration::from_secs(600), "the look was not made");
            if let Some(look) = keep.look.lock().unwrap().clone().filter(|look| look.done) {
                break look;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        println!("{} things found in {:.1} s", look.things.len(), began.elapsed().as_secs_f32());
        // Drawn at half size: a thing's pixels lightened, its edge in a
        // colour of its own.
        let (dw, dh) = (w / 2, h / 2);
        let mut drawn: Vec<u8> = (0..dw * dh).flat_map(|p| {
            let at = ((p / dw) * 2 * w + (p % dw) * 2) * 3;
            [rgb[at] / 2, rgb[at + 1] / 2, rgb[at + 2] / 2]
        }).collect();
        for (n, thing) in look.things.iter().enumerate() {
            let inside = |x: usize, y: usize| thing.alpha[(y * look.side / dh) * look.side + x * look.side / dw] >= 0.5;
            let colour = [[255, 80, 80], [80, 255, 80], [80, 160, 255], [255, 255, 80], [255, 80, 255], [80, 255, 255]][n % 6];
            let share = thing.alpha.iter().filter(|a| **a >= 0.5).count() as f32 / thing.alpha.len() as f32;
            println!("thing {n}: {:.1}% of the picture, {:?}", share * 100., colour);
            for y in 0..dh - 1 {
                for x in 0..dw - 1 {
                    let p = (y * dw + x) * 3;
                    if inside(x, y) != inside(x + 1, y) || inside(x, y) != inside(x, y + 1) {
                        drawn[p..p + 3].copy_from_slice(&colour);
                    } else if inside(x, y) {
                        (0..3).for_each(|c| drawn[p + c] = drawn[p + c].saturating_mul(2));
                    }
                }
            }
        }
        let mut ppm = format!("P6\n{dw} {dh}\n255\n").into_bytes();
        ppm.extend_from_slice(&drawn);
        std::fs::write(var("TEAMS_KEEP_OUT"), ppm).expect("the drawing");
        // And one kept, followed in the same picture.
        if !look.things.is_empty() {
            keep.ask(Ask::Thing(look.scene, 0));
            let plane = until_long("no plane for the first thing", || {
                keeper.sent = None;
                keeper.follow(&rgb, w, h).flatten()
            });
            let outline = keep.latest().expect("an outline");
            let alpha = outline.alpha.as_ref().expect("in view");
            println!(
                "the first thing kept: {} pixels of the frame over a half, {} over none, the most {}; its alpha covers {:.1}% and is at most {:.2}",
                plane.iter().filter(|p| **p > 128).count(),
                plane.iter().filter(|p| **p > 0).count(),
                plane.iter().max().copied().unwrap_or(0),
                alpha.iter().sum::<f32>() / alpha.len() as f32 * 100.,
                alpha.iter().copied().fold(0f32, f32::max)
            );
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(1500));
                keeper.sent = None;
                if let Some(Some(plane)) = keeper.follow(&rgb, w, h) {
                    println!("then {} pixels over a half", plane.iter().filter(|p| **p > 128).count());
                }
            }
        }
        keep.shutdown();
    }

    fn until_long<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(done) = ready() {
                return done;
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn two_alphas_share_what_both_cover() {
        assert_eq!(shared(&[1., 1., 0., 0.], &[1., 1., 0., 0.]), 1.);
        assert_eq!(shared(&[1., 1., 0., 0.], &[0., 1., 1., 0.]), 1. / 3.);
        assert_eq!(shared(&[0.; 4], &[0.; 4]), 0.);
    }
}
