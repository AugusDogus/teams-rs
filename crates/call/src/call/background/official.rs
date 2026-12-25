//! The official web client's own segmentation in the camera loop: what
//! the module Teams runs in a browser does (see the `teams-slimcv` crate),
//! given each frame as the camera takes it and giving it back with the
//! room blurred or replaced. It answers in milliseconds on one core, so
//! it runs where the frame is, with no thread or GPU of its own: the matte
//! is the frame's own, and nothing trails.
//!
//! The work is done by the crate's port of the module in Rust, which gives
//! the module's own bytes and reads the module's file only for its
//! networks' weights. The module itself, on Wasmtime, stands behind it:
//! for a frame the port does not take (a size it has no blur for), where
//! the file is a build the port can't read, and when `TEAMS_CAMERA_MODULE`
//! is set.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use anyhow::{Context as _, Result};
use teams_matting::pack::Pack;
use teams_slimcv::native::track as ours;
use teams_slimcv::{Effect, Segmenter};

use super::{packs_root, MattingStatus};

/// The files the pack keeps: the module, and the script the official
/// client loads it with (read for the module's import names).
pub const MODULE: &str = "module.wasm";
pub const LOADER: &str = "loader.js";

/// Where the module stands, for the camera tile to say (see
/// [`super::matting_status`]): a [`MattingStatus`] as a number.
static STATUS: AtomicU8 = AtomicU8::new(0);

fn say(status: MattingStatus) {
    STATUS.store(status as u8, Ordering::Relaxed);
}

pub(super) fn status() -> MattingStatus {
    match STATUS.load(Ordering::Relaxed) {
        1 => MattingStatus::Loading,
        2 => MattingStatus::Ready,
        3 => MattingStatus::Failed,
        _ => MattingStatus::Off,
    }
}

/// What goes behind the caller.
pub(super) enum Room<'a> {
    Blur,
    /// A picture at the frame's size, three bytes a pixel.
    Picture(&'a [u8]),
}

/// What the frames are run through.
enum Engine {
    /// The port, with the module's files kept for the day it refuses a frame.
    Ours(Box<ours::Segmenter>, Files),
    /// The module itself.
    Theirs(Box<Segmenter>),
}

/// The module's file and the script it is loaded with.
struct Files {
    module: Vec<u8>,
    loader: String,
}

impl Files {
    fn read(dir: &std::path::Path) -> Result<Self> {
        let module = std::fs::read(dir.join(MODULE)).with_context(|| format!("reading {}", dir.join(MODULE).display()))?;
        let loader = std::fs::read_to_string(dir.join(LOADER)).with_context(|| format!("reading {}", dir.join(LOADER).display()))?;
        Ok(Self { module, loader })
    }

    /// The module itself, compiled (about half a second).
    fn theirs(&self) -> Result<Engine> {
        let started = Instant::now();
        let segmenter = Segmenter::load(&self.module, &self.loader)?;
        log::info!("background: the official segmentation module is ready in {:.1} s", started.elapsed().as_secs_f32());
        Ok(Engine::Theirs(Box::new(segmenter)))
    }

    /// The port if it can read the file and nothing asks for the module.
    fn engine(self) -> Result<Engine> {
        if std::env::var_os("TEAMS_CAMERA_MODULE").is_some() {
            return self.theirs();
        }
        let started = Instant::now();
        match ours::Segmenter::load(&self.module) {
            Ok(segmenter) => {
                log::info!("background: the segmentation module's networks are read in {:.0} ms; frames go through the port of it", started.elapsed().as_secs_f32() * 1000.);
                Ok(Engine::Ours(Box::new(segmenter), self))
            }
            Err(e) => {
                log::warn!("background: the port can't read the segmentation module's file ({e:#}); the module itself runs instead");
                self.theirs()
            }
        }
    }
}

enum State {
    /// The engine is being made ready off the camera's thread.
    Loading(std::thread::JoinHandle<Result<Engine>>),
    Ready(Engine),
}

pub(super) struct Official {
    state: Option<State>,
    rgba: Vec<u8>,
    out: Vec<u8>,
    mask: Vec<u8>,
    /// The size the module has the picture at, if it has one.
    pictured: Option<(usize, usize)>,
    /// What is kept with the caller from the next frame on, when that has
    /// changed (see [`super::keep`]).
    kept: Option<Option<Vec<u8>>>,
    frames: u32,
    spent: f32,
    reported: Instant,
}

