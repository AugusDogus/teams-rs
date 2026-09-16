//! The room laid in behind the caller: a picture fitted to the frame, or
//! the frame's own blur, and the one pass that composites either under the
//! alpha.

use std::path::Path;

use anyhow::{Context as _, Result};
use teams_matting::refine::{grey, Coefficients};

/// The blur runs on the frame shrunk by this; a box blur of `BLUR_RADIUS`
/// there, three times over (near a Gaussian), spreads to the scale of the
/// official client's blur when brought back up.
const BLUR_SHRINK: usize = 4;
const BLUR_RADIUS: usize = 6;

/// A picture for the background, fitted to the frame once per frame size
/// (covering it, cropped at the middle).
pub(super) struct Picture {
    source: image::RgbImage,
    fitted: Option<(usize, usize, Vec<u8>)>,
}

impl Picture {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let source = image::open(path).with_context(|| format!("opening {}", path.display()))?.to_rgb8();
        Ok(Self { source, fitted: None })
    }

    pub(super) fn fitted(&mut self, w: usize, h: usize) -> &[u8] {
        if self.fitted.as_ref().is_none_or(|(fw, fh, _)| (*fw, *fh) != (w, h)) {
            let (sw, sh) = (self.source.width() as f32, self.source.height() as f32);
            let scale = (w as f32 / sw).max(h as f32 / sh);
            let (rw, rh) = ((sw * scale).ceil() as u32, (sh * scale).ceil() as u32);
            let resized = image::imageops::resize(&self.source, rw.max(w as u32), rh.max(h as u32), image::imageops::FilterType::Triangle);
            let (x0, y0) = ((resized.width() as usize - w) / 2, (resized.height() as usize - h) / 2);
            let cropped = image::imageops::crop_imm(&resized, x0 as u32, y0 as u32, w as u32, h as u32).to_image();
            self.fitted = Some((w, h, cropped.into_raw()));
        }
        &self.fitted.as_ref().expect("fitted just now").2
    }
}

/// The room blurred: the frame shrunk and box-blurred three times over,
/// kept small (the compositor brings it up as it lays it in).
#[derive(Default)]
pub(super) struct Blur {
    small: Vec<f32>,
    scratch: Vec<f32>,
}

impl Blur {
    /// The blurred frame at a [`BLUR_SHRINK`]th of `w` by `h`: the plane
    /// and its size.
    pub(super) fn small(&mut self, rgb: &[u8], w: usize, h: usize) -> (&[f32], usize, usize) {
        let (sw, sh) = ((w / BLUR_SHRINK).max(1), (h / BLUR_SHRINK).max(1));
        self.small.clear();
        self.small.resize(sw * sh * 3, 0.);
        for sy in 0..sh {
            for sx in 0..sw {
                let (mut sum, mut n) = ([0f32; 3], 0f32);
                for y in sy * BLUR_SHRINK..((sy + 1) * BLUR_SHRINK).min(h) {
                    for x in sx * BLUR_SHRINK..((sx + 1) * BLUR_SHRINK).min(w) {
                        let i = (y * w + x) * 3;
                        sum[0] += f32::from(rgb[i]);
                        sum[1] += f32::from(rgb[i + 1]);
                        sum[2] += f32::from(rgb[i + 2]);
                        n += 1.;
                    }
                }
                let o = (sy * sw + sx) * 3;
                for (c, s) in sum.iter().enumerate() {
                    self.small[o + c] = s / n.max(1.);
                }
            }
        }
        self.scratch.clear();
        self.scratch.resize(sw * sh * 3, 0.);
        for _ in 0..3 {
            box_blur_rows(&self.small, &mut self.scratch, sw, sh, BLUR_RADIUS);
            box_blur_cols(&self.scratch, &mut self.small, sw, sh, BLUR_RADIUS);
        }
        (&self.small, sw, sh)
    }
}

/// A running-sum box blur along each row of an RGB float image.
fn box_blur_rows(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    for y in 0..h {
        for c in 0..3 {
            let at = |x: usize| src[(y * w + x.min(w - 1)) * 3 + c];
            let mut sum: f32 = (0..=r).map(at).sum::<f32>() + at(0) * r as f32;
            let span = (2 * r + 1) as f32;
            for x in 0..w {
                dst[(y * w + x) * 3 + c] = sum / span;
                let leaving = if x >= r { at(x - r) } else { at(0) };
                sum += at(x + r + 1) - leaving;
            }
        }
    }
}

/// The same down each column.
fn box_blur_cols(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    for x in 0..w {
        for c in 0..3 {
            let at = |y: usize| src[(y.min(h - 1) * w + x) * 3 + c];
            let mut sum: f32 = (0..=r).map(at).sum::<f32>() + at(0) * r as f32;
            let span = (2 * r + 1) as f32;
            for y in 0..h {
                dst[(y * w + x) * 3 + c] = sum / span;
                let leaving = if y >= r { at(y - r) } else { at(0) };
                sum += at(y + r + 1) - leaving;
            }
        }
    }
}

