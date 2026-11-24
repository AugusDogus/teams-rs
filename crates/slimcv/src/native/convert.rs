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
    let at = |row: usize, col: usize| {
        let p = &pixels[(row * w + col) * step..];
        (p[0] as i32, p[1] as i32, p[2] as i32)
    };
    for row in (0..h - 1).step_by(2) {
        for col in (0..w - 1).step_by(2) {
            let (mut red, mut green, mut blue) = (0, 0, 0);
            for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let (r, g, b) = at(row + dy, col + dx);
                out.y[(row + dy) * w + col + dx] = (((25 * b + 129 * g + 66 * r + 128) >> 8) + 16).min(255) as u8;
                red += r;
                green += g;
                blue += b;
            }
            let (r, g, b) = (red >> 2, green >> 2, blue >> 2);
            let pair = &mut out.uv[(row / 2) * w + col..][..2];
            pair[0] = ((((112 * b - 74 * g - 38 * r + 128) >> 8).clamp(-128, 127)) ^ 128) as u8;
            pair[1] = ((((-18 * b - 94 * g + 112 * r + 128) >> 8).clamp(-128, 127)) ^ 128) as u8;
        }
    }
}

/// Planes back as pixels of `step` bytes (red, green, blue; a fourth
/// byte, where there is one, is set to 255).
pub fn to_pixels(y: &[u8], uv: &[u8], w: usize, h: usize, step: usize, out: &mut [u8]) {
    for row in 0..h {
        for col in 0..w {
            let pair = &uv[(row / 2) * w + (col & !1)..][..2];
            let (u, v) = (pair[0] as i32 - 128, pair[1] as i32 - 128);
            let bright = (y[row * w + col] as i32 - 16) * 9532 + 4096;
            let pixel = &mut out[(row * w + col) * step..][..step];
            pixel[0] = ((v * 13099 + u * -22 + bright) >> 13).clamp(0, 255) as u8;
            pixel[1] = ((v * -6704 + u * -3205 + bright) >> 13).clamp(0, 255) as u8;
            pixel[2] = ((bright + (v * 14 + u * 16599)) >> 13).clamp(0, 255) as u8;
            if let Some(alpha) = pixel.get_mut(3) {
                *alpha = 255;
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
