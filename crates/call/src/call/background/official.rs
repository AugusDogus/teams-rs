//! The official web client's own segmentation in the camera loop: the
//! module Teams runs in a browser (see the `teams-slimcv` crate), given
//! each frame as the camera takes it and giving it back with the room
//! blurred or replaced. It answers in a few milliseconds on one core, so
//! it runs where the frame is, with no thread or GPU of its own: the matte
//! is the frame's own, and nothing trails.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

use anyhow::{Context as _, Result};
use teams_matting::pack::Pack;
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

enum State {
    /// The module is being compiled (about half a second) off the camera's
    /// thread.
    Loading(std::thread::JoinHandle<Result<Segmenter>>),
    Ready(Box<Segmenter>),
}

pub(super) struct Official {
    state: Option<State>,
    rgba: Vec<u8>,
    out: Vec<u8>,
    mask: Vec<u8>,
    /// The size the module has the picture at, if it has one.
    pictured: Option<(usize, usize)>,
    frames: u32,
    spent: f32,
    reported: Instant,
}

impl Official {
    /// Start loading the module from `pack`'s files.
    pub(super) fn start(pack: Pack) -> Self {
        say(MattingStatus::Loading);
        let dir = pack.dir(&packs_root());
        let loading = std::thread::Builder::new().name("teams-segmentation-load".into()).spawn(move || {
            let started = Instant::now();
            let module = std::fs::read(dir.join(MODULE)).with_context(|| format!("reading {}", dir.join(MODULE).display()))?;
            let loader = std::fs::read_to_string(dir.join(LOADER)).with_context(|| format!("reading {}", dir.join(LOADER).display()))?;
            let segmenter = Segmenter::load(&module, &loader)?;
            log::info!("background: the official segmentation module is ready in {:.1} s", started.elapsed().as_secs_f32());
            Ok(segmenter)
        });
        Self { state: loading.ok().map(State::Loading), rgba: Vec::new(), out: Vec::new(), mask: Vec::new(), pictured: None, frames: 0, spent: 0., reported: Instant::now() }
    }

    /// The picture behind the caller has changed: the module is given the
    /// new one with the next frame.
    pub(super) fn forget_picture(&mut self) {
        self.pictured = None;
    }

    pub(super) fn ready(&self) -> bool {
        matches!(self.state, Some(State::Ready(_)))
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
        let mut segmenter = match self.state.take().context("the official segmentation module did not load")? {
            State::Loading(loading) if !loading.is_finished() => {
                self.state = Some(State::Loading(loading));
                return Ok(false);
            }
            State::Loading(loading) => {
                let segmenter = loading.join().map_err(|_| anyhow::anyhow!("loading the official segmentation module panicked"))??;
                say(MattingStatus::Ready);
                Box::new(segmenter)
            }
            State::Ready(segmenter) => segmenter,
        };
        self.frame(&mut segmenter, rgb, w, h, room)?;
        self.state = Some(State::Ready(segmenter));
        Ok(true)
    }

    fn frame(&mut self, segmenter: &mut Segmenter, rgb: &mut [u8], w: usize, h: usize, room: Room<'_>) -> Result<()> {
        let started = Instant::now();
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
        self.frames += 1;
        self.spent += started.elapsed().as_secs_f32() * 1000.;
        if self.reported.elapsed().as_secs() >= 10 {
            let (segmentation, effect) = segmenter.durations().unwrap_or_default();
            log::info!(
                "background: the official module at {w}x{h}, {:.1} ms a frame over {} frames (by its own count for the last: segmentation {segmentation} ms, effect {effect} ms)",
                self.spent / self.frames.max(1) as f32,
                self.frames
            );
            self.frames = 0;
            self.spent = 0.;
            self.reported = Instant::now();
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
    }
}