impl Official {
    /// Start loading the module from `pack`'s files.
    pub(super) fn start(pack: Pack) -> Self {
        say(MattingStatus::Loading);
        let dir = pack.dir(&packs_root());
        let loading = std::thread::Builder::new().name("teams-segmentation-load".into()).spawn(move || Files::read(&dir)?.engine());
        Self { state: loading.ok().map(State::Loading), rgba: Vec::new(), out: Vec::new(), mask: Vec::new(), pictured: None, kept: None, frames: 0, spent: 0., reported: Instant::now() }
    }

    /// The picture behind the caller has changed: the module is given the
    /// new one with the next frame.
    pub(super) fn forget_picture(&mut self) {
        self.pictured = None;
    }

    /// Keep `kept` (a byte a pixel of the frame's size, 255 kept whole)
    /// with the caller from the next frame on, or with `None` the caller
    /// alone. Only the port can: the module's mask is its own.
    pub(super) fn keep(&mut self, kept: Option<Vec<u8>>) {
        self.kept = Some(kept);
    }

    /// The caller's own mask for the frame last applied (a byte a pixel
    /// at its size), when the port made it.
    pub(super) fn caller(&self) -> Option<&[u8]> {
        match &self.state {
            Some(State::Ready(Engine::Ours(segmenter, _))) => Some(segmenter.caller()),
            _ => None,
        }
    }

    pub(super) fn ready(&self) -> bool {
        matches!(self.state, Some(State::Ready(_)))
    }

    /// Whether it can't be run: kept all the same where nothing else can
    /// do its work, as dropping it says the background is off.
    pub(super) fn failed(&self) -> bool {
        self.state.is_none()
    }

    /// The frame with `room` behind the caller, in place. `Ok(false)`
    /// while the module is still loading (the frame is untouched); an
    /// error when it can't be run at all, or failed on this frame.
    pub(super) fn apply(&mut self, rgb: &mut [u8], w: usize, h: usize, room: Room<'_>) -> Result<bool> {
        let result = self.run(rgb, w, h, room);
        if result.is_err() {
            self.state = None;
            say(MattingStatus::Failed);
        }
        result
    }

    fn run(&mut self, rgb: &mut [u8], w: usize, h: usize, room: Room<'_>) -> Result<bool> {
        let engine = match self.state.take().context("the official segmentation module did not load")? {
            State::Loading(loading) if !loading.is_finished() => {
                self.state = Some(State::Loading(loading));
                return Ok(false);
            }
            State::Loading(loading) => {
                let engine = loading.join().map_err(|_| anyhow::anyhow!("loading the official segmentation module panicked"))??;
                say(MattingStatus::Ready);
                engine
            }
            State::Ready(engine) => engine,
        };
        let started = Instant::now();
        let engine = match engine {
            Engine::Ours(mut segmenter, files) => match self.ours(&mut segmenter, rgb, w, h, &room) {
                Ok(()) => Engine::Ours(segmenter, files),
                Err(e) => {
                    // The frame is as it came: the module takes it from here.
                    log::warn!("background: the port did not take a {w}x{h} frame ({e:#}); the module itself runs from here");
                    self.pictured = None;
                    self.state = std::thread::Builder::new().name("teams-segmentation-load".into()).spawn(move || files.theirs()).ok().map(State::Loading);
                    say(MattingStatus::Loading);
                    return Ok(false);
                }
            },
            Engine::Theirs(mut segmenter) => {
                self.theirs(&mut segmenter, rgb, w, h, &room)?;
                Engine::Theirs(segmenter)
            }
        };
        self.frames += 1;
        self.spent += started.elapsed().as_secs_f32() * 1000.;
        if self.reported.elapsed().as_secs() >= 10 {
            let frames = self.frames.max(1) as f32;
            match &engine {
                Engine::Ours(..) => log::info!("background: the port of the official module at {w}x{h}, {:.1} ms a frame over {} frames", self.spent / frames, self.frames),
                Engine::Theirs(_) => log::info!("background: the official module at {w}x{h}, {:.1} ms a frame over {} frames", self.spent / frames, self.frames),
            }
            self.frames = 0;
            self.spent = 0.;
            self.reported = Instant::now();
        }
        self.state = Some(State::Ready(engine));
        Ok(true)
    }

