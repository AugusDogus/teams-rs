//! Frames in the shapes the graphs want: the camera's frame squashed to the
//! model's square, and that square normalised to a channels-first tensor.

/// ImageNet mean and deviation, per channel: SAM 2's normalisation.
pub const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// `rgb` (`w` by `h`, three bytes a pixel) squashed to `side` by `side`
/// into `out`: each output pixel the average of the source pixels its cell
/// covers (the aspect goes, as SAM 2 works on a square; alphas come back
/// the same way). When the source is smaller than the square the cells
/// are single pixels, repeated.
pub fn squash(rgb: &[u8], w: usize, h: usize, side: usize, out: &mut Vec<u8>) {
    out.clear();
    out.resize(side * side * 3, 0);
    if w == 0 || h == 0 || rgb.len() < w * h * 3 {
        return;
    }
    for oy in 0..side {
        let y0 = oy * h / side;
        let y1 = ((oy + 1) * h / side).max(y0 + 1).min(h);
        for ox in 0..side {
            let x0 = ox * w / side;
            let x1 = ((ox + 1) * w / side).max(x0 + 1).min(w);
            let (mut sum, mut n) = ([0u32; 3], 0u32);
            for y in y0..y1 {
                for px in rgb[(y * w + x0) * 3..(y * w + x1) * 3].chunks_exact(3) {
                    sum[0] += u32::from(px[0]);
                    sum[1] += u32::from(px[1]);
                    sum[2] += u32::from(px[2]);
                    n += 1;
                }
            }
            let o = (oy * side + ox) * 3;
            for c in 0..3 {
                out[o + c] = ((sum[c] + n / 2) / n.max(1)) as u8;
            }
        }
    }
}

/// A square RGB frame as the encoder's tensor: `[3, side, side]`, each
/// channel normalised by [`MEAN`] and [`STD`].
pub fn normalise(rgb_square: &[u8], side: usize, out: &mut Vec<f32>) {
    let n = side * side;
    out.clear();
    out.resize(3 * n, 0.);
    let (r, rest) = out.split_at_mut(n);
    let (g, b) = rest.split_at_mut(n);
    for (i, px) in rgb_square.chunks_exact(3).take(n).enumerate() {
        r[i] = (f32::from(px[0]) / 255. - MEAN[0]) / STD[0];
        g[i] = (f32::from(px[1]) / 255. - MEAN[1]) / STD[1];
        b[i] = (f32::from(px[2]) / 255. - MEAN[2]) / STD[2];
    }
}

/// A square shrunk by an integer `factor`, each cell averaged (a mask or a
/// picture alike; `channels` interleaved).
pub fn shrink(src: &[f32], side: usize, factor: usize, out: &mut Vec<f32>) {
    let small = side / factor;
    out.clear();
    out.resize(small * small, 0.);
    let inv = 1. / (factor * factor) as f32;
    for y in 0..small {
        for x in 0..small {
            let mut sum = 0.;
            for dy in 0..factor {
                let row = (y * factor + dy) * side + x * factor;
                sum += src[row..row + factor].iter().sum::<f32>();
            }
            out[y * small + x] = sum * inv;
        }
    }
}

/// `src` (`side` by `side`) brought up to `w` by `h` bilinearly into `out`,
/// for an alpha laid back over the camera's frame.
pub fn stretch(src: &[f32], side: usize, w: usize, h: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(w * h, 0.);
    if side == 0 || w == 0 || h == 0 {
        return;
    }
    let last = (side - 1) as f32;
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * side as f32 / h as f32 - 0.5).clamp(0., last);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(side - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * side as f32 / w as f32 - 0.5).clamp(0., last);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(side - 1);
            let top = src[y0 * side + x0] * (1. - tx) + src[y0 * side + x1] * tx;
            let bottom = src[y1 * side + x0] * (1. - tx) + src[y1 * side + x1] * tx;
            out[y * w + x] = top * (1. - ty) + bottom * ty;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squash_averages_each_cell() {
        // 4x2 frame: left half red, right half blue -> 2x2 square.
        let mut rgb = Vec::new();
        for _ in 0..2 {
            rgb.extend_from_slice(&[255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255]);
        }
        let mut out = Vec::new();
        squash(&rgb, 4, 2, 2, &mut out);
        assert_eq!(out, vec![255, 0, 0, 0, 0, 255, 255, 0, 0, 0, 0, 255]);
    }

    #[test]
    fn normalise_is_channels_first() {
        let mut out = Vec::new();
        normalise(&[255, 0, 0, 0, 0, 0], 1, &mut out);
        // A single pixel: side 1 keeps only the first pixel.
        assert_eq!(out.len(), 3);
        assert!((out[0] - (1. - MEAN[0]) / STD[0]).abs() < 1e-6);
        assert!((out[1] - (0. - MEAN[1]) / STD[1]).abs() < 1e-6);
    }

    #[test]
    fn stretch_keeps_a_flat_field_flat_and_interpolates_between() {
        let mut out = Vec::new();
        stretch(&[1.; 4], 2, 5, 3, &mut out);
        assert!(out.iter().all(|v| (v - 1.).abs() < 1e-6));
        stretch(&[0., 1., 0., 1.], 2, 4, 1, &mut out);
        assert!(out[0] < out[1] && out[1] < out[2] && out[2] < out[3]);
    }

    #[test]
    fn shrink_halves() {
        let mut out = Vec::new();
        shrink(&[1., 1., 0., 0., 1., 1., 0., 0., 0., 0., 0., 0., 0., 0., 0., 0.], 4, 2, &mut out);
        assert_eq!(out, vec![1., 0., 0., 0.]);
    }
}
