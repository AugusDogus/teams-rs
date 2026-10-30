//! The tenant's custom emoji, from the GPUI app's cache
//! (`custom-emoji.json`, read only): one typed as its `:name:` goes out as
//! its picture (`custom_emoji_to_teams_markup`), as the GPUI app sends it.
//! The composer reaches emoji through its emoji button's grid, as the GPUI
//! app's does; there is no `:` picker.

use teams_core::api::models::{EmojiCatalog, Emoticon};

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

#[cfg(test)]
mod tests {
    use super::*;
    use teams_core::api::models::EmojiCategory;

    #[test]
    fn deleted_custom_emoji_are_left_out() {
        let emoticon = |id: &str, is_deleted: bool| Emoticon { id: id.into(), is_deleted, ..Emoticon::default() };
        let custom = EmojiCatalog { categories: vec![EmojiCategory { emoticons: vec![emoticon("shipit;doc1", false), emoticon("gone;doc2", true)], ..EmojiCategory::default() }] };
        let ids: Vec<String> = EmojiTable::new(Some(custom)).custom.into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["shipit;doc1"]);
    }
}
