//! Self-validating per-composer cache for rich-text decorations, quotes,
//! chips, pill marks and catalog emoji. Avoids repeating full-draft scans
//! across `restyle_composer`, `want_box_art`, `view`, layout re-passes,
//! and redraws where the draft text did not change.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use rune::{Mark, MarkRange, TextEdit};
use teams_core::util::{MarkupStyle, Mention, image_tokens, markup_spans, mention_spans, quote_runs};

use super::art::BoxEmoji;
use super::chips::{BoxChip, Chip, words};
use super::emoji::EmojiGlyphs;

/// The text laid out by `edit`: borrowed directly when no IME preedit is
/// active (avoiding a full-draft clone), or spliced via `TextEdit::display`.
pub(super) fn display_text(edit: &TextEdit) -> Cow<'_, str> {
    if edit.preedit().is_none() {
        Cow::Borrowed(&edit.text)
    } else {
        Cow::Owned(edit.display().0)
    }
}

/// Whether `text` contains any byte sequence that [`markup_spans`] could
/// style: backtick, `*`, `~`, `_`, `=`, or `://` (for `http://`/`https://`).
/// When `false`, `markup_spans(text)` is guaranteed empty.
pub(super) fn may_have_markup(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'`' | b'*' | b'~' | b'_' | b'=' => return true,
            b':' if bytes.get(i + 1..i + 3) == Some(b"//") => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

/// Cached markup and quote runs parsed from `edit.text`.
pub(super) struct TextAnalysis {
    pub markup: Vec<(Range<usize>, MarkupStyle)>,
    pub has_strike: bool,
    pub quotes: Vec<Range<usize>>,
}

#[derive(Default)]
struct TextCache {
    text: String,
    data: Option<Rc<TextAnalysis>>,
}

#[derive(Default)]
struct ChipsCache {
    shown: String,
    mentions: Vec<Mention>,
    chips: Option<Rc<[BoxChip]>>,
    marks: Option<Rc<[MarkRange]>>,
}

#[derive(Default)]
struct EmojiCache {
    glyphs_id: u64,
    shown: String,
    emoji: Option<Rc<[BoxEmoji]>>,
}

/// Per-composer cached analysis. Each entry validates against its exact
/// inputs so direct mutations, undo/redo, IME preedit, and catalog updates
/// never observe stale results.
#[derive(Default)]
pub(super) struct ComposerCache {
    text: RefCell<TextCache>,
    chips: RefCell<ChipsCache>,
    emoji: RefCell<EmojiCache>,
}

impl ComposerCache {
    pub(super) fn text_analysis(&self, text: &str) -> Rc<TextAnalysis> {
        let mut cache = self.text.borrow_mut();
        if cache.text == text
            && let Some(data) = &cache.data
        {
            return Rc::clone(data);
        }
        let markup = if may_have_markup(text) { markup_spans(text) } else { Vec::new() };
        let has_strike = markup.iter().any(|(_, marks)| marks.has(MarkupStyle::STRIKE));
        let quotes = if text.as_bytes().contains(&b'>') { quote_runs(text) } else { Vec::new() };
        let data = Rc::new(TextAnalysis { markup, has_strike, quotes });
        reuse_string(&mut cache.text, text);
        cache.data = Some(Rc::clone(&data));
        data
    }

    pub(super) fn chips_and_marks(&self, shown: &str, mentions: &[Mention]) -> (Rc<[BoxChip]>, Rc<[MarkRange]>) {
        let mut cache = self.chips.borrow_mut();
        if cache.shown == shown
            && cache.mentions.as_slice() == mentions
            && let (Some(chips), Some(marks)) = (&cache.chips, &cache.marks)
        {
            return (Rc::clone(chips), Rc::clone(marks));
        }
        let (chips, marks) = compute_chips_and_marks(shown, mentions);
        let chips: Rc<[BoxChip]> = Rc::from(chips);
        let marks: Rc<[MarkRange]> = Rc::from(marks);
        reuse_string(&mut cache.shown, shown);
        cache.mentions.clear();
        cache.mentions.extend_from_slice(mentions);
        cache.chips = Some(Rc::clone(&chips));
        cache.marks = Some(Rc::clone(&marks));
        (chips, marks)
    }

    pub(super) fn emoji(&self, shown: &str, glyphs: &EmojiGlyphs) -> Rc<[BoxEmoji]> {
        let glyphs_id = glyphs.id();
        let mut cache = self.emoji.borrow_mut();
        if cache.glyphs_id == glyphs_id
            && cache.shown == shown
            && let Some(emoji) = &cache.emoji
        {
            return Rc::clone(emoji);
        }
        let emoji: Rc<[BoxEmoji]> = glyphs
            .find(shown)
            .into_iter()
            .map(|(range, key)| BoxEmoji { range, key })
            .collect::<Vec<_>>()
            .into();
        reuse_string(&mut cache.shown, shown);
        cache.glyphs_id = glyphs_id;
        cache.emoji = Some(Rc::clone(&emoji));
        emoji
    }
}

fn reuse_string(slot: &mut String, value: &str) {
    if slot.capacity() > 4096 && value.len() < slot.capacity() / 4 {
        *slot = value.to_owned();
        return;
    }
    slot.clear();
    slot.push_str(value);
}

fn compute_chips_and_marks(shown: &str, mentions: &[Mention]) -> (Vec<BoxChip>, Vec<MarkRange>) {
    let has_mentions = !mentions.is_empty() && shown.as_bytes().contains(&b'@');
    let has_images = shown.contains("[image ");
    if !has_mentions && !has_images {
        return (Vec::new(), Vec::new());
    }
    let mut chips = Vec::new();
    let mut marks = Vec::new();
    if has_mentions {
        for (range, ix) in mention_spans(shown, mentions) {
            if let Some(m) = mentions.get(ix) {
                marks.push(MarkRange::new(range.clone(), Mark::Pill(format!("mention:{}", m.mri))));
                let id = m.mri.strip_prefix("8:orgid:").unwrap_or(&m.mri).to_owned();
                chips.push(BoxChip {
                    words: words(shown, range.start + 1..range.end),
                    range,
                    what: Chip::Person { name: m.name.clone(), id },
                });
            }
        }
    }
    if has_images {
        for (range, n) in image_tokens(shown) {
            marks.push(MarkRange::new(range.clone(), Mark::Pill(format!("image:{n}"))));
            chips.push(BoxChip {
                words: words(shown, range.start + 1..range.end - 1),
                range,
                what: Chip::Picture(n),
            });
        }
    }
    if has_mentions && has_images {
        chips.sort_by_key(|c| c.range.start);
        marks.sort_by_key(|m| m.start);
    }
    (chips, marks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_core::api::models::{EmojiCategory, Emoticon};

    fn catalog(entries: &[(&str, &str)]) -> Vec<EmojiCategory> {
        let emoticons = entries
            .iter()
            .map(|(id, glyph)| Emoticon { id: (*id).into(), unicode: Some((*glyph).into()), ..Emoticon::default() })
            .collect();
        vec![EmojiCategory { emoticons, ..EmojiCategory::default() }]
    }

    #[test]
    fn may_have_markup_never_misses_styled_spans() {
        let cases = [
            "",
            "Plain prose with punctuation: commas, colons, quotes \"hi\", café, 日本語.",
            "Time is 10:30 and ratio 2:1 without links",
            "See http://larkspur.example/docs and https://larkspur.example/a",
            "Inline `code` here",
            "**bold** *italic* ***both*** ~~strike~~ __under__ _em_ ==red==",
            "Math a == b stays plain, ==word== is red",
        ];
        for text in cases {
            let expected = markup_spans(text);
            if !may_have_markup(text) {
                assert!(expected.is_empty(), "may_have_markup missed spans for {text:?}: {expected:?}");
            }
        }
        assert!(!may_have_markup("Plain prose with 10:30 and café 日本語"));
    }

    #[test]
    fn text_analysis_caches_and_matches_direct_parses() {
        let cache = ComposerCache::default();
        let rich = "> quoted line\n> second line\n\nAnswer **bold** and ~~old~~ ==red==";
        let first = cache.text_analysis(rich);
        let second = cache.text_analysis(rich);
        assert!(Rc::ptr_eq(&first, &second), "unchanged text reuses cached analysis");
        assert_eq!(first.markup, markup_spans(rich));
        assert!(first.has_strike);
        assert_eq!(first.quotes, quote_runs(rich));

        let plain = "Just ordinary text with no formatting or quotes.";
        let third = cache.text_analysis(plain);
        assert!(!Rc::ptr_eq(&first, &third), "changed text invalidates cache");
        assert!(third.markup.is_empty());
        assert!(!third.has_strike);
        assert!(third.quotes.is_empty());
    }

    #[test]
    fn chips_and_emoji_caches_invalidate_on_text_mentions_and_catalog_changes() {
        let cache = ComposerCache::default();
        let mentions = vec![Mention::person("Clara Whitmore", "8:orgid:fx-lena")];
        let text = "See [image 1] and @Clara Whitmore 👍";
        let (chips1, marks1) = cache.chips_and_marks(text, &mentions);
        let (chips2, marks2) = cache.chips_and_marks(text, &mentions);
        assert!(Rc::ptr_eq(&chips1, &chips2));
        assert!(Rc::ptr_eq(&marks1, &marks2));
        assert_eq!(chips1.len(), 2);
        assert_eq!(marks1.len(), 2);
        assert!(chips1[0].range.start < chips1[1].range.start);
        assert!(marks1[0].start < marks1[1].start);

        let (chips3, _) = cache.chips_and_marks(text, &[]);
        assert!(!Rc::ptr_eq(&chips1, &chips3));
        assert_eq!(chips3.len(), 1);

        let g1 = EmojiGlyphs::new(&catalog(&[("launch", "🚀")]));
        let g2 = EmojiGlyphs::new(&catalog(&[("rocketship", "🚀")]));
        let e1 = cache.emoji("Ship 🚀", &g1);
        let e1_again = cache.emoji("Ship 🚀", &g1);
        assert!(Rc::ptr_eq(&e1, &e1_again));
        assert_eq!(e1.len(), 1);
        assert_eq!(e1[0].key, "launch");

        let e2 = cache.emoji("Ship 🚀", &g2);
        assert!(!Rc::ptr_eq(&e1, &e2));
        assert_eq!(e2.len(), 1);
        assert_eq!(e2[0].key, "rocketship");
    }

    #[test]
    fn display_text_borrows_without_preedit() {
        let edit = TextEdit::new("hello world");
        assert!(matches!(display_text(&edit), Cow::Borrowed("hello world")));
    }
}
