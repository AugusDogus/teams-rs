//! A text file over the window, as the GPUI app's `render_text_viewer`:
//! its name (and "first 256 KB" when it was cut), Open in browser,
//! Download and close over a box holding its language, its line count and
//! Copy above its lines, a list built only where it shows, so a file of
//! thousands of lines opens and scrolls at once. The lines are one
//! selection, unwrapped.

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_core::util::FileCard;

use super::{TextViewer, open_in_browser};
use crate::chrome::Dialog;
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

const LINE_H: f32 = 20.0;
const LINE: TextStyle = TextStyle::new(12.5, 400.0).lh(LINE_H).mono();

/// The viewer, in a window `size` points large, as `chrome::Dialog` draws
/// one: the file's name and Close in its header (the kit's dialog has no
/// header slots, G14, so Open in browser, Download and Copy sit in a row
/// over the lines).
pub fn view(s: &Teams, v: &TextViewer, size: [f32; 2]) -> El {
    let t = Look::current();
    let k = &t.kit;
    let count = v.lines.len();
    let copied = v.text.to_string();
    let copy = Button::new("Copy")
        .icon(k.glyph.copy)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.copy(copied.clone());
            s.notify("Copied");
        })
        .build(k)
        .key("text-viewer-copy");
    let language = teams_model::preview::language_label(&v.ext);
    let bar = row()
        .w_full()
        .h(32.0)
        .px(10.0)
        .items_center()
        .justify_between()
        .child(text(format!("{language} · {count} lines")).key("text-viewer-count").font(k.ty.text_xsmall).color(k.c.text_faint))
        .child(copy);
    let rows = col()
        .key("text-viewer-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(count, LINE_H, |_: &Teams, i| Cow::Owned(format!("l{i}")), line);
    // Middle-click autoscroll, its lines a `text_column` so dragging still selects.
    let rows = crate::autoscroll::text_column(rows);
    let surface = crate::scrollbar::Surface::TextViewer;
    let list = col().key("text-viewer-lines").w_full().grow(1.0).min_h(0.0).py(6.0).scroll(ScrollSpec { stick_bottom: false }).selection_group(true).child(rows);
    let list = crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), crate::autoscroll::on_middle(s, surface, list));
    let body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .radius(k.radius.lg)
        .clip_rounded(k.radius.lg)
        .border(1.0, k.c.border_muted)
        .fill(k.c.bg_base)
        .child(bar)
        .child(el().w_full().h(1.0).fill(k.c.border_muted))
        .child(list);
    let url = v.url.clone();
    let file = FileCard { name: v.title.clone(), ext: v.ext.clone(), url: v.url.clone() };
    let mut actions = row().w_full().gap(6.0).items_center().child(icon(&icons::FILE, 16.0).color(k.c.icon_accent));
    if v.truncated {
        actions = actions.child(text("first 256 KB").font(k.ty.text_xsmall).color(k.c.text_faint));
    }
    let actions = actions
        .child(el().grow(1.0))
        .child(button("Open in browser", &icons::VIDEO).on_press_tx(move |_: &mut Teams, tx: &mut Tx| open_in_browser(&url, tx)).build(k).key("text-viewer-open"))
        .child(button("Download", &icons::DOWNLOAD).on_press(move |s: &mut Teams| s.download_shared_file(&file)).build(k).key("text-viewer-dl"));
    let (w, h) = (900.0f32.min(size[0] - 48.0), 700.0f32.min(size[1] - 48.0));
    let content = col().key("text-viewer").w_full().h(h - DIALOG_HEADER).px(16.0).pb(16.0).gap(12.0).child(actions).child(body);
    Dialog::new("text-viewer", v.title.clone(), Teams::dismiss_top_layer).width(w).child(content).build(&t)
}

/// What `chrome::Dialog`'s header takes over its body (16 points round
/// a title row as tall as its Close button).
pub(super) const DIALOG_HEADER: f32 = 16.0 + 18.0 + 16.0;

/// Line `i` of the open file.
fn line(s: &Teams, i: usize) -> El {
    let t = Look::current();
    let words = s.ui.layers.text_viewer.as_ref().and_then(|v| v.lines.get(i)).map_or("", String::as_str);
    // An empty line still takes its height, and a selection over it a
    // line of its own.
    let words = if words.is_empty() { " " } else { words };
    row().h(LINE_H).px(12.0).items_center().child(text(words).key("t").font(LINE).color(t.text).selectable(true).selection_color(t.selection))
}

/// A viewer's button: a kit button with its glyph and word.
pub(super) fn button(label: &str, glyph: &'static rune::Icon) -> Button {
    Button::new(label).icon(glyph).variant(ButtonVariant::Neutral).control_size(ControlSize::Regular)
}
