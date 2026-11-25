//! The whole of the module's work on a frame, in Rust: where the caller
//! was is followed from frame to frame so that the network is shown only
//! that part of the picture, the mask it gives is cleaned and brought to
//! the frame's size, and the room is blurred or replaced. Nothing of the
//! module runs; its file is read once for the two networks' weights.
//!
//! [`Segmenter`] takes what the crate's module-running one takes and
//! gives, frame for frame, the bytes the module gives.

use anyhow::{ensure, Context as _, Result};

use super::blur::{self, Mixed};
use super::convert::{self, Frame};
use super::model::Models;
use super::net::Tensor;
use super::post::{self, Steady};
use super::pre::{self, Planes, Region};
use super::refine;

/// The module's settings the web client leaves alone.
mod set {
    /// How much of the caller's outline must change sides for a new mask
    /// to be taken whole.
    pub const SETTLE: f32 = 0.05;
    /// The scene model is run again, and a whole frame looked at, every
    /// so many passes.
    pub const REFRESH: i32 = 150;
    /// A look at the whole frame at the other scale, after so many passes
    /// following the caller.
    pub const CHECK: i32 = 151;
    /// How many boxes back the region shown to the network covers.
    pub const BOXES: usize = 50;
}

/// The size the frame is worked at: about the network's own 176x96 in
/// area (times `scale`), the frame's shape, in steps of 16.
fn working_size(frame: (usize, usize), scale: f32) -> (usize, usize) {
    let (w, h) = (frame.0 as i32, frame.1 as i32);
    let area = ((scale * 96.0) * 176.0).trunc();
    let side = (area * h as f32 / w as f32).sqrt().round() as i32;
    let grid = |v: i32| ((v + 8) - (v + 8) % 16).clamp(32, 16384);
    let high = grid(side);
    let wide = ((high as i64 * w as i64 / h as i64).min(16384) as i32).max(32);
    (grid(wide) as usize, high as usize)
}

/// The part of the working picture that covers `around` (left, top,
/// width, height in the frame), on the grid of 16 and at least 32 a side.
fn region(work: (usize, usize), frame: (usize, usize), around: [i32; 4]) -> Region {
    let span = |from: i32, len: i32, work: i32, frame: i32| {
        let end = 16 + (from + len) * work / frame - 1;
        let floored = end - end % 16;
        let end = if floored >= 0 { floored.min(work) } else { 0 };
        let start = work * from / frame;
        let floored = start - start % 16;
        let start = if floored >= 0 { floored.min(work - 1) } else { 0 };
        let len = end - start;
        let len = if len < 32 { 32 } else { len.min(work) };
        (if len + start > work { work - len } else { start }, len)
    };
    let ((x, w), (y, h)) = (span(around[0], around[2], work.0 as i32, frame.0 as i32), span(around[1], around[3], work.1 as i32, frame.1 as i32));
    Region { x: x as usize, y: y as usize, w: w as usize, h: h as usize }
}

/// What a pass found: the caller's box in the frame, how many of the
/// frame's pixels are the caller's, and how much the outline moved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Found {
    at: [i32; 4],
    pixels: i32,
    moved: f32,
}

/// How the caller is being looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Looking {
    /// At the whole frame, having found nobody yet.
    Whole,
    /// At the whole frame twice as large, nobody having shown at the
    /// usual size.
    WholeLarger,
    /// Where the caller was.
    Following,
    /// Where the caller was, twice as large.
    FollowingLarger,
    /// At the whole frame at the usual size, to see whether following
    /// twice as large is still the thing to do.
    CheckingUsual,
    /// At the whole frame twice as large, to see whether following at the
    /// usual size is.
    CheckingLarger,
    /// Nobody at either size: the last mask stands for a frame.
    Resting,
}

impl Looking {
    fn scale(self) -> f32 {
        match self {
            Looking::WholeLarger | Looking::FollowingLarger | Looking::CheckingLarger => 2.0,
            _ => 1.0,
        }
    }