/// What replaces the room: a picture at the frame's size, or the frame's
/// own blur at a fraction of it (brought up as it is laid in).
#[derive(Clone, Copy)]
pub(super) enum Room<'a> {
    Picture(&'a [u8]),
    /// The blurred frame at `w` by `h` (see [`Blur::small`]).
    Blurred(&'a [f32], usize, usize),
}

/// Lay the room in where the alpha isn't the person (a person absent is
/// all room), the rows shared out over the cores: one pass reads the alpha
/// (bilinear from its square) and the room (bilinear from the blur's small
/// frame) and writes the pixel.
/// The frame with the room laid in where the alpha says so. `alpha` is the
/// guided filter's fit of the matte to this frame (see `refine`): a pixel's
/// alpha is `a * grey + b`, so the matte's edge follows the image's.
pub(super) fn composite(rgb: &mut [u8], w: usize, h: usize, alpha: Option<Coefficients<'_>>, room: Room<'_>) {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 8);
    let rows_per = h.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (chunk, rows) in rgb[..w * h * 3].chunks_mut(rows_per * w * 3).enumerate() {
            let y0 = chunk * rows_per;
            let alpha = alpha.as_ref().map(|c| Coefficients { a: c.a, b: c.b, side: c.side });
            scope.spawn(move || composite_rows(rows, w, h, y0, alpha, room));
        }
    });
}

fn composite_rows(rows: &mut [u8], w: usize, h: usize, y0: usize, alpha: Option<Coefficients<'_>>, room: Room<'_>) {
    let bilinear = |plane: &[f32], pw: usize, ph: usize, channels: usize, fx: f32, fy: f32, c: usize| -> f32 {
        let fx = fx.clamp(0., (pw - 1) as f32);
        let fy = fy.clamp(0., (ph - 1) as f32);
        let (x0, tx) = (fx.floor() as usize, fx.fract());
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let (x1, y1) = ((x0 + 1).min(pw - 1), (y0 + 1).min(ph - 1));
        let at = |x: usize, y: usize| plane[(y * pw + x) * channels + c];
        let top = at(x0, y0) * (1. - tx) + at(x1, y0) * tx;
        let bottom = at(x0, y1) * (1. - tx) + at(x1, y1) * tx;
        top * (1. - ty) + bottom * ty
    };
    for (dy, row) in rows.chunks_exact_mut(w * 3).enumerate() {
        let y = y0 + dy;
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let m = match &alpha {
                Some(c) => {
                    let fx = (x as f32 + 0.5) * c.side as f32 / w as f32 - 0.5;
                    let fy = (y as f32 + 0.5) * c.side as f32 / h as f32 - 0.5;
                    let a = bilinear(c.a, c.side, c.side, 1, fx, fy, 0);
                    let b = bilinear(c.b, c.side, c.side, 1, fx, fy, 0);
                    (a * grey(px[0], px[1], px[2]) + b).clamp(0., 1.)
                }
                None => 0.,
            };
            if m >= 0.995 {
                continue;
            }
            for c in 0..3 {
                let r = match room {
                    Room::Picture(p) => f32::from(p[(y * w + x) * 3 + c]),
                    Room::Blurred(small, sw, sh) => {
                        let fx = (x as f32 + 0.5) / BLUR_SHRINK as f32 - 0.5;
                        let fy = (y as f32 + 0.5) / BLUR_SHRINK as f32 - 0.5;
                        bilinear(small, sw, sh, 3, fx, fy, c)
                    }
                };
                px[c] = (f32::from(px[c]) * m + r * (1. - m)).round().clamp(0., 255.) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_keeps_a_flat_frame_flat_and_softens_an_edge() {
        let (w, h) = (64usize, 48usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in w / 2..w {
                let o = (y * w + x) * 3;
                rgb[o..o + 3].copy_from_slice(&[200, 200, 200]);
            }
        }
        let mut blur = Blur::default();
        let (small, sw, sh) = blur.small(&rgb, w, h);
        let mid = small[(sh / 2 * sw + sw / 2) * 3];
        assert!(mid > 40. && mid < 160., "the edge is blended, got {mid}");
        let flat = vec![90u8; w * h * 3];
        let (small, _, _) = blur.small(&flat, w, h);
        assert!(small.iter().all(|&v| (88.0..=92.0).contains(&v)));
    }

    #[test]
    fn compositing_keeps_the_person_and_lays_the_room_in_elsewhere() {
        let (w, h) = (8usize, 4usize);
        let mut rgb = vec![10u8; w * h * 3];
        let picture = vec![200u8; w * h * 3];
        // Coefficients on a 2x2 grid: the left half person (b = 1, a = 0),
        // the right half room.
        let (a, b) = ([0., 0., 0., 0.], [1., 0., 1., 0.]);
        composite(&mut rgb, w, h, Some(Coefficients { a: &a, b: &b, side: 2 }), Room::Picture(&picture));
        assert_eq!(rgb[0], 10, "the person's pixel is kept");
        assert_eq!(rgb[(w - 1) * 3], 200, "the room's pixel is the picture");
        // No person at all: all picture.
        let mut rgb = vec![10u8; w * h * 3];
        composite(&mut rgb, w, h, None, Room::Picture(&picture));
        assert!(rgb.iter().all(|&v| v == 200));
        // A blurred room from a 2x1 small plane over an 8x4 frame.
        let small = vec![100., 100., 100., 100., 100., 100.];
        let mut rgb = vec![10u8; w * h * 3];
        composite(&mut rgb, w, h, None, Room::Blurred(&small, 2, 1));
        assert!(rgb.iter().all(|&v| v == 100));
    }
}
