//! Frames in the shapes the graphs want: the camera's frame squashed to the
//! model's square, and that square normalised to a channels-first tensor.

/// ImageNet mean and deviation, per channel: SAM 2's normalisation.
pub const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
pub const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// `rgb` (`w` by `h`, three bytes a pixel) squashed to `side` by `side`
/// into `out` (the aspect goes, as SAM 2 works on a square; alphas come
/// back the same way).
pub fn squash(rgb: &[u8], w: usize, h: usize, side: usize, out: &mut Vec<u8>) {
    resize(rgb, w, h, side, side, out);
}

/// `rgb` (`w` by `h`, three bytes a pixel) resized to `dw` by `dh` into
/// `out`: each output pixel the average of the source pixels its cell
/// covers. When the source is smaller the cells are single pixels,
/// repeated.
pub fn resize(rgb: &[u8], w: usize, h: usize, dw: usize, dh: usize, out: &mut Vec<u8>) {
    out.clear();
    out.resize(dw * dh * 3, 0);
    if w == 0 || h == 0 || dw == 0 || dh == 0 || rgb.len() < w * h * 3 {
        return;
    }
    for oy in 0..dh {
        let y0 = oy * h / dh;
        let y1 = ((oy + 1) * h / dh).max(y0 + 1).min(h);
        for ox in 0..dw {
            let x0 = ox * w / dw;
            let x1 = ((ox + 1) * w / dw).max(x0 + 1).min(w);
            let (mut sum, mut n) = ([0u32; 3], 0u32);
            for y in y0..y1 {
                for px in rgb[(y * w + x0) * 3..(y * w + x1) * 3].as_chunks::<3>().0 {
                    sum[0] += u32::from(px[0]);
                    sum[1] += u32::from(px[1]);
                    sum[2] += u32::from(px[2]);
                    n += 1;
                }
            }
            let o = (oy * dw + ox) * 3;
            for c in 0..3 {
                out[o + c] = ((sum[c] + n / 2) / n.max(1)) as u8;
            }
        }
    }
}

/// A plane of `side` by `side` brought to `to` by `to` into `out`, each
/// output the average of the cells it covers (a probability map at another
/// square).
pub fn resize_plane(plane: &[f32], side: usize, to: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(to * to, 0.);
    if side == 0 || to == 0 || plane.len() < side * side {
        return;
    }
    for oy in 0..to {
        let y0 = oy * side / to;
        let y1 = ((oy + 1) * side / to).max(y0 + 1).min(side);
        for ox in 0..to {
            let x0 = ox * side / to;
            let x1 = ((ox + 1) * side / to).max(x0 + 1).min(side);
            let (mut sum, mut n) = (0f32, 0f32);
            for y in y0..y1 {
                for v in &plane[y * side + x0..y * side + x1] {
                    sum += v;
                    n += 1.;
                }
            }
            out[oy * to + ox] = sum / n.max(1.);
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
    for (i, px) in rgb_square.as_chunks::<3>().0.iter().take(n).enumerate() {
        r[i] = (f32::from(px[0]) / 255. - MEAN[0]) / STD[0];
        g[i] = (f32::from(px[1]) / 255. - MEAN[1]) / STD[1];
        b[i] = (f32::from(px[2]) / 255. - MEAN[2]) / STD[2];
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
        resize(&rgb, 4, 2, 2, 1, &mut out);
        assert_eq!(out, vec![255, 0, 0, 0, 0, 255]);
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
}
