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
//!
//! rune's pill room before its label (margin, padding, a 0.95 em icon and
//! its gap, sized from the field's text) is fixed, but the token's first
//! character (the `@`, a picture's `[`) is ours to size: it is set so the
//! room and its advance come to the chip's 2 em before the label, so the
//! chip starts where the pill does, where the `@` stands in the GPUI app's
//! box; a picture's `]` takes no room. The chip is placed from that first
//! character's box less the pill's room. Not while the box holds struck
//! text: rune draws a line's strike at the offset of the line's first
//! glyph run (rune 07c369b `text/decorations.rs` 160-176), which a small
//! `@` leading the line would put near the baseline; then the `@` keeps
//! the label's size and the chip starts a few points into the pill.

use std::ops::Range;
use std::rc::Rc;

use rune::{Color, El, Span, TextHighlight, TextStyle, icon, row, text};
use teams_core::util::{MarkupStyle, markup_spans};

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
    /// Cached chips for `pane`'s box, shared across `restyle_composer`,
    /// `want_box_art`, and `view` without re-cloning or re-scanning.
    pub(super) fn box_chips_cached(&self, pane: Pane) -> Rc<[BoxChip]> {
        if !self.composer_rich() {
            return Rc::from(Vec::new());
        }
        let c = self.composer(pane);
        let shown = super::cache::display_text(&c.edit);
        c.cache.chips_and_marks(&shown, &c.mentions).0
    }

    /// The chips `pane`'s box draws, with formatting shown, in the text it
    /// lays out (any IME composition spliced in); none in a plain box.
    pub fn box_chips(&self, pane: Pane) -> Vec<BoxChip> {
        self.box_chips_cached(pane).to_vec()
    }

    /// Whether `pane`'s chips take the GPUI app's room exactly (their first
    /// character sized to it): while the box holds no struck text.
    pub(super) fn box_chips_exact(&self, pane: Pane) -> bool {
        let c = self.composer(pane);
        if c.edit.preedit().is_none() {
            return !c.cache.text_analysis(&c.edit.text).has_strike;
        }
        let shown = super::cache::display_text(&c.edit);
        if !shown.contains("~~") {
            return true;
        }
        !markup_spans(&shown).into_iter().any(|(_, marks)| marks.has(MarkupStyle::STRIKE))
    }
}

/// The words of `text` within `range`, without the spaces between them.
pub(super) fn words(text: &str, range: Range<usize>) -> Vec<Range<usize>> {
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

/// The key of the clear highlight over the first character of `pane`'s
/// `n`th chip's token (its `@` or `[`).
fn lead_key(pane: Pane, n: usize) -> String {
    format!("{}-composer-chip-{n}-lead", pane.key())
}

/// rune's room in a pill before its label, for text `size` points tall in
/// a window of `scale`: margin, padding, the icon and its gap (rune
/// 07c369b `text/span.rs` `PillMetrics`), whole device pixels as the
/// layout rounds it (`text.rs` 514-523).
fn pill_lead(size: f32, scale: f32) -> f32 {
    let lead = (size * 0.12).max(1.5) + (size * 0.36).max(3.0) + (size * 0.95).round() + (size * 0.22).max(2.0);
    (lead * scale).round() / scale.max(0.01)
}

/// The size `ch` is set at so its advance and the pill's room before it
/// come to the chip's room before its label (`style` the field's text).
fn lead_size(ch: &str, style: TextStyle, scale: f32) -> f32 {
    let room = (BEFORE * style.size - pill_lead(style.size, scale)).max(0.0);
    let per_point = rune::text::advance(ch, TextStyle { size: 100.0, weight: 500.0, ..style }) / 100.0;
    if per_point > 0.0 { (room / per_point).max(UNSEEN) } else { style.size * LABEL }
}

/// The size of a character that takes no room (a picture's `]`).
const UNSEEN: f32 = 0.01;

/// Each chip's token at the label's size and weight, so the field makes
/// the label's room; when `exact`, its first character sized so the chip
/// starts where the pill does and a picture's `]` taking none (`style` is
/// the field's text).
pub(super) fn spans(chips: &[BoxChip], style: TextStyle, exact: bool) -> Vec<Span> {
    if chips.is_empty() {
        return Vec::new();
    }
    if !exact {
        return chips.iter().map(|c| Span::new(c.range.start, c.range.end).size(style.size * LABEL).weight(500.0)).collect();
    }
    let scale = super::art::scale();
    let mut at_lead = None;
    let mut bracket_lead = None;
    let mut out = Vec::with_capacity(chips.len() * 3);
    for c in chips {
        let (start, end) = (c.range.start, c.range.end);
        let Some(first) = c.words.first().map(|w| w.start) else { continue };
        let last = c.words.last().map_or(end, |w| w.end);
        let slot = match c.what {
            Chip::Person { .. } => &mut at_lead,
            Chip::Picture(_) => &mut bracket_lead,
        };
        let lead = *slot.get_or_insert_with(|| lead_size(c.what.lead(), style, scale));
        out.push(Span::new(start, first).size(lead).weight(500.0));
        out.push(Span::new(first, last).size(style.size * LABEL).weight(500.0));
        if last < end {
            out.push(Span::new(last, end).size(UNSEEN).weight(500.0));
        }
    }
    out
}

impl Chip {
    /// Its token's first character, as the field holds it.
    fn lead(&self) -> &'static str {
        match self {
            Chip::Person { .. } => "@",
            Chip::Picture(_) => "[",
        }
    }
}