    fn following(self) -> bool {
        matches!(self, Looking::Following | Looking::FollowingLarger)
    }
}

/// The boxes the caller was lately in, and the box around them all.
#[derive(Debug, Default)]
struct Boxes {
    kept: Vec<[i32; 4]>,
    next: usize,
    full: bool,
    around: [i32; 4],
}

impl Boxes {
    fn clear(&mut self) {
        self.next = 0;
        self.full = false;
        self.around = [0; 4];
    }

    fn keep(&mut self, one: [i32; 4]) {
        if self.kept.len() < set::BOXES {
            self.kept.resize(set::BOXES, [0; 4]);
        }
        self.kept[self.next] = one;
        self.next += 1;
        if self.next >= set::BOXES {
            self.full = true;
            self.next = 0;
        }
    }

    /// Keep `one` and give the box around it and those kept before it.
    fn around(&mut self, one: [i32; 4]) -> [i32; 4] {
        let before = if self.full { set::BOXES } else { self.next };
        self.keep(one);
        let mut all = one;
        for kept in &self.kept[..before] {
            let left = kept[0].min(all[0]);
            all[2] = (all[0] + all[2]).max(kept[0] + kept[2]) - left;
            all[0] = left;
            let top = kept[1].min(all[1]);
            all[3] = (all[1] + all[3]).max(kept[1] + kept[3]) - top;
            all[1] = top;
        }
        if all != self.around {
            self.keep(all);
        }
        self.around = all;
        all
    }
}

/// The module's work on frames, one after another.
pub struct Segmenter {
    models: Models,
    looking: Looking,
    last: Found,
    size: (usize, usize),
    /// Passes until the whole frame is looked at again while following.
    until_whole: i32,
    /// Passes since following began, or since the last check.
    followed: i32,
    passes: i32,
    /// Whether each of the last sixteen passes changed between following
    /// and not: too many and the caller is not followed any more.
    flips: [bool; 16],
    flipped: usize,
    was_following: bool,
    unsteady: bool,
    boxes: Boxes,
    /// The working mask as the next pass's network is to see it.
    working: Tensor,
    steady: Steady,
    /// What the scene model made of a whole frame.
    scene: Tensor,
    mask: Vec<u8>,
    frame: Frame,
    picture: Option<Frame>,
    /// What stays with the caller besides them, a byte a pixel.
    kept: Option<Vec<u8>>,
    effect: Effect,
    spent: Spent,
}

/// Where the time of the frames so far went, a part of the work each.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spent {
    pub frames: u32,
    /// To planes and back.
    pub converting: std::time::Duration,
    /// The scene model, on the passes it runs.
    pub scene: std::time::Duration,
    /// Making the network's input.
    pub input: std::time::Duration,
    pub network: std::time::Duration,
    /// The mask cleaned at the working size.
    pub cleaning: std::time::Duration,
    /// The mask brought to the frame's size.
    pub refining: std::time::Duration,
    /// The blur or the picture.
    pub effect: std::time::Duration,
}

/// Run `work` and add how long it took to `to`.
fn timed<T>(to: &mut std::time::Duration, work: impl FnOnce() -> T) -> T {
    let started = std::time::Instant::now();
    let done = work();
    *to += started.elapsed();
    done
}

/// What is done with the room behind the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Blur,
    /// The picture last given ([`Segmenter::set_background`]).
    Replacement,
}

impl Segmenter {
    /// From the module's file, read for its networks.
    pub fn load(module: &[u8]) -> Result<Self> {
        Ok(Self {
            models: Models::read(module)?,
            looking: Looking::Whole,
            last: Found::default(),
            size: (0, 0),
            until_whole: set::REFRESH,
            followed: 0,
            passes: 0,
            flips: [false; 16],
            flipped: 0,
            was_following: false,
            unsteady: false,
            boxes: Boxes::default(),
            working: Tensor::default(),
            steady: Steady::default(),
            scene: Tensor::default(),
            mask: Vec::new(),
            frame: Frame::default(),
            picture: None,
            kept: None,
            effect: Effect::Blur,
            spent: Spent::default(),
        })
    }

