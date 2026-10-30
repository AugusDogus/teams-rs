//! The emoji the composer's `:` picker offers: the tenant's custom emoji,
//! then the Teams catalog, from the GPUI app's cache (`custom-emoji.json`,
//! `emoji-catalog.json`, read only). A query matches as the GPUI app's
//! emoji picker searches (`emoji_picker_rows`): a key, description,
//! shortcut or keyword holding it. A catalog emoji goes into the text as
//! its glyph, the one picked kept for the send; a custom one as its
//! `:name:`, which the send makes its picture
//! (`custom_emoji_to_teams_markup`) and a rich box draws as a chip.
//!
//! The picker itself is this port's: the GPUI app reaches emoji through
//! its picker only, which this build doesn't draw yet (M8); its search
//! rules are the same.

use std::ops::Range;

use teams_core::api::models::{EmojiCatalog, Emoticon};

/// How many emoji the picker lists at most.
pub const PICKS: usize = 8;
/// How many characters after the `:` before the picker opens, as chat
/// apps wait so a time (`10:30`) or a smiley (`:)`) doesn't open it.
const MIN_QUERY: usize = 2;

/// The emoji known to the composer, custom first.
#[derive(Clone, Debug, Default)]
pub struct EmojiTable {
    pub custom: Vec<Emoticon>,
    pub catalog: Vec<Emoticon>,
}

/// One emoji the picker offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiChoice {
    /// The catalog's key, or a custom emoji's `<name>;<document id>`.
    pub key: String,
    /// What goes into the text: the glyph, or `:name:`.
    pub insert: String,
    /// What the picker labels it with.
    pub label: String,
    pub custom: bool,
}

impl EmojiTable {
    /// The table from the catalog and the tenant's custom emoji (those
    /// deleted left out).
    pub fn new(catalog: Option<EmojiCatalog>, custom: Option<EmojiCatalog>) -> EmojiTable {
        let all = |c: Option<EmojiCatalog>| c.map(|c| c.categories.into_iter().flat_map(|c| c.emoticons).collect::<Vec<_>>()).unwrap_or_default();
        let custom = all(custom).into_iter().filter(|e| !e.is_deleted).collect();
        // Only the catalog's emoji with a glyph can be typed.
        let catalog = all(catalog).into_iter().filter(|e| e.unicode.is_some()).collect();
        EmojiTable { custom, catalog }
    }

    /// The emoji matching `query` (by key, description, shortcut or
    /// keyword), custom first, at most [`PICKS`].
    pub fn matches(&self, query: &str) -> Vec<EmojiChoice> {
        let q = query.to_lowercase();
        let hit = |e: &&Emoticon| {
            e.id.to_lowercase().contains(&q)
                || e.description.to_lowercase().contains(&q)
                || e.shortcuts.iter().any(|s| s.to_lowercase().contains(&q))
                || e.keywords.iter().any(|k| k.to_lowercase().contains(&q))
        };
        let custom = self.custom.iter().filter(hit).map(|e| {
            let name = custom_name(e);
            EmojiChoice { key: e.id.clone(), insert: format!(":{name}:"), label: format!(":{name}:"), custom: true }
        });
        let catalog = self.catalog.iter().filter(hit).filter_map(|e| {
            let glyph = e.unicode.clone()?;
            let label = if e.description.is_empty() { e.id.clone() } else { e.description.clone() };
            Some(EmojiChoice { key: e.id.clone(), insert: glyph, label, custom: false })
        });
        custom.chain(catalog).take(PICKS).collect()
    }

