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
            return &self.history;
        }
        let changed = mask.iter().zip(&self.history).filter(|(new, old)| (*new ^ *old) & 128 != 0).count();
        let caller = 1 + mask.iter().filter(|v| **v & 128 != 0).count();
        let moved = changed as f32 / caller as f32;
        let moved = if moved < 1.0 { moved } else { 1.0 };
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
    fn softening_keeps_a_flat_mask_flat_and_spreads_a_point() {
        assert_eq!(soften(&[90u8; 20], 5, 4), vec![90u8; 20]);
        let mut point = vec![0u8; 25];
        point[12] = 160;
        let soft = soften(&point, 5, 5);
        assert_eq!((soft[12], soft[11], soft[6], soft[0]), (40, 20, 10, 0));
    }
}
