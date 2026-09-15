//! Frames in, alphas out: the tracker prompted from a segmentation when it
//! has no one to follow, checked against a fresh segmentation now and then,
//! and prompted again when the person leaves and comes back or the tracked
//! mask has grown onto something that isn't a person.

use anyhow::Result;

use crate::frame;
use crate::prompt::{self, Prompt};
use crate::sam2::{Mark, Point, Tracker, MAX_POINTS};

/// Frames the score may say "gone" (below SAMURAI's presence threshold)
/// before the tracker gives the person up and looks for them afresh (half a
/// second at 30 fps: a brief occlusion, a hand over the lens, shouldn't
/// restart tracking).
const GONE_FRAMES: u32 = 15;
/// How often the tracked mask is checked against a fresh segmentation.
const CHECK_EVERY: u32 = 60;
/// The share of the tracked mask a fresh segmentation doesn't count as
/// person above which the tracker is prompted again: it has taken a chair,
/// a basket or a second person along. The segmentation is coarse and has
/// its own bad frames, so it takes three checks in a row to say so.
const MAX_EXTRA: f32 = 0.5;
const STRIKES: u32 = 3;
/// Below this overlap between the two the tracker is prompted again: it
/// has drifted off the caller altogether.
const MIN_OVERLAP: f32 = 0.5;
/// The share of the segmentation's square marked person before it counts
/// as one (a few stray pixels aren't a caller).
const MIN_PERSON: f32 = 0.005;
/// Pixels (at the segmentation's square) the prompt mask is worn away by
/// before it is kept to its largest piece: whatever touches the person
/// through a thin bridge is cut off, and SAM 2 grows the person back out
/// from what's left.
const PROMPT_ERODE: usize = 3;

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
    alpha: Vec<f32>,
    present: bool,
    gone: u32,
    since_check: u32,
    /// Checks in a row the segmentation disagreed with the tracker.
    strikes: u32,
    frames: u32,
    spent_ms: f32,
    reported: std::time::Instant,
    dump: Option<Dump>,
}

impl Engine {
    pub fn new(tracker: Tracker, prompt: Prompt) -> Self {
        let a = tracker.geometry().alpha();
        Self {
            tracker,
            prompt,
            image: Vec::new(),
            alpha: vec![0.; a * a],
            present: false,
            gone: 0,
            since_check: 0,
            strikes: 0,
            frames: 0,
            spent_ms: 0.,
            reported: std::time::Instant::now(),
            dump: Dump::from_env(),
        }
    }

    /// The square the engine takes frames at.
    pub fn side(&self) -> usize {
        self.tracker.geometry().side()
    }

    /// Pay the provider's first-run costs now (see [`Tracker::warm_up`]).
    pub fn warm_up(&mut self) -> Result<()> {
        let started = std::time::Instant::now();
        let g = self.tracker.geometry();
        let blank = vec![0u8; g.side * g.side * 3];
        self.prompt.probability(&blank, g.side)?;
        self.tracker.warm_up()?;
        log::info!("matting: warmed up in {:.1} s", started.elapsed().as_secs_f32());
        Ok(())
    }

    /// Forget the person: the next frame is prompted afresh (a new camera,
    /// a new call).
    pub fn reset(&mut self) {
        self.tracker.reset();
        self.present = false;
        self.gone = 0;
        self.since_check = 0;
        self.strikes = 0;
    }

