//! Synthetic pictures for scenes and tests, drawn here as PNG bytes so they
//! go through the same decoder as the service's: a person's portrait (a
//! head and shoulders on a ground of their hue), a landscape for a
//! message's picture, an emoji face; and, as GIF and as a Teams emoticon's
//! strip, animations of them. Nothing here is anyone's picture.

use image::{ImageFormat, Rgba, RgbaImage};
use teams_model::theme::Rgba as Srgb;

/// A `size`-pixel portrait in `seed`'s hue (as its initials disc would be).
pub fn portrait(seed: &str, size: u32) -> Vec<u8> {
    let hue = teams_model::avatar_hue(seed);
    let ground = Srgb::hsla(hue, 0.45, 0.58, 1.0);
    let figure = Srgb::hsla(hue, 0.35, 0.86, 1.0);
    let s = size as f32;
    png(RgbaImage::from_fn(size, size, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
        let head = ((u - 0.5).powi(2) + (v - 0.40).powi(2)).sqrt() < 0.19;
        let shoulders = ((u - 0.5) / 0.36).powi(2) + ((v - 1.04) / 0.34).powi(2) < 1.0;
        // A little light from the top left.
        let shade = 1.0 - 0.18 * (u + v) / 2.0;
        pixel(if head || shoulders { figure } else { scaled(ground, shade) })
    }))
}

/// A `w` by `h` landscape: a sky, a sun and two hills in `seed`'s hue.
pub fn landscape(seed: &str, w: u32, h: u32) -> Vec<u8> {
    let hue = teams_model::avatar_hue(seed);
    let (fw, fh) = (w as f32, h as f32);
    png(RgbaImage::from_fn(w, h, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / fw, (y as f32 + 0.5) / fh);
        let far = 0.62 + 0.08 * (u * 7.0 + hue * 6.0).sin();
        let near = 0.78 + 0.07 * (u * 4.0 + 1.3).cos();
        let sun = ((u - 0.74) * fw / fh).powi(2) + (v - 0.30).powi(2) < 0.012;
        let colour = if v > near {
            Srgb::hsla(hue, 0.40, 0.30, 1.0)
        } else if v > far {
            Srgb::hsla(hue, 0.30, 0.45, 1.0)
        } else if sun {
            Srgb::hsla(0.12, 0.90, 0.75, 1.0)
        } else {
            Srgb::hsla(0.58, 0.55, 0.80 - 0.25 * v, 1.0)
        };
        pixel(colour)
    }))
}

/// A `size`-pixel emoji face on a clear ground.
pub fn emoji(size: u32) -> Vec<u8> {
    emoji_hued(0.13, size)
}

/// [`emoji`] in hue `hue` (0 to 1), so emoji told apart by key draw
/// apart.
pub fn emoji_hued(hue: f32, size: u32) -> Vec<u8> {
    let s = size as f32;
    let face = Srgb::hsla(hue, 0.95, 0.60, 1.0);
    let ink = Srgb::hsla(0.08, 0.60, 0.25, 1.0);
    png(RgbaImage::from_fn(size, size, |x, y| {
        let (u, v) = ((x as f32 + 0.5) / s - 0.5, (y as f32 + 0.5) / s - 0.5);
        let r = (u * u + v * v).sqrt();
        let eye = ((u.abs() - 0.15).powi(2) + (v + 0.10).powi(2)).sqrt() < 0.06;
        let smile = (0.18..0.26).contains(&(u * u + (v - 0.02).powi(2)).sqrt()) && v > 0.08;
        match r {
            r if r >= 0.46 => Rgba([0, 0, 0, 0]),
            _ if eye || smile => pixel(ink),
            _ => pixel(face),
        }
    }))
}

/// A `w` by `h` GIF of `frames` frames, `delay_ms` each, looping: a sun
/// crossing a sky in `seed`'s hue, a step a frame, so each frame differs.
pub fn animated_gif(seed: &str, w: u32, h: u32, frames: u32, delay_ms: u32) -> Vec<u8> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let hue = teams_model::avatar_hue(seed);
    let (fw, fh) = (w as f32, h as f32);
    let mut out = Vec::new();
    let encoded = (|| -> image::ImageResult<()> {
        let mut encoder = GifEncoder::new(&mut out);
        encoder.set_repeat(Repeat::Infinite)?;
        for i in 0..frames {
            let at = (i as f32 + 0.5) / frames as f32;
            let frame = RgbaImage::from_fn(w, h, |x, y| {
                let (u, v) = ((x as f32 + 0.5) / fw, (y as f32 + 0.5) / fh);
                let sun = ((u - at) * fw / fh).powi(2) + (v - 0.45).powi(2) < 0.03;
                pixel(if sun { Srgb::hsla(0.12, 0.90, 0.70, 1.0) } else { Srgb::hsla(hue, 0.45, 0.35 + 0.3 * v, 1.0) })
            });
            encoder.encode_frame(image::Frame::from_parts(frame, 0, 0, image::Delay::from_numer_denom_ms(delay_ms, 1)))?;
        }
        Ok(())
    })();
    if let Err(e) = encoded {
        log::warn!("a synthetic GIF didn't encode: {e}");
    }
    out
}

/// A Teams emoticon's animated strip: `frames` square `size`-pixel faces
/// stacked top to bottom, each a little more turned.
pub fn emoji_strip(size: u32, frames: u32) -> Vec<u8> {
    let s = size as f32;
    let face = Srgb::hsla(0.13, 0.95, 0.60, 1.0);
    let ink = Srgb::hsla(0.08, 0.60, 0.25, 1.0);
    png(RgbaImage::from_fn(size, size * frames, |x, y| {
        let turn = (y / size) as f32 / frames as f32 * 0.2;
        let (u, v) = ((x as f32 + 0.5) / s - 0.5, ((y % size) as f32 + 0.5) / s - 0.5);
        let r = (u * u + v * v).sqrt();
        let eye = ((u.abs() - 0.15 + turn).powi(2) + (v + 0.10).powi(2)).sqrt() < 0.06;
        match r {
            r if r >= 0.46 => Rgba([0, 0, 0, 0]),
            _ if eye => pixel(ink),
            _ => pixel(face),
        }
    }))
}

fn scaled(c: Srgb, k: f32) -> Srgb {
    Srgb { r: c.r * k, g: c.g * k, b: c.b * k, a: c.a }
}

fn pixel(c: Srgb) -> Rgba<u8> {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba([byte(c.r), byte(c.g), byte(c.b), byte(c.a)])
}

/// `image` as PNG bytes (none if it couldn't be encoded, which the
/// decoder then reports).
fn png(image: RgbaImage) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    match image.write_to(&mut out, ImageFormat::Png) {
        Ok(()) => out.into_inner(),
        Err(e) => {
            log::warn!("a synthetic picture didn't encode: {e}");
            Vec::new()
        }
    }
}
