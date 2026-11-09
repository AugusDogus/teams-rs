//! The box's chips drawn as the GPUI app draws them (`rich_composer.rs`
//! `chip_el`, T3 Code's chip): a picked person's `@name` and a staged
//! picture's `[image N]` as a rounded box edged in the accent at 45% on the
//! accent at 11%, its picture first (the person's face, or the picture
//! glyph), then its label a little smaller and of medium weight (the name
//! alone, blurred in streamer mode; "image N"), the box 2 em before the
//! label and half an em after it, at most 1.41 em tall, centred on its
//! line. A chip wrapped across lines is a piece a line, the first with the
//! picture.
//!
//! rune's chip (`Mark::Pill`) takes only a glyph icon and its label is the
//! field's own text (`el.rs` `PillStyle`; `text/pill_chips.rs`). So the
//! field keeps the pill for its editing (the caret steps over it, a delete
//! takes it whole) and its room (the icon's room for the picture), drawn
//! clear, its text at the label's size and weight; and the chip is drawn
//! over it as `art.rs` draws an emoji: each word of the label keyed by a
//! clear `TextHighlight`, whose box the view reads (`memo::layout`), in a
//! layer beside the field in its viewport's content.

use std::ops::Range;

use rune::{Color, El, Span, TextHighlight, TextStyle, icon, row, text};
use teams_core::util::{image_tokens, mention_spans};

use crate::icons;
use crate::look::Look;
use crate::media::Pic;
use crate::state::{Pane, Teams};

/// One chip in the text the field lays out.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxChip {
    /// The whole token: `@Name` or `[image N]`.
    pub range: Range<usize>,
    /// Each word of its label (the token without its `@` or brackets).
    pub words: Vec<Range<usize>>,
    pub what: Chip,
}

/// What a chip stands for.
#[derive(Clone, Debug, PartialEq)]
pub enum Chip {
    /// A picked person: their name and object id.
    Person { name: String, id: String },
    /// A staged or kept picture's token.
    Picture(usize),
}

/// The label's size against the box's text (`0.86 em`), and the chip's
/// metrics, in em: the room before the label (padding, picture, gap),
/// after it, the picture, and the chip's height and corner.
const LABEL: f32 = 0.86;
const BEFORE: f32 = 0.5 + 1.17 + 0.33;
const AFTER: f32 = 0.5;
const PICTURE: f32 = 1.17;
const HEIGHT: f32 = 1.41;
const RADIUS: f32 = 0.5;

impl Teams {
    /// The chips `pane`'s box draws, with formatting shown, in the text it
    /// lays out (any IME composition spliced in); none in a plain box.
    pub fn box_chips(&self, pane: Pane) -> Vec<BoxChip> {
        if !self.composer_rich() {
            return Vec::new();
        }
        let c = self.composer(pane);
        let (shown, _) = c.edit.display();
        let mut out: Vec<BoxChip> = mention_spans(&shown, &c.mentions)
            .into_iter()
            .filter_map(|(range, ix)| {
                let m = c.mentions.get(ix)?;
                let id = m.mri.strip_prefix("8:orgid:").unwrap_or(&m.mri).to_owned();
                Some(BoxChip { words: words(&shown, range.start + 1..range.end), range, what: Chip::Person { name: m.name.clone(), id } })
            })
            .collect();
        out.extend(image_tokens(&shown).into_iter().map(|(range, n)| BoxChip { words: words(&shown, range.start + 1..range.end - 1), range, what: Chip::Picture(n) }));
        out.sort_by_key(|c| c.range.start);
        out
    }
}

