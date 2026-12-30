//! The emoji picker and reaction art, apart from any UI: the CDN picture a
//! reaction key is drawn with, the character it types as, the reactions
//! offered first, and the picker's sections, searched or not. Each app
//! draws the keys these give it with its own pictures.

use std::collections::HashMap;

use crate::api::models::{EmojiCategory, Emoticon};
use crate::html::{emoticon_asset_url, split_tone, toned_glyph};
use crate::reactions::{reaction_fallback, REACTION_SET};

/// Cells in a row of the picker's grid.
pub const PICKER_COLS: usize = 9;
/// A row of the picker's grid (and a section's header), in points.
pub const PICKER_ROW: f32 = 34.;
/// The picker cell that makes a new custom emoji.
pub const ADD_CUSTOM_EMOJI: &str = "+custom";
/// How many reactions the recent list keeps.
pub const RECENT_KEPT: usize = 48;
/// Default number of quick reactions on the message hover bar and menu.
pub const DEFAULT_QUICK_REACTIONS: usize = 6;
/// Maximum configurable pinned quick reaction slots.
pub const MAX_QUICK_REACTIONS: usize = 8;

/// The CDN's static 40 px frame of a Fluent emoji. A reaction's `like` is
/// drawn as the plain thumb (`yes`, what a message's thumbs up is): the
/// CDN's `like` emoticon is a face giving a thumbs up, which is not what
/// the official client shows for the reaction. A call's `applause` is a
/// shortcut, not an emoticon: its art is `clappinghands`'s.
pub fn emoticon_art_url(key: &str) -> String {
    emoticon_asset_url(&reaction_art_key(key), "40_f")
}

/// The emoticon whose pictures a reaction is drawn with (see
/// [`emoticon_art_url`]).
pub fn reaction_art_key(key: &str) -> String {
    match split_tone(key) {
        ("like", Some(n)) => format!("yes-tone{n}"),
        ("like", None) => "yes".to_string(),
        ("applause", tone) => format!("clappinghands{}", tone.map(|n| format!("-tone{n}")).unwrap_or_default()),
        _ => key.to_string(),
    }
}

/// A key's Unicode from `unicode` (the catalog's), a toned key's from its
/// base with the tone's modifier, else the built-in set's, else a thumb.
pub fn glyph_for(unicode: &HashMap<String, String>, key: &str) -> String {
    if let Some(g) = unicode.get(key) {
        return g.clone();
    }
    let (base, tone) = split_tone(key);
    let glyph = unicode.get(base).cloned().unwrap_or_else(|| reaction_fallback(base).to_string());
    match tone {
        Some(n) => toned_glyph(&glyph, n),
        None => glyph,
    }
}

/// The character a reaction key draws as, from `catalog` (the built-in
/// set before it loads). Two keys can share one: "like" and "yes" are both
/// a thumbs up.
pub fn reaction_glyph(catalog: &[EmojiCategory], key: &str) -> Option<String> {
    let (base, tone) = split_tone(key);
    let glyph = catalog
        .iter()
        .flat_map(|c| c.emoticons.iter())
        .find(|e| e.id == base)
        .and_then(|e| e.unicode.clone())
        .or_else(|| REACTION_SET.iter().find(|(k, _)| *k == base).map(|(_, g)| g.to_string()))?;
    Some(match tone {
        Some(n) => toned_glyph(&glyph, n),
        None => glyph,
    })
}

/// The first `n` keys whose pictures differ: a key with no known picture
/// stands for itself.
pub fn distinct_by_glyph<'a>(keys: impl Iterator<Item = &'a str>, glyph: impl Fn(&str) -> Option<String>, n: usize) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for key in keys {
        if out.len() >= n {
            break;
        }
        let picture = glyph(key).unwrap_or_else(|| key.to_string());
        if seen.contains(&picture) {
            continue;
        }
        seen.push(picture);
        out.push(key.to_string());
    }
    out
}

/// Quick reactions for the message hover bar and menu: the user's pinned
/// reactions in order (up to [`MAX_QUICK_REACTIONS`], deduplicated by glyph),
/// or the classic six when none are pinned yet.
pub fn quick_reactions(catalog: &[EmojiCategory], pinned: &[String]) -> Vec<String> {
    let keys = distinct_by_glyph(
        pinned.iter().map(String::as_str),
        |k| reaction_glyph(catalog, k),
        MAX_QUICK_REACTIONS,
    );
    if !keys.is_empty() {
        return keys;
    }
    default_pinned_reactions()
}

/// The classic six reactions shown when the user has not customized pins yet.
pub fn default_pinned_reactions() -> Vec<String> {
    REACTION_SET
        .iter()
        .take(DEFAULT_QUICK_REACTIONS)
        .map(|(k, _)| (*k).to_string())
        .collect()
}

