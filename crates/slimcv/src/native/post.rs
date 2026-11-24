//! What the module does with the network's mask before it is laid over
//! the frame, at the working picture's size: made bytes, steadied against
//! the frames before, and softened.

/// The working mask as bytes: 0 the room, 255 the caller.
pub fn to_bytes(mask: &[f32]) -> Vec<u8> {
    mask.iter()
        .map(|x| {
            let v = x * 255.0;
            let v = if v > 255.0 { 255.0 } else { v };
            (if v > 0.0 { v } else { 0.0 }) as u8
        })
        .collect()
}

/// The mask steadied over time: each frame's is mixed into a history, by
/// more the more of the caller's outline has moved.
#[derive(Default)]
pub struct Steady {
    history: Vec<u8>,
    size: (usize, usize),
    moved: f32,
}

impl Steady {
    /// Mix `mask` (`w` by `h`) in and give the history back. `settle` is
    /// the share of the caller's pixels that must have changed sides for
    /// the new mask to be taken whole (the module's setting, 0.05); with
    /// none changed a tenth of it is taken.
    pub fn mix(&mut self, mask: &[u8], w: usize, h: usize, settle: f32) -> &[u8] {
        if self.size != (w, h) {
            self.history = mask.to_vec();
            self.size = (w, h);
            self.moved = 0.0;
            return &self.history;
        }
        let changed = mask.iter().zip(&self.history).filter(|(new, old)| (*new ^ *old) & 128 != 0).count();
        let caller = 1 + mask.iter().filter(|v| **v & 128 != 0).count();
        let moved = changed as f32 / caller as f32;
        let moved = if moved < 1.0 { moved } else { 1.0 };
        self.moved = moved;
        let weight = if settle <= 0.0 {
            1.0
        } else {
            let rest = 1.0 - moved / settle;
            (if rest > 0.0 { rest } else { 0.0 }) * -0.9 + 1.0
        };
        let new = (weight * 65536.0) as i32 as u32;
        let old = 65536u32.wrapping_sub(new);
        for (kept, mask) in self.history.iter_mut().zip(mask) {
            *kept = (old.wrapping_mul(*kept as u32).wrapping_add(*mask as u32 * new) >> 16) as u8;
        }
        &self.history
    }

    /// How much of the caller's outline changed sides at the last mix (0
    /// to 1; 0 when the history was begun anew).
    pub fn moved(&self) -> f32 {
        self.moved
    }
}

/// The mask softened: each pixel the 1-2-1 by 1-2-1 mean of its
/// neighbourhood, the picture's edge repeated outwards.
pub fn soften(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for row in 0..h {
        let above = &src[row.saturating_sub(1) * w..][..w];
        let here = &src[row * w..][..w];
        let below = &src[(row + 1).min(h - 1) * w..][..w];
        let v = |r: &[u8], col: usize| r[col] as u32;
        for col in 1..w.saturating_sub(1) {
            out[row * w + col] = ((v(above, col + 1) + v(above, col - 1) + (v(here, col) << 2) + v(below, col - 1) + v(below, col + 1) + ((v(below, col) + v(here, col + 1) + v(here, col - 1) + v(above, col)) << 1)) >> 4) as u8;
        }
        if w >= 2 {
            out[row * w] = ((v(below, 1) + v(above, 1) + v(here, 0) * 6 + (v(here, 1) << 1) + (v(below, 0) + v(above, 0)) * 3) >> 4) as u8;
            let (k, l) = (w - 1, w - 2);
            out[row * w + k] = ((v(below, l) + v(above, l) + (v(here, l) << 1) + v(here, k) * 6 + (v(below, k) + v(above, k)) * 3) >> 4) as u8;
        }
    }
    out
}

/// Where the caller is in the working mask: a box around every pixel
/// over the threshold with a pixel to spare, and how many such pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PersonBox {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub pixels: i32,
}

/// The mask value above which a pixel is the caller's, for the box.
const IN_BOX: u8 = 32;

pub fn person_box(mask: &[u8], w: usize, h: usize) -> PersonBox {
    let any = |row: usize| mask[row * w..][..w].iter().any(|v| *v > IN_BOX);
    let Some(top) = (0..h).find(|row| any(*row)) else { return PersonBox::default() };
    let bottom = (0..h).rev().find(|row| any(*row)).unwrap_or(h - 1);
    let (mut left, mut right) = (w, 0);
    for row in top..=bottom {
        let line = &mask[row * w..][..w];
        if let Some(first) = line[..left].iter().position(|v| *v > IN_BOX) {
            left = first;
        }
        // From the right, no further than the rightmost found so far.
        let mut d = w;
        while d > right {
            d -= 1;
            if line[d] > IN_BOX {
                break;
            }
        }
        right = right.max(d);
    }
    let (w, h, left, top, right, bottom) = (w as i32, h as i32, left as i32, top as i32, right as i32 + 1, bottom as i32);
    let (first_col, first_row) = (left.max(1), top.max(1));
    let found = PersonBox { x: first_col - 1, y: first_row - 1, w: right.min(w - 1) - first_col + 2, h: (bottom + 1).min(h - 1) - first_row + 2, pixels: 0 };
    let mut pixels = 0;
    for row in found.y..found.y + found.h {
        for col in found.x..found.x + found.w {
            pixels += (mask[(row * w + col) as usize] > IN_BOX) as i32;
        }
    }
    PersonBox { pixels, ..found }
}

