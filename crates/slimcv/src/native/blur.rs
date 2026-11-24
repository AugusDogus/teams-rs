//! The room blurred behind the caller, as the module does it: the frame
//! is brought down to a sixteenth of its size with the caller left out of
//! every mean, what the caller covered is filled in from the room around
//! it, and the small picture is doubled back up to the frame's size and
//! mixed with the frame by the mask. Whole numbers all the way but for
//! one division, and the module's to the byte.

use super::pre::Planes;
use super::refine::{double, halve};

/// The frame at a sixteenth of its size, seen without the caller.
pub struct Small {
    pub w: usize,
    pub h: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    /// How much of each pixel was the room: 0 none of it, 240 all.
    pub room: Vec<u8>,
}

/// Each pixel of the small frame the mean of the frame under it, every
/// sample counted by how far it is from being the caller's (1 to 16). The
/// frame is halved `levels` times; `half_mask` is the mask at half the
/// frame's size, `stride` bytes a row.
pub fn shrink(frame: &Planes<'_>, half_mask: &[u8], stride: usize, levels: usize) -> Small {
    let (w, h) = (frame.width >> levels, frame.height >> levels);
    // A small pixel is `side` samples each way: every pixel of the half
    // mask and of the colours under it, every other of the brightness.
    let side = 1usize << (levels - 1);
    let mut small = Small { w, h, y: vec![0; w * h], u: vec![0; w * h], v: vec![0; w * h], room: vec![0; w * h] };
    for row in 0..h {
        for col in 0..w {
            let (mut y, mut u, mut v, mut all) = (0u32, 0u32, 0u32, 0u32);
            for r in 0..side {
                let mask = &half_mask[(side * row + r) * stride + side * col..][..side];
                let ys = &frame.y[(2 * side * row + 2 * r) * frame.y_stride + 2 * side * col..][..2 * side];
                let uv = &frame.uv[(side * row + r) * frame.uv_stride + 2 * side * col..][..2 * side];
                for ((mask, ys), uv) in mask.iter().zip(ys.chunks_exact(2)).zip(uv.chunks_exact(2)) {
                    let weight = 16 - (mask >> 4) as u32;
                    y += weight * ys[0] as u32;
                    u += weight * uv[0] as u32;
                    v += weight * uv[1] as u32;
                    all += weight;
                }
            }
            let share = 1.0f32 / all as f32;
            let at = row * w + col;
            small.y[at] = (share * y as f32) as i32 as u8;
            small.u[at] = (share * u as f32) as i32 as u8;
            small.v[at] = (share * v as f32) as i32 as u8;
            small.room[at] = (all as usize * 16 / (side * side) - 16) as u8;
        }
    }
    small
}

/// The three rows a pixel's neighbourhood is in: the picture's first and
/// last rows stand in for the ones past them.
fn rows(row: usize, h: usize) -> [usize; 3] {
    [row.max(1) - 1, row, (row + 1).min(h - 1)]
}

/// How surely each pixel is the room: no more than any pixel next to it
/// is, plus 64 (90 cornerwise), so the room right beside the caller
/// counts for little and the caller's rim is not smeared into it.
pub fn clear(room: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for row in 0..h {
        let around = rows(row, h);
        for x in 0..w {
            let mut least = u32::MAX;
            for (n, from) in around.iter().enumerate() {
                for dx in [-1isize, 0, 1] {
                    let Some(col) = x.checked_add_signed(dx).filter(|col| *col < w) else { continue };
                    let far = match (n != 1, dx != 0) {
                        (true, true) => 90,
                        (false, false) => 0,
                        _ => 64,
                    };
                    least = least.min(room[from * w + col] as u32 + far);
                }
            }
            out[row * w + x] = least as u8;
        }
    }
    out
}

/// The 1-2-1 by 1-2-1 weights of a pixel's neighbourhood.
const AROUND: [[u32; 3]; 3] = [[1, 2, 1], [2, 4, 2], [1, 2, 1]];

