//! The camera's background effects, as the official client has them: the
//! caller is matted out of each frame and the room behind them blurred or
//! replaced by a picture, before the frame is previewed and encoded, so
//! what the others see is what the pre-join preview shows.
//!
//! The matting is SAM2Matting on the GPU (see the `teams-matting` crate),
//! run by [`matting`]: in this process on ONNX Runtime's WebGPU provider,
//! or, on an NVIDIA card with the TensorRT for RTX runtime fetched, in the
//! `teams-matting-nv` helper process. (That is what mattes where the
//! official client's own module can't be run; where it can, which is the
//! plan, the frame goes through that module in the camera loop itself:
//! see [`official`].) Either way it runs on its own thread
//! with a one-frame mailbox, so the camera's rate never waits on the model:
//! the camera thread hands it the latest frame, keeps the frame (see
//! [`Held`]), and what goes out is the newest frame whose own alpha has
//! come back, composited with it (see [`room`]). The picture is behind the
//! camera by the model's time for a frame; the matte is never behind the
//! picture, which is what a matte laid over a later frame is: the person
//! has moved, and their outline trails after them.

mod keep;
mod matting;
mod official;
mod room;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use teams_matting::frame;
use teams_matting::refine::Refiner;

pub use keep::{keep_clear, keep_close, keep_fetched, keep_look, keep_looked, keep_pick, keep_pick_at, keep_shutdown, keep_state, KeepStatus, Look, LookThing, KEPT_MOST};
pub use matting::{matting_status, Matted, Matting, MattingLease, MattingStatus, Plan};
use room::{composite, Blur, Picture, Room};

/// What is done with the room behind the caller (teams-model's, which the
/// settings keep).
pub use teams_model::call::Background;

/// Where the packs live: the app's data directory, under `matting`.
pub fn packs_root() -> PathBuf {
    crate::store::data_dir().join("matting")
}

/// The effect a camera loop applies to each frame it captures.
pub struct BackgroundEffect {
    /// What was asked for (what [`Self::follow`] compares the wish against:
    /// a fallback in effect doesn't make it ask again each frame).
    requested: Background,
    /// What is in effect: the request, or what it fell back to (blur for
    /// an unreadable picture; off without the weights).
    background: Background,
    matting: Option<MattingLease>,
    /// The official client's module, when that is what mattes: the frame
    /// goes through it here and nothing below is used.
    official: Option<official::Official>,
    /// What was clicked to be kept with the caller, followed for the
    /// official module's port to keep.
    keeper: keep::Keeper,
    picture: Option<Picture>,
    blur: Blur,
    /// The matte fitted to each frame along its edges.
    refiner: Refiner,
    square: Vec<u8>,
    /// The frames handed to the model, until their alphas come back.
    held: Held,
    /// What last went out: a frame composited with its own alpha, its
    /// number and its size. It goes out again until the next is ready.
    shown: Option<Shown>,
    /// For the log: frames and time spent compositing, and how long after
    /// their capture the frames shown went out, since the last report.
    frames: u32,
    spent: f32,
    behind: f32,
    paired: u32,
    reported: Instant,
}

/// A frame composited with its own alpha.
struct Shown {
    frame: u64,
    rgb: Vec<u8>,
    w: usize,
    h: usize,
}

/// The most frames kept waiting for their alphas: what the camera takes in
/// a quarter of a second, far past the model's time for one.
const HELD_MAX: usize = 8;

/// The frames handed to the model, each under the number its alpha comes
/// back with, oldest first. Only the latest handed in is ever taken by the
/// model (its mailbox holds one), so most wait for nothing and are dropped
/// when a later frame's alpha arrives.
#[derive(Default)]
struct Held {
    frames: VecDeque<HeldFrame>,
    /// Buffers of frames let go, for the next ones.
    spare: Vec<Vec<u8>>,
}

struct HeldFrame {
    number: u64,
    rgb: Vec<u8>,
    w: usize,
    h: usize,
    taken: Instant,
}

impl Held {
    fn push(&mut self, number: u64, rgb: &[u8], w: usize, h: usize) {
        while self.frames.len() >= HELD_MAX {
            if let Some(old) = self.frames.pop_front() {
                self.spare.push(old.rgb);
            }
        }
        let mut copy = self.spare.pop().unwrap_or_default();
        copy.clear();
        copy.extend_from_slice(rgb);
        self.frames.push_back(HeldFrame { number, rgb: copy, w, h, taken: Instant::now() });
    }

