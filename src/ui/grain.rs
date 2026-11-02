//! The grain T3 Code lays over its surfaces (and Nimbus after it): a faint
//! monochrome noise, tiled, that keeps large flat areas from reading as
//! dead pixels. Drawn as a texture under a surface's content, never over
//! its text, and never in the way of the pointer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{canvas, px, AnyElement, Bounds, IntoElement, Pixels, RenderImage, Styled};

/// The tile's side in logical pixels, as T3 Code's `--surface-grain-size`
/// (256 px, repeated).
const TILE: u32 = 256;
/// How strong the grain is: T3 Code's rect is `opacity="0.035"` over
/// `feTurbulence`, whose alpha channel is itself noise, so a speck's
/// weight is anywhere from nothing up to that, half of it on average.
const OPACITY: f32 = 0.035;

/// A tile's pixels for a display of `scale` device pixels per logical one,
/// and its side in device pixels. T3 Code's (and Nimbus's) grain is
/// `feTurbulence` fractal noise in an SVG, which the browser rasterises
/// at the display's resolution, so its specks are a device pixel fine; so
/// are these, one texel per device pixel. (A logical-pixel tile stretched
/// over a dense display is filtered on the way: each speck blurs into its
/// neighbours, and every tile edge blends in what lies beyond it, a seam
/// across the surface every tile.) Its colour and alpha are both noise.
/// Fractal noise clusters around mid-grey (its spread is well under half
/// that of white noise), so each speck's grey is the mean of six draws;
/// its alpha is a draw of its own under the opacity.
fn tile_pixels(scale: f32) -> (Vec<u8>, u32) {
    use rand::{Rng as _, SeedableRng as _};
    let side = device_side(scale);
    let mut rng = rand::rngs::StdRng::seed_from_u64(0x67726169);
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for _ in 0..side * side {
        // Straight alpha, as gpui takes its image data.
        let grey = ((0..6).map(|_| rng.gen_range(0..=255u32)).sum::<u32>() / 6) as u8;
        let alpha = (rng.gen_range(0.0..=1.0f32) * OPACITY * 255.).round() as u8;
        pixels.extend_from_slice(&[grey, grey, grey, alpha]);
    }
    (pixels, side)
}

/// The tile's side in device pixels at `scale`.
fn device_side(scale: f32) -> u32 {
    (TILE as f32 * scale).round().max(1.) as u32
}

/// The tile for `scale`, made once per tile size, and its side in device
/// pixels.
fn tile(scale: f32) -> Option<(Arc<RenderImage>, u32)> {
    static TILES: OnceLock<Mutex<HashMap<u32, Arc<RenderImage>>>> = OnceLock::new();
    let mut tiles = TILES.get_or_init(Default::default).lock().ok()?;
    if let Some(image) = tiles.get(&device_side(scale)) {
        return Some((image.clone(), device_side(scale)));
    }
    let (pixels, side) = tile_pixels(scale);
    let image = Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(side, side, pixels)?)]));
    tiles.insert(side, image.clone());
    Some((image, side))
}

/// The grain over the element's whole box; add it as a child under the
/// content of a surface that paints a flat background. Tiles start on
/// whole device pixels, so each texel lands on one.
pub fn grain() -> AnyElement {
    canvas(
        |_, _, _| (),
        |bounds: Bounds<Pixels>, _, window, _| {
            let scale = window.scale_factor();
            let Some((image, side)) = tile(scale) else {
                log::warn!("grain: no tile for scale {scale}");
                return;
            };
            let device = |p: Pixels| f32::from(p) * scale;
            let logical = |d: f32| px(d / scale);
            let (left, top) = (device(bounds.origin.x).floor(), device(bounds.origin.y).floor());
            let (right, bottom) = (device(bounds.origin.x + bounds.size.width), device(bounds.origin.y + bounds.size.height));
            let step = side as f32;
            let mut y = top;
            while y < bottom {
                let mut x = left;
                while x < right {
                    let tile_bounds = Bounds::new(gpui::point(logical(x), logical(y)), gpui::size(logical(step), logical(step)));
                    if let Err(e) = window.paint_image(tile_bounds.intersect(&bounds), tile_bounds, gpui::Corners::default(), image.clone(), 0, false) {
                        log::warn!("grain: {e:#}");
                        return;
                    }
                    x += step;
                }
                y += step;
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tile_has_a_texel_for_every_device_pixel_it_covers() {
        for (scale, side) in [(1., TILE), (2., TILE * 2), (1.5, 384)] {
            let (pixels, got) = tile_pixels(scale);
            assert_eq!(got, side, "scale {scale}");
            assert_eq!(pixels.len(), (side * side * 4) as usize, "scale {scale}");
        }
    }

    #[test]
    fn a_dense_display_gets_specks_a_device_pixel_fine() {
        // As a browser rasterises T3 Code's and Nimbus's SVG noise: per
        // device pixel, not one logical speck stretched over four.
        let (pixels, side) = tile_pixels(2.);
        let differing = (0..side / 2)
            .filter(|&x| {
                let i = ((2 * x) * 4) as usize;
                pixels[i..i + 4] != pixels[i + 4..i + 8]
            })
            .count();
        assert!(differing > side as usize / 4, "only {differing} of {} neighbouring pairs differ", side / 2);
    }

    #[test]
    fn the_grain_stays_faint() {
        let (pixels, _) = tile_pixels(2.);
        let max = (OPACITY * 255.).round() as u8;
        assert!(pixels.chunks_exact(4).all(|p| p[3] <= max));
    }
}
