//! Streamer mode: people's names are drawn as an unreadable smudge so a
//! screen recording doesn't leak who you talk to. GPUI has no blur filter,
//! and painting the text several times over is too much work per frame, so
//! the smudge is built from the *shape* of the text instead: one soft,
//! translucent block per glyph, sized from the glyph's advance and a
//! deterministic per-glyph height, so it keeps the rhythm of a word without
//! any letter being drawn. Cost per name: one cached line shaping, then two
//! GPU quads (shadow + fill) per glyph.

use gpui::prelude::*;
use gpui::{
    canvas, div, fill, point, px, size, AnyElement, Bounds, BoxShadow, Corners, Pixels,
    SharedString, TextRun,
};

/// Alpha of the block behind each glyph, and of its soft halo.
const FILL_ALPHA: f32 = 0.16;
const HALO_ALPHA: f32 = 0.32;
const HALO_BLUR: f32 = 2.5;

/// `text` drawn as a smudge. Inherits the surrounding text style; takes the
/// same width as the plain text would, so layout doesn't shift when the mode
/// is toggled.
pub fn redacted(text: impl Into<SharedString>) -> AnyElement {
    let text: SharedString = text.into();
    let shaped_text = text.clone();
    div()
        .relative()
        .whitespace_nowrap()
        // Invisible copy in normal flow, to reserve the text's size.
        .child(div().opacity(0.).child(text))
        .child(
            canvas(
                move |_bounds, window, _cx| {
                    let style = window.text_style();
                    let font_size = style.font_size.to_pixels(window.rem_size());
                    let run = TextRun {
                        len: shaped_text.len(),
                        font: style.font(),
                        color: style.color,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line = window.text_system().shape_line(shaped_text, font_size, &[run], None);
                    (line, window.line_height(), style.color)
                },
                |bounds, (line, line_height, color), window, _cx| {
                    let font_size = line.font_size;
                    let padding_top = (line_height - line.ascent - line.descent) / 2.;
                    let baseline = bounds.origin.y + padding_top + line.ascent;
                    let bytes = line.text.as_bytes();
                    let glyphs: Vec<(Pixels, bool)> = line
                        .runs
                        .iter()
                        .flat_map(|r| {
                            r.glyphs.iter().map(|g| {
                                let space = bytes.get(g.index).is_some_and(|b| b.is_ascii_whitespace());
                                (g.position.x, space)
                            })
                        })
                        .collect();
                    for (i, &(x, space)) in glyphs.iter().enumerate() {
                        let next = glyphs.get(i + 1).map(|g| g.0).unwrap_or(line.width);
                        let advance = next - x;
                        // Word gaps stay gaps.
                        if space || advance <= px(0.5) {
                            continue;
                        }
                        let (top, bottom) = glyph_extent(i, font_size);
                        let block = Bounds::new(
                            point(bounds.origin.x + x, baseline - top),
                            size(advance, top + bottom),
                        );
                        let radii = Corners::all(px(1.5));
                        window.paint_drop_shadows(
                            block,
                            radii,
                            &[BoxShadow {
                                color: color.opacity(HALO_ALPHA),
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(HALO_BLUR),
                                spread_radius: px(0.),
                                inset: false,
                            }],
                        );
                        window.paint_quad(fill(block, color.opacity(FILL_ALPHA)).corner_radii(radii));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

/// (above baseline, below baseline) extent of the block for glyph `i`:
/// most sit at x-height, some reach ascender height, a few dip below the
/// baseline, in a fixed pattern so a name always smudges the same way.
fn glyph_extent(i: usize, font_size: Pixels) -> (Pixels, Pixels) {
    let h = |f: f32| font_size * f;
    match (i * 7 + 3) % 11 {
        0 | 4 => (h(0.72), h(0.02)),
        7 => (h(0.52), h(0.2)),
        _ => (h(0.52), h(0.02)),
    }
}