    pub fn set_effect(&mut self, effect: Effect) {
        self.effect = effect;
    }

    /// What stays with the caller besides them (a microphone in front of
    /// them, say): a byte a pixel of the frames' size, 255 kept whole. The
    /// module has no such thing; with none the frames are its own.
    pub fn set_kept(&mut self, kept: Option<Vec<u8>>) {
        self.kept = kept;
    }

    /// The caller's own mask for the last frame (a byte a pixel, 255 the
    /// caller), without what is kept beside them.
    pub fn caller(&self) -> &[u8] {
        &self.mask
    }

    /// Where the time went since this was last asked.
    pub fn spent(&mut self) -> Spent {
        std::mem::take(&mut self.spent)
    }

    /// The picture to lay behind the caller: `pixels` of `step` bytes
    /// each (red, green, blue first), the frames' size.
    pub fn set_background(&mut self, pixels: &[u8], step: usize, width: usize, height: usize) -> Result<()> {
        ensure!(step >= 3 && pixels.len() == width * height * step, "a background of {} bytes is not {width}x{height} at {step} bytes a pixel", pixels.len());
        let mut picture = Frame::default();
        convert::to_planes(pixels, step, width, height, &mut picture);
        self.picture = Some(picture);
        Ok(())
    }

    /// One frame: `pixels` (`width` by `height`, `step` bytes each, red,
    /// green and blue first) comes back in `out` in the same layout with
    /// the effect applied, and the caller's mask (a byte a pixel, 255 the
    /// caller) in `mask`.
    pub fn process(&mut self, pixels: &[u8], step: usize, width: usize, height: usize, out: &mut Vec<u8>, mask: &mut Vec<u8>) -> Result<()> {
        ensure!(step >= 3 && pixels.len() == width * height * step, "a frame of {} bytes is not {width}x{height} at {step} bytes a pixel", pixels.len());
        ensure!(width % 4 == 0 && height % 4 == 0 && width >= 64 && height >= 64, "a {width}x{height} frame is not one this port of the camera module takes: its sides must be multiples of four, 64 or more");
        let mut frame = std::mem::take(&mut self.frame);
        timed(&mut self.spent.converting, || convert::to_planes(pixels, step, width, height, &mut frame));
        let done = self.segment(&frame.planes()).and_then(|()| {
            mask.clear();
            mask.extend_from_slice(&self.mask);
            if let Some(kept) = self.kept.as_ref().filter(|kept| kept.len() == mask.len()) {
                mask.iter_mut().zip(kept).for_each(|(m, k)| *m = (*m).max(*k));
            }
            let started = std::time::Instant::now();
            let mixed = self.lay(&frame.planes(), mask);
            self.spent.effect += started.elapsed();
            mixed
        });
        self.frame = frame;
        let mixed = done?;
        out.resize(width * height * step, 0);
        timed(&mut self.spent.converting, || convert::to_pixels(&mixed.y, &mixed.uv, width, height, step, out));
        self.spent.frames += 1;
        Ok(())
    }

    fn lay(&self, frame: &Planes<'_>, mask: &[u8]) -> Result<Mixed> {
        match self.effect {
            Effect::Blur => blur::blur(frame, mask).with_context(|| format!("a {}x{} frame is not one this port of the camera module blurs: its shorter side must be from 225 to 1649 pixels", frame.width, frame.height)),
            Effect::Replacement => {
                let picture = self.picture.as_ref().filter(|p| (p.w, p.h) == (frame.width, frame.height)).context("the camera's background picture is not the frame's size, or none was given")?;
                Ok(blur::replace(frame, &picture.planes(), mask))
            }
        }
    }