/// A plane spread into where there is none of it: each pixel the mean of
/// its neighbourhood, every neighbour counted by `weights` there; with
/// nothing to count it stays as it was.
pub fn spread(src: &[u8], weights: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for row in 0..h {
        let around = rows(row, h);
        for x in 0..w {
            let (mut count, mut sum) = (0u32, 0u32);
            for (n, from) in around.iter().enumerate() {
                for (k, dx) in [-1isize, 0, 1].into_iter().enumerate() {
                    let Some(col) = x.checked_add_signed(dx).filter(|col| *col < w) else { continue };
                    let weight = AROUND[n][k] * weights[from * w + col] as u32;
                    count += weight;
                    sum += weight * src[from * w + col] as u32;
                }
            }
            out[row * w + x] = if count == 0 { src[row * w + x] } else { ((sum + (count >> 1)) / count) as u8 };
        }
    }
    out
}

/// A plane smoothed: each pixel the 1-2-1 by 1-2-1 mean of its
/// neighbourhood, the picture's edge repeated outwards.
pub fn smooth(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h];
    for row in 0..h {
        let around = rows(row, h);
        for x in 0..w {
            let mut sum = 0u32;
            for (n, from) in around.iter().enumerate() {
                for (k, col) in [x.max(1) - 1, x, (x + 1).min(w - 1)].into_iter().enumerate() {
                    sum += AROUND[n][k] * src[from * w + col] as u32;
                }
            }
            out[row * w + x] = (sum >> 4) as u8;
        }
    }
    out
}

/// A small plane doubled until it is the frame's size halved `stop`
/// times; it is `levels` halvings down to begin with, and is smoothed
/// after each doubling of the first half of the way. Where the frame's
/// size is odd at a level the last column or row is said twice.
pub fn grow(mut plane: Vec<u8>, mut w: usize, mut h: usize, frame: (usize, usize), levels: usize, stop: usize) -> (Vec<u8>, usize, usize) {
    let half = levels >> 1;
    let mut level = levels;
    while level > stop {
        level -= 1;
        let (to_w, to_h) = (frame.0 >> level, frame.1 >> level);
        let doubled = double(&plane, w, w, h);
        let mut next = vec![0u8; to_w * to_h];
        for row in 0..to_h {
            let from = &doubled[row.min(2 * h - 1) * 2 * w..][..2 * w];
            let to = &mut next[row * to_w..][..to_w];
            to[..2 * w].copy_from_slice(from);
            if to_w > 2 * w {
                to[to_w - 1] = to[to_w - 2];
            }
        }
        (plane, w, h) = (if level > half { smooth(&next, to_w, to_h) } else { next }, to_w, to_h);
    }
    (plane, w, h)
}

/// How many times the module halves the frame for its blur, whose
/// strength is a twenty-fifth of the frame's shorter side (three at
/// least): once for every doubling of the strength past eight.
fn levels(w: usize, h: usize) -> usize {
    let mut levels = 2;
    let mut strength = (w.min(h) / 25).max(3) as f32 * 0.25;
    if strength > 2.0 && w >= 32 && h >= 32 {
        let (mut across, mut down) = (w >> 2, h >> 2);
        loop {
            levels += 1;
            strength *= 0.5;
            if strength <= 2.0 || across < 16 {
                break;
            }
            across >>= 1;
            let more = down > 15;
            down >>= 1;
            if !more {
                break;
            }
        }
    }
    levels
}

/// The depths of shrinking this port's blur has been held against the
/// module's at: frames from 225 to 1649 pixels on the shorter side.
const KNOWN: [usize; 3] = [3, 4, 5];

/// The room laid behind the caller: the frame where the mask says the
/// caller is, `behind` where it does not.
pub struct Mixed {
    pub y: Vec<u8>,
    pub uv: Vec<u8>,
}