/// The three reactions a message's hover bar offers by default in legacy
/// callers: the official client's `recent` list, topped up from local
/// `usage`; each a different picture (the recent list can hold "like" and
/// "yes", both a thumbs up).
pub fn top_reactions(catalog: &[EmojiCategory], recent: &[String], usage: &HashMap<String, u32>) -> Vec<String> {
    let mut fallback: Vec<&'static str> = REACTION_SET.iter().map(|(k, _)| *k).collect();
    fallback.sort_by_key(|k| std::cmp::Reverse(usage.get(*k).copied().unwrap_or(0)));
    distinct_by_glyph(
        recent.iter().map(String::as_str).chain(fallback),
        |k| reaction_glyph(catalog, k),
        3,
    )
}

/// `key` used just now: first in `recent`, which keeps [`RECENT_KEPT`].
pub fn note_recent(recent: &mut Vec<String>, key: &str) {
    recent.retain(|k| k != key);
    recent.insert(0, key.to_string());
    recent.truncate(RECENT_KEPT);
}

/// A section of the picker: its title and its emoji, by key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub keys: Vec<String>,
}

/// The picker's sections for `query`. Without one, the recent reactions,
/// the tenant's custom emoji with the cell that makes a new one, and the
/// catalog's categories (the built-in set while the catalog is empty);
/// with one, whatever matches by key, name, shortcut or keyword, custom
/// emoji first, up to twelve rows of it.
pub fn picker_sections(query: &str, catalog: &[EmojiCategory], custom: &[Emoticon], recent: &[String]) -> Vec<Section> {
    let q = query.trim().to_lowercase();
    let section = |title: &str, keys: Vec<String>| Section { title: title.to_string(), keys };
    let mut sections = Vec::new();
    if q.is_empty() {
        let recent = distinct_by_glyph(recent.iter().map(String::as_str), |k| reaction_glyph(catalog, k), PICKER_COLS * 2);
        if !recent.is_empty() {
            sections.push(section("Recent", recent));
        }
        // Custom emoji go into a message as `:name:`, which the send turns
        // into their picture.
        let mut mine: Vec<String> = custom.iter().map(|e| e.id.clone()).collect();
        mine.push(ADD_CUSTOM_EMOJI.to_string());
        sections.push(section("Custom emoji", mine));
        if catalog.is_empty() {
            sections.push(section("Reactions", REACTION_SET.iter().map(|(k, _)| k.to_string()).collect()));
        }
        for c in catalog {
            sections.push(section(&c.title, c.emoticons.iter().map(|e| e.id.clone()).collect()));
        }
    } else {
        let matches = |e: &Emoticon| {
            e.id.to_lowercase().contains(&q)
                || e.description.to_lowercase().contains(&q)
                || e.shortcuts.iter().any(|s| s.to_lowercase().contains(&q))
                || e.keywords.iter().any(|k| k.to_lowercase().contains(&q))
        };
        let found: Vec<String> = custom
            .iter()
            .chain(catalog.iter().flat_map(|c| c.emoticons.iter()))
            .filter(|e| matches(e))
            .take(PICKER_COLS * 12)
            .map(|e| e.id.clone())
            .collect();
        let title = if found.is_empty() { "No matches" } else { "Results" };
        sections.push(section(title, found));
    }
    sections
}

/// A row of the picker's grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerRow {
    Header(String),
    /// Up to [`PICKER_COLS`] emoji, by key.
    Cells(Vec<String>),
}

/// `sections` as the grid's rows: each header, then its emoji a row of
/// [`PICKER_COLS`] at a time.
pub fn picker_rows(sections: Vec<Section>) -> Vec<PickerRow> {
    let mut rows = Vec::new();
    for s in sections {
        rows.push(PickerRow::Header(s.title));
        for chunk in s.keys.chunks(PICKER_COLS) {
            rows.push(PickerRow::Cells(chunk.to_vec()));
        }
    }
    rows
}

