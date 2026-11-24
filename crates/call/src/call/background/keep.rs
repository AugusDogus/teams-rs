//! Things kept with the caller: a microphone in front of them, say, which
//! the official segmentation takes for the room (it knows people and
//! nothing else) and blurs. The user clicks on the thing in a preview;
//! SAM 2 (the tracker of the `teams-matting` crate, on the GPU) outlines
//! what the clicks are on and follows it from frame to frame, and the
//! outline is added to the caller's mask before the room is laid in (see
//! [`super::official`]). The official client has nothing like it.
//!
//! The tracker runs on a thread of its own with a one-frame mailbox, as the
//! matting does: the camera loop hands it a frame a few times a second and
//! takes the latest outline, so the camera never waits for it. A thing kept
//! mostly stands still, and where it moves its outline is a moment behind.
//! The thread loads the model when the first frame comes with clicks to
//! follow and lets it go when no camera has handed it a frame for a while.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use teams_matting::pack::MODEL_FP16;
use teams_matting::refine::{grey, Refiner};
use teams_matting::sam2::{Files, Mark, Point, Tracker, MAX_POINTS, MIN_OBJECT_SCORE};
use teams_matting::{engine, frame};

use super::packs_root;

/// The least time between two frames handed to the tracker.
const EVERY: Duration = Duration::from_millis(150);
/// How long the model is kept with no frame coming.
const LINGER: Duration = Duration::from_secs(20);
/// The most of a frame an outline may cover and still be kept: past it the
/// clicks have landed on the room (a wall, the desk) and keeping that
/// would show what the background is there to hide.
const MOST: f32 = 0.2;

/// Where the keeping stands, for a preview to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum KeepStatus {
    /// Nothing was clicked.
    Off = 0,
    /// The model is loading, or the first outline is being made.
    Loading,
    /// The thing is outlined and kept.
    Following,
    /// The thing is not in view, or the clicks took in too much of the
    /// picture: nothing is kept.
    Lost,
    /// The model could not be run (the log says why).
    Failed,
}

/// Outlines what clicks are on in a frame, then follows it.
pub(super) trait Outliner {
    /// The thing `points` (each 0..1 across and down the frame) are on in
    /// `square` (the frame squashed to the model's square): its alpha.
    fn start(&mut self, square: &[u8], points: &[(f32, f32)]) -> Result<Vec<f32>>;
    /// The same thing in a later frame; `None` when it is not in view.
    fn next(&mut self, square: &[u8]) -> Result<Option<Vec<f32>>>;
    /// The alpha's side.
    fn side(&self) -> usize;
}

/// SAM 2 on WebGPU, from the tracker's weights.
struct Sam {
    tracker: Tracker,
    image: Vec<f32>,
}

impl Sam {
    fn load() -> Result<Box<dyn Outliner>> {
        teams_matting::init_runtime();
        let providers = vec![ort::ep::WebGPU::default().build().error_on_failure()];
        let mut tracker = Tracker::load(&Files::in_dir(&MODEL_FP16.dir(&packs_root())), teams_matting::SIDE, &providers, None)?;
        tracker.warm_up()?;
        Ok(Box::new(Self { tracker, image: Vec::new() }))
    }
}

impl Outliner for Sam {
    fn start(&mut self, square: &[u8], points: &[(f32, f32)]) -> Result<Vec<f32>> {
        let side = self.tracker.geometry().side();
        frame::normalise(square, side, &mut self.image);
        let points: Vec<Point> = points.iter().map(|(x, y)| Point { x: x * side as f32, y: y * side as f32, mark: Mark::Person }).collect();
        self.tracker.start(&self.image, &points)
    }

    fn next(&mut self, square: &[u8]) -> Result<Option<Vec<f32>>> {
        frame::normalise(square, self.tracker.geometry().side(), &mut self.image);
        let step = self.tracker.next(&self.image, None)?;
        Ok((step.score > MIN_OBJECT_SCORE).then_some(step.alpha))
    }

    fn side(&self) -> usize {
        self.tracker.geometry().alpha()
    }
}

/// What was clicked, and which set of clicks it is.
#[derive(Clone, Default)]
struct Clicks {
    points: Vec<(f32, f32)>,
    set: u64,
}

