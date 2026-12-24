//! A message's body as the GPUI app lays it out: its text in the pieces
//! `split_code_blocks` gives, each picture where the text has it (a box of
//! its size until it loads, then the picture, pressed to open it in the
//! lightbox), and what each piece copies as within a selection spanning
//! messages.

use rune::{Color, Cursor, El, SurfaceFit, TextStyle, col, icon, text};
use teams_core::util::{BodySegment, html_to_markdown, split_code_blocks};
use teams_model::copy::image_placeholder;
use teams_model::html::{split_forward, split_pictures};
use teams_model::{MessageVm, MsgImage};

use crate::html_view::{self, Art, Ctx};
use crate::look::Look;
use crate::media::{Media, Pic};
use crate::scrollbar::Surface;
use crate::state::{Pane, Teams};

/// A picture's label, and a code block's header.
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);

/// One piece of a body, numbered from 0 in this order everywhere (the
/// keys of its texts, and what a copy reads).
pub enum Segment {
    Html(String),
    Code { language: Option<String>, code: String },
    /// The message's picture of this index.
    Picture(usize),
}

/// A body in the pieces it is drawn in (cut where its pictures are, then
/// at its code blocks), in order, each with whether it is
/// of what a forward carries (drawn in the forward's box, under who it is
/// from) and not of the message sent with it (the GPUI app's
/// `body_pieces`). `forwarded` is whether the message is a forward: only
/// then is its Forward quote set apart.
pub fn pieces(html: &str, forwarded: bool) -> Vec<(Segment, bool)> {
    let parts = match split_forward(html).filter(|_| forwarded) {
        Some((before, quoted, after)) => vec![(before, false), (quoted, true), (after, false)],
        None => vec![(html, false)],
    };
    let single = parts.len() == 1;
    let mut out = Vec::new();
    let mut picture = 0;
    // (A forward's empty parts, no message with it or nothing after it,
    // draw nothing.)
    for (part, quoted) in parts.into_iter().filter(|(part, _)| single || !part.is_empty()) {
        for (i, piece) in split_pictures(part).iter().enumerate() {
            if i > 0 {
                out.push((Segment::Picture(picture), quoted));
                picture += 1;
            }
            out.extend(split_code_blocks(piece).into_iter().map(|s| match s {
                BodySegment::Html(h) => (Segment::Html(h), quoted),
                BodySegment::Code { language, code } => (Segment::Code { language, code }, quoted),
            }));
        }
    }
    out
}

/// The pieces of `m`'s body, as it is drawn.
fn pieces_of(m: &MessageVm) -> Vec<(Segment, bool)> {
    pieces(&m.html, m.forwarded.is_some())
}

/// Whether what `m` forwards is drawn in a box of its own, headed by who
/// it is from; else that line heads the message (the GPUI app's
/// `forward_boxed`).
pub fn forward_boxed(m: &MessageVm) -> bool {
    m.forwarded.is_some() && m.recording.is_none() && split_forward(&m.html).is_some()
}

/// What a boxed forward brings with it: the line over it, and its files'
/// cards, which go in its box under its words.
pub struct Forward {
    pub head: El,
    pub files: Vec<El>,
}

/// How a body is set where it is drawn: whose mentions are boxed, how
/// wide a picture may be, and whether it is a channel's post.
#[derive(Clone, Copy)]
pub struct Shape<'a> {
    /// Names to mask in ordinary message text while streaming.
    pub known: &'a [String],
    /// Our name: a mention of it is boxed (none where it isn't known).
    pub me: &'a str,
    /// The widest a picture is drawn.
    pub picture_w: f32,
    /// Selected picture labels.
    pub lit: &'a [String],
    /// A channel's post: its own heading line is its title
    /// (`address::post_title`).
    pub post: bool,
}

impl Default for Shape<'_> {
    fn default() -> Self {
        Shape { lit: &[], me: "", known: &[], picture_w: PICTURE_W, post: false }
    }
}

/// A message's text and pictures: each piece under the one before (6 pt
/// apart), its texts keyed `b<n>.<k>` (a code block's `b<n>.0`), its
/// pictures' labels `i<k>`. Pictures the text has no place for follow it.
/// An image-only message has no text: its pictures are drawn bare, by the
/// row. Emoji in the text are their pictures from `art`, once come.
pub fn body(pane: Pane, m: &MessageVm, art: Art, look: &Look, color: Color, lit: &[String]) -> El {
    body_shaped(pane, m, art, look, color, Shape { lit, ..Shape::default() }, None)
}

