//! The camera's background effects, as the official client has them: the
//! caller is matted out of each frame and the room behind them blurred or
//! replaced by a picture, before the frame is previewed and encoded, so
//! what the others see is what the pre-join preview shows.
//!
//! The matting is SAM2Matting on the GPU (see the `teams-matting` crate),
//! run by [`matting`]: in this process on ONNX Runtime's WebGPU provider,
//! or, on an NVIDIA card with the TensorRT for RTX runtime fetched, in the
//! `teams-matting-nv` helper process. Either way it runs on its own thread
//! with a one-frame mailbox: the camera thread hands it the latest frame and
//! composites (see [`room`]) with the latest alpha it has, so the camera's
//! rate never waits on the model.

mod matting;
mod room;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use teams_matting::frame;
use teams_matting::refine::Refiner;

pub use matting::{matting_status, Matting, MattingLease, MattingStatus, Plan};
use room::{composite, Blur, Picture, Room};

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
    picture: Option<Picture>,
    blur: Blur,
    /// The matte fitted to each frame along its edges.
    refiner: Refiner,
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
            refiner: Refiner::default(),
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
        let fitted = alpha.as_ref().filter(|a| a.present).map(|a| {
            self.refiner.fit(&a.data, a.side, rgb, w, h);
            self.refiner.coefficients()
        });
        composite(rgb, w, h, fitted, room);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backgrounds_have_labels_and_round_trip() {
        assert_eq!(Background::Blur.label(), "Blur");
        assert_eq!(Background::Image("/tmp/beach.jpg".into()).label(), "beach.jpg");
        let json = serde_json::to_string(&Background::Image("/tmp/beach.jpg".into())).unwrap();
        assert_eq!(serde_json::from_str::<Background>(&json).unwrap(), Background::Image("/tmp/beach.jpg".into()));
        assert_eq!(serde_json::from_str::<Background>(r#"{"kind":"off"}"#).unwrap(), Background::Off);
    }
}