#[derive(Default)]
struct Inbox {
    clicks: Clicks,
    /// The latest frame handed in, not yet taken.
    frame: Option<Vec<u8>>,
    /// The tracker's thread is up (loading, or waiting for a frame).
    running: bool,
    /// The set of clicks the model failed under: not tried again until
    /// something else is clicked.
    failed: Option<u64>,
    stop: bool,
}

/// The thing's alpha in one frame.
pub(super) struct Outline {
    /// Which outline it is: a later one has a larger number.
    number: u64,
    /// `side` by `side`, 0 room to 1 the thing; `None` with nothing to keep.
    alpha: Option<Vec<f32>>,
    side: usize,
}

type Make = Box<dyn Fn() -> Result<Box<dyn Outliner>> + Send + Sync>;

/// The clicks and the tracker that follows them.
pub(super) struct Keep {
    inbox: Mutex<Inbox>,
    wake: Condvar,
    latest: Mutex<Option<Arc<Outline>>>,
    status: AtomicU8,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    make: Make,
    linger: Duration,
}

/// The process's: every camera loop keeps what was clicked.
static KEEP: LazyLock<Arc<Keep>> = LazyLock::new(|| Arc::new(Keep::new(Box::new(Sam::load), LINGER)));

/// Whether the tracker's weights are on this machine: without them nothing
/// can be kept, and no preview offers it.
pub fn keep_fetched() -> bool {
    MODEL_FP16.ready(&packs_root())
}

/// Keep what is at (`x`, `y`) of the camera's picture (each 0..1, across
/// and down) with the caller, beside what was clicked before.
pub fn keep_click(x: f32, y: f32) {
    KEEP.click(x, y);
}

/// Keep nothing but the caller again.
pub fn keep_clear() {
    KEEP.clear();
}

/// How many clicks are kept, and where the keeping stands.
pub fn keep_state() -> (usize, KeepStatus) {
    (KEEP.clicks().points.len(), KEEP.status())
}

/// Stop the tracker and wait for it, on the way out of the process (see
/// [`super::Matting::shutdown`] for why).
pub fn keep_shutdown() {
    KEEP.shutdown();
}

impl Keep {
    fn new(make: Make, linger: Duration) -> Self {
        Self { inbox: Mutex::default(), wake: Condvar::new(), latest: Mutex::default(), status: AtomicU8::new(KeepStatus::Off as u8), thread: Mutex::default(), make, linger }
    }

    fn say(&self, status: KeepStatus) {
        self.status.store(status as u8, Ordering::Relaxed);
    }

    fn status(&self) -> KeepStatus {
        match self.status.load(Ordering::Relaxed) {
            1 => KeepStatus::Loading,
            2 => KeepStatus::Following,
            3 => KeepStatus::Lost,
            4 => KeepStatus::Failed,
            _ => KeepStatus::Off,
        }
    }

    fn clicks(&self) -> Clicks {
        self.inbox.lock().map(|inbox| inbox.clicks.clone()).unwrap_or_default()
    }

    fn click(&self, x: f32, y: f32) {
        let Ok(mut inbox) = self.inbox.lock() else { return };
        // The tracker takes so many points: the oldest gives way.
        if inbox.clicks.points.len() == MAX_POINTS {
            inbox.clicks.points.remove(0);
        }
        inbox.clicks.points.push((x.clamp(0., 1.), y.clamp(0., 1.)));
        inbox.clicks.set += 1;
        self.say(KeepStatus::Loading);
    }

