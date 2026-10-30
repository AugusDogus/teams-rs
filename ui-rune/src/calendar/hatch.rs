//! The hatching over the hours outside the working week, as the GPUI app
//! fills them (`gpui::pattern_slash` at the border colour, 55%: lines
//! 1.5 points thick, 7 points apart, rising to the right): one tile of the
//! lines, made once per look at twice the points' resolution, repeated
//! from a stretch's corner and clipped to it, never in the pointer's way.

use std::cell::RefCell;

use rune::{El, Pixels, el};

use crate::look::Look;

/// The tile's side in points: a whole number of the lines' period, so the
/// tiles meet seamlessly.
const TILE: f32 = 112.0;
/// The lines' period and thickness, along a row, in points.
const PERIOD: f32 = 7.0;
const WIDTH: f32 = 1.5;
/// Pixels per point in the tile.
const SCALE: u32 = 2;
/// How strong the lines are over the border colour's own alpha.
const OPACITY: f32 = 0.55;

thread_local! {
    /// The tile, and the look it was made for.
    static TILE_PIXELS: RefCell<Option<(u64, Pixels)>> = const { RefCell::new(None) };
}

/// The tile in `t`'s border colour.
fn tile(t: &Look) -> Pixels {
    TILE_PIXELS.with(|cell| {
        let mut cell = cell.borrow_mut();
        if let Some((rev, pixels)) = cell.as_ref()
            && *rev == t.rev
        {
            return pixels.clone();
        }
        let pixels = make(t);
        *cell = Some((t.rev, pixels.clone()));
        pixels
    })
}

fn make(t: &Look) -> Pixels {
    let c = t.theme.border;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let side = (TILE as u32) * SCALE;
    // Four by four samples a pixel, for the lines' edges.
    const SAMPLES: u32 = 4;
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let mut hits = 0;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / SCALE as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / SCALE as f32;
                    if (u + v).rem_euclid(PERIOD) < WIDTH {
                        hits += 1;
                    }
                }
            }
            let coverage = hits as f32 / (SAMPLES * SAMPLES) as f32;
            rgba.extend_from_slice(&[byte(c.r), byte(c.g), byte(c.b), byte(c.a * OPACITY * coverage)]);
        }
    }
    let pixels = Pixels::new();
    pixels.set(side, side, rgba);
    pixels
}

/// The hatching (keyed `key`) over a stretch `w` × `h` points at
/// `(left, top)` of its parent.
pub fn stretch(t: &Look, key: String, left: f32, top: f32, w: f32, h: f32) -> El {
    let tile = tile(t);
    let (columns, rows) = ((w / TILE).ceil().max(1.0) as usize, (h / TILE).ceil().max(1.0) as usize);
    let tiles: Vec<El> = (0..rows).flat_map(|r| (0..columns).map(move |c| (c, r))).map(|(c, r)| el().size(TILE, TILE).pin(Some(c as f32 * TILE), Some(r as f32 * TILE), None, None).pixels(&tile)).collect();
    el().key(key).pin(Some(left), Some(top), None, None).size(w, h).clip_rounded(0.0).inert().children(tiles)
}
