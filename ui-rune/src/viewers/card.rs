//! A shared file's card in a message, as the GPUI app's
//! `render_file_cards` draws one: the file's name and kind (or how its
//! preview stands) beside Save to Downloads; under them, for a text file
//! its first eight lines as code, for a workbook its first sheet's first
//! rows, for a picture the picture in a 360 by 240 box, each in a box of
//! the same size while it loads, so nothing jumps. A file of any other
//! kind has the header alone, narrower. A press opens the file
//! ([`Teams::open_file_card`]).

use rune::{El, SurfaceFit, TextStyle, col, el, icon, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, ListRow, Skeleton};
use teams_core::util::FileCard;

use super::{FilePreview, Previews};
use crate::icons;
use crate::look::Look;
use crate::state::{Pane, Teams};

/// The preview's height (the GPUI app's `TEXT_H`).
pub const PREVIEW_H: f32 = 214.0;
/// A picture's box (the GPUI app's `IMAGE_W` and `IMAGE_H`).
pub const PICTURE_W: f32 = 360.0;
pub const PICTURE_H: f32 = 240.0;
/// The lines a text file's card shows.
const CARD_LINES: usize = 8;

const NOTE: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);

/// What a message's file cards draw from, for its row's memo: the
/// previews' rev when it has files (they change seldom: once as each
/// file comes; a picture's coming is in the row's pictures).
pub fn version(previews: &Previews, files: &[FileCard]) -> u64 {
    if files.is_empty() { 0 } else { previews.rev }
}

/// An attachment's metadata, with a separate download action only once shared.
pub(crate) fn header(file: &FileCard, detail: String, t: &Look) -> ListRow {
    let title = t.name(&file.name);
    ListRow::new(t.shown(&file.name)).description(detail)
        .title_with(move |font, ink| title.font(font).color(ink).truncate().w_full())
        .leading(icon(&icons::FILE, 22.0).color(t.kit.c.icon_accent))
}

pub(crate) fn download(s: &Teams, file: &FileCard, msg: &str, n: usize, t: &Look) -> El {
    let key = format!("file-dl-{msg}-{n}");
    if s.is_downloading(&crate::downloads::shared_key(&file.url)) {
        return crate::chrome::busy_icon(s, t, key, &format!("file-dl-loading-{msg}-{n}"), (28.0, 14.0), "Saving to Downloads", None);
    }
    let saved = file.clone();
    IconButton::new(&icons::DOWNLOAD)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .label("Save to Downloads")
        .help("Save to Downloads")
        .on_press(move |s: &mut Teams| s.download_shared_file(&saved))
        .build(&t.kit)
        .key(key)
}

pub(crate) const CARD_PAD: f32 = 10.0;

/// The header already handles the keyboard. Keep the preview beside the
/// button so its text, selection, scroll arrows and Copy stay independent.
pub(crate) fn preview_button<M>(label: String, open: impl rune::IntoPressHandler<M>, t: &Look) -> El {
    let button = Button::new(label).variant(ButtonVariant::Ghost)
        .label_with(|_, _| el()).on_press(open).build(&t.kit).key("preview-open")
        .pin(Some(0.0), Some(0.0), None, None).w_full().h_full();
    crate::chrome::keeps_focus(button)
}

pub(crate) fn preview_body() -> El {
    col().w_full().px(CARD_PAD).pb(8.0)
}

/// `file`'s card, the `n`th of message `msg`'s files, in `pane`'s
/// transcript, no wider than `room` (a narrow pane's: the GPUI app's
/// `card_room`).
pub fn card(s: &Teams, pane: Pane, file: &FileCard, n: usize, msg: &str, room: f32, t: &Look) -> El {
    let preview = match s.file_preview(file) {
        Some(FilePreview::Unavailable(_)) if t.streamer => Some(FilePreview::Unavailable("Preview unavailable".into())),
        other => other,
    };
    let ext = file.ext.to_uppercase();
    let kind = match &preview {
        Some(FilePreview::Unavailable(why)) => format!("{ext} · {why}"),
        _ if file.ext.is_empty() => "File".to_owned(),
        _ => ext,
    };
    let k = &t.kit;
    let opened = file.clone();
    let open = move |s: &mut Teams, tx: &mut rune::Tx| s.open_file_card(&opened, tx);
    let header = header(file, kind, t).key("file-header")
        .on_press(open.clone()).trailing(download(s, file, msg, n, t)).build(k);
    let picture = super::is_picture(file);
    // What the card's padding and edge leave a picture's box.
    let inner = (400.0f32.min(room) - 2.0 * CARD_PAD - 2.0).max(60.0);
    let shown = preview.map(|preview| match preview {
        // Rune resolves a click on selectable text up its ancestors only.
        // A drag still selects and Copy takes its own press.
        FilePreview::Text { lines, .. } => text_lines(pane, file, &lines, n, t).on_background_press(open.clone()),
        FilePreview::Sheet(book) => super::sheet::card_grid(&book, t),
        FilePreview::Picture(p) => picture_box(inner, t).key(format!("file-picture-{msg}-{n}")).role("image").child(el().w_full().h_full().pixels_fit(p.pixels(), SurfaceFit::Fit)),
        FilePreview::Unavailable(why) => preview_box(picture, inner, t)
            .center().child(text(why).font(NOTE).color(t.tertiary).wrap().px(12.0)),
        FilePreview::Loading => preview_box(picture, inner, t)
            .child(Skeleton::new().build(k).key("preview-loading").label("Loading preview").h_full()),
    });
    col()
        .key(format!("file-{msg}-{n}"))
        .mt(6.0)
        .w(if shown.is_some() { 400.0f32 } else { 300.0 }.min(room))
        .shrink()
        .min_w(0.0)
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_muted)
        .child(header)
        .children(shown.map(|content| {
            let action = preview_button(format!("Open {}", t.shown(&file.name)), open, t);
            preview_body().child(action).child(content)
        }))
}

/// A picture's box, no wider than `room`, in proportion.
fn picture_box(room: f32, t: &Look) -> El {
    let w = PICTURE_W.min(room);
    col().size(w, PICTURE_H * w / PICTURE_W).radius(6.0).clip_rounded(6.0).fill(t.inset)
}

/// A text file's first lines as code, "…" under them when there are more.
fn text_lines(pane: Pane, file: &FileCard, lines: &[String], n: usize, t: &Look) -> El {
    let mut shown = lines.iter().take(CARD_LINES).map(String::as_str).collect::<Vec<_>>().join("\n");
    if lines.len() > CARD_LINES {
        shown.push_str("\n…");
    }
    let language = teams_model::preview::language(&file.ext);
    col().w_full().h(PREVIEW_H).clip_rounded(8.0).child(crate::html_view::code_block(language, &shown, t, format!("f{n}"), Some(crate::scrollbar::Surface::Transcript(pane))))
}

/// Keep the preview's footprint through loading and failure.
fn preview_box(picture: bool, room: f32, t: &Look) -> El {
    if picture { picture_box(room, t) } else { col().w_full().h(PREVIEW_H).radius(6.0).fill(t.inset) }
}
