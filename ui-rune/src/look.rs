//! Waku's dark palette as the GPUI app draws it (`src/theme.rs`,
//! `Theme::dark`), applied directly until the theme itself is ported, and
//! the type sizes the sidebar and transcript use.

use rune::{Color, TextStyle};

/// The colours a view draws with, from [`Look::current`] as GPUI's are from
/// `Theme::current(cx)`.
pub struct Look {
    /// The chat pane's background.
    pub canvas: Color,
    pub sidebar: Color,
    pub text: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub ghost: Color,
    pub accent: Color,
    /// A sidebar row under the pointer, and the open chat's row.
    pub row_active: Color,
    /// The hairline between the sidebar and the chat, and under the chat's title.
    pub border: Color,
}

impl Look {
    /// The dark Waku look, the GPUI app's default; the only one until the
    /// theme is ported.
    pub fn current() -> Look {
        Look {
            canvas: srgb(0x1A1A1A, 1.0),
            sidebar: srgb(0x181818, 1.0),
            text: srgb(0xE2E2E2, 1.0),
            secondary: srgb(0xA3A3A3, 1.0),
            tertiary: srgb(0x7D7D7D, 1.0),
            ghost: srgb(0x575757, 1.0),
            accent: srgb(0x7F85F5, 1.0),
            row_active: srgb(0xF0F0F0, 0.06),
            border: srgb(0xFFFFFF, 0.06),
        }
    }
}

pub const HEADING: TextStyle = TextStyle::new(15.0, 600.0);
pub const SECTION: TextStyle = TextStyle::new(12.0, 500.0);
pub const ROW_TITLE: TextStyle = TextStyle::new(13.5, 400.0);
pub const ROW_TITLE_UNREAD: TextStyle = TextStyle::new(13.5, 600.0);
pub const ROW_PREVIEW: TextStyle = TextStyle::new(12.5, 400.0);
pub const META: TextStyle = TextStyle::new(11.0, 400.0);
pub const SENDER: TextStyle = TextStyle::new(13.0, 600.0);
pub const BODY: TextStyle = TextStyle::new(14.0, 400.0).lh(20.0);
pub const NOTE: TextStyle = TextStyle::new(13.0, 400.0).lh(19.0);

/// An sRGB `0xRRGGBB` with straight alpha `a`, as rune's linear colour. The
/// window blends in sRGB as GPUI does, so the GPUI app's translucent tokens
/// carry over as they are.
fn srgb(rgb: u32, a: f32) -> Color {
    let channel = |shift: u32| rune::color::srgb_decode(((rgb >> shift) & 0xff) as f32 / 255.0);
    Color { r: channel(16), g: channel(8), b: channel(0), a }
}