/// `frame` with everything but the caller blurred. `mask` is the frame's
/// size, 255 the caller; the frame's sides are even. `None` for a frame
/// the module shrinks more or less often than has been checked here
/// (under 225 or over 1649 pixels on its shorter side).
pub fn blur(frame: &Planes<'_>, mask: &[u8]) -> Option<Mixed> {
    let (w, h) = (frame.width, frame.height);
    let levels = levels(w, h);
    if !KNOWN.contains(&levels) {
        return None;
    }
    let half_mask = halve(mask, w, w, h);
    let small = shrink(frame, &half_mask, w / 2, levels);
    let near = clear(&small.room, small.w, small.h);
    let filled = |plane: &[u8]| spread(&spread(plane, &near, small.w, small.h), &small.room, small.w, small.h);
    let (y, _, _) = grow(filled(&small.y), small.w, small.h, (w, h), levels, 0);
    let (u, cw, _) = grow(filled(&small.u), small.w, small.h, (w, h), levels, 1);
    let (v, _, _) = grow(filled(&small.v), small.w, small.h, (w, h), levels, 1);
    let mut out = Mixed { y: vec![0; w * h], uv: vec![0; w * (h / 2)] };
    // The mask counts for 255 parts in 256 at most: the caller's own
    // pixels take a little of the blur too, as the module's do.
    let mix = |mask: u8, frame: u8, blurred: u8| (((256 - mask as u32) * blurred as u32 + frame as u32 * mask as u32) >> 8) as u8;
    for (((out, ys), mask), y) in out.y.chunks_exact_mut(w).zip(frame.y.chunks(frame.y_stride)).zip(mask.chunks_exact(w)).zip(y.chunks_exact(w)) {
        for (((out, frame), mask), blurred) in out.iter_mut().zip(ys).zip(mask).zip(y) {
            *out = mix(*mask, *frame, *blurred);
        }
    }
    let rows = out.uv.chunks_exact_mut(w).zip(frame.uv.chunks(frame.uv_stride)).zip(mask.chunks_exact(2 * w)).zip(u.chunks_exact(cw).zip(v.chunks_exact(cw)));
    for (((out, uvs), mask), (u, v)) in rows {
        // A colour pair goes by the mask at its top left pixel.
        for ((((out, frame), mask), u), v) in out.chunks_exact_mut(2).zip(uvs.chunks_exact(2)).zip(mask.chunks_exact(2)).zip(u).zip(v) {
            out[0] = mix(mask[0], frame[0], *u);
            out[1] = mix(mask[0], frame[1], *v);
        }
    }
    Some(out)
}