    /// The caller's mask for `frame`, into `self.mask`: a pass over the
    /// frame, or two where the way of looking changes, or none where the
    /// last mask stands.
    fn segment(&mut self, frame: &Planes<'_>) -> Result<()> {
        let (w, h) = (frame.width, frame.height);
        let area = (w * h) as f32;
        let part = |share: f32| (area * share) as i32;
        let (most, much, some, little, none) = (part(0.35), part(0.25), part(0.15), part(0.05), part(0.001));
        let mut settle = set::SETTLE;
        loop {
            let resting = self.looking == Looking::Resting;
            if (self.size.0 != w && self.size.1 != h) || (resting && self.mask.len() != w * h) {
                self.looking = Looking::Whole;
                self.boxes.clear();
            }
            let scale = self.looking.scale();
            if self.passes % set::REFRESH == 0 {
                let work = working_size((w, h), 1.0);
                let all = Region { x: 0, y: 0, w: work.0, h: work.1 };
                let started = std::time::Instant::now();
                self.scene = self.models.scene.run(&[&pre::colours(frame, work, all, 3)])?;
                self.spent.scene += started.elapsed();
            }
            let mut again = false;
            let found = if self.looking == Looking::Resting {
                self.last
            } else {
                let following = self.looking.following();
                self.flips[self.flipped % 16] = following != self.was_following;
                self.was_following = following;
                self.flipped += 1;
                if self.flips.iter().filter(|flip| **flip).count() >= 8 {
                    self.unsteady = true;
                }
                let whole = [0, 0, w as i32, h as i32];
                let around = if !(following && self.last.at[2] > 0 && self.last.at[3] > 0 && !self.unsteady) {
                    self.until_whole = set::REFRESH;
                    self.boxes.clear();
                    whole
                } else {
                    let left = self.until_whole;
                    self.until_whole -= 1;
                    let [x, y, wide, high] = self.last.at;
                    if left <= 1 && area * 0.75 > (wide as u32).wrapping_mul(high as u32) as f32 {
                        // Time to look at the whole frame: this pass does,
                        // taking the new mask more readily, and another
                        // follows it where the caller is.
                        self.until_whole = set::REFRESH;
                        settle *= 5.0;
                        again = true;
                        whole
                    } else {
                        let room = (wide + high) / 20 + 1;
                        let left = (x - room).max(0);
                        let top = (y - room).max(0);
                        let grown = [left, top, (x + room - left + wide).min(w as i32 - left), (y + room - top + high).min(h as i32 - top)];
                        // Down to the frame's foot: the caller's body is
                        // below the head that was found.
                        let [left, top, wide, _] = self.boxes.around(grown);
                        [left, top, wide, h as i32 - top]
                    }
                };
                let found = self.pass(frame, around, scale, settle)?;
                found
            };
            let (pixels, before) = (found.pixels, self.last.pixels);
            let grew = pixels as f32 > before as f32 * 1.05;
            let mut found = found;
            self.looking = match self.looking {
                Looking::Whole if pixels <= none => Looking::WholeLarger,
                Looking::Whole => Looking::Following,
                Looking::WholeLarger if pixels > none => Looking::FollowingLarger,
                Looking::WholeLarger => Looking::Resting,
                Looking::Following if pixels < some && self.followed >= set::CHECK => {
                    self.followed = 0;
                    Looking::CheckingLarger
                }
                Looking::Following if pixels <= none => Looking::Whole,
                Looking::Following => Looking::Following,
                Looking::FollowingLarger if (pixels > much || pixels <= none) && self.followed >= set::CHECK => {
                    self.followed = 0;
                    Looking::CheckingUsual
                }
                Looking::FollowingLarger if pixels > none => Looking::FollowingLarger,
                Looking::FollowingLarger => Looking::WholeLarger,
                Looking::CheckingUsual => {
                    again = true;
                    if grew || pixels > most {
                        Looking::Following
                    } else if pixels > none || before > none {
                        // Twice as large was right: go on from what was
                        // found before the check.
                        found = self.last;
                        Looking::FollowingLarger
                    } else {
                        Looking::WholeLarger
                    }
                }
                Looking::CheckingLarger => {
                    again = true;
                    if grew || (pixels < little && pixels > none) {
                        Looking::FollowingLarger
                    } else if pixels > none || before > none {
                        found = self.last;
                        Looking::Following
                    } else {
                        Looking::Whole
                    }
                }
                Looking::Resting => Looking::Whole,
            };
            self.last = found;
            self.size = (w, h);
            self.followed += 1;
            self.passes += 1;
            if !again {
                return Ok(());
            }
        }
    }