/// [`body`] as `shape` sets it. A long bare address in the text is drawn
/// short (`address::shortened_links`), the whole of it in its link. What
/// a `forward` carries is boxed under who it is from, as the official
/// client has it, below the message sent with it.
pub fn body_shaped(pane: Pane, m: &MessageVm, art: Art, look: &Look, color: Color, shape: Shape, forward: Option<Forward>) -> El {
    let lit = shape.lit;
    let media = art.media;
    let mut c = col().gap(6.0);
    let mut placed = vec![false; m.images.len()];
    let (mut head, files) = match forward {
        Some(f) => (Some(f.head), f.files),
        None => (None, Vec::new()),
    };
    let boxed = head.is_some();
    // The forward's box while its pieces are being gathered.
    let mut forward_box: Option<El> = None;
    // (In its box a picture has the box's padding and rule less.)
    let picture_in = |quoted: bool| if quoted { (shape.picture_w - super::parts::FORWARD_BOX_INSET).max(120.0) } else { shape.picture_w };
    for (n, (segment, quoted)) in pieces_of(m).into_iter().enumerate() {
        let quoted = quoted && boxed;
        let piece = match segment {
            Segment::Html(h) => {
                let h = super::address::shortened_links(&h).0;
                let h = if shape.post { super::address::post_title(&h) } else { h };
                let h = if look.streamer { crate::streamer::masked_prose(&h, shape.known) } else { h };
                html_view::piece(&h, &mut Ctx::new(look, color, format!("b{n}")).message().me(shape.me).menu_of(pane, &m.id).emoji_art(art).within(Surface::Transcript(pane)))
            }
            Segment::Code { language, code } => Ctx::new(look, color, format!("b{n}")).message().within(Surface::Transcript(pane)).code_block(language.as_deref(), &code),
            Segment::Picture(k) => match m.images.get(k) {
                Some(im) => {
                    placed[k] = true;
                    picture(im, k, m.images.len(), media, look, lit, picture_in(quoted))
                }
                None => continue,
            },
        };
        if quoted {
            let boxed = forward_box.take().unwrap_or_else(|| super::parts::forward_box(look).children(head.take()));
            forward_box = Some(boxed.child(piece));
        } else {
            c = c.children(forward_box.take()).child(piece);
        }
    }
    // What was forwarded brings its files: their cards go in its box,
    // under its words (a file forwarded with no words: the box is its
    // alone).
    let forward_box = match forward_box {
        Some(boxed) => Some(boxed.children(files)),
        None if !files.is_empty() => Some(super::parts::forward_box(look).children(head.take()).children(files)),
        None => None,
    };
    c = c.children(forward_box);
    for (k, im) in m.images.iter().enumerate().filter(|(k, _)| !placed[*k]) {
        c = c.child(col().pt(6.0).child(picture(im, k, m.images.len(), media, look, lit, shape.picture_w)));
    }
    c
}

/// The pictures of an image-only message, bare, each at most `max_w`
/// wide.
pub fn bare_pictures(m: &MessageVm, media: &Media, look: &Look, lit: &[String], max_w: f32) -> El {
    let mut c = col().gap(6.0);
    for (k, im) in m.images.iter().enumerate() {
        c = c.child(col().pt(6.0).child(picture(im, k, m.images.len(), media, look, lit, max_w)));
    }
    c
}

/// Whether a message is pictures alone: no text, no quote, no recording.
/// (A forwarded picture is drawn in the forward's box.)
pub fn image_only(m: &MessageVm) -> bool {
    !forward_boxed(m)
        && m.only_emoji.is_empty()
        && m.reply.is_none()
        && m.recording.is_none()
        && !m.images.is_empty()
        && !m.html.contains("<img")
        && teams_core::util::html_to_text(&m.html).trim().is_empty()
}

/// The widest a picture is drawn (the GPUI app's reading width), and the
/// tallest.
pub const PICTURE_W: f32 = 560.0;
const PICTURE_H: f32 = 420.0;

