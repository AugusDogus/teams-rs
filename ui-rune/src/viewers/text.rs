//! A text file over the window, as the GPUI app's `render_text_viewer`:
//! its name (and "first 256 KB" when it was cut), Open in browser,
//! Download and close over a box holding its language, its line count and
//! Copy above its lines, a list built only where it shows, so a file of
//! thousands of lines opens and scrolls at once. The lines are one
//! selection, unwrapped.

use std::borrow::Cow;

use rune::{Cursor, El, GrowthSpec, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use teams_core::util::FileCard;

use super::{TextViewer, open_in_browser};
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::state::Teams;

const LINE_H: f32 = 20.0;
const LINE: TextStyle = TextStyle::new(12.5, 400.0).lh(LINE_H).mono();
const TITLE: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
pub(super) const BUTTON: TextStyle = TextStyle::new(12.5, 400.0).lh(16.0);

/// The viewer, in a window `size` points large.
pub fn view(s: &Teams, v: &TextViewer, size: [f32; 2]) -> El {
    let t = Look::current();
    let count = v.lines.len();
    let copied = v.text.to_string();
    let copy = text("Copy")
        .key("text-viewer-copy")
        .font(SMALL)
        .color(t.tertiary)
        .px(6.0)
        .py(1.0)
        .radius(4.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.copy(copied.clone());
            s.notify("Copied");
        });
    let language = teams_model::preview::language_label(&v.ext);
    let bar = row()
        .w_full()
        .px(10.0)
        .py(4.0)
        .items_center()
        .justify_between()
        .child(text(format!("{language} · {count} lines")).key("text-viewer-count").font(SMALL).color(t.tertiary))
        .child(copy);
    let rows = col()
        .key("text-viewer-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(count, LINE_H, |_: &Teams, i| Cow::Owned(format!("l{i}")), line);
    let list = col().key("text-viewer-lines").w_full().grow(1.0).min_h(0.0).py(6.0).scroll(ScrollSpec { stick_bottom: false }).selection_group(true).child(rows);
    let list = crate::scrollbar::framed(s, crate::scrollbar::Surface::TextViewer, col().w_full().grow(1.0).min_h(0.0), list);
    let body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .radius(8.0)
        .clip_rounded(8.0)
        .border(1.0, t.border)
        .fill(t.canvas)
        .child(bar)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(list);
    let url = v.url.clone();
    let file = FileCard { name: v.title.clone(), ext: v.ext.clone(), url: v.url.clone() };
    let mut title = row().gap(10.0).items_center().min_w(0.0).shrink().child(icon(&icons::FILE, 16.0).color(t.accent)).child(text(&v.title).font(TITLE).color(t.text).truncate().shrink());
    if v.truncated {
        title = title.child(text("first 256 KB").font(SMALL).color(t.tertiary));
    }
    let header = row()
        .w_full()
        .h(48.0)
        .px(16.0)
        .gap(12.0)
        .items_center()
        .justify_between()
        .child(title)
        .child(
            row()
                .gap(6.0)
                .child(button("text-viewer-open", "Open in browser", &icons::VIDEO, &t).on_press_tx(move |_: &mut Teams, tx: &mut Tx| open_in_browser(&url, tx)))
                .child(button("text-viewer-dl", "Download", &icons::DOWNLOAD, &t).on_press(move |s: &mut Teams| s.download_shared_file(&file)))
                .child(close("text-viewer-close", Layer::TextViewer, &t)),
        );
    let panel = col()
        .w(900.0)
        .max_w(size[0] - 48.0)
        .h(700.0)
        .max_h(size[1] - 48.0)
        .radius(12.0)
        .fill(t.raised)
        .border(1.0, t.border_strong)
        .child(header)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(col().w_full().grow(1.0).min_h(0.0).padding(16.0).child(body));
    crate::menu::modal("text-viewer", panel, false)
}

/// Line `i` of the open file.
fn line(s: &Teams, i: usize) -> El {
    let t = Look::current();
    let words = s.ui.layers.text_viewer.as_ref().and_then(|v| v.lines.get(i)).map_or("", String::as_str);
    // An empty line still takes its height, and a selection over it a
    // line of its own.
    let words = if words.is_empty() { " " } else { words };
    row().h(LINE_H).px(12.0).items_center().child(text(words).key("t").font(LINE).color(t.text).selectable(true).selection_color(t.selection))
}

/// A viewer's button: its glyph and word on the item ground.
pub(super) fn button(key: &str, label: &str, glyph: &'static rune::Icon, t: &Look) -> El {
    row()
        .key(key)
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(7.0)
        .fill(t.sidebar_item)
        .hover(t.overlay)
        // Deeper while pressed (the GPUI app dims it to 0.75).
        .press(t.overlay_strong)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 13.0).color(t.secondary))
        .child(text(label).font(BUTTON).color(t.text))
}

/// A viewer's close.
pub(super) fn close(key: &str, layer: Layer, t: &Look) -> El {
    col()
        .key(key)
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::X, 14.0).color(t.secondary))
        .on_press(move |s: &mut Teams| s.close_layer(layer))
}