    /// One look at the frame: the network over the part of it that covers
    /// `around`, its mask cleaned at the working size and brought to the
    /// frame's (into `self.mask`).
    fn pass(&mut self, frame: &Planes<'_>, around: [i32; 4], scale: f32, settle: f32) -> Result<Found> {
        let size = (frame.width, frame.height);
        let work = working_size(size, scale);
        let shown = region(work, size, around);
        let started = std::time::Instant::now();
        let mut input = pre::input(frame, work, shown);
        pre::previous_mask(&mut input, &self.working, work, shown);
        self.spent.input += started.elapsed();
        let made = timed(&mut self.spent.network, || self.models.caller.run(&[&input, &self.scene]))?;
        ensure!((made.h, made.w) == (shown.h, shown.w), "the camera module's network gave a {}x{} mask for a {}x{} picture", made.w, made.h, shown.w, shown.h);
        let started = std::time::Instant::now();
        let (ww, wh) = work;
        let mut working = vec![0f32; ww * wh];
        for row in 0..shown.h {
            working[(shown.y + row) * ww + shown.x..][..shown.w].copy_from_slice(&made.data[row * shown.w..][..shown.w]);
        }
        let bytes = post::to_bytes(&working);
        let soft = post::soften(self.steady.mix(&bytes, ww, wh, settle), ww, wh);
        let boxed = post::person_box(&soft, ww, wh).scaled((ww as i32, wh as i32), (size.0 as i32, size.1 as i32));
        let found = Found { at: [boxed.x, boxed.y, boxed.w, boxed.h], pixels: boxed.pixels, moved: self.steady.moved() };
        self.working = Tensor { h: wh, w: ww, c: 1, data: post::to_floats(&soft) };
        let small = post::resize(&soft, ww, wh, size.0 / 4, size.1 / 4);
        self.spent.cleaning += started.elapsed();
        self.mask = timed(&mut self.spent.refining, || refine::full_mask(frame, &small, found.at, found.pixels));
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_working_size_is_the_frames_shape_at_about_the_networks_area() {
        assert_eq!(working_size((1280, 720), 1.0), (176, 96));
        assert_eq!(working_size((1280, 720), 2.0), (256, 144));
        assert_eq!(working_size((640, 480), 1.0), (144, 112));
    }

    #[test]
    fn the_region_covers_the_box_on_the_grid() {
        let work = (176, 96);
        assert_eq!(region(work, (1280, 720), [0, 0, 1280, 720]), Region { x: 0, y: 0, w: 176, h: 96 });
        assert_eq!(region(work, (1280, 720), [497, 72, 611, 648]), Region { x: 64, y: 0, w: 96, h: 96 });
        assert_eq!(region(work, (1280, 720), [390, 22, 718, 698]), Region { x: 48, y: 0, w: 112, h: 96 });
        assert_eq!(region(work, (1280, 720), [299, 0, 809, 720]), Region { x: 32, y: 0, w: 128, h: 96 });
        // A sliver is widened to the least the network takes, inside the picture.
        assert_eq!(region(work, (1280, 720), [1270, 0, 10, 720]).w, 32);
    }

    #[test]
    fn the_box_around_the_last_boxes_is_what_is_shown() {
        let mut boxes = Boxes::default();
        assert_eq!(boxes.around([497, 72, 611, 648]), [497, 72, 611, 648]);
        // The box and the box around it are both kept.
        assert_eq!(boxes.next, 2);
        assert_eq!(boxes.around([390, 22, 665, 698]), [390, 22, 718, 698]);
        assert_eq!(boxes.next, 4);
        boxes.clear();
        assert_eq!(boxes.around([10, 10, 5, 5]), [10, 10, 5, 5]);
    }
}