    fn clear(&self) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.clicks.points.clear();
            inbox.clicks.set += 1;
            inbox.frame = None;
        }
        if let Ok(mut latest) = self.latest.lock() {
            *latest = None;
        }
        self.say(KeepStatus::Off);
    }

    fn latest(&self) -> Option<Arc<Outline>> {
        self.latest.lock().ok().and_then(|latest| latest.clone())
    }

    /// Hand in the latest frame (squashed to the model's square); an
    /// earlier one not yet taken is dropped. The tracker's thread is
    /// started if it is not up.
    fn submit(self: &Arc<Self>, square: Vec<u8>) {
        let Ok(mut inbox) = self.inbox.lock() else { return };
        if inbox.clicks.points.is_empty() || inbox.failed == Some(inbox.clicks.set) {
            return;
        }
        inbox.frame = Some(square);
        if !inbox.running {
            let keep = self.clone();
            let thread = std::thread::Builder::new().name("teams-keep".into()).spawn(move || keep.run());
            inbox.running = thread.is_ok();
            if let Ok(mut slot) = self.thread.lock() {
                *slot = thread.ok();
            }
        }
        self.wake.notify_one();
    }

    /// The next frame handed in and the clicks of the moment, or `None` to
    /// stop: told to, or nothing came for a while.
    fn next_frame(&self) -> Option<(Vec<u8>, Clicks)> {
        let mut inbox = self.inbox.lock().ok()?;
        let waiting = Instant::now();
        loop {
            if inbox.stop {
                inbox.running = false;
                return None;
            }
            if let Some(frame) = inbox.frame.take() {
                return Some((frame, inbox.clicks.clone()));
            }
            let left = self.linger.checked_sub(waiting.elapsed()).filter(|left| !left.is_zero());
            let Some(left) = left else {
                log::info!("background: nothing to keep in view for {} s; letting the tracker go", self.linger.as_secs());
                inbox.running = false;
                return None;
            };
            inbox = self.wake.wait_timeout(inbox, left).ok()?.0;
        }
    }

    /// The tracker's thread.
    fn run(&self) {
        let started = Instant::now();
        let outcome = (self.make)().and_then(|mut outliner| {
            log::info!("background: the tracker for what is kept with the caller is ready in {:.1} s", started.elapsed().as_secs_f32());
            self.follow(outliner.as_mut())
        });
        if let Err(e) = outcome {
            log::warn!("background: what was clicked can't be kept with the caller ({e:#}); it goes with the room. Click it again to try once more");
            if let Ok(mut inbox) = self.inbox.lock() {
                inbox.failed = Some(inbox.clicks.set);
                inbox.frame = None;
                inbox.running = false;
            }
            if let Ok(mut latest) = self.latest.lock() {
                *latest = None;
            }
            self.say(KeepStatus::Failed);
        }
    }

    fn follow(&self, outliner: &mut dyn Outliner) -> Result<()> {
        let side = outliner.side();
        let mut following: Option<u64> = None;
        let mut steadied: Vec<f32> = Vec::new();
        let mut number = 0u64;
        let (mut frames, mut spent, mut reported) = (0u32, 0f32, Instant::now());
        while let Some((square, clicks)) = self.next_frame() {
            if clicks.points.is_empty() {
                continue;
            }
            let began = Instant::now();
            let alpha = if following == Some(clicks.set) {
                outliner.next(&square).context("following what is kept")?
            } else {
                following = Some(clicks.set);
                steadied.clear();
                Some(outliner.start(&square, &clicks.points).context("outlining what was clicked")?)
            };
            anyhow::ensure!(alpha.as_ref().is_none_or(|alpha| alpha.len() == side * side), "the tracker's outline is not {side}x{side}");
            let share = alpha.as_ref().map(|alpha| alpha.iter().sum::<f32>() / (side * side) as f32);
            let alpha = match (alpha, share) {
                (Some(alpha), Some(share)) if share <= MOST && share > 0. => {
                    // Eased against the outline before it, as the caller's
                    // matte is: the edge doesn't flicker.
                    if steadied.len() == alpha.len() {
                        engine::steady(&mut steadied, &alpha);
                    } else {
                        steadied = alpha;
                    }
                    Some(steadied.clone())
                }
                (_, share) => {
                    if let Some(share) = share.filter(|share| *share > MOST) {
                        log::warn!("background: what was clicked covers {:.0}% of the picture, which is the room and not a thing in front of it; nothing is kept", share * 100.);
                    }
                    steadied.clear();
                    None
                }
            };
            // Clicks cleared or changed while this frame was worked on: its
            // outline is of the old ones.
            let current = self.clicks().set == clicks.set;
            if current {
                self.say(if alpha.is_some() { KeepStatus::Following } else { KeepStatus::Lost });
                number += 1;
                if let Ok(mut latest) = self.latest.lock() {
                    *latest = Some(Arc::new(Outline { number, alpha, side }));
                }
            }
            frames += 1;
            spent += began.elapsed().as_secs_f32() * 1000.;
            if reported.elapsed().as_secs() >= 10 {
                log::info!("background: following what is kept with the caller, {:.0} ms a frame over {frames} frames", spent / frames.max(1) as f32);
                frames = 0;
                spent = 0.;
                reported = Instant::now();
            }
        }
        // The tracker goes: an outline of some minutes ago is not laid
        // over the next camera's first frames (the thing may have moved,
        // and the room where it was would go out sharp).
        if let Ok(mut latest) = self.latest.lock() {
            *latest = None;
        }
        if !self.clicks().points.is_empty() {
            self.say(KeepStatus::Loading);
        }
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
}

