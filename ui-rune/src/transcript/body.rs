//! A message's body as the GPUI app lays it out: its text in the pieces
//! `split_code_blocks` gives, each picture where the text has it (a sized
//! placeholder until pictures load), and what each piece copies as within
//! a selection spanning messages.

use rune::{Color, El, TextStyle, col, text};
use teams_core::util::{BodySegment, html_to_markdown, split_code_blocks};
use teams_model::copy::image_placeholder;
use teams_model::html::split_pictures;
use teams_model::{MessageVm, MsgImage};

use crate::html_view::{self, Ctx};
use crate::look::Look;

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

/// `html` cut where its pictures are, then at its code blocks.
pub fn segments(html: &str) -> Vec<Segment> {
    let mut out = Vec::new();
    for (i, piece) in split_pictures(html).iter().enumerate() {
        if i > 0 {
            out.push(Segment::Picture(i - 1));
        }
        out.extend(split_code_blocks(piece).into_iter().map(|s| match s {
            BodySegment::Html(h) => Segment::Html(h),
            BodySegment::Code { language, code } => Segment::Code { language, code },
        }));
    }
    out
}

/// A message's text and pictures: each piece under the one before (6 pt
/// apart), its texts keyed `b<n>.<k>` (a code block's `b<n>.0`), its
/// pictures' labels `i<k>`. Pictures the text has no place for follow it.
/// An image-only message has no text: its pictures are drawn bare, by the
/// row.
pub fn body(m: &MessageVm, look: &Look, color: Color) -> El {
    let mut c = col().gap(6.0);
    let mut placed = vec![false; m.images.len()];
    for (n, segment) in segments(&m.html).into_iter().enumerate() {
        let piece = match segment {
            Segment::Html(h) => html_view::piece(&h, &mut Ctx::new(look, color, format!("b{n}"))),
            Segment::Code { language, code } => html_view::code_block(language.as_deref(), &code, look, format!("b{n}.0")),
            Segment::Picture(k) => match m.images.get(k) {
                Some(im) => {
                    placed[k] = true;
                    picture(im, k, m.images.len(), look)
                }
                None => continue,
            },
        };
        c = c.child(piece);
    }
    for (k, im) in m.images.iter().enumerate().filter(|(k, _)| !placed[*k]) {
        c = c.child(col().pt(6.0).child(picture(im, k, m.images.len(), look)));
    }
    c
}

/// The pictures of an image-only message, bare.
pub fn bare_pictures(m: &MessageVm, look: &Look) -> El {
    let mut c = col().gap(6.0);
    for (k, im) in m.images.iter().enumerate() {
        c = c.child(col().pt(6.0).child(picture(im, k, m.images.len(), look)));
    }
    c
}

/// Whether a message is pictures alone: no text, no quote, no recording.
pub fn image_only(m: &MessageVm) -> bool {
    m.standalone_emoji.is_none()
        && m.reply.is_none()
        && m.recording.is_none()
        && !m.images.is_empty()
        && !m.html.contains("<img")
        && teams_core::util::html_to_text(&m.html).trim().is_empty()
}

/// The widest a picture is drawn in a bubble, and the tallest.
const PICTURE_MAX: (f32, f32) = (380.0, 320.0);

/// A picture's place: its declared size fitted into 380 by 320 (else 380
/// by 240), as the GPUI app reserves it before the bytes arrive, with what
/// it copies as for its label.
fn picture(im: &MsgImage, k: usize, count: usize, look: &Look) -> El {
    let (w, h) = match im.w.zip(im.h).filter(|(w, h)| *w > 0.0 && *h > 0.0) {
        Some((w, h)) => {
            let scale = (PICTURE_MAX.0 / w).min(PICTURE_MAX.1 / h).min(1.0);
            (w * scale, h * scale)
        }
        None => (PICTURE_MAX.0, 240.0),
    };
    col()
        .w(w)
        .h(h)
        .mt(4.0)
        .radius(8.0)
        .fill(look.sidebar_item)
        .center()
        .child(text(image_placeholder(k, count)).key(format!("i{k}")).font(SMALL).color(look.tertiary).selectable(true).selection_color(look.selection))
}

/// What piece `n` of `m` copies as within a selection spanning messages:
/// its markdown (a code block fenced), the message's `lead` (its
/// forwarded-from line) ahead of the first.
pub fn spanning(m: &MessageVm, n: usize, lead: &str) -> Option<String> {
    let lead = if n == 0 { lead } else { "" };
    match segments(&m.html).into_iter().nth(n)? {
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
