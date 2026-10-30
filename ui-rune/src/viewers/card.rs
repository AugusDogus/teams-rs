//! A text file's or a workbook's card in a message, as the GPUI app's
//! `render_file_cards` draws one: the file's name and kind (or how its
//! preview stands) over what it shows of the file, its first eight lines as
//! code or its first sheet's first rows, in a box of the same size while it
//! loads, so nothing jumps; the download button beside the name. A press
//! opens the file over the window ([`Teams::open_file_card`]).

use rune::{Cursor, El, TextStyle, col, icon, row, text};
use teams_core::util::FileCard;

use super::{FilePreview, Previews};
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

/// The preview's height (the GPUI app's `TEXT_H`).
pub const PREVIEW_H: f32 = 214.0;
/// The lines a text file's card shows.
const CARD_LINES: usize = 8;

const NAME: TextStyle = TextStyle::new(13.0, 600.0).lh(17.0);
const KIND: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const NOTE: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);

/// What a message's file cards draw from, for its row's memo: the
/// previews' rev when it has files (they change seldom: once as each
/// file comes).
pub fn version(previews: &Previews, files: &[FileCard]) -> u64 {
    if files.is_empty() { 0 } else { previews.rev }
}

/// `file`'s card, the `n`th of message `msg`'s files.
pub fn card(file: &FileCard, n: usize, msg: &str, previews: &Previews, t: &Look) -> El {
    let preview = previews.get(&file.url);
    let ext = file.ext.to_uppercase();
    let kind = match preview {
        Some(FilePreview::Loading) => "Loading preview…".to_owned(),
        Some(FilePreview::Unavailable(why)) => format!("{ext} · {why}"),
        _ if file.ext.is_empty() => "File".to_owned(),
        _ => ext,
    };
    let download = col()
        .key(format!("file-dl-{msg}-{n}"))
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::DOWNLOAD, 14.0).color(t.secondary))
        .on_press(|s: &mut Teams| s.download_file());
    let header = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(icon(&icons::FILE, 22.0).color(t.accent))
        .child(col().grow(1.0).min_w(0.0).shrink().child(text(&file.name).font(NAME).color(t.text).truncate()).child(text(kind).font(KIND).color(t.tertiary).truncate()))
        .child(download);
    let shown = match preview {
        Some(FilePreview::Text { lines, .. }) => text_lines(file, lines, n, t),
        Some(FilePreview::Sheet(book)) => super::sheet::card_grid(book, t),
        Some(FilePreview::Unavailable(why)) => skeleton(why, t),
        _ => skeleton("Loading preview…", t),
    };
    let opened = file.clone();
    col()
        .key(format!("file-{msg}-{n}"))
        .mt(6.0)
        .w(400.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(t.raised)
        .border(1.0, t.border)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(header)
        .child(shown)
        .on_press_tx(move |s: &mut Teams, tx| s.open_file_card(&opened, tx))
}

/// A text file's first lines as code, "…" under them when there are more.
fn text_lines(file: &FileCard, lines: &[String], n: usize, t: &Look) -> El {
    let mut shown = lines.iter().take(CARD_LINES).map(String::as_str).collect::<Vec<_>>().join("\n");
    if lines.len() > CARD_LINES {
        shown.push_str("\n…");
    }
    let language = teams_model::preview::language(&file.ext);
    col().w_full().h(PREVIEW_H).clip_rounded(8.0).child(crate::html_view::code_block(language, &shown, t, format!("f{n}")))
}

/// The preview's box with `label` in it: while it loads, or why it can't
/// show.
fn skeleton(label: &str, t: &Look) -> El {
    col().w_full().h(PREVIEW_H).radius(6.0).fill(t.inset).center().child(text(label).font(NOTE).color(t.tertiary).wrap().px(12.0))
}