/// `frame` with `picture` (planes of the frame's size) behind the caller.
pub fn replace(frame: &Planes<'_>, picture: &Planes<'_>, mask: &[u8]) -> Mixed {
    let (w, h) = (frame.width, frame.height);
    let mut out = Mixed { y: vec![0; w * h], uv: vec![0; w * (h / 2)] };
    let mix = |mask: u8, frame: u8, behind: u8| ((behind as u32 * (mask ^ 255) as u32 + mask as u32 * frame as u32) >> 8) as u8;
    for row in 0..h {
        let (ys, behind) = (&frame.y[row * frame.y_stride..][..w], &picture.y[row * picture.y_stride..][..w]);
        for x in 0..w {
            out.y[row * w + x] = mix(mask[row * w + x], ys[x], behind[x]);
        }
    }
    for row in 0..h / 2 {
        let (uvs, behind) = (&frame.uv[row * frame.uv_stride..][..w], &picture.uv[row * picture.uv_stride..][..w]);
        // Each of a pair's two colours goes by the mask at its own place
        // in the pair's upper row.
        for x in 0..w {
            out.uv[row * w + x] = mix(mask[2 * row * w + x], uvs[x], behind[x]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_caller_is_left_out_of_the_small_frame() {
        // The left half of the frame is the caller, bright; the right half
        // the room, dark. A small pixel that is all caller still has a
        // value (every sample counts for one at least), and one on the
        // line between them is nearly the room's.
        let (w, h) = (64, 64);
        let y: Vec<u8> = (0..w * h).map(|i| if i % w < 40 { 250 } else { 10 }).collect();
        let uv = vec![128u8; w * h / 2];
        let mask: Vec<u8> = (0..w * h / 4).map(|i| if i % (w / 2) < 20 { 255 } else { 0 }).collect();
        let small = shrink(&Planes { y: &y, uv: &uv, width: w, height: h, y_stride: w, uv_stride: w }, &mask, w / 2, 4);
        assert_eq!((small.w, small.h), (4, 4));
        assert_eq!(&small.y[..4], [250, 250, 24, 10]);
        assert_eq!(&small.room[..4], [0, 0, 120, 240]);
        assert!(small.u.iter().all(|v| *v == 128));
    }

    #[test]
    fn what_the_caller_covered_is_filled_from_the_room() {
        let (w, h) = (6, 3);
        let room: Vec<u8> = (0..w * h).map(|i| if i % w < 3 { 0 } else { 240 }).collect();
        let y: Vec<u8> = (0..w * h).map(|i| if i % w < 3 { 250 } else { 10 }).collect();
        let once = spread(&y, &room, w, h);
        // Beside the room a covered pixel takes the room's value, further
        // in it keeps its own.
        assert_eq!(&once[..w], [250, 250, 10, 10, 10, 10]);
        assert_eq!(clear(&room, w, h)[..w], [0, 0, 0, 64, 240, 240]);
    }

    #[test]
    fn a_plane_grows_to_the_frame_whatever_its_size() {
        let (plane, w, h) = grow(vec![77; 120 * 67], 120, 67, (1920, 1080), 4, 0);
        assert_eq!((w, h, plane.len()), (1920, 1080, 1920 * 1080));
        assert!(plane.iter().all(|v| *v == 77));
        let (_, w, h) = grow(vec![77; 120 * 67], 120, 67, (1920, 1080), 4, 1);
        assert_eq!((w, h), (960, 540));
    }

    #[test]
    fn a_picture_goes_where_the_caller_is_not() {
        let (w, h) = (8, 4);
        let (y, uv) = (vec![200u8; w * h], vec![100u8; w * h / 2]);
        let (py, puv) = (vec![20u8; w * h], vec![180u8; w * h / 2]);
        let mask: Vec<u8> = (0..w * h).map(|i| if i % w < 4 { 255 } else { 0 }).collect();
        let planes = |y, uv| Planes { y, uv, width: w, height: h, y_stride: w, uv_stride: w };
        let out = replace(&planes(&y, &uv), &planes(&py, &puv), &mask);
        assert_eq!(&out.y[..w], [199, 199, 199, 199, 19, 19, 19, 19]);
        assert_eq!(&out.uv[..w], [99, 99, 99, 99, 179, 179, 179, 179]);
    }

    #[test]
    fn the_blur_is_as_deep_as_the_frame_is_large() {
        assert_eq!((levels(1280, 720), levels(640, 480), levels(1920, 1080), levels(640, 360)), (4, 4, 5, 3));
    }

    #[test]
    fn the_caller_is_kept_and_the_room_blurred() {
        let (w, h) = (64, 64);
        let y: Vec<u8> = (0..w * h).map(|i| ((i * 37) % 251) as u8).collect();
        let uv = vec![128u8; w * h / 2];
        let mask: Vec<u8> = (0..w * h).map(|i| if i % w < 32 { 255 } else { 0 }).collect();
        let out = blur(&Planes { y: &y, uv: &uv, width: w, height: h, y_stride: w, uv_stride: w }, &mask);
        assert!(out.is_none(), "a frame this small is shrunk another number of times");
        let (w, h) = (640, 480);
        let y: Vec<u8> = (0..w * h).map(|i| ((i * 37) % 251) as u8).collect();
        let uv = vec![128u8; w * h / 2];
        let mask: Vec<u8> = (0..w * h).map(|i| if i % w < 320 { 255 } else { 0 }).collect();
        let out = blur(&Planes { y: &y, uv: &uv, width: w, height: h, y_stride: w, uv_stride: w }, &mask).expect("a 640x480 frame is blurred");
        let kept = (0..h).flat_map(|row| (0..300).map(move |x| row * w + x)).all(|at| out.y[at].abs_diff(y[at]) <= 1);
        assert!(kept, "the caller's pixels are the frame's");
        let spread_of = |v: &[u8]| v.iter().max().map_or(0, |max| max - v.iter().min().unwrap_or(max));
        let room: Vec<u8> = (0..h).flat_map(|row| (400..w).map(move |x| row * w + x)).map(|at| out.y[at]).collect();
        assert!(spread_of(&room) < 60, "the room is smooth: {}", spread_of(&room));
    }
}