impl Default for Keeper {
    fn default() -> Self {
        Self::of(KEEP.clone())
    }
}

impl Keeper {
    fn of(keep: Arc<Keep>) -> Self {
        Self { keep, square: Vec::new(), sent: None, given: None, refiner: Refiner::default() }
    }

    /// Take this frame (`rgb`, `w` by `h`) into account. When what the
    /// segmenter should keep has changed, it comes back: a plane of the
    /// frame's size (a byte a pixel, 255 kept whole), or `None` for
    /// nothing kept any more.
    pub(super) fn follow(&mut self, rgb: &[u8], w: usize, h: usize) -> Option<Option<Vec<u8>>> {
        if self.keep.clicks().points.is_empty() {
            self.sent = None;
            return self.given.take().map(|_| None);
        }
        if self.sent.is_none_or(|sent| sent.elapsed() >= EVERY) {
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

    /// What is bright in the frame is the thing: all of it at the first
    /// frame, and after that for as long as any of it is there.
    struct Bright {
        side: usize,
        started: Arc<Mutex<Vec<Vec<(f32, f32)>>>>,
    }

    impl Bright {
        fn alpha(&self, square: &[u8]) -> Vec<f32> {
            let full = teams_matting::SIDE;
            let step = full / self.side;
            (0..self.side * self.side).map(|i| if square[((i / self.side) * step * full + (i % self.side) * step) * 3] > 128 { 1. } else { 0. }).collect()
        }
    }

    impl Outliner for Bright {
        fn start(&mut self, square: &[u8], points: &[(f32, f32)]) -> Result<Vec<f32>> {
            self.started.lock().unwrap().push(points.to_vec());
            Ok(self.alpha(square))
        }

        fn next(&mut self, square: &[u8]) -> Result<Option<Vec<f32>>> {
            let alpha = self.alpha(square);
            Ok(alpha.iter().any(|a| *a > 0.).then_some(alpha))
        }

        fn side(&self) -> usize {
            self.side
        }
    }

    type Started = Arc<Mutex<Vec<Vec<(f32, f32)>>>>;

    fn keep(linger: Duration) -> (Arc<Keep>, Started) {
        let started: Started = Arc::default();
        let made = started.clone();
        let make: Make = Box::new(move || Ok(Box::new(Bright { side: teams_matting::SIDE / 2, started: made.clone() }) as Box<dyn Outliner>));
        (Arc::new(Keep::new(make, linger)), started)
    }

    /// A dark `w` by `h` frame with a white block of `bw` by `bh` at (`bx`, `by`).
    fn frame(w: usize, h: usize, (bx, by, bw, bh): (usize, usize, usize, usize)) -> Vec<u8> {
        let mut rgb = vec![20u8; w * h * 3];
        for y in by..by + bh {
            for x in bx..bx + bw {
                rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        rgb
    }

    /// Hand frames in until the keeper has something new to say.
    fn until_change(keeper: &mut Keeper, rgb: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(change) = keeper.follow(rgb, w, h) {
                return change;
            }
            assert!(Instant::now() < deadline, "the keeper said nothing new");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn what_is_clicked_comes_back_as_a_plane_at_the_frames_size_and_goes_when_cleared() {
        let (keep, started) = keep(Duration::from_secs(5));
        let mut keeper = Keeper::of(keep.clone());
        let (w, h) = (320, 180);
        let rgb = frame(w, h, (100, 60, 40, 30));
        // Nothing clicked: nothing to say, and no tracker.
        assert!(keeper.follow(&rgb, w, h).is_none());
        assert_eq!(keep.status(), KeepStatus::Off);
        keep.click(0.37, 0.4);
        assert_eq!(keep.status(), KeepStatus::Loading);
        let plane = until_change(&mut keeper, &rgb, w, h).expect("a plane");
        assert_eq!(plane.len(), w * h);
        assert_eq!(keep.status(), KeepStatus::Following);
        assert_eq!(*started.lock().unwrap(), vec![vec![(0.37, 0.4)]]);
        // The block is kept and the room well away from it is not.
        assert!(plane[75 * w + 120] > 240, "the block's middle is {}", plane[75 * w + 120]);
        assert_eq!(plane[20 * w + 20], 0);
        assert_eq!(plane[150 * w + 300], 0);
        let kept = plane.iter().filter(|p| **p > 128).count();
        assert!((1000..1500).contains(&kept), "{kept} pixels kept of the block's 1200");
        // A second click starts over with both.
        keep.click(0.4, 0.45);
        let deadline = Instant::now() + Duration::from_secs(5);
        while started.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "the second click was not taken up");
            keeper.follow(&rgb, w, h);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(started.lock().unwrap()[1], vec![(0.37, 0.4), (0.4, 0.45)]);
        // Cleared: said once, at the next frame.
        keep.clear();
        assert_eq!(keeper.follow(&rgb, w, h), Some(None));
        assert!(keeper.follow(&rgb, w, h).is_none());
        assert_eq!(keep.status(), KeepStatus::Off);
        keep.shutdown();
    }

    #[test]
    fn a_thing_gone_from_view_or_too_much_of_the_picture_is_not_kept() {
        let (keep, _) = keep(Duration::from_secs(5));
        let mut keeper = Keeper::of(keep.clone());
        let (w, h) = (320, 180);
        keep.click(0.37, 0.4);
        assert!(until_change(&mut keeper, &frame(w, h, (100, 60, 40, 30)), w, h).is_some());
        // The thing leaves: nothing kept, and the status says so.
        std::thread::sleep(EVERY);
        assert!(until_change(&mut keeper, &frame(w, h, (0, 0, 0, 0)), w, h).is_none());
        assert_eq!(keep.status(), KeepStatus::Lost);
        // Back, but as half the picture: the room, not a thing.
        std::thread::sleep(EVERY);
        let wall = frame(w, h, (0, 0, 160, 180));
        keep.click(0.2, 0.5);
        let deadline = Instant::now() + Duration::from_secs(5);
        while keep.status() != KeepStatus::Lost || keep.latest().is_none_or(|o| o.alpha.is_some()) {
            assert!(Instant::now() < deadline, "the wall was kept");
            keeper.follow(&wall, w, h);
            std::thread::sleep(Duration::from_millis(10));
        }
        keep.shutdown();
    }

    #[test]
    fn the_tracker_is_let_go_when_no_frame_comes_and_started_again_by_the_next() {
        let (keep, started) = keep(Duration::from_millis(50));
        let mut keeper = Keeper::of(keep.clone());
        let (w, h) = (320, 180);
        let rgb = frame(w, h, (100, 60, 40, 30));
        keep.click(0.37, 0.4);
        assert!(until_change(&mut keeper, &rgb, w, h).is_some());
        let deadline = Instant::now() + Duration::from_secs(5);
        while keep.inbox.lock().unwrap().running {
            assert!(Instant::now() < deadline, "the tracker was not let go");
            std::thread::sleep(Duration::from_millis(10));
        }
        // The next frame starts it again, from the clicks.
        std::thread::sleep(EVERY);
        while started.lock().unwrap().len() < 2 {
            assert!(Instant::now() < deadline, "the tracker did not start again");
            keeper.follow(&rgb, w, h);
            std::thread::sleep(Duration::from_millis(10));
        }
        keep.shutdown();
    }

    #[test]
    fn a_model_that_cant_be_run_is_not_tried_again_until_something_else_is_clicked() {
        let tries = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let tried = tries.clone();
        let make: Make = Box::new(move || {
            tried.fetch_add(1, Ordering::Relaxed);
            anyhow::bail!("no GPU here")
        });
        let keep = Arc::new(Keep::new(make, Duration::from_secs(5)));
        let mut keeper = Keeper::of(keep.clone());
        let (w, h) = (320, 180);
        let rgb = frame(w, h, (100, 60, 40, 30));
        keep.click(0.37, 0.4);
        let deadline = Instant::now() + Duration::from_secs(5);
        while keep.status() != KeepStatus::Failed {
            assert!(Instant::now() < deadline, "the failure was not said");
            keeper.follow(&rgb, w, h);
            std::thread::sleep(Duration::from_millis(10));
        }
        keeper.sent = None;
        keeper.follow(&rgb, w, h);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(tries.load(Ordering::Relaxed), 1);
        keep.click(0.4, 0.4);
        keeper.sent = None;
        keeper.follow(&rgb, w, h);
        while tries.load(Ordering::Relaxed) < 2 {
            assert!(Instant::now() < deadline, "the second click was not tried");
            std::thread::sleep(Duration::from_millis(10));
        }
        keep.shutdown();
    }
}
