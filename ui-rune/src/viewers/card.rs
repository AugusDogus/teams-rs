//! A shared file's card in a message, as the GPUI app's
//! `render_file_cards` draws one: the file's name and kind (or how its
//! preview stands) beside Save to Downloads; under them, for a text file
//! its first eight lines as code, for a workbook its first sheet's first
//! rows, for a picture the picture in a 360 by 240 box, each in a box of
//! the same size while it loads, so nothing jumps. A file of any other
//! kind has the header alone, narrower. A press opens the file
//! ([`Teams::open_file_card`]).

use rune::{El, SurfaceFit, TextStyle, col, el, icon, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};
use teams_core::util::FileCard;

use super::{FilePreview, Previews};
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

/// The preview's height (the GPUI app's `TEXT_H`).
pub const PREVIEW_H: f32 = 214.0;
/// A picture's box (the GPUI app's `IMAGE_W` and `IMAGE_H`).
pub const PICTURE_W: f32 = 360.0;
pub const PICTURE_H: f32 = 240.0;
/// The lines a text file's card shows.
const CARD_LINES: usize = 8;

const NAME: TextStyle = TextStyle::new(13.0, 600.0).lh(17.0);
const KIND: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const NOTE: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);

/// What a message's file cards draw from, for its row's memo: the
/// previews' rev when it has files (they change seldom: once as each
/// file comes; a picture's coming is in the row's pictures).
pub fn version(previews: &Previews, files: &[FileCard]) -> u64 {
    if files.is_empty() { 0 } else { previews.rev }
}

/// `file`'s card, the `n`th of message `msg`'s files.
pub fn card(s: &Teams, file: &FileCard, n: usize, msg: &str, t: &Look) -> El {
    let preview = s.file_preview(file);
    let ext = file.ext.to_uppercase();
    let kind = match &preview {
        Some(FilePreview::Loading) => "Loading preview…".to_owned(),
        Some(FilePreview::Unavailable(why)) => format!("{ext} · {why}"),
        _ if file.ext.is_empty() => "File".to_owned(),
        _ => ext,
    };
    let saved = file.clone();
    let k = &t.kit;
    let download = IconButton::new(&icons::DOWNLOAD)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Large)
        .label("Save to Downloads")
        .help("Save to Downloads")
        .on_press(move |s: &mut Teams| s.download_shared_file(&saved))
        .build(k)
        .key(format!("file-dl-{msg}-{n}"));
    let header = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(icon(&icons::FILE, 22.0).color(k.c.icon_accent))
        .child(col().grow(1.0).min_w(0.0).shrink().child(text(&file.name).font(k.ty.ui_medium).color(k.c.text_base).truncate()).child(text(kind).font(k.ty.small).color(k.c.text_faint).truncate()))
        .child(download);
    let picture = super::is_picture(file);
    let shown = preview.map(|preview| match preview {
        FilePreview::Text { lines, .. } => text_lines(file, &lines, n, t),
        FilePreview::Sheet(book) => super::sheet::card_grid(&book, t),
        FilePreview::Picture(p) => picture_box(t).key(format!("file-picture-{msg}-{n}")).role("image").child(el().w_full().h_full().pixels_fit(p.pixels(), SurfaceFit::Fit)),
        FilePreview::Unavailable(why) => skeleton(&why, picture, t),
        FilePreview::Loading => skeleton("Loading preview…", picture, t),
    });
    let opened = file.clone();
    // A card on the Kit's first layer, lit under the pointer and while
    // pressed as the kit's rows are.
    k.interactive(
        col()
            .key(format!("file-{msg}-{n}"))
            .mt(6.0)
            .w(if shown.is_some() { 400.0 } else { 300.0 })
            .shrink()
            .min_w(0.0)
            .gap(8.0)
            .px(10.0)
            .py(8.0)
            .radius(k.radius.lg)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_muted),
    )
    .child(header)
    .children(shown)
    .on_press_tx(move |s: &mut Teams, tx| s.open_file_card(&opened, tx))
}

/// A file of a message on its way, the `n`th of its files (the GPUI
/// app's pending card): its name over how its upload stands, "Uploading…
/// N%" over a bar in the accent while it goes up (`progress`, 0 to 1),
/// "Uploaded, sharing…" once it is up and its link is being made, plain
/// "Uploading…" before its upload counts. Nothing to press or save yet.
pub fn uploading(file: &FileCard, progress: Option<f32>, n: usize, msg: &str, t: &Look) -> El {
    let label = match progress {
        Some(f) if f >= 1.0 => "Uploaded, sharing…".to_owned(),
        Some(f) => format!("Uploading… {}%", (f * 100.0) as u32),
        None => "Uploading…".to_owned(),
    };
    let header = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(icon(&icons::FILE, 22.0).color(t.accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .child(text(&file.name).font(NAME).color(t.text).truncate())
                .child(text(label).key(format!("upload-{msg}-{n}")).font(KIND).color(t.tertiary).truncate()),
        );
    let bar = progress.map(|f| {
        let fill = el().key(format!("upload-bar-{msg}-{n}")).h_full().w_frac(f).radius(2.0).fill(t.accent);
        row().w_full().h(4.0).radius(2.0).fill(t.overlay).child(fill)
    });
    col()
        .key(format!("file-{msg}-{n}"))
        .mt(6.0)
        .w(300.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(t.raised)
        .border(1.0, t.border)
        .child(header)
        .children(bar)
}

/// A picture's box.
fn picture_box(t: &Look) -> El {
    col().size(PICTURE_W, PICTURE_H).radius(6.0).clip_rounded(6.0).fill(t.inset)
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

/// The preview's box (a `picture`'s, or a text file's and a workbook's)
/// with `label` in it: while it loads, or why it can't show.
fn skeleton(label: &str, picture: bool, t: &Look) -> El {
    let boxed = if picture { picture_box(t) } else { col().w_full().h(PREVIEW_H).radius(6.0).fill(t.inset) };
    boxed.center().child(text(label).font(NOTE).color(t.tertiary).wrap().px(12.0))
}
