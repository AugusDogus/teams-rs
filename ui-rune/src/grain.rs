//! The grain T3 Code lays over its surfaces, as the GPUI app draws it
//! (`src/ui/grain.rs`): a faint monochrome noise, one 256-point tile
//! repeated from the surface's corner, under the surface's content and
//! never in the pointer's way. It keeps large flat areas from reading as
//! dead pixels.

use rune::{El, Pixels, el};

/// The tile's side in points (T3 Code's `--surface-grain-size`).
const TILE: u32 = 256;
/// How strong the grain is: a speck's alpha is anywhere from nothing up
/// to this (T3 Code's `opacity="0.035"` over noise whose alpha is noise).
const OPACITY: f32 = 0.035;

thread_local! {
    static TILE_PIXELS: Pixels = tile();
}

/// One tile, made once and the same every time: each speck's grey the
/// mean of six draws (T3 Code's fractal noise clusters around mid-grey),
/// its alpha a draw of its own under the opacity, as the GPUI app's are
/// (from a generator of our own, so the specks fall elsewhere).
fn tile() -> Pixels {
    // SplitMix64, seeded as the GPUI app seeds its own.
    let mut state: u64 = 0x6772_6169;
    let mut next = move || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    let mut rgba = Vec::with_capacity((TILE * TILE * 4) as usize);
    for _ in 0..TILE * TILE {
        let grey = ((0..6).map(|_| next() % 256).sum::<u64>() / 6) as u8;
        let unit = (next() >> 40) as f32 / (1u64 << 24) as f32;
        let alpha = (unit * OPACITY * 255.0).round() as u8;
        rgba.extend_from_slice(&[grey, grey, grey, alpha]);
    }
    let pixels = Pixels::new();
    pixels.set(TILE, TILE, rgba);
    pixels
}

/// The grain over a surface `w` × `h` points: its first child, pinned to
/// its edges and clipped to them.
pub fn layer(w: f32, h: f32) -> El {
    let side = TILE as f32;
    let (columns, rows) = ((w / side).ceil().max(1.0) as usize, (h / side).ceil().max(1.0) as usize);
    TILE_PIXELS.with(|tile| {
        let tiles = (0..rows).flat_map(|r| (0..columns).map(move |c| (c, r))).map(|(c, r)| {
            el().size(side, side).pin(Some(c as f32 * side), Some(r as f32 * side), None, None).pixels(tile)
        });
        el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).clip_rounded(0.0).inert().children(tiles.collect::<Vec<_>>())
    })
}
