//! The tenant's custom emoji, from the GPUI app's cache
//! (`custom-emoji.json`, read only): one typed as its `:name:` goes out as
//! its picture (`custom_emoji_to_teams_markup`), as the GPUI app sends it.
//! The composer reaches emoji through its emoji button's grid, as the GPUI
//! app's does; there is no `:` picker.
//!
//! And which emoji in the box are drawn as Teams' pictures
//! ([`EmojiGlyphs`]), as the GPUI app's `EmojiArt` finds them.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

use teams_core::api::models::{EmojiCatalog, EmojiCategory, Emoticon};
use teams_model::html::{bare_glyph, emoticon_mark_at, glyph_meaning_first, glyph_sharers, marked_glyph};

/// The custom emoji known to the composer.
#[derive(Clone, Debug, Default)]
pub struct EmojiTable {
    pub custom: Vec<Emoticon>,
}

impl EmojiTable {
    /// The table from the tenant's custom emoji, those deleted left out.
    pub fn new(custom: Option<EmojiCatalog>) -> EmojiTable {
        let custom = custom.map(|c| c.categories.into_iter().flat_map(|c| c.emoticons).filter(|e| !e.is_deleted).collect()).unwrap_or_default();
        EmojiTable { custom }
    }
}

static NEXT_GLYPHS_ID: AtomicU64 = AtomicU64::new(1);

/// The catalog's glyphs, for finding them in the box's text (the GPUI
/// app's `EmojiArt::set_catalog` and `find`): each by its first
/// character, with and without its variation selector, the longest first
/// and, among glyphs as long, in the catalog's order, so a glyph two
/// emoticons share (😅 is "sweatgrinning" and "whew") is the first the
/// catalog lists.
#[derive(Clone, Debug, Default)]
pub struct EmojiGlyphs {
    id: u64,
    /// Bitset of UTF-8 lead bytes that can start a catalog glyph; allows
    /// skipping non-emoji bytes (including multi-byte Unicode text) without
    /// UTF-8 decoding or HashMap probes.
    first_bytes: [u64; 4],
    by_first: HashMap<char, Vec<(String, String)>>,
    shared: std::collections::BTreeMap<String, Vec<String>>,
}

impl EmojiGlyphs {
    /// The glyphs of `catalog`'s emoticons, in its order.
    pub fn new(catalog: &[EmojiCategory]) -> EmojiGlyphs {
        let mut by_first: HashMap<char, Vec<(String, String)>> = HashMap::new();
        let mut emoticons: Vec<_> = catalog.iter().flat_map(|c| &c.emoticons).collect();
        glyph_meaning_first(&mut emoticons, |e| &e.id);
        let shared = glyph_sharers(emoticons.iter().filter_map(|e| Some((e.id.as_str(), e.unicode.as_deref()?))));
        for e in emoticons {
            let Some(glyph) = e.unicode.as_deref().filter(|g| !g.is_empty()) else { continue };
            let bare = bare_glyph(glyph);
            let forms = if bare != glyph && !bare.is_empty() { vec![glyph.to_owned(), bare] } else { vec![glyph.to_owned()] };
            for form in forms {
                if let Some(first) = form.chars().next() {
                    by_first.entry(first).or_default().push((form, e.id.clone()));
                }
            }
        }
        let mut first_bytes = [0u64; 4];
        for (&first, list) in &mut by_first {
            // Stable: among equals the catalog's order holds.
            list.sort_by_key(|(glyph, _)| std::cmp::Reverse(glyph.len()));
            let mut buf = [0u8; 4];
            let b = first.encode_utf8(&mut buf).as_bytes()[0];
            first_bytes[(b >> 6) as usize] |= 1u64 << (b & 63);
        }
        let id = NEXT_GLYPHS_ID.fetch_add(1, Ordering::Relaxed);
        EmojiGlyphs { id, first_bytes, by_first, shared }
    }

    pub(super) fn id(&self) -> u64 {
        self.id
    }

    #[inline]
    fn has_first_byte(&self, b: u8) -> bool {
        (self.first_bytes[(b >> 6) as usize] & (1u64 << (b & 63))) != 0
    }

    /// Every catalog emoji in `text`: its byte range and the key its
    /// picture is filed under, reading an alternate emoticon selector when present.
    pub fn marked(&self, glyph: &str, key: &str) -> String {
        let index = self.shared.get(&bare_glyph(glyph)).and_then(|keys| keys.iter().position(|id| id == key)).unwrap_or(0);
        marked_glyph(glyph, index)
    }