    /// Each `:name:` of a custom emoji in `text`, with its key: what a
    /// rich box draws as a chip, and the send makes a picture.
    pub fn custom_spans(&self, text: &str) -> Vec<(Range<usize>, String)> {
        let mut out = Vec::new();
        if self.custom.is_empty() {
            return out;
        }
        let mut from = 0;
        while let Some(open) = text[from..].find(':').map(|i| i + from) {
            let after = &text[open + 1..];
            let len = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
            let name = &after[..len];
            let found = (len > 0 && after[len..].starts_with(':')).then(|| self.custom.iter().find(|e| custom_name(e) == name || e.shortcuts.iter().any(|s| s == name))).flatten();
            match found {
                Some(e) => {
                    let end = open + 1 + len + 1;
                    out.push((open..end, e.id.clone()));
                    from = end;
                }
                None => from = open + 1,
            }
        }
        out
    }
}

/// A custom emoji's name: its first shortcut, else its key's name.
fn custom_name(e: &Emoticon) -> &str {
    e.shortcuts.first().map(String::as_str).unwrap_or_else(|| e.id.split(';').next().unwrap_or(&e.id))
}

/// The `:query` the caret at byte `cursor` ends: a `:` at the start of a
/// line or after whitespace, then at least two letters, digits, `_`, `+`
/// or `-` up to the caret, as `(offset of the ':', query)`.
pub fn emoji_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let start = before.rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')))?;
    if before[start..].chars().next() != Some(':') {
        return None;
    }
    if start > 0 && !before[..start].ends_with(char::is_whitespace) {
        return None;
    }
    let query = &before[start + 1..];
    (query.len() >= MIN_QUERY).then_some((start, query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_core::api::models::EmojiCategory;

    fn emoticon(id: &str, unicode: Option<&str>, description: &str, shortcuts: &[&str]) -> Emoticon {
        Emoticon {
            id: id.into(),
            description: description.into(),
            shortcuts: shortcuts.iter().map(|s| s.to_string()).collect(),
            unicode: unicode.map(str::to_owned),
            ..Emoticon::default()
        }
    }

    fn table() -> EmojiTable {
        let catalog = EmojiCatalog {
            categories: vec![EmojiCategory {
                emoticons: vec![emoticon("smile", Some("🙂"), "Smile", &["(smile)"]), emoticon("party", Some("🥳"), "Party", &[]), emoticon("nofont", None, "Smile too", &[])],
                ..EmojiCategory::default()
            }],
        };
        let custom = EmojiCatalog {
            categories: vec![EmojiCategory {
                emoticons: vec![emoticon("shipit;doc1", None, "", &["shipit"]), Emoticon { is_deleted: true, ..emoticon("smilegone;doc2", None, "", &["smilegone"]) }],
                ..EmojiCategory::default()
            }],
        };
        EmojiTable::new(Some(catalog), Some(custom))
    }

    #[test]
    fn the_query_is_a_colon_at_a_word_start_and_two_letters() {
        assert_eq!(emoji_query("hi :sm", 6), Some((3, "sm")));
        assert_eq!(emoji_query(":party", 6), Some((0, "party")));
        assert_eq!(emoji_query("hi :s", 5), None);
        assert_eq!(emoji_query("at 10:30", 8), None);
        assert_eq!(emoji_query("hi :sm ile", 10), None);
        assert_eq!(emoji_query("plain", 5), None);
    }

    #[test]
    fn matches_are_custom_first_then_the_catalog_with_a_glyph() {
        let t = table();
        let keys = |q: &str| t.matches(q).into_iter().map(|c| c.key).collect::<Vec<_>>();
        assert_eq!(keys("smi"), vec!["smile".to_string()]);
        assert_eq!(keys("i"), vec!["shipit;doc1".to_string(), "smile".to_string()]);
        let ship = &t.matches("ship")[0];
        assert_eq!((ship.insert.as_str(), ship.custom), (":shipit:", true));
        assert_eq!(t.matches("party")[0].insert, "🥳");
    }

    #[test]
    fn a_custom_emojis_name_in_the_text_is_found_whole() {
        let t = table();
        assert_eq!(t.custom_spans("go :shipit: now :nope: :shipit:"), vec![(3..11, "shipit;doc1".to_string()), (23..31, "shipit;doc1".to_string())]);
        assert!(t.custom_spans("no :smilegone: here").is_empty());
    }
}