    /// The frame `number`, and with it gone every frame before it.
    fn take(&mut self, number: u64) -> Option<HeldFrame> {
        let at = self.frames.iter().position(|f| f.number == number)?;
        for old in self.frames.drain(..at) {
            self.spare.push(old.rgb);
        }
        self.frames.pop_front()
    }

    fn clear(&mut self) {
        self.frames.clear();
    }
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
            official: None,
            keeper: keep::Keeper::default(),
            picture: None,
            blur: Blur::default(),
            refiner: Refiner::default(),
            square: Vec::new(),
            held: Held::default(),
            shown: None,
            frames: 0,
            spent: 0.,
            behind: 0.,
            paired: 0,
            reported: Instant::now(),
        };
        effect.set(background);
        effect
    }

    /// The effect on an engine of the test's own.
    #[cfg(test)]
    fn on(background: Background, matting: MattingLease) -> Self {
        let mut effect = Self::new(Background::Off);
        effect.requested = background.clone();
        effect.background = background;
        effect.matting = Some(matting);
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
        // (What was held or shown was of the last choice.)
        self.held.clear();
        self.shown = None;
        if background == Background::Off {
            self.background = Background::Off;
            self.picture = None;
            self.matting = None;
            self.official = None;
            return;
        }
        if let Some(official) = self.official.as_mut() {
            official.forget_picture();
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
        // One that failed is tried again. (Dropped first: letting it go says
        // the segmenter is off, which a new one's word must come after.)
        if self.official.as_ref().is_some_and(|official| official.failed()) {
            self.official = None;
        }
        if self.matting.is_none() && self.official.is_none() {
            match Plan::for_this_machine() {
                plan if !plan.ready() => {
                    log::warn!("background: what the camera's background needs isn't fetched; the camera goes out as it is");
                    self.background = Background::Off;
                    self.picture = None;
                    return;
                }
                Plan::Official { module } => {
                    self.official = Some(official::Official::start(module));
                    // A new segmenter knows nothing of what is kept.
                    self.keeper = keep::Keeper::default();
                }
                plan => self.track(plan),
            }
        }
        self.background = background;
    }

    /// Matte with the process's tracking engine, started under `plan`.
    fn track(&mut self, plan: Plan) {
        let matting = Matting::shared(plan);
        // A fresh camera: whatever it followed before is gone.
        matting.reset();
        self.matting = Some(matting);
    }

    /// Take up a wish kept behind a lock (the camera loops' way of being
    /// told of a change): the value is copied out before the lock is let
    /// go, as a switch loads a picture or starts the engine.
    pub fn follow(&mut self, wish: &Mutex<Background>) {
        let wanted = wish.lock().map(|b| b.clone()).unwrap_or_default();
        if wanted != self.requested {
            self.set(wanted);
        }
    }

    pub fn is_on(&self) -> bool {
        self.background != Background::Off
    }

    /// Whether the model has produced an alpha yet (frames before that go
    /// out as room alone).
    pub fn ready(&self) -> bool {
        self.official.as_ref().is_some_and(|o| o.ready()) || self.matting.as_ref().is_some_and(|m| m.latest().is_some())
    }

    /// Apply the effect: `rgb` comes back as the newest frame the model
    /// has answered for, composited with that frame's own alpha (the same
    /// one again until the next answer), so the matte and the picture are
    /// of one moment.
    pub fn apply(&mut self, rgb: &mut [u8], w: usize, h: usize) {
        if w == 0 || h == 0 || rgb.len() < w * h * 3 {
            return;
        }
        if let Some(official) = self.official.as_mut().filter(|official| !official.failed()) {
            if let Some(kept) = self.keeper.follow(rgb, w, h) {
                official.keep(kept);
            }
            let room = match (&self.background, self.picture.as_mut()) {
                (Background::Image(_), Some(picture)) => official::Room::Picture(picture.fitted(w, h)),
                _ => official::Room::Blur,
            };
            let applied = official.apply(rgb, w, h, room);
            self.keeper.looked(official.caller());
            match applied {
                Ok(true) => return,
                // Still loading: all room, as before any engine's first alpha.
                Ok(false) => return Self::lay(&self.background, self.picture.as_mut(), &mut self.blur, &mut self.refiner, rgb, w, h, None),
                Err(e) => {
                    let plan = Plan::tracker();
                    if plan.ready() {
                        self.official = None;
                        log::warn!("background: the official segmentation module can't be used ({e:#}); matting with the tracker instead");
                        self.track(plan);
                    } else {
                        log::warn!("background: the official segmentation module can't be used ({e:#}) and the tracker's weights aren't fetched; the room alone goes out");
                    }
                }
            }
        }
        let Some(matting) = self.matting.as_ref() else {
            // Nothing to matte with: nothing of the real room goes out.
            if self.background != Background::Off {
                Self::lay(&self.background, self.picture.as_mut(), &mut self.blur, &mut self.refiner, rgb, w, h, None);
            }
            return;
        };
        let started = Instant::now();
        frame::squash(rgb, w, h, matting.side(), &mut self.square);
        let number = matting.submit(std::mem::take(&mut self.square));
        self.held.push(number, &rgb[..w * h * 3], w, h);
        let latest = matting.latest();
        // The model has answered for a frame held here: that frame, with
        // its alpha, is what is shown from now.
        if let Some(matted) = latest.as_ref().filter(|m| self.shown.as_ref().is_none_or(|s| s.frame != m.frame)) {
            if let Some(mut held) = self.held.take(matted.frame) {
                self.behind += held.taken.elapsed().as_secs_f32() * 1000.;
                self.paired += 1;
                Self::lay(&self.background, self.picture.as_mut(), &mut self.blur, &mut self.refiner, &mut held.rgb, held.w, held.h, Some(&matted.alpha));
                if let Some(old) = self.shown.replace(Shown { frame: held.number, rgb: held.rgb, w: held.w, h: held.h }) {
                    self.held.spare.push(old.rgb);
                }
            }
        }
        match (&self.shown, &latest) {
            (Some(shown), Some(_)) if (shown.w, shown.h) == (w, h) => rgb[..w * h * 3].copy_from_slice(&shown.rgb),
            // Nothing of this size composited yet (the camera has just
            // changed its size, or the engine was already running for
            // another camera loop): this frame with the latest alpha, a
            // moment out of step, rather than the caller gone for a frame
            // or two. Until the model has spoken at all (loading, a fresh
            // camera) the frame is all room: nothing of the real background
            // ever goes out with the effect on, and the caller appears
            // with the first alpha.
            _ => {
                self.shown = None;
                Self::lay(&self.background, self.picture.as_mut(), &mut self.blur, &mut self.refiner, rgb, w, h, latest.as_ref().map(|m| &m.alpha));
            }
        }
        self.frames += 1;
        self.spent += started.elapsed().as_secs_f32() * 1000.;
        if self.reported.elapsed().as_secs() >= 10 {
            log::info!(
                "background: {:?} at {}x{}, compositing {:.1} ms a frame over {} frames; {} went out with their own alpha, {:.0} ms after the camera took them",
                self.background,
                w,
                h,
                self.spent / self.frames.max(1) as f32,
                self.frames,
                self.paired,
                self.behind / self.paired.max(1) as f32
            );
            self.frames = 0;
            self.spent = 0.;
            self.behind = 0.;
            self.paired = 0;
            self.reported = Instant::now();
        }
    }

    /// Lay the room into `rgb` where `alpha` (of this frame) says the
    /// caller isn't; with no alpha, or no one in view, everywhere.
    #[allow(clippy::too_many_arguments)]
    fn lay(background: &Background, picture: Option<&mut Picture>, blur: &mut Blur, refiner: &mut Refiner, rgb: &mut [u8], w: usize, h: usize, alpha: Option<&teams_matting::AlphaFrame>) {
        let room = match (background, picture) {
            (Background::Image(_), Some(picture)) => Room::Picture(picture.fitted(w, h)),
            _ => {
                let (small, sw, sh) = blur.small(rgb, w, h);
                Room::Blurred(small, sw, sh)
            }
        };
        let fitted = alpha.filter(|a| a.present).map(|a| {
            refiner.fit(&a.data, a.side, rgb, w, h);
            refiner.coefficients()
        });
        composite(rgb, w, h, fitted, room);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (`Official` says the camera's background is off when it is dropped,
    /// which hid that it had failed.)
    #[test]
    fn a_segmenter_that_cant_be_run_goes_on_saying_so() {
        let mut effect = BackgroundEffect::new(Background::Off);
        effect.background = Background::Blur;
        effect.official = Some(official::Official::start(teams_matting::pack::Pack { id: "no-such-pack", title: "", licence: "", licence_url: "", sources: &[] }));
        for _ in 0..100 {
            effect.apply(&mut vec![90; 64 * 64 * 3], 64, 64);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(effect.official.is_some() || effect.matting.is_some(), "nothing says why the room alone goes out");
    }

    /// A model that takes its time: the person is wherever the frame is
    /// bright.
    struct Slow(std::time::Duration);

    impl matting::Backend for Slow {
        fn alpha(&mut self, rgb_square: &[u8]) -> anyhow::Result<teams_matting::AlphaFrame> {
            std::thread::sleep(self.0);
            let side = teams_matting::SIDE;
            let half = side / 2;
            let data = (0..half * half).map(|i| if rgb_square[((i / half) * 2 * side + (i % half) * 2) * 3] > 128 { 1. } else { 0. }).collect();
            Ok(teams_matting::AlphaFrame { data, side: half, present: true })
        }

        fn reset(&mut self) -> anyhow::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_frame_goes_out_with_the_alpha_made_from_it() {
        // A white square crossing a black room, a third of its width a
        // frame, the model three frames slow. Laid over the frame of the
        // moment, the alpha is where the square was: the square comes out
        // blurred into the room but for the strip the two share. Laid over
        // its own frame, the square comes out whole.
        const W: usize = 128;
        const SQUARE: usize = 24;
        let frame = |n: usize| {
            let mut rgb = vec![0u8; W * W * 3];
            let x0 = 8 + (n * 8) % (W - SQUARE - 16);
            for y in 40..40 + SQUARE {
                for x in x0..x0 + SQUARE {
                    rgb[(y * W + x) * 3..(y * W + x) * 3 + 3].copy_from_slice(&[255, 255, 255]);
                }
            }
            rgb
        };
        let mut effect = BackgroundEffect::on(Background::Blur, MattingLease::of(Slow(std::time::Duration::from_millis(30))));
        let mut whole = 0;
        for n in 0..40 {
            let mut rgb = frame(n);
            effect.apply(&mut rgb, W, W);
            std::thread::sleep(std::time::Duration::from_millis(10));
            if effect.shown.is_none() {
                continue;
            }
            let white = rgb.chunks_exact(3).filter(|p| p.iter().all(|c| *c >= 250)).count();
            assert!(white * 10 >= SQUARE * SQUARE * 8, "frame {n}: {white} of the square's {} pixels came out sharp", SQUARE * SQUARE);
            whole += 1;
        }
        assert!(whole >= 10, "only {whole} frames went out with an alpha");
    }

    #[test]
    fn frames_are_held_until_their_alpha_and_no_longer() {
        let mut held = Held::default();
        for number in 1..=3 {
            held.push(number, &[number as u8; 12], 2, 2);
        }
        // The model answered for the second: the first waited for nothing.
        let frame = held.take(2).expect("the second frame is held");
        assert_eq!((frame.number, frame.rgb[0]), (2, 2));
        assert!(held.take(1).is_none());
        assert_eq!(held.frames.len(), 1);
        // An alpha for a frame never held here (another camera loop's).
        assert!(held.take(9).is_none());
        assert_eq!(held.frames.len(), 1);
        // No more are kept than the model could be behind by.
        for number in 10..40 {
            held.push(number, &[0; 12], 2, 2);
        }
        assert_eq!(held.frames.len(), HELD_MAX);
        assert_eq!(held.frames.back().map(|f| f.number), Some(39));
    }

    #[test]
    fn backgrounds_have_labels_and_round_trip() {
        assert_eq!(Background::Blur.label(), "Blur");
        assert_eq!(Background::Image("/tmp/beach.jpg".into()).label(), "beach.jpg");
        let json = serde_json::to_string(&Background::Image("/tmp/beach.jpg".into())).unwrap();
        assert_eq!(serde_json::from_str::<Background>(&json).unwrap(), Background::Image("/tmp/beach.jpg".into()));
        assert_eq!(serde_json::from_str::<Background>(r#"{"kind":"off"}"#).unwrap(), Background::Off);
    }
}