    pub fn find(&self, text: &str) -> Vec<(Range<usize>, String)> {
        if self.by_first.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            // UTF-8 continuation bytes (0x80..=0xBF) are never set in
            // `first_bytes`, so advancing by 1 skips whole non-matching chars
            // and always stops on a valid char boundary.
            if !self.has_first_byte(bytes[i]) {
                i += 1;
                continue;
            }
            let Some(first) = text[i..].chars().next() else { break };
            let found = self.by_first.get(&first).and_then(|list| list.iter().find(|(glyph, _)| text[i..].starts_with(glyph.as_str())));
            match found {
                Some((glyph, key)) => {
                    let (index, mark_bytes) = emoticon_mark_at(&text[i + glyph.len()..]);
                    let key = self.shared.get(&bare_glyph(glyph)).and_then(|keys| keys.get(index)).unwrap_or(key);
                    let end = i + glyph.len() + mark_bytes;
                    out.push((i..end, key.clone()));
                    i = end;
                }
                None => i += first.len_utf8(),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_custom_emoji_are_left_out() {
        let emoticon = |id: &str, is_deleted: bool| Emoticon { id: id.into(), is_deleted, ..Emoticon::default() };
        let custom = EmojiCatalog { categories: vec![EmojiCategory { emoticons: vec![emoticon("shipit;doc1", false), emoticon("gone;doc2", true)], ..EmojiCategory::default() }] };
        let ids: Vec<String> = EmojiTable::new(Some(custom)).custom.into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["shipit;doc1"]);
    }

    fn catalog(entries: &[(&str, &str)]) -> Vec<EmojiCategory> {
        let emoticons = entries.iter().map(|(id, glyph)| Emoticon { id: (*id).into(), unicode: Some((*glyph).into()), ..Emoticon::default() }).collect();
        vec![EmojiCategory { emoticons, ..EmojiCategory::default() }]
    }

    fn keys(glyphs: &EmojiGlyphs, text: &str) -> Vec<String> {
        glyphs.find(text).into_iter().map(|(_, k)| k).collect()
    }

    #[test]
    fn a_shared_glyph_uses_the_official_default() {
        let glyphs = EmojiGlyphs::new(&catalog(&[("sweatgrinning", "😅"), ("whew", "😅"), ("grinningface", "😁")]));
        assert_eq!(keys(&glyphs, "ok 😅 😁"), ["sweatgrinning", "grinningface"]);
        let glyphs = EmojiGlyphs::new(&catalog(&[("whew", "😅"), ("sweatgrinning", "😅")]));
        assert_eq!(keys(&glyphs, "😅"), ["sweatgrinning"]);
    }

    #[test]
    fn a_picked_emoticon_is_drawn_for_its_glyph_with_or_without_its_selector() {
        let glyphs = EmojiGlyphs::new(&catalog(&[("fingerscrossed", "🤞"), ("crossedfingers", "🤞"), ("heart", "❤\u{fe0f}")]));
        let alternate = glyphs.marked("🤞", "crossedfingers");
        assert_eq!(keys(&glyphs, &format!("🤞 {alternate} ❤\u{fe0f} ❤")), ["fingerscrossed", "crossedfingers", "heart", "heart"]);
    }

    #[test]
    fn a_classic_shared_emoticon_marks_past_the_official_default() {
        let glyphs = EmojiGlyphs::new(&catalog(&[("facepalm", "🤦"), ("1f926_personfacepalming", "🤦")]));
        assert_eq!(glyphs.marked("🤦", "1f926_personfacepalming"), "🤦");
        let classic = glyphs.marked("🤦", "facepalm");
        assert_eq!(classic, "🤦\u{E0100}");
        assert_eq!(keys(&glyphs, &format!("{classic} 🤦")), ["facepalm", "1f926_personfacepalming"]);
    }

    #[test]
    fn the_longest_glyph_is_found_and_its_range_is_its_bytes() {
        // A toned thumb is one emoji, not a thumb and a tone; the selector
        // is part of the heart it follows.
        let glyphs = EmojiGlyphs::new(&catalog(&[("like", "👍"), ("like-tone2", "👍🏼"), ("heart", "❤\u{fe0f}")]));
        let found = glyphs.find("a👍🏼b❤\u{fe0f}c👍");
        let ranges: Vec<Range<usize>> = found.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(keys(&glyphs, "a👍🏼b❤\u{fe0f}c👍"), ["like-tone2", "heart", "like"]);
        assert_eq!(ranges, [1..9, 10..16, 17..21]);
        assert!(glyphs.find("plain text, :shipit: stays text").is_empty());
    }

    #[test]
    fn first_byte_filter_preserves_ascii_keycaps_symbols_and_multibyte_unicode() {
        let glyphs = EmojiGlyphs::new(&catalog(&[
            ("one", "1\u{fe0f}\u{20e3}"),
            ("hash", "#\u{fe0f}\u{20e3}"),
            ("copyright", "\u{00a9}\u{fe0f}"),
            ("like", "👍"),
        ]));
        let sample = "café 日本語 привет — 1 and # alone, then 1\u{fe0f}\u{20e3} #\u{fe0f}\u{20e3} \u{00a9}\u{fe0f} \u{00a9} 👍!";
        let found = glyphs.find(sample);
        let matched: Vec<(&str, &str)> = found.iter().map(|(r, k)| (&sample[r.clone()], k.as_str())).collect();
        assert_eq!(
            matched,
            [
                ("1\u{fe0f}\u{20e3}", "one"),
                ("#\u{fe0f}\u{20e3}", "hash"),
                ("\u{00a9}\u{fe0f}", "copyright"),
                ("\u{00a9}", "copyright"),
                ("👍", "like"),
            ]
        );
        assert!(EmojiGlyphs::default().find(sample).is_empty());
        let other = EmojiGlyphs::new(&catalog(&[("like", "👍")]));
        assert_ne!(glyphs.id(), other.id());
    }
}
