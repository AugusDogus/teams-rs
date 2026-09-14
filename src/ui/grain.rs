//! The grain T3 Code lays over its surfaces (and Nimbus after it): a faint
//! monochrome noise, tiled, that keeps large flat areas from reading as
//! dead pixels. Drawn as a texture under a surface's content, never over
//! its text, and never in the way of the pointer.

use std::sync::{Arc, OnceLock};

use gpui::{canvas, px, AnyElement, Bounds, IntoElement, Pixels, RenderImage, Styled};

/// The tile's side in logical pixels, as T3 Code's `--surface-grain-size`
/// (256 px, repeated): its noise is rasterised in CSS pixels, so on a
/// dense display each speck spans the display's pixels per logical one,
/// and so does ours.
const TILE: u32 = 256;
/// How strong the grain is: T3 Code's rect is `opacity="0.035"` over
/// `feTurbulence`, whose alpha channel is itself noise, so a speck's
/// weight is anywhere from nothing up to that, half of it on average.
const OPACITY: f32 = 0.035;

/// One tile of grain, made once: T3 Code's is `feTurbulence` fractal
/// noise (four octaves from a frequency near one per pixel, so every
/// octave lands within a pixel and the specks are pixel-fine), whose
/// colour and alpha are both noise. Fractal noise clusters around mid-grey
/// (its spread is well under half that of white noise), so each speck's
/// grey here is the mean of six draws; its alpha is a draw of its own
/// under the opacity.
fn tile() -> Arc<RenderImage> {
    static TILE_IMAGE: OnceLock<Arc<RenderImage>> = OnceLock::new();
    TILE_IMAGE
        .get_or_init(|| {
            use rand::{Rng as _, SeedableRng as _};
            let mut rng = rand::rngs::StdRng::seed_from_u64(0x67726169);
            let mut pixels = Vec::with_capacity((TILE * TILE * 4) as usize);
            for _ in 0..TILE * TILE {
                // Straight alpha, as gpui takes its image data.
                let grey = ((0..6).map(|_| rng.gen_range(0..=255u32)).sum::<u32>() / 6) as u8;
                let alpha = (rng.gen_range(0.0..=1.0f32) * OPACITY * 255.).round() as u8;
                pixels.extend_from_slice(&[grey, grey, grey, alpha]);
            }
            let image = image::RgbaImage::from_raw(TILE, TILE, pixels).expect("the grain tile has its pixels");
            Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
        })
        .clone()
}

/// The grain over the element's whole box; add it as a child under the
/// content of a surface that paints a flat background. The tile is laid
/// in logical pixels, as T3 Code's is.
pub fn grain() -> AnyElement {
    canvas(
        |_, _, _| (),
        |bounds: Bounds<Pixels>, _, window, _| {
            let image = tile();
            let side = px(TILE as f32);
            let mut y = bounds.origin.y;
            while y < bounds.origin.y + bounds.size.height {
                let mut x = bounds.origin.x;
                while x < bounds.origin.x + bounds.size.width {
                    let tile_bounds = Bounds::new(gpui::point(x, y), gpui::size(side, side));
                    if let Err(e) = window.paint_image(tile_bounds.intersect(&bounds), tile_bounds, gpui::Corners::default(), image.clone(), 0, false) {
                        log::warn!("grain: {e:#}");
                        return;
                    }
                    x += side;
                }
                y += side;
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}