    /// The alpha of `rgb_square` (`side` by `side`, see [`Self::side`]).
    pub fn alpha(&mut self, rgb_square: &[u8]) -> Result<Alpha<'_>> {
        let started = std::time::Instant::now();
        let g = self.tracker.geometry();
        frame::normalise(rgb_square, g.side, &mut self.image);
        let mut checked: Option<Vec<f32>> = None;
        if self.tracker.started() {
            let step = self.tracker.next(&self.image)?;
            self.alpha = step.alpha;
            self.gone = if step.score > crate::sam2::MIN_OBJECT_SCORE { 0 } else { self.gone + 1 };
            self.since_check += 1;
            if self.gone >= GONE_FRAMES {
                log::info!("matting: the person left view; looking for them again");
                if let Some(d) = &mut self.dump {
                    d.event("the person left view (score below the presence threshold for 15 frames)");
                }
                self.tracker.reset();
                self.present = false;
                self.alpha.iter_mut().for_each(|a| *a = 0.);
            } else if self.since_check >= CHECK_EVERY {
                self.since_check = 0;
                let prob = self.prompt.probability(rgb_square, g.side)?;
                let (overlap, extra) = agreement(prob, prompt::SIDE, &self.alpha, g.alpha());
                self.strikes = if overlap < MIN_OVERLAP || extra > MAX_EXTRA { self.strikes + 1 } else { 0 };
                if let Some(d) = &mut self.dump {
                    d.event(&format!("check: overlap {overlap:.2}, {:.0}% beyond the segmentation, strikes {}", extra * 100., self.strikes));
                }
                if self.strikes >= STRIKES {
                    log::info!("matting: the tracked mask overlaps a fresh segmentation {overlap:.2} with {:.0}% beyond it, {STRIKES} checks running; prompting again", extra * 100.);
                    self.tracker.reset();
                    self.strikes = 0;
                } else {
                    self.present = true;
                }
                checked = Some(prob.to_vec());
            } else {
                self.present = true;
            }
        }
        if !self.tracker.started() {
            let prob = match checked {
                Some(p) => p,
                None => self.prompt.probability(rgb_square, g.side)?.to_vec(),
            };
            let mut mask = person_mask(&prob, prompt::SIDE);
            let person = mask.iter().filter(|p| **p > 0.5).count() as f32 / mask.len() as f32;
            let points = person_points(&mask, prompt::SIDE, g.side);
            if person >= MIN_PERSON && !points.is_empty() {
                self.alpha = self.tracker.start(&self.image, &points)?;
                self.present = true;
                self.gone = 0;
                self.since_check = 0;
                self.strikes = 0;
                if let Some(d) = &mut self.dump {
                    d.event(&format!("prompted with {points:?}"));
                    d.prompt(&prob, &mask);
                }
            } else {
                self.present = false;
                self.alpha.iter_mut().for_each(|a| *a = 0.);
                mask.clear();
            }
        }
        if let Some(d) = &mut self.dump {
            d.frame(rgb_square, g.side, &self.alpha, g.alpha());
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

/// The prompt from a segmentation's probabilities: thresholded, worn away
/// by [`PROMPT_ERODE`], and kept to its largest connected piece, so what
/// the segmentation lumped in beside the person (through a thin bridge, or
/// as a separate blob) doesn't become part of the person for the tracker.
/// Returned at the segmentation's square, 0 or 1.
pub fn person_mask(prob: &[f32], side: usize) -> Vec<f32> {
    let mut mask: Vec<u8> = prob.iter().map(|p| u8::from(*p > 0.5)).collect();
    for _ in 0..PROMPT_ERODE {
        let before = mask.clone();
        for y in 0..side {
            for x in 0..side {
                let i = y * side + x;
                if before[i] == 0 {
                    continue;
                }
                let edge = x == 0 || y == 0 || x + 1 == side || y + 1 == side;
                let bare = edge || before[i - 1] == 0 || before[i + 1] == 0 || before[i - side] == 0 || before[i + side] == 0;
                // The frame's own edge isn't a boundary of the person.
                let bare = if edge {
                    (x > 0 && before[i - 1] == 0) || (x + 1 < side && before[i + 1] == 0) || (y > 0 && before[i - side] == 0) || (y + 1 < side && before[i + side] == 0)
                } else {
                    bare
                };
                if bare {
                    mask[i] = 0;
                }
            }
        }
    }
    // The largest 4-connected piece.
    let mut label = vec![0u32; side * side];
    let mut sizes: Vec<usize> = vec![0];
    let mut stack = Vec::new();
    for start in 0..side * side {
        if mask[start] == 0 || label[start] != 0 {
            continue;
        }
        let id = sizes.len() as u32;
        sizes.push(0);
        stack.push(start);
        label[start] = id;
        while let Some(i) = stack.pop() {
            sizes[id as usize] += 1;
            let (x, y) = (i % side, i / side);
            for n in [(x > 0).then(|| i - 1), (x + 1 < side).then(|| i + 1), (y > 0).then(|| i - side), (y + 1 < side).then(|| i + side)].into_iter().flatten() {
                if mask[n] != 0 && label[n] == 0 {
                    label[n] = id;
                    stack.push(n);
                }
            }
        }
    }
    let biggest = sizes.iter().enumerate().skip(1).max_by_key(|(_, s)| **s).map(|(id, _)| id as u32).unwrap_or(0);
    label.iter().map(|l| if *l != 0 && *l == biggest { 1. } else { 0. }).collect()
}

/// The margin, as a share of the side, the prompt box is widened by beyond
/// the mask (the segmentation runs a little tight; the box should not).
const BOX_MARGIN: f32 = 0.04;

/// The prompt for SAM 2, from the prompt mask: a box around it (widened a
/// little, and to the frame's edge where the mask reaches it, so a person
/// cut off by the frame isn't boxed short), and points down its middle at
/// a few heights, the middle of the mask's run in each row. The box pins
/// the object's extent, which points alone leave to SAM's judgement (a
/// face rather than the person wearing it); the points say which object
/// in the box. Scaled from the mask's square to the frame's.
pub fn person_points(mask: &[f32], mask_side: usize, side: usize) -> Vec<Point> {
    let rows: Vec<usize> = (0..mask_side).filter(|y| mask[y * mask_side..(y + 1) * mask_side].iter().any(|v| *v > 0.5)).collect();
    let (Some(&top), Some(&bottom)) = (rows.first(), rows.last()) else { return Vec::new() };
    let cols: Vec<usize> = (0..mask_side).filter(|x| (0..mask_side).any(|y| mask[y * mask_side + x] > 0.5)).collect();
    let (left, right) = (cols[0], cols[cols.len() - 1]);
    let scale = side as f32 / mask_side as f32;
    let margin = BOX_MARGIN * mask_side as f32;
    let last = (mask_side - 1) as f32;
    let widen = |lo: usize, hi: usize| -> (f32, f32) {
        let lo = if lo == 0 { 0. } else { (lo as f32 - margin).max(0.) };
        let hi = if hi + 1 == mask_side { last + 1. } else { (hi as f32 + 1. + margin).min(last + 1.) };
        (lo * scale, hi * scale)
    };
    let (x0, x1) = widen(left, right);
    let (y0, y1) = widen(top, bottom);
    let mut points = vec![Point { x: x0, y: y0, mark: Mark::BoxTopLeft }, Point { x: x1, y: y1, mark: Mark::BoxBottomRight }];
    for frac in [0.2, 0.45, 0.65, 0.85] {
        let y = top + ((bottom - top) as f32 * frac) as usize;
        let xs: Vec<usize> = (0..mask_side).filter(|x| mask[y * mask_side + x] > 0.5).collect();
        if xs.is_empty() {
            continue;
        }
        let x = xs[xs.len() / 2];
        let p = Point { x: (x as f32 + 0.5) * scale, y: (y as f32 + 0.5) * scale, mark: Mark::Person };
        if !points.contains(&p) {
            points.push(p);
        }
        if points.len() == MAX_POINTS {
            break;
        }
    }
    points
}

/// How the tracked alpha `b` agrees with a fresh segmentation `a` (each at
/// its own square, thresholded at a half, sampled at the coarser grid):
/// their intersection over union, and the share of the tracked mask the
/// segmentation doesn't count as person.
fn agreement(a: &[f32], a_side: usize, b: &[f32], b_side: usize) -> (f32, f32) {
    let side = a_side.min(b_side);
    let (mut inter, mut union, mut tracked) = (0u32, 0u32, 0u32);
    for y in 0..side {
        for x in 0..side {
            let pa = a[(y * a_side / side) * a_side + x * a_side / side] > 0.5;
            let pb = b[(y * b_side / side) * b_side + x * b_side / side] > 0.5;
            inter += u32::from(pa && pb);
            union += u32::from(pa || pb);
            tracked += u32::from(pb);
        }
    }
    let overlap = if union == 0 { 1. } else { inter as f32 / union as f32 };
    let extra = if tracked == 0 { 0. } else { (tracked - inter) as f32 / tracked as f32 };
    (overlap, extra)
}

impl crate::sam2::Geometry {
    pub fn side(self) -> usize {
        self.side
    }
}

/// Frames, alphas and prompts written out for a look, when
/// `TEAMS_MATTING_DUMP` names a directory: every thirtieth frame as a PPM
/// with its alpha as a PGM, and each prompt (the segmentation and the mask
/// made of it) as PGMs.
struct Dump {
    dir: std::path::PathBuf,
    frames: u64,
    prompts: u64,
}

impl Dump {
    fn from_env() -> Option<Self> {
        let dir = std::path::PathBuf::from(std::env::var_os("TEAMS_MATTING_DUMP")?);
        std::fs::create_dir_all(&dir).ok()?;
        log::info!("matting: dumping frames, alphas and prompts to {}", dir.display());
        Some(Self { dir, frames: 0, prompts: 0 })
    }

    fn pgm(&self, name: &str, plane: &[f32], side: usize) {
        let mut out = format!("P5\n{side} {side}\n255\n").into_bytes();
        out.extend(plane.iter().map(|v| (v.clamp(0., 1.) * 255.).round() as u8));
        let _ = std::fs::write(self.dir.join(name), out);
    }

    fn frame(&mut self, rgb: &[u8], side: usize, alpha: &[f32], alpha_side: usize) {
        self.frames += 1;
        if self.frames % 30 != 1 {
            return;
        }
        let mut out = format!("P6\n{side} {side}\n255\n").into_bytes();
        out.extend_from_slice(&rgb[..side * side * 3]);
        let _ = std::fs::write(self.dir.join(format!("frame{:05}.ppm", self.frames)), out);
        self.pgm(&format!("alpha{:05}.pgm", self.frames), alpha, alpha_side);
    }

    /// A line in the dump's `events.log`, with the frame count.
    fn event(&mut self, what: &str) {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("events.log")) {
            let _ = writeln!(f, "frame {}: {what}", self.frames);
        }
    }

    fn prompt(&mut self, prob: &[f32], mask: &[f32]) {
        self.prompts += 1;
        self.pgm(&format!("prompt{:03}-segmentation.pgm", self.prompts), prob, prompt::SIDE);
        self.pgm(&format!("prompt{:03}-mask.pgm", self.prompts), mask, prompt::SIDE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agreement_is_overlap_and_the_tracked_excess() {
        // 4x4 segmentation with the top half person; 2x2 tracked with the top-left only.
        let mut a = vec![0.; 16];
        a[..8].iter_mut().for_each(|v| *v = 1.);
        let b = vec![1., 0., 0., 0.];
        let (overlap, extra) = agreement(&a, 4, &b, 2);
        assert!((overlap - 0.5).abs() < 1e-6);
        assert_eq!(extra, 0.);
        // Tracked covers the whole square: half of it is beyond the person.
        let (overlap, extra) = agreement(&a, 4, &[1.; 4], 2);
        assert!((overlap - 0.5).abs() < 1e-6 && (extra - 0.5).abs() < 1e-6);
        assert_eq!(agreement(&[0.; 4], 2, &[0.; 4], 2), (1., 0.));
    }

    #[test]
    fn the_prompt_keeps_the_largest_piece_and_cuts_thin_bridges() {
        let side = 32;
        let mut prob = vec![0.; side * side];
        let fill = |prob: &mut Vec<f32>, x0: usize, x1: usize, y0: usize, y1: usize| {
            for y in y0..y1 {
                for x in x0..x1 {
                    prob[y * side + x] = 1.;
                }
            }
        };
        fill(&mut prob, 2, 14, 2, 30); // the person, 12 wide
        fill(&mut prob, 14, 20, 15, 17); // a bridge 2 tall to...
        fill(&mut prob, 20, 30, 10, 22); // ...a basket, 10 wide
        fill(&mut prob, 0, 3, 0, 3); // a stray blob in the corner
        let mask = person_mask(&prob, side);
        let at = |x: usize, y: usize| mask[y * side + x];
        assert_eq!(at(8, 16), 1., "the person's middle is kept");
        assert_eq!(at(25, 16), 0., "the basket over the bridge is cut off");
        assert_eq!(at(1, 1), 0., "the stray blob goes");
        assert_eq!(at(2, 2), 0., "the person's rim is worn away");
        // Nothing at all stays nothing.
        assert!(person_mask(&vec![0.; side * side], side).iter().all(|v| *v == 0.));
    }

    #[test]
    fn points_run_down_the_persons_middle() {
        let side = 32;
        let mut mask = vec![0.; side * side];
        for y in 4..28 {
            for x in 10..14 {
                mask[y * side + x] = 1.;
            }
        }
        let points = person_points(&mask, side, 512);
        assert!(points.len() >= 4 && points.len() <= MAX_POINTS);
        // The box first, widened by the margin (1.28 px at this square) and scaled 16x.
        assert_eq!(points[0].mark, Mark::BoxTopLeft);
        assert_eq!(points[1].mark, Mark::BoxBottomRight);
        assert!((points[0].x - (10. - 1.28) * 16.).abs() < 1e-3 && (points[0].y - (4. - 1.28) * 16.).abs() < 1e-3, "{:?}", points[0]);
        assert!((points[1].x - (14. + 1.28) * 16.).abs() < 1e-3 && (points[1].y - (28. + 1.28) * 16.).abs() < 1e-3, "{:?}", points[1]);
        for p in &points[2..] {
            assert_eq!(p.mark, Mark::Person);
            assert!((p.x - 12. * 16.).abs() <= 16., "x {}", p.x);
            assert!(p.y > 4. * 16. && p.y < 28. * 16., "y {}", p.y);
        }
        // A mask reaching the frame's bottom is boxed to the edge, not short of it.
        let mut mask = vec![0.; side * side];
        for y in 10..side {
            mask[y * side + 16] = 1.;
        }
        let points = person_points(&mask, side, 512);
        assert_eq!(points[1].y, 512.);
        assert!(person_points(&vec![0.; side * side], side, 512).is_empty());
    }
}
