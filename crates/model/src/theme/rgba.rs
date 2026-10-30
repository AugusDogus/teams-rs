//! A colour as the palettes hold it: sRGB channels and straight alpha, each
//! 0 to 1, with no UI framework's type in the way. The GPUI app turns one
//! into its `Hsla` at its edge, the rune app into its linear `Color`.

/// sRGB, straight alpha, every channel 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const WHITE: Rgba = Rgba { r: 1., g: 1., b: 1., a: 1. };
    pub const BLACK: Rgba = Rgba { r: 0., g: 0., b: 0., a: 1. };
    pub const TRANSPARENT: Rgba = Rgba { r: 0., g: 0., b: 0., a: 0. };

    /// `0xRRGGBB`, opaque: each channel its byte over 255, as gpui's `rgb`
    /// makes it.
    pub const fn hex(v: u32) -> Rgba {
        let [_, r, g, b] = v.to_be_bytes();
        Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
    }

    /// `#rrggbb` (the `#` optional, surrounding space allowed), as the
    /// palettes write their colours: the text read as one hex number, so
    /// it reads as GPUI's `hex_color` always did.
    pub fn parse_hex(text: &str) -> Option<Rgba> {
        let v = u32::from_str_radix(text.trim().trim_start_matches('#'), 16).ok()?;
        Some(Rgba::hex(v))
    }

    /// Hue, saturation and lightness (each 0 to 1, clamped) and alpha, in
    /// sRGB by gpui's own conversion, so a colour Waku wrote as HSL comes
    /// out as the GPUI app drew it.
    pub fn hsla(h: f32, s: f32, l: f32, a: f32) -> Rgba {
        let (h, s, l, a) = (h.clamp(0., 1.), s.clamp(0., 1.), l.clamp(0., 1.), a.clamp(0., 1.));
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
        let m = l - c / 2.0;
        let (cm, xm) = (c + m, x + m);
        let (r, g, b) = match (h * 6.0).floor() as i32 {
            0 | 6 => (cm, xm, m),
            1 => (xm, cm, m),
            2 => (m, cm, xm),
            3 => (m, xm, cm),
            4 => (xm, m, cm),
            _ => (cm, m, xm),
        };
        Rgba { r: r.clamp(0., 1.), g: g.clamp(0., 1.), b: b.clamp(0., 1.), a }
    }

    /// This colour with its alpha scaled by `factor` (clamped to 0 to 1).
    pub fn opacity(self, factor: f32) -> Rgba {
        Rgba { a: self.a * factor.clamp(0., 1.), ..self }
    }

    /// This colour at alpha `a`.
    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba { a, ..self }
    }

    /// `top` laid over `base` at `alpha`, flattened (opaque); the colours'
    /// own alphas are not used.
    pub fn mix(base: Rgba, top: Rgba, alpha: f32) -> Rgba {
        Rgba {
            r: base.r + (top.r - base.r) * alpha,
            g: base.g + (top.g - base.g) * alpha,
            b: base.b + (top.b - base.b) * alpha,
            a: 1.0,
        }
    }

    /// `#rrggbbaa`, each channel rounded to its byte.
    pub fn to_hex(self) -> String {
        let byte = |c: f32| (c.clamp(0., 1.) * 255.).round() as u8;
        format!("#{:02x}{:02x}{:02x}{:02x}", byte(self.r), byte(self.g), byte(self.b), byte(self.a))
    }
}