/// Teams' emoji table (`assets/emoji/shortcuts.tsv`: a shortcut, the
/// emoticon it types, its Unicode, a line each, as the web client's
/// metadata has them) as one category of emoticons in the table's order,
/// each with every shortcut that types it: the picker's emoji before the
/// catalog is read.
pub fn shortcut_category(tsv: &str, title: &str) -> EmojiCategory {
    let mut emoticons: Vec<Emoticon> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for line in tsv.lines() {
        let mut fields = line.split('\t');
        let (Some(shortcut), Some(id), Some(unicode)) = (fields.next(), fields.next(), fields.next()) else { continue };
        if id.is_empty() {
            continue;
        }
        let ix = *at.entry(id.to_string()).or_insert_with(|| {
            emoticons.push(Emoticon { id: id.to_string(), unicode: Some(unicode.to_string()), ..Emoticon::default() });
            emoticons.len() - 1
        });
        if shortcut != id {
            emoticons[ix].shortcuts.push(shortcut.to_string());
        }
    }
    EmojiCategory { id: String::new(), title: title.to_string(), emoticons }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_that_draw_alike_count_once() {
        let glyph = |k: &str| match k {
            "like" | "yes" => Some("👍".to_string()),
            "heart" => Some("❤️".to_string()),
            _ => None,
        };
        let keys = ["heart", "like", "yes", "custom;1", "custom;1", "laugh"];
        assert_eq!(distinct_by_glyph(keys.into_iter(), glyph, 3), vec!["heart", "like", "custom;1"]);
        assert_eq!(distinct_by_glyph(keys.into_iter(), glyph, 10), vec!["heart", "like", "custom;1", "laugh"]);
    }

    #[test]
    fn a_like_reaction_draws_the_plain_thumb() {
        assert!(emoticon_art_url("like").ends_with("/emoticons/yes/default/40_f.png"));
        assert!(emoticon_art_url("like-tone3").ends_with("/emoticons/yes/default/40_f_s4.png"));
        assert!(emoticon_art_url("heart").ends_with("/emoticons/heart/default/40_f.png"));
    }

    #[test]
    fn a_call_applause_draws_the_clapping_hands() {
        // The CDN has no `applause` (404, checked 2026-10-28).
        assert!(emoticon_art_url("applause").ends_with("/emoticons/clappinghands/default/40_f.png"));
    }

    fn emoticon(id: &str, unicode: &str, shortcuts: &[&str]) -> Emoticon {
        Emoticon { id: id.into(), unicode: Some(unicode.into()), shortcuts: shortcuts.iter().map(|s| s.to_string()).collect(), ..Emoticon::default() }
    }

    #[test]
    fn the_picker_lists_recent_custom_then_the_catalog_and_searches_them_all() {
        let catalog = vec![EmojiCategory {
            id: "smileys".into(),
            title: "Smileys".into(),
            emoticons: vec![emoticon("smile", "🙂", &[":)"]), emoticon("laugh", "😆", &[":D"]), emoticon("yes", "👍", &["(y)"])],
        }];
        let custom = vec![Emoticon { id: "partyparrot;0-doc".into(), description: "Party parrot".into(), ..Emoticon::default() }];
        let recent = vec!["like".to_string(), "yes".to_string(), "laugh".to_string()];
        let sections = picker_sections("", &catalog, &custom, &recent);
        let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Recent", "Custom emoji", "Smileys"]);
        assert_eq!(sections[0].keys, ["like", "laugh"], "like and yes are one thumbs up");
        assert_eq!(sections[1].keys, ["partyparrot;0-doc", ADD_CUSTOM_EMOJI]);
        let found = picker_sections(" :D ", &catalog, &custom, &recent);
        assert_eq!(found, vec![Section { title: "Results".into(), keys: vec!["laugh".into()] }]);
        let parrot = picker_sections("parrot", &catalog, &custom, &recent);
        assert_eq!(parrot[0].keys, ["partyparrot;0-doc"]);
        assert_eq!(picker_sections("zzz", &catalog, &custom, &recent)[0].title, "No matches");
        // Before the catalog: the built-in set.
        let bare = picker_sections("", &[], &[], &[]);
        assert_eq!(bare.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Custom emoji", "Reactions"]);
        let rows = picker_rows(bare);
        assert_eq!(rows[0], PickerRow::Header("Custom emoji".into()));
        assert!(matches!(&rows[3], PickerRow::Cells(keys) if keys.len() == PICKER_COLS));
    }

    #[test]
    fn the_hover_bar_offers_the_recent_three_topped_up_by_use() {
        let usage: HashMap<String, u32> = [("sad".to_string(), 5), ("heart".to_string(), 2)].into();
        assert_eq!(top_reactions(&[], &[], &usage), ["sad", "heart", "like"]);
        let recent = vec!["heart".to_string()];
        assert_eq!(top_reactions(&[], &recent, &usage), ["heart", "sad", "like"]);
        let mut recent = vec!["a".to_string(), "b".to_string()];
        note_recent(&mut recent, "b");
        assert_eq!(recent, ["b", "a"]);
    }

    #[test]
    fn quick_reactions_defaults_to_classic_six_and_preserves_pinned_order() {
        assert_eq!(
            quick_reactions(&[], &[]),
            ["like", "heart", "laugh", "surprised", "sad", "angry"]
        );
        let pinned = vec!["fire".to_string(), "like".to_string()];
        assert_eq!(quick_reactions(&[], &pinned), ["fire", "like"]);
        let nine: Vec<String> = (0..9).map(|i| format!("k{i}")).collect();
        assert_eq!(quick_reactions(&[], &nine).len(), MAX_QUICK_REACTIONS);
    }

    #[test]
    fn the_shortcut_table_is_one_emoticon_per_key_with_its_shortcuts() {
        let tsv = "smile\tsmile\t🙂\n:)\tsmile\t🙂\n:D\tlaugh\t😆\nbad line\n";
        let c = shortcut_category(tsv, "Emoji");
        assert_eq!(c.emoticons.len(), 2);
        assert_eq!(c.emoticons[0].id, "smile");
        assert_eq!(c.emoticons[0].shortcuts, [":)"]);
        assert_eq!(c.emoticons[1].unicode.as_deref(), Some("😆"));
    }
}
