//! Frames in, alphas out: the tracker prompted from a segmentation when it
//! has no one to follow, checked against a fresh segmentation now and then,
//! and prompted again when the person leaves and comes back.

use anyhow::Result;

use crate::frame;
use crate::prompt::{self, Prompt};
use crate::sam2::Tracker;

/// Frames the score may say "gone" before the tracker gives the person up
/// and looks for them afresh (half a second at 30 fps: a brief occlusion,
/// a hand over the lens, shouldn't restart tracking).
const GONE_FRAMES: u32 = 15;
/// How often the tracked mask is checked against a fresh segmentation.
const CHECK_EVERY: u32 = 90;
/// Below this overlap between the two the tracker is prompted again: it
/// has drifted onto something else, or a second person has taken over.
const MIN_OVERLAP: f32 = 0.6;
/// The share of the low-resolution mask a segmentation must mark as person
/// before it counts as one (a few stray pixels aren't a caller).
const MIN_PERSON: f32 = 0.005;

/// One frame's alpha.
pub struct Alpha<'a> {
    /// `side` by `side`, 0 room to 1 person.
    pub data: &'a [f32],
    pub side: usize,
    /// Whether a person is in view at all (when not, `data` is all room).
    pub present: bool,
}

pub struct Engine {
    tracker: Tracker,
    prompt: Prompt,
    image: Vec<f32>,
    prob_low: Vec<f32>,
    alpha: Vec<f32>,
    present: bool,
    gone: u32,
    since_check: u32,
    frames: u32,
    spent_ms: f32,
    reported: std::time::Instant,
}

impl Engine {
    pub fn new(tracker: Tracker, prompt: Prompt) -> Self {
        let a = tracker.geometry().alpha();
        Self {
            tracker,
            prompt,
            image: Vec::new(),
            prob_low: Vec::new(),
            alpha: vec![0.; a * a],
            present: false,
            gone: 0,
            since_check: 0,
            frames: 0,
            spent_ms: 0.,
            reported: std::time::Instant::now(),
        }
    }

    /// The square the engine takes frames at.
    pub fn side(&self) -> usize {
        self.tracker.geometry().side()
    }

    /// The alpha of `rgb_square` (`side` by `side`, see [`Self::side`]).
    pub fn alpha(&mut self, rgb_square: &[u8]) -> Result<Alpha<'_>> {
        let started = std::time::Instant::now();
        let g = self.tracker.geometry();
        frame::normalise(rgb_square, g.side, &mut self.image);
        if self.tracker.started() {
            let step = self.tracker.next(&self.image)?;
            self.alpha = step.alpha;
            self.gone = if step.score > 0. { 0 } else { self.gone + 1 };
            self.since_check += 1;
            if self.gone >= GONE_FRAMES {
                log::info!("matting: the person left view; looking for them again");
                self.tracker.reset();
                self.present = false;
                self.alpha.iter_mut().for_each(|a| *a = 0.);
            } else if self.since_check >= CHECK_EVERY {
                self.since_check = 0;
                let prob = self.prompt.probability(rgb_square, g.side)?;
                let overlap = overlap(prob, prompt::SIDE, &self.alpha, g.alpha());
                if overlap < MIN_OVERLAP {
                    log::info!("matting: the tracked mask and a fresh segmentation overlap {overlap:.2}; prompting again");
                    self.tracker.reset();
                } else {
                    self.present = true;
                }
            } else {
                self.present = true;
            }
        }
        if !self.tracker.started() {
            let prob = self.prompt.probability(rgb_square, g.side)?;
            let person = prob.iter().filter(|p| **p > 0.5).count() as f32 / prob.len() as f32;
            if person >= MIN_PERSON {
                frame::shrink(prob, prompt::SIDE, prompt::SIDE / g.low(), &mut self.prob_low);
                self.alpha = self.tracker.start(&self.image, &self.prob_low)?;
                self.present = true;
                self.gone = 0;
                self.since_check = 0;
            } else {
                self.present = false;
                self.alpha.iter_mut().for_each(|a| *a = 0.);
            }
        }
        self.frames += 1;
        self.spent_ms += started.elapsed().as_secs_f32() * 1000.;
        if self.reported.elapsed().as_secs() >= 10 {
            log::info!("matting: {:.1} ms a frame over {} frames", self.spent_ms / self.frames.max(1) as f32, self.frames);
            self.frames = 0;
            self.spent_ms = 0.;
            self.reported = std::time::Instant::now();
        }
        Ok(Alpha { data: &self.alpha, side: g.alpha(), present: self.present })
    }
}

/// Intersection over union of two masks at different squares, each
/// thresholded at a half, sampled at the coarser one's grid.
fn overlap(a: &[f32], a_side: usize, b: &[f32], b_side: usize) -> f32 {
    let side = a_side.min(b_side);
    let (mut inter, mut union) = (0u32, 0u32);
    for y in 0..side {
        for x in 0..side {
            let pa = a[(y * a_side / side) * a_side + x * a_side / side] > 0.5;
            let pb = b[(y * b_side / side) * b_side + x * b_side / side] > 0.5;
            inter += u32::from(pa && pb);
            union += u32::from(pa || pb);
        }
    }
    if union == 0 {
        1.
    } else {
        inter as f32 / union as f32
    }
}

impl crate::sam2::Geometry {
    pub fn side(self) -> usize {
        self.side
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_is_intersection_over_union_across_grids() {
        // 4x4 mask with the top half set; 2x2 with the top-left set.
        let mut a = vec![0.; 16];
        a[..8].iter_mut().for_each(|v| *v = 1.);
        let b = vec![1., 0., 0., 0.];
        assert!((overlap(&a, 4, &b, 2) - 0.5).abs() < 1e-6);
        assert_eq!(overlap(&[0.; 4], 2, &[0.; 4], 2), 1.);
    }
}