/// `field` with each chip's label words and its first character keyed by
/// a clear highlight.
pub(super) fn keyed(pane: Pane, chips: &[BoxChip], mut field: El) -> El {
    for (n, c) in chips.iter().enumerate() {
        for (w, word) in c.words.iter().enumerate() {
            field = field.text_highlight(TextHighlight::new(word.clone(), Color::TRANSPARENT).pad(0.0).key(word_key(pane, n, w)));
        }
    }
    for (n, c) in chips.iter().enumerate() {
        let first = c.range.start..c.words.first().map_or(c.range.start + 1, |w| w.start);
        field = field.text_highlight(TextHighlight::new(first, Color::TRANSPARENT).pad(0.0).key(lead_key(pane, n)));
    }
    field
}

/// The chips over the field, in the layer whose top-left is `origin`
/// (window points, unscrolled), for text of `style` on lines `line` tall.
pub(super) fn layer(s: &Teams, pane: Pane, chips: &[BoxChip], exact: bool, origin: [f32; 4], style: TextStyle, line: f32) -> Vec<El> {
    if chips.is_empty() {
        return Vec::new();
    }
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
        let ink = match c.what {
            Chip::Person { .. } => t.chip_ink(teams_model::theme::chip::Kind::Mention, t.text),
            Chip::Picture(_) => t.chip_ink(teams_model::theme::chip::Kind::Image, t.text),
        };
        // Where the pill starts on its line: its first character's box less
        // the pill's room before it.
        let pill = rune::memo::layout(&lead_key(pane, n)).filter(|_| exact).map(|r| r[0] - origin[0] - pill_lead(em, super::art::scale()));
        for (i, (at, x0, x1, words)) in pieces.into_iter().enumerate() {
            let (first, end) = (i == 0, i == last);
            let lead = match (first, pill) {
                // On the label's line: from the pill's start.
                (true, Some(p)) if p <= x0 => x0 - p,
                (true, _) => BEFORE * em,
                (false, _) => 0.0,
            };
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
                    Chip::Picture(_) => icon(&icons::IMAGE, PICTURE * em).color(ink),
                });
            }
            out.push(chip.child(label_el.font(label).color(ink).truncate().shrink()));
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
        assert_eq!(words("@Felix  Calder x", 1..14), vec![1..6, 8..14]);
        assert_eq!(words("[image 2]", 1..8), vec![1..6, 7..8]);
    }
}
