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

use teams_core::api::models::{EmojiCatalog, EmojiCategory, Emoticon};
use teams_model::html::{EmojiPicks, bare_glyph};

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

/// The catalog's glyphs, for finding them in the box's text (the GPUI
/// app's `EmojiArt::set_catalog` and `find`): each by its first
/// character, with and without its variation selector, the longest first
/// and, among glyphs as long, in the catalog's order, so a glyph two
/// emoticons share (😅 is "sweatgrinning" and "whew") is the first the
/// catalog lists.
#[derive(Clone, Debug, Default)]
pub struct EmojiGlyphs {
    by_first: HashMap<char, Vec<(String, String)>>,
}

impl EmojiGlyphs {
    /// The glyphs of `catalog`'s emoticons, in its order.
    pub fn new(catalog: &[EmojiCategory]) -> EmojiGlyphs {
        let mut by_first: HashMap<char, Vec<(String, String)>> = HashMap::new();
        for e in catalog.iter().flat_map(|c| &c.emoticons) {
            let Some(glyph) = e.unicode.as_deref().filter(|g| !g.is_empty()) else { continue };
            let bare = bare_glyph(glyph);
            let forms = if bare != glyph && !bare.is_empty() { vec![glyph.to_owned(), bare] } else { vec![glyph.to_owned()] };
            for form in forms {
                if let Some(first) = form.chars().next() {
                    by_first.entry(first).or_default().push((form, e.id.clone()));
                }
            }
        }
        for list in by_first.values_mut() {
            // Stable: among equals the catalog's order holds.
            list.sort_by_key(|(glyph, _)| std::cmp::Reverse(glyph.len()));
        }
        EmojiGlyphs { by_first }
    }

    /// Every catalog emoji in `text`: its byte range and the key its
    /// picture is filed under, the one picked for its glyph when there is
    /// one (`picks`, by the glyph without its variation selector).
    pub fn find(&self, text: &str, picks: &EmojiPicks) -> Vec<(Range<usize>, String)> {
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(first) = text[i..].chars().next() {
            let found = self.by_first.get(&first).and_then(|list| list.iter().find(|(glyph, _)| text[i..].starts_with(glyph.as_str())));
            match found {
                Some((glyph, key)) => {
                    let key = picks.get(&bare_glyph(glyph)).unwrap_or(key);
                    out.push((i..i + glyph.len(), key.clone()));
                    i += glyph.len();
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

    fn keys(glyphs: &EmojiGlyphs, text: &str, picks: &EmojiPicks) -> Vec<String> {
        glyphs.find(text, picks).into_iter().map(|(_, k)| k).collect()
    }

    #[test]
    fn a_glyph_two_emoticons_share_is_the_first_the_catalog_lists() {
        let glyphs = EmojiGlyphs::new(&catalog(&[("sweatgrinning", "😅"), ("whew", "😅"), ("grinningface", "😁")]));
        assert_eq!(keys(&glyphs, "ok 😅 😁", &EmojiPicks::new()), ["sweatgrinning", "grinningface"]);
        let glyphs = EmojiGlyphs::new(&catalog(&[("whew", "😅"), ("sweatgrinning", "😅")]));
        assert_eq!(keys(&glyphs, "😅", &EmojiPicks::new()), ["whew"], "the other order picks the other: the catalog decides");
    }

    #[test]
    fn a_picked_emoticon_is_drawn_for_its_glyph_with_or_without_its_selector() {
        let glyphs = EmojiGlyphs::new(&catalog(&[("fingerscrossed", "🤞"), ("crossedfingers", "🤞"), ("heart", "❤\u{fe0f}")]));
        let picks = EmojiPicks::from([("🤞".to_owned(), "crossedfingers".to_owned()), ("❤".to_owned(), "heart".to_owned())]);
        assert_eq!(keys(&glyphs, "🤞 ❤\u{fe0f} ❤", &picks), ["crossedfingers", "heart", "heart"]);
    }

    #[test]
    fn the_longest_glyph_is_found_and_its_range_is_its_bytes() {
        // A toned thumb is one emoji, not a thumb and a tone; the selector
        // is part of the heart it follows.
        let glyphs = EmojiGlyphs::new(&catalog(&[("like", "👍"), ("like-tone2", "👍🏼"), ("heart", "❤\u{fe0f}")]));
        let found = glyphs.find("a👍🏼b❤\u{fe0f}c👍", &EmojiPicks::new());
        let ranges: Vec<Range<usize>> = found.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(keys(&glyphs, "a👍🏼b❤\u{fe0f}c👍", &EmojiPicks::new()), ["like-tone2", "heart", "like"]);
        assert_eq!(ranges, [1..9, 10..16, 17..21]);
        assert!(glyphs.find("plain text, :shipit: stays text", &EmojiPicks::new()).is_empty());
    }
}
