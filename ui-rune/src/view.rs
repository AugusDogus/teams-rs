//! The window: a title and what the cached sidebar holds, on Waku's dark
//! canvas.

use rune::{Color, Cx, El, TextStyle, col, text};

use crate::{SidebarCount, State, TITLE};

/// Waku's dark palette (sRGB), the GPUI app's default look.
const CANVAS: u32 = 0x1A1A1A;
const TEXT: u32 = 0xE2E2E2;
const SECONDARY: u32 = 0xA3A3A3;

const HEADING: TextStyle = TextStyle::new(20.0, 600.0);
const BODY: TextStyle = TextStyle::new(13.0, 400.0);

pub fn root(s: &State, _: &mut Cx<State>) -> El {
    col().key("root").w_full().h_full().center().gap(8.0).fill(srgb(CANVAS))
        .child(text(TITLE).key("title").font(HEADING).color(srgb(TEXT)))
        .child(text(SidebarCount::summary(s.sidebar.as_ref())).key("sidebar-count").font(BODY).color(srgb(SECONDARY)))
}

/// An sRGB `0xRRGGBB` as rune's linear colour.
fn srgb(rgb: u32) -> Color {
    let channel = |shift: u32| rune::color::srgb_decode(((rgb >> shift) & 0xff) as f32 / 255.0);
    Color { r: channel(16), g: channel(8), b: channel(0), a: 1.0 }
}