impl PersonBox {
    /// The box in a picture `to` (width, height) for one found in a mask
    /// of `from`.
    pub fn scaled(self, from: (i32, i32), to: (i32, i32)) -> Self {
        Self {
            x: self.x * to.0 / from.0,
            w: self.w * to.0 / from.0,
            y: self.y * to.1 / from.1,
            h: self.h * to.1 / from.1,
            pixels: (self.pixels as i64 * to.1 as i64 * to.0 as i64 / (from.0 * from.1) as i64) as i32,
        }
    }
}

/// The cleaned mask as the next frame's network is to see it.
pub fn to_floats(mask: &[u8]) -> Vec<f32> {
    const PER_BYTE: f32 = f32::from_bits(0x3b80_8081);
    mask.iter().map(|v| *v as f32 * PER_BYTE).collect()
}

/// A byte picture brought to another size between its pixels' centres,
/// in the module's arithmetic: sevenths of a bit of fraction, eight
/// pixels at a time, and in floats for what a row has left over.
pub fn resize(src: &[u8], w: usize, h: usize, dw: usize, dh: usize) -> Vec<u8> {
    let (sx, sy) = (w as f32 / dw as f32, h as f32 / dh as f32);
    let (ox, oy) = (sx * 0.5 + -0.5, sy * 0.5 + -0.5);
    // Each column's source pixel and how far past it, of 128.
    let columns: Vec<(usize, u32)> = (0..dw)
        .map(|n| {
            let at = sx * n as f32 + ox;
            if !(at >= 0.0) {
                (0, 0)
            } else if at as i32 > w as i32 - 2 {
                (w - 2, 128)
            } else {
                (at as i32 as usize, ((at - (at as i32) as f32) * 128.0) as i32 as u32)
            }
        })
        .collect();
    let mut out = vec![0u8; dw * dh];
    let (last_col, last_row) = ((w - 1) as f32, (h - 1) as f32);
    for r in 0..dh {
        let at = sy * r as f32 + oy;
        let at = if at > 0.0 { at } else { 0.0 };
        let at = if at > last_row { last_row } else { at };
        let row = at as i32 as usize;
        let (above, below) = (&src[row.min(h - 1) * w..][..w], &src[(row + 1).min(h - 1) * w..][..w]);
        let fraction = at - at.trunc();
        let fy = (fraction * 128.0) as i32 as u32;
        let whole = if dw > 7 { dw - dw % 8 } else { 0 };
        for (n, (col, fx)) in columns.iter().enumerate().take(whole) {
            let mix = |line: &[u8]| ((line[*col] as u32 * (128 - fx) + line[col + 1] as u32 * fx).min(65535) >> 7) & 0xffff;
            let v = ((mix(above) * (128 - fy)).min(65535) + (mix(below) * fy).min(65535)).min(65535) >> 7;
            out[r * dw + n] = v.min(255) as u8;
        }
        for n in whole..dw {
            let at = sx * n as f32 + ox;
            let at = if at > 0.0 { at } else { 0.0 };
            let at = if at > last_col { last_col } else { at };
            let col = at as i32 as usize;
            let next = (col + 1).min(w - 1);
            let part = at - at.trunc();
            let rest = 1.0 - part;
            let top = part * above[next] as f32 + rest * above[col] as f32;
            out[r * dw + n] = ((((rest * below[col] as f32 - top) + part * below[next] as f32) * fraction) + top) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mask_becomes_bytes_within_their_range() {
        assert_eq!(to_bytes(&[-0.5, 0.0, 0.5, 1.0, 2.0]), vec![0, 0, 127, 255, 255]);
    }

    #[test]
    fn a_still_mask_is_taken_slowly_and_a_moved_one_whole() {
        let mut steady = Steady::default();
        let first = vec![200u8; 16];
        assert_eq!(steady.mix(&first, 4, 4, 0.05), &first[..]);
        // The same outline, brighter: a tenth of the way there.
        assert_eq!(steady.mix(&[255u8; 16], 4, 4, 0.05)[0], 205);
        // The caller gone from every pixel: taken as it is.
        assert_eq!(steady.mix(&[0u8; 16], 4, 4, 0.05), &[0u8; 16][..]);
    }

    #[test]
    fn the_box_holds_the_caller_with_a_pixel_to_spare() {
        let (w, h) = (10, 8);
        let mut mask = vec![0u8; w * h];
        for row in 3..6 {
            for col in 4..7 {
                mask[row * w + col] = 200;
            }
        }
        let found = person_box(&mask, w, h);
        assert_eq!(found, PersonBox { x: 3, y: 2, w: 5, h: 5, pixels: 9 });
        assert_eq!(found.scaled((10, 8), (100, 80)), PersonBox { x: 30, y: 20, w: 50, h: 50, pixels: 900 });
        assert_eq!(person_box(&vec![0u8; w * h], w, h), PersonBox::default());
    }

    #[test]
    fn a_resized_flat_picture_stays_flat() {
        assert_eq!(resize(&[77u8; 12 * 6], 12, 6, 16, 9), vec![77u8; 16 * 9]);
        assert_eq!(resize(&[77u8; 12 * 6], 12, 6, 5, 3), vec![77u8; 15]);
    }

    #[test]
    fn softening_keeps_a_flat_mask_flat_and_spreads_a_point() {
        assert_eq!(soften(&[90u8; 20], 5, 4), vec![90u8; 20]);
        let mut point = vec![0u8; 25];
        point[12] = 160;
        let soft = soften(&point, 5, 5);
        assert_eq!((soft[12], soft[11], soft[6], soft[0]), (40, 20, 10, 0));
    }
}