/// The words of `text` within `range`, without the spaces between them.
fn words(text: &str, range: Range<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, ch) in text[range.clone()].char_indices() {
        let at = range.start + i;
        match (ch.is_whitespace(), start) {
            (true, Some(s)) => {
                out.push(s..at);
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push(s..range.end);
    }
    out
}

/// The key of the clear highlight over word `w` of `pane`'s `n`th chip.
fn word_key(pane: Pane, n: usize, w: usize) -> String {
    format!("{}-composer-chip-{n}-{w}", pane.key())
}

/// Each chip's token at the label's size and weight, so the field makes
/// the label's room (`style` is the field's text).
pub(super) fn spans(chips: &[BoxChip], style: TextStyle) -> Vec<Span> {
    chips.iter().map(|c| Span::new(c.range.start, c.range.end).size(style.size * LABEL).weight(500.0)).collect()
}

/// `field` with each chip's label words keyed by a clear highlight.
pub(super) fn keyed(pane: Pane, chips: &[BoxChip], mut field: El) -> El {
    for (n, c) in chips.iter().enumerate() {
        for (w, word) in c.words.iter().enumerate() {
            field = field.text_highlight(TextHighlight::new(word.clone(), Color::TRANSPARENT).pad(0.0).key(word_key(pane, n, w)));
        }
    }
    field
}

/// The chips over the field, in the layer whose top-left is `origin`
/// (window points, unscrolled), for text of `style` on lines `line` tall.
pub(super) fn layer(s: &Teams, pane: Pane, chips: &[BoxChip], origin: [f32; 4], style: TextStyle, line: f32) -> Vec<El> {
    let t = Look::current();
    let em = style.size;
    let label = TextStyle::new(em * LABEL, 500.0).lh(em);
    let media = &s.m.read().media;
    let mut out = Vec::new();
    for (n, c) in chips.iter().enumerate() {
        // The words' boxes, a piece per line they are on.
        let mut pieces: Vec<(f32, f32, f32, Vec<usize>)> = Vec::new();
        for (w, _) in c.words.iter().enumerate() {
            let Some(r) = rune::memo::layout(&word_key(pane, n, w)) else { continue };
            let at = ((r[1] + r[3] / 2.0 - origin[1]) / line).floor().max(0.0);
            let (x0, x1) = (r[0] - origin[0], r[0] + r[2] - origin[0]);
            match pieces.last_mut().filter(|p| p.0 == at) {
                Some(p) => {
                    p.2 = x1;
                    p.3.push(w);
                }
                None => pieces.push((at, x0, x1, vec![w])),
            }
        }
        let last = pieces.len().saturating_sub(1);
        for (i, (at, x0, x1, words)) in pieces.into_iter().enumerate() {
            let (first, end) = (i == 0, i == last);
            let lead = if first { BEFORE * em } else { 0.0 };
            let tail = if end { AFTER * em } else { 0.0 };
            let h = (HEIGHT * em).min(line);
            let top = at * line + (line - h) / 2.0;
            let shown = match &c.what {
                Chip::Person { name, .. } => words.iter().filter_map(|&w| name.split_whitespace().nth(w)).collect::<Vec<_>>().join(" "),
                Chip::Picture(k) if first => format!("image {k}"),
                Chip::Picture(_) => String::new(),
            };
            let label_el = match &c.what {
                Chip::Person { .. } => t.name(&shown),
                Chip::Picture(_) => text(shown),
            };
            let mut chip = row()
                .key(format!("chip-{n}-{i}"))
                .pin(Some(x0 - lead), Some(top), None, None)
                .size(x1 - x0 + lead + tail, h)
                .radius(RADIUS * em)
                .border(1.0, t.accent.alpha(0.45))
                .fill(t.accent.alpha(0.11))
                .items_center()
                .pl(if first { AFTER * em } else { 0.0 })
                .gap(0.33 * em)
                .clip_rounded(RADIUS * em)
                .inert();
            if first {
                chip = chip.child(match &c.what {
                    Chip::Person { name, id } => {
                        let picture = media.picture(&Pic::Avatar(id.clone()));
                        crate::avatar::person(name, id, picture.as_ref(), PICTURE * em)
                    }
                    Chip::Picture(_) => icon(&icons::IMAGE, PICTURE * em).color(t.text),
                });
            }
            out.push(chip.child(label_el.font(label).color(t.text).truncate().shrink()));
        }
    }
    out
}

/// The faces the chips draw, for the image loader.
pub(super) fn faces(chips: &[BoxChip]) -> Vec<Pic> {
    chips
        .iter()
        .filter_map(|c| match &c.what {
            Chip::Person { id, .. } => Some(Pic::Avatar(id.clone())),
            Chip::Picture(_) => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn a_label_splits_into_its_words_without_the_spaces() {
        assert_eq!(words("@Sam  Adeyemi x", 1..13), vec![1..4, 6..13]);
        assert_eq!(words("[image 2]", 1..8), vec![1..6, 7..8]);
    }
}
