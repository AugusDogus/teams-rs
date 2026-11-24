//! A frame between the app's red, green and blue and the two planes the
//! module works in (brightness, and the two colours interleaved at half
//! size), in the module's own whole-number arithmetic: the studio-range
//! BT.601 matrix it picks for a camera frame.

/// A frame's two planes, owned: `w` by `h` of brightness, `w` by `h / 2`
/// of colour pairs.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub y: Vec<u8>,
    pub uv: Vec<u8>,
}

impl Frame {
    pub fn planes(&self) -> super::pre::Planes<'_> {
        super::pre::Planes { y: &self.y, uv: &self.uv, width: self.w, height: self.h, y_stride: self.w, uv_stride: self.w }
    }
}

/// `pixels` (`step` bytes a pixel: red, green, blue first) as planes. A
/// pair of colours is made from the mean of the four pixels it covers.
pub fn to_planes(pixels: &[u8], step: usize, w: usize, h: usize, out: &mut Frame) {
    out.w = w;
    out.h = h;
    out.y.resize(w * h, 0);
    out.uv.resize(w * (h / 2), 0);
    let bright = |p: &[u8]| (((25 * p[2] as i32 + 129 * p[1] as i32 + 66 * p[0] as i32 + 128) >> 8) + 16).min(255) as u8;
    let rows = pixels.chunks_exact(2 * w * step).zip(out.y.chunks_exact_mut(2 * w)).zip(out.uv.chunks_exact_mut(w));
    for ((pixels, ys), uv) in rows {
        let (top, bottom) = pixels.split_at(w * step);
        let (y_top, y_bottom) = ys.split_at_mut(w);
        let pairs = top.chunks_exact(2 * step).zip(bottom.chunks_exact(2 * step)).zip(y_top.chunks_exact_mut(2).zip(y_bottom.chunks_exact_mut(2))).zip(uv.chunks_exact_mut(2));
        for (((top, bottom), (y_top, y_bottom)), uv) in pairs {
            let four = [&top[..3], &top[step..step + 3], &bottom[..3], &bottom[step..step + 3]];
            y_top[0] = bright(four[0]);
            y_top[1] = bright(four[1]);
            y_bottom[0] = bright(four[2]);
            y_bottom[1] = bright(four[3]);
            let mean = |c: usize| (four[0][c] as i32 + four[1][c] as i32 + four[2][c] as i32 + four[3][c] as i32) >> 2;
            let (r, g, b) = (mean(0), mean(1), mean(2));
            uv[0] = ((((112 * b - 74 * g - 38 * r + 128) >> 8).clamp(-128, 127)) ^ 128) as u8;
            uv[1] = ((((-18 * b - 94 * g + 112 * r + 128) >> 8).clamp(-128, 127)) ^ 128) as u8;
        }
    }
}

/// Planes back as pixels of `step` bytes (red, green, blue; a fourth
/// byte, where there is one, is set to 255).
pub fn to_pixels(y: &[u8], uv: &[u8], w: usize, h: usize, step: usize, out: &mut [u8]) {
    let rows = y.chunks_exact(w).zip(out.chunks_exact_mut(w * step)).take(h).enumerate();
    for (row, (ys, out)) in rows {
        let pairs = uv[(row / 2) * w..][..w].chunks_exact(2);
        for ((pair, ys), out) in pairs.zip(ys.chunks_exact(2)).zip(out.chunks_exact_mut(2 * step)) {
            let (u, v) = (pair[0] as i32 - 128, pair[1] as i32 - 128);
            let (red, green, blue) = (v * 13099 + u * -22, v * -6704 + u * -3205, v * 14 + u * 16599);
            for (y, pixel) in ys.iter().zip(out.chunks_exact_mut(step)) {
                let bright = (*y as i32 - 16) * 9532 + 4096;
                pixel[0] = ((red + bright) >> 13).clamp(0, 255) as u8;
                pixel[1] = ((green + bright) >> 13).clamp(0, 255) as u8;
                pixel[2] = ((bright + blue) >> 13).clamp(0, 255) as u8;
                if let Some(alpha) = pixel.get_mut(3) {
                    *alpha = 255;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_stays_grey_and_colours_come_back_close() {
        let (w, h) = (4, 2);
        let colours = [[128u8, 128, 128], [255, 255, 255], [0, 0, 0], [200, 40, 40]];
        for colour in colours {
            let pixels: Vec<u8> = (0..w * h).flat_map(|_| colour).collect();
            let mut frame = Frame::default();
            to_planes(&pixels, 3, w, h, &mut frame);
            if colour[0] == colour[1] {
                assert!(frame.uv.iter().all(|v| *v == 128), "no colour in grey: {:?}", frame.uv);
            }
            let mut back = vec![0u8; w * h * 4];
            to_pixels(&frame.y, &frame.uv, w, h, 4, &mut back);
            for pixel in back.chunks_exact(4) {
                assert_eq!(pixel[3], 255);
                for (was, is) in colour.iter().zip(pixel) {
                    assert!(was.abs_diff(*is) <= 3, "{colour:?} came back {pixel:?}");
                }
            }
        }
    }
}