/// A picture: its declared size (its own for a screenshot or a picture
/// with no size in the markup) fitted into `max_w` by 420, or `max_w` by
/// 240 when neither is known. Until then the box is blank; what
/// the picture copies as is in it unseen, for a selection, before and
/// after. Once it is there a hairline runs round it, so a dark picture
/// doesn't run into a dark page. A message's own picture opens in the
/// lightbox when pressed (a mark in its corner says so while the pointer
/// is on it), and its menu (Copy image) on a right click; one hosted
/// elsewhere plays once its frames are in when it is a GIF, or says so
/// when it couldn't be had. While a selection reaches it (`lit` holds its
/// label's key) it is lit whole, as the GPUI app's stand-in is.
fn picture(im: &MsgImage, k: usize, count: usize, media: &Media, look: &Look, lit: &[String], max_w: f32) -> El {
    let pic = Pic::of_image(im);
    let loaded = pic.as_ref().and_then(|p| media.picture(p));
    let fit = |(w, h): (f32, f32)| {
        let scale = (max_w / w).min(PICTURE_H / h).min(1.0);
        (w * scale, h * scale)
    };
    let declared = im.w.zip(im.h).filter(|(w, h)| *w > 0.0 && *h > 0.0);
    let own = loaded.as_ref().map(|p| p.size()).filter(|(w, h)| *w > 0.0 && *h > 0.0);
    let ground = loaded.as_ref().and_then(|p| p.page_ground);
    let (w, h) = own.filter(|_| ground.is_some()).or(declared).or(own).map(fit).unwrap_or((max_w, 240.0));
    let key = format!("i{k}");
    let on = lit.contains(&key);
    let label = text(image_placeholder(k, count)).key(key).font(SMALL).selectable(true).selection_color(super::stand_in::band(on, look));
    let frame = col().key(format!("pic{k}")).w(w).h(h).mt(4.0).radius(8.0).fill(look.sidebar_item).center();
    // A few rows of a table need a little space against the frame.
    let frame = match ground {
        Some([r, g, b]) if h < 110.0 => frame.h(h + 14.0).fill(Color::srgb_u8(r, g, b)),
        _ => frame,
    };
    let edged = |frame: El| frame.clip_rounded(8.0).border(1.0, look.border_strong);
    let frames = pic.as_ref().and_then(|p| media.animation(p));
    let piece = match (loaded, pic) {
        (Some(picture), pic) => {
            let pixels = frames.unwrap_or_else(|| picture.pixels().clone());
            let shown = edged(frame).role("image").pixels_fit(&pixels, SurfaceFit::Fit).child(label.color(Color::TRANSPARENT));
            match pic {
                Some(Pic::Message(oid)) => {
                    let menu = oid.clone();
                    // One size and place on every picture; a thin one has
                    // it centred on its height. Under the pointer only.
                    let opens = col()
                        .key(format!("pic-open{k}"))
                        .pin(None, Some(((h - 22.0) / 2.0).clamp(2.0, 6.0)), Some(6.0), None)
                        .size(22.0, 22.0)
                        .radius(6.0)
                        .fill(Color::BLACK.alpha(0.7))
                        .center()
                        .group_opacity(0.0, 1.0)
                        .child(icon(&crate::icons::MAXIMIZE_2, 12.0).color(Color::WHITE));
                    // Preserve the image and its selectable placeholder inside the action.
                    col().key(format!("picture-action-{k}")).mt(4.0)
                        .child(shown.mt(0.0).hover_group().child(opens))
                        .role("button").label(format!("Open image {} of {count}", k + 1))
                        .description("Use Shift+F10 for Copy image")
                        .focusable(true).keyboard_focus_only().press_on_return()
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut Teams| s.open_lightbox(&oid))
                        .on_secondary_press(move |s: &mut Teams, p: rune::PointerPress, _| s.open_image_menu(&menu, (p.x, p.y)))
                }
                _ => shown,
            }
        }
        (None, Some(pic @ Pic::Remote(_))) if media.missing(&pic) => edged(frame)
            .gap(6.0)
            .child(icon(&crate::icons::IMAGE, 20.0).color(look.tertiary))
            .child(text("Couldn't load this GIF").font(SMALL).color(look.tertiary))
            .child(label.color(Color::TRANSPARENT).pin(Some(0.0), Some(0.0), None, None)),
        // One from the web keeps its hairline while it loads, as the GPUI
        // app's box does.
        (None, Some(Pic::Remote(_))) => edged(frame).child(label.color(Color::TRANSPARENT)),
        // A blank box until it comes, as the GPUI app's; the label is
        // there, unseen, for a selection.
        (None, _) => frame.child(label.color(Color::TRANSPARENT)),
    };
    super::stand_in::lit(piece, on, look)
}

/// What piece `n` of `m` copies as within a selection spanning messages:
/// its markdown (a code block fenced), the message's `lead` (its
/// forwarded-from line) ahead of the first.
pub fn spanning(m: &MessageVm, n: usize, lead: &str) -> Option<String> {
    let lead = if n == 0 { lead } else { "" };
    match pieces_of(m).into_iter().nth(n).map(|(segment, _)| segment)? {
        Segment::Html(h) => Some(format!("{lead}{}", html_to_markdown(&h))),
        Segment::Code { language, code } => {
            let fence_lang = language.map(|l| l.to_ascii_lowercase()).filter(|l| !matches!(l.as_str(), "plaintext" | "plain" | "text" | "txt")).unwrap_or_default();
            let longest_run = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let fence = "`".repeat(longest_run.max(2) + 1);
            Some(format!("{lead}{fence}{fence_lang}\n{code}\n{fence}"))
        }
        Segment::Picture(_) => None,
    }
}
