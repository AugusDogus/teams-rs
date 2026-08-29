//! Streamer mode: people's names are drawn as an unreadable smudge so a
//! screen recording doesn't leak who you talk to. GPUI has no blur filter,
//! so the "blur" is the same text stacked a few times at small offsets and
//! low opacity, which reads as a soft smear at any zoom.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, SharedString};

/// Offsets (px) of the stacked copies: a grid wide enough sideways that no
/// glyph outline survives, and short enough vertically that it still reads
/// as a line of text.
const DX: [f32; 7] = [-4.2, -2.8, -1.4, 0., 1.4, 2.8, 4.2];
const DY: [f32; 3] = [-1.6, 0., 1.6];
const COPY_OPACITY: f32 = 0.085;

/// `text` drawn as a smudge. Inherits the surrounding text style; takes the
/// same width as the plain text would, so layout doesn't shift when the mode
/// is toggled.
pub fn redacted(text: impl Into<SharedString>) -> AnyElement {
    let text: SharedString = text.into();
    let mut el = div()
        .relative()
        .whitespace_nowrap()
        // Invisible copy in normal flow, to reserve the text's size.
        .child(div().opacity(0.).child(text.clone()));
    for dy in DY {
        for dx in DX {
            el = el.child(div().absolute().left(px(dx)).top(px(dy)).opacity(COPY_OPACITY).child(text.clone()));
        }
    }
    el.into_any_element()
}