    /// A frame through the port, in place; untouched where it fails.
    fn ours(&mut self, segmenter: &mut ours::Segmenter, rgb: &mut [u8], w: usize, h: usize, room: &Room<'_>) -> Result<()> {
        match room {
            Room::Blur => segmenter.set_effect(ours::Effect::Blur),
            Room::Picture(picture) => {
                segmenter.set_effect(ours::Effect::Replacement);
                if self.pictured != Some((w, h)) {
                    segmenter.set_background(&picture[..w * h * 3], 3, w, h)?;
                    self.pictured = Some((w, h));
                }
            }
        }
        if let Some(kept) = self.kept.take() {
            segmenter.set_kept(kept);
        }
        segmenter.process(&rgb[..w * h * 3], 3, w, h, &mut self.out, &mut self.mask)?;
        rgb[..w * h * 3].copy_from_slice(&self.out);
        Ok(())
    }

    /// A frame through the module itself, in place.
    fn theirs(&mut self, segmenter: &mut Segmenter, rgb: &mut [u8], w: usize, h: usize, room: &Room<'_>) -> Result<()> {
        let widen = |rgb: &[u8], rgba: &mut Vec<u8>| {
            rgba.clear();
            rgba.reserve(w * h * 4);
            for pixel in rgb[..w * h * 3].chunks_exact(3) {
                rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        };
        match room {
            Room::Blur => segmenter.set_effect(Effect::Blur)?,
            Room::Picture(picture) => {
                segmenter.set_effect(Effect::Replacement)?;
                if self.pictured != Some((w, h)) {
                    widen(picture, &mut self.rgba);
                    segmenter.set_background(&self.rgba, w, h)?;
                    self.pictured = Some((w, h));
                }
            }
        }
        widen(rgb, &mut self.rgba);
        segmenter.process(&self.rgba, w, h, &mut self.out, &mut self.mask)?;
        for (pixel, done) in rgb[..w * h * 3].chunks_exact_mut(3).zip(self.out.chunks_exact(4)) {
            pixel.copy_from_slice(&done[..3]);
        }
        Ok(())
    }
}

impl Drop for Official {
    fn drop(&mut self) {
        say(MattingStatus::Off);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the pack fetched (under the data directory the test runs with)
    /// and `TEAMS_SLIMCV_FRAME` naming a 1280x720 RGBA frame of someone at
    /// a webcam's distance: the frame comes back with the room replaced.
    #[test]
    #[ignore = "needs the official module fetched and TEAMS_SLIMCV_FRAME"]
    fn a_frame_comes_back_with_the_room_replaced() {
        let (w, h) = (1280, 720);
        let rgba = std::fs::read(std::env::var("TEAMS_SLIMCV_FRAME").expect("TEAMS_SLIMCV_FRAME")).expect("the frame");
        let frame: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let green: Vec<u8> = [32u8, 160, 64].iter().copied().cycle().take(w * h * 3).collect();
        let mut official = Official::start(teams_matting::pack::OFFICIAL_SEGMENTATION);
        let mut out = frame.clone();
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while !official.apply(&mut out, w, h, Room::Picture(&green)).expect("the module runs") {
            assert!(Instant::now() < deadline, "the module did not load");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(status(), MattingStatus::Ready);
        let near = |a: &[u8], b: &[u8]| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 6);
        let room = out.chunks_exact(3).filter(|p| near(p, &green[..3])).count() as f32 / (w * h) as f32;
        let kept = out.chunks_exact(3).zip(frame.chunks_exact(3)).filter(|(o, f)| near(o, f) && !near(o, &green[..3])).count() as f32 / (w * h) as f32;
        assert!(room > 0.4 && kept > 0.08, "the room is {room:.2} of the frame and the caller {kept:.2}");
        // And blurred: the caller as before, the room no longer the picture.
        let mut blurred = frame.clone();
        assert!(official.apply(&mut blurred, w, h, Room::Blur).expect("the module runs"));
        let green_left = blurred.chunks_exact(3).filter(|p| near(p, &green[..3])).count() as f32 / (w * h) as f32;
        assert!(green_left < 0.01, "{green_left:.2} of the blurred frame is still the picture");
        // The port and the module itself give the same bytes: a second
        // run through the module, from its first frame as the port's was.
        let files = Files::read(&teams_matting::pack::OFFICIAL_SEGMENTATION.dir(&packs_root())).expect("the pack's files");
        let Engine::Theirs(mut module) = files.theirs().expect("the module loads") else { panic!("the module itself was asked for") };
        let mut theirs = Official { state: None, rgba: Vec::new(), out: Vec::new(), mask: Vec::new(), pictured: None, kept: None, frames: 0, spent: 0., reported: Instant::now() };
        let mut pictured = frame.clone();
        theirs.theirs(&mut module, &mut pictured, w, h, &Room::Picture(&green)).expect("the module runs");
        assert!(out == pictured, "the port's frame is the module's");
    }
}
