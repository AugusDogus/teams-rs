//! Reactions and emoji, as the GPUI app has them (`src/ui/app/reactions.rs`):
//! the emoji the window knows (the Fluent catalog, the tenant's custom
//! emoji, the recent reactions and how often each was used here), each
//! reaction's art (a bundled still, the CDN's frame, a custom emoji's
//! picture), and a reaction toggled on a message. The chips under a
//! message are `chips.rs`, its hover bar `toolbar.rs`, the emoji grid
//! `picker.rs`.
//!
//! The emoji come from the GPUI app's cache (`emoji-catalog.json`,
//! `custom-emoji.json`, `reaction-usage.json`), Teams' shortcut table
//! standing for the catalog until one is had; then from the service (the
//! catalog when the cached one is a week old, the custom emoji and the
//! recent reactions every start). The live copy keeps them there as the
//! GPUI app does (`media::keep`); an observer only reads them.
//!
//! A reaction changes the service: an observer's client takes it only in
//! the notes chat (`teams_core::api::gate`), so elsewhere the window
//! changes nothing and says so in the toast.

pub mod chips;
pub(crate) mod local;
pub mod new_emoji;
pub mod picker;
pub mod popup;
pub mod toolbar;

use std::collections::HashMap;
use std::time::Duration;

use teams_core::api::models::{EmojiCatalog, EmojiCategory, Emoticon};
use teams_model::emoji;

use crate::media::{Pic, Region};
use crate::gate::MessageWrite;
use crate::services::Cache;
use crate::state::{History, Pane, Teams};

pub use chips::PeopleHover;
pub use picker::PickerUi;
pub use toolbar::{Bar, MsgHover};

/// The classic six and the call picker's applause, ready before the network.
const BUNDLED: [(&str, &[u8]); 7] = [
    ("like", include_bytes!("../../../assets/emoji/like.png")),
    ("heart", include_bytes!("../../../assets/emoji/heart.png")),
    ("laugh", include_bytes!("../../../assets/emoji/laugh.png")),
    ("surprised", include_bytes!("../../../assets/emoji/surprised.png")),
    ("sad", include_bytes!("../../../assets/emoji/sad.png")),
    ("angry", include_bytes!("../../../assets/emoji/angry.png")),
    ("applause", include_bytes!("../../../assets/emoji/applause.png")),
];

/// Teams' emoji table, the picker's emoji until a catalog is had.
const SHORTCUTS: &str = include_str!("../../../assets/emoji/shortcuts.tsv");

/// How old the cached catalog may be before the service's is asked for
/// (the GPUI app's week).
const CATALOG_FRESH: Duration = Duration::from_secs(7 * 86_400);

/// The bundled picture of reaction `key`.
pub fn bundled(key: &str) -> Option<&'static [u8]> {
    let key = if key == "clappinghands" { "applause" } else { key };
    BUNDLED.iter().find(|(k, _)| *k == key).map(|(_, png)| *png)
}

/// The bundled art, by its picture keys.
pub fn bundled_art() -> impl Iterator<Item = (Pic, &'static [u8])> {
    BUNDLED.iter().map(|(key, png)| (Pic::Reaction((*key).to_owned()), *png))
}

/// A custom emoji key ends in a private media identifier.
pub(crate) fn emoji_name(key: &str) -> &str {
    key.split_once(';').map_or(key, |(name, _)| name)
}

/// Push a disk-cached or freshly fetched catalog into the process-global
/// HTML emoji table so outgoing markup agrees with the composer's marks.
pub(crate) fn sync_emoji_table(cache: &Cache, catalog: &EmojiCatalog) {
    if matches!(cache, Cache::Disk(_)) {
        teams_model::html::set_emoji_table(
            catalog
                .categories
                .iter()
                .flat_map(|c| c.emoticons.iter())
                .filter_map(|e| e.unicode.clone().map(|u| (u, e.id.clone(), e.description.clone())))
                .collect(),
        );
    }
}

/// The picture reaction `key` is drawn with: a custom emoji's own, else
/// the Fluent art.
pub fn reaction_pic(key: &str) -> Pic {
    if key.contains(';') { Pic::CustomEmoji(key.to_owned()) } else { Pic::Reaction(key.to_owned()) }
}

/// The window's own state for reactions: the hover bar's message, the
/// chip whose list is open, the emoji picker's search.
#[derive(Default)]
pub struct ReactUi {
    /// By [`Pane`]: the message the pointer is over, for its hover bar.
    pub hover: [Option<MsgHover>; Pane::COUNT],
    pub people: PeopleHover,
    pub picker: PickerUi,
    pub(crate) local: local::Local,
    /// A custom emoji being made from the picker's `+` (`new_emoji`), and
    /// its name's field.
    pub new_emoji: Option<new_emoji::NewEmoji>,
    pub new_emoji_name: rune::TextEdit,
}

/// The emoji the window knows.
pub struct EmojiBook {
    /// The Fluent catalog's categories, in the official picker's order.
    pub catalog: Vec<EmojiCategory>,
    /// Where the catalog came from.
    pub catalog_from: CatalogFrom,
    /// The tenant's custom emoji, deleted ones left out.
    pub custom: Vec<Emoticon>,
    /// Picture lookups depend on both catalogs, but not on reaction usage.
    pub(crate) catalog_rev: u64,
    /// The official client's most recently used reactions, newest first
    /// (the `recentReactions` user property).
    pub recent: Vec<String>,
    /// How often each reaction was used, as the GPUI app counted them
    /// (`reaction-usage.json`, read only), and here since.
    pub usage: HashMap<String, u32>,
    /// A catalog key's Unicode.
    pub unicode: HashMap<String, String>,
    /// The catalog's glyphs, for the composer to find in its text and draw
    /// as their pictures.
    pub glyphs: crate::composer::EmojiGlyphs,
    /// Bumped by every change, so what is drawn from it is made again.
    pub rev: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogFrom {
    /// Teams' shortcut table: nothing cached, nothing fetched yet.
    Table,
    /// The GPUI app's cache, this old.
    Cache { age: Option<Duration> },
    Service,
}

impl EmojiBook {
    /// What `cache` holds of the emoji.
    pub fn from_cache(cache: &Cache) -> EmojiBook {
        let mut book = EmojiBook {
            catalog: Vec::new(),
            catalog_from: CatalogFrom::Table,
            custom: Vec::new(),
            catalog_rev: 0,
            recent: Vec::new(),
            usage: cache.load("reaction-usage.json").unwrap_or_default(),
            unicode: HashMap::new(),
            glyphs: crate::composer::EmojiGlyphs::default(),
            rev: 0,
        };
        match cache.load::<EmojiCatalog>("emoji-catalog.json").filter(|c| !c.categories.is_empty()) {
            Some(c) => book.set_catalog(c, CatalogFrom::Cache { age: age(cache, "emoji-catalog.json") }),
            None => book.set_catalog(EmojiCatalog { categories: vec![emoji::shortcut_category(SHORTCUTS, "Emoji")] }, CatalogFrom::Table),
        }
        if let Some(c) = cache.load::<EmojiCatalog>("custom-emoji.json") {
            book.set_custom(c);
        }
        book
    }

    pub fn set_catalog(&mut self, catalog: EmojiCatalog, from: CatalogFrom) {
        self.unicode = catalog.categories.iter().flat_map(|c| &c.emoticons).filter_map(|e| Some((e.id.clone(), e.unicode.clone()?))).collect();
        self.glyphs = crate::composer::EmojiGlyphs::new(&catalog.categories);
        self.catalog = catalog.categories;
        self.catalog_from = from;
        self.catalog_rev += 1;
        self.rev += 1;
    }

    pub fn set_custom(&mut self, catalog: EmojiCatalog) {
        self.custom = catalog.categories.into_iter().flat_map(|c| c.emoticons).filter(|e| !e.is_deleted).collect();
        self.catalog_rev += 1;
        self.rev += 1;
    }

    /// Whether the service's catalog is worth asking for.
    fn catalog_stale(&self) -> bool {
        match self.catalog_from {
            CatalogFrom::Table => true,
            CatalogFrom::Cache { age } => age.is_none_or(|a| a > CATALOG_FRESH),
            CatalogFrom::Service => false,
        }
    }

    /// The pinned quick reactions configured for the hover bar and message menu.
    pub fn quick(&self, pinned: &[String]) -> Vec<String> {
        emoji::quick_reactions(&self.catalog, pinned)
    }

    /// The three reactions the hover bar offers by default.
    pub fn top(&self) -> Vec<String> {
        emoji::top_reactions(&self.catalog, &self.recent, &self.usage)
    }

    /// The character emoji `key` draws as until its art comes: the
    /// catalog's (a toned key's from its base), else what the transcript
    /// knows of it (`reaction_face`); none for a custom emoji, which only
    /// has its picture.
    pub fn glyph(&self, key: &str) -> String {
        if key.contains(';') {
            return String::new();
        }
        let (base, tone) = teams_model::html::split_tone(key);
        match (self.unicode.get(key), self.unicode.get(base), tone) {
            (Some(g), ..) => g.clone(),
            (None, Some(g), Some(n)) => teams_model::html::toned_glyph(g, n),
            _ => crate::transcript::reaction_face(key),
        }
    }

    /// What `key` types as in a message: its Unicode, or `:name:` for a
    /// custom emoji, which the send makes its picture.
    pub fn typed(&self, key: &str) -> String {
        match key.split_once(';') {
            Some((name, _)) => format!(":{name}:"),
            None => emoji::glyph_for(&self.unicode, key),
        }
    }
}

/// How old cache file `name` is, for a cache on disk.
fn age(cache: &Cache, name: &str) -> Option<Duration> {
    match cache {
        Cache::Disk(dir) => std::fs::metadata(dir.join(name)).ok()?.modified().ok()?.elapsed().ok(),
        Cache::Fixtures(_) => None,
    }
}

impl Teams {
    /// Keep the pinned quick reaction pictures warm independently of the scroll range.
    pub(crate) fn want_quick_reactions(&mut self) {
        let pics: Vec<_> = {
            let m = self.m.read();
            m.emoji
                .quick(&m.prefs.quick_reactions_pinned)
                .into_iter()
                .map(|key| reaction_pic(&key))
                .collect()
        };
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::QuickReactions, pics);
    }

    /// The pinned quick reactions for message hover bars and context menus,
    /// always in the user's fixed order (classic six until customized).
    pub(crate) fn quick_reactions(&self) -> Vec<String> {
        let model = self.m.read();
        model.emoji.quick(&model.prefs.quick_reactions_pinned)
    }

    /// Ensure `prefs.quick_reactions_pinned` is materialized before mutating it.
    fn ensure_pinned_quick_reactions(pinned: &mut Vec<String>) {
        if pinned.is_empty() {
            *pinned = emoji::default_pinned_reactions();
        }
    }

    /// Add (or remove if already pinned) an emoji in the user's pinned quick reactions.
    pub fn toggle_pinned_quick_reaction(&mut self, key: &str) {
        {
            let mut m = self.m.write();
            let pinned = &mut m.prefs.quick_reactions_pinned;
            Self::ensure_pinned_quick_reactions(pinned);
            if let Some(pos) = pinned.iter().position(|k| k == key) {
                if pinned.len() > 1 {
                    pinned.remove(pos);
                }
            } else if pinned.len() < emoji::MAX_QUICK_REACTIONS {
                pinned.push(key.to_owned());
            }
        }
        self.want_quick_reactions();
        self.prefs_changed();
    }

    /// Replace pinned slot `index` with `key` (or swap if `key` is already pinned elsewhere).
    pub fn set_pinned_quick_reaction_at(&mut self, index: usize, key: &str) {
        {
            let mut m = self.m.write();
            let pinned = &mut m.prefs.quick_reactions_pinned;
            Self::ensure_pinned_quick_reactions(pinned);
            if index >= pinned.len() {
                if pinned.len() < emoji::MAX_QUICK_REACTIONS && !pinned.iter().any(|k| k == key) {
                    pinned.push(key.to_owned());
                }
            } else if let Some(existing) = pinned.iter().position(|k| k == key) {
                pinned.swap(index, existing);
            } else {
                pinned[index] = key.to_owned();
            }
        }
        self.want_quick_reactions();
        self.prefs_changed();
    }

    /// Move a pinned quick reaction from slot `from` to slot `to` in memory (without saving yet).
    pub(crate) fn reorder_pinned_quick_reaction_live(&mut self, from: usize, to: usize) -> bool {
        let mut m = self.m.write();
        let pinned = &mut m.prefs.quick_reactions_pinned;
        Self::ensure_pinned_quick_reactions(pinned);
        if from >= pinned.len() || to >= pinned.len() || from == to {
            return false;
        }
        let item = pinned.remove(from);
        pinned.insert(to, item);
        true
    }

    /// Reorder a pinned quick reaction by one slot (`delta`: `-1` left, `1` right).
    pub fn move_pinned_quick_reaction(&mut self, index: usize, delta: isize) {
        {
            let mut m = self.m.write();
            let pinned = &mut m.prefs.quick_reactions_pinned;
            Self::ensure_pinned_quick_reactions(pinned);
            let len = pinned.len();
            let Some(next) = index.checked_add_signed(delta).filter(|&n| n < len) else { return };
            pinned.swap(index, next);
        }
        self.prefs_changed();
    }

    /// Reset pinned quick reactions back to the classic six.
    pub fn reset_pinned_quick_reactions(&mut self) {
        self.m.write().prefs.quick_reactions_pinned.clear();
        self.want_quick_reactions();
        self.prefs_changed();
    }

    /// React to message `msg_id` of `pane`'s conversation with `key`, or
    /// take the reaction back (`on` false), as the GPUI app's
    /// `toggle_reaction`: drawn at once, sent, then the conversation read
    /// again. One the service didn't take is undone here: what is read
    /// again is what changed there, which this message did not. Where this
    /// copy may not write, nothing changes and the toast says so.
    pub fn toggle_reaction(&mut self, pane: Pane, msg_id: &str, key: &str, on: bool) {
        let Some(conv_id) = self.open_id(pane) else { return };
        if self.svc.canary().is_some() {
            let what = if on { "reacting to a message" } else { "removing a reaction" };
            let change = teams_core::api::Change::OnMessage { conv: &conv_id, id: msg_id };
            if let Some(refused) = self.svc.write_mode().refusal(what, change) {
                return self.notify(refused.to_string());
            }
        }
        if self.message_write(&conv_id) == MessageWrite::ReadOnly {
            self.refused_here(if on { "Not reacted" } else { "Reaction not taken back" });
            return;
        }
        if on {
            *self.m.write().emoji.usage.entry(key.to_owned()).or_insert(0) += 1;
            self.keep_json("reaction-usage.json", &self.m.read().emoji.usage);
            self.note_recent_reaction(key);
        }
        if !self.set_local_reaction(pane, msg_id, key, on) {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        self.persist_sample(pane, msg_id);
        let (msg, key) = (msg_id.to_owned(), key.to_owned());
        self.svc.spawn(
            {
                let (conv_id, msg, key) = (conv_id.clone(), msg.clone(), key.clone());
                move |client| async move { client.set_reaction(&conv_id, &msg, &key, on).await }
            },
            move |s: &mut Teams, result, _| {
                if let Err(e) = result {
                    log::warn!("reaction not saved: {e:#}");
                    if s.open_id(pane).as_deref() == Some(&conv_id) {
                        s.set_local_reaction(pane, &msg, &key, !on);
                    }
                    s.notify_private(format!("Reaction not saved: {}", crate::status::whole(&e)), "Reaction not saved. Try again.");
                }
                s.load_messages(pane, true);
                true
            },
        );
    }

    /// A manual toggle is optimistic. A feed approval updates the same
    /// chip only after Teams confirms the write.
    pub(crate) fn set_local_reaction(&mut self, pane: Pane, msg_id: &str, key: &str, on: bool) -> bool {
        let mut model = self.m.write();
        let p = &mut model.panes[pane.ix()];
        let Some(conv) = p.conv.as_mut() else { return false };
        let History::Known(messages) = &mut conv.history else { return false };
        let Some(m) = messages.iter_mut().find(|m| m.id == msg_id) else { return false };
        match m.reactions.iter_mut().find(|(k, ..)| k == key) {
            Some((_, count, mine)) => {
                if on && !*mine {
                    *count += 1;
                    *mine = true;
                } else if !on && *mine {
                    *count = count.saturating_sub(1);
                    *mine = false;
                }
            }
            None if on => m.reactions.push((key.to_owned(), 1, true)),
            None => {}
        }
        m.reactions.retain(|(_, count, _)| *count > 0);
        p.rev += 1;
        true
    }

    /// A reaction used: first in the recent list, which the live copy
    /// tells the service of (the official client shows the same list); an
    /// observer keeps it here.
    fn note_recent_reaction(&mut self, key: &str) {
        emoji::note_recent(&mut self.m.write().emoji.recent, key);
        self.m.write().emoji.rev += 1;
        self.want_quick_reactions();
        if !self.svc.live() {
            return;
        }
        let keys = self.m.read().emoji.recent.clone();
        self.svc.spawn(
            move |client| async move { client.set_recent_reactions(&keys).await },
            |_: &mut Teams, result, _| {
                if let Err(e) = result {
                    log::warn!("recent reactions not saved: {e:#}");
                }
                false
            },
        );
    }

    /// The emoji from the service, at the network's start: the recent
    /// reactions and the custom emoji every time, the catalog when the one
    /// read is a week old or none was. All reads; the live copy keeps what
    /// comes (`media::keep`).
    pub fn load_emoji(&mut self) {
        self.svc.spawn(|client| async move { client.get_user_properties().await }, |s: &mut Teams, result, _| s.on_user_properties(result));
        self.svc.spawn(|client| async move { client.custom_emoji().await }, |s: &mut Teams, result, _| s.on_custom_emoji(result));
        if self.m.read().emoji.catalog_stale() {
            self.svc.spawn(|client| async move { client.emoji_catalog().await }, |s: &mut Teams, result, _| s.on_emoji_catalog(result));
        }
    }

    /// The user's properties: their recent reactions (a JSON list in a
    /// string). Whether the view changed.
    pub fn on_user_properties(&mut self, result: anyhow::Result<serde_json::Value>) -> bool {
        let props = match result {
            Ok(props) => props,
            Err(e) => {
                log::warn!("recent reactions not read: {e:#}");
                return false;
            }
        };
        let Some(keys) = props.get("recentReactions").and_then(|r| r.as_str()).and_then(|l| serde_json::from_str::<Vec<String>>(l).ok()) else {
            return false;
        };
        self.m.write().emoji.recent = keys;
        self.m.write().emoji.rev += 1;
        self.want_quick_reactions();
        true
    }

    pub fn on_custom_emoji(&mut self, result: anyhow::Result<EmojiCatalog>) -> bool {
        match result {
            Ok(c) => {
                self.keep_json("custom-emoji.json", &c);
                let mut model = self.m.write();
                model.compose.emoji = crate::composer::EmojiTable::new(Some(c.clone()));
                model.emoji.set_custom(c);
                true
            }
            Err(e) => {
                log::warn!("custom emoji not loaded: {e:#}");
                false
            }
        }
    }

    pub fn on_emoji_catalog(&mut self, result: anyhow::Result<EmojiCatalog>) -> bool {
        match result {
            Ok(c) if !c.categories.is_empty() => {
                self.keep_json("emoji-catalog.json", &c);
                sync_emoji_table(&self.svc.cache, &c);
                self.m.write().emoji.set_catalog(c, CatalogFrom::Service);
                self.want_quick_reactions();
                // The boxes' emoji as the new catalog finds them, their art
                // wanted with no edit (the GPUI app's box asks for it as it
                // next draws).
                for pane in Pane::ALL {
                    self.want_box_art(pane);
                }
                true
            }
            Ok(_) => {
                log::warn!("the emoji catalog came back empty; keeping the one read");
                false
            }
            Err(e) => {
                log::warn!("emoji catalog not loaded: {e:#}");
                false
            }
        }
    }

    /// The keys of the reactions we have on message `msg_id` of `pane`'s
    /// conversation.
    pub fn my_reactions(&self, pane: Pane, msg_id: &str) -> Vec<String> {
        let model = self.m.read();
        let messages = model.panes[pane.ix()].conv.as_ref().map(|c| c.messages()).unwrap_or(&[]);
        messages.iter().find(|m| m.id == msg_id).map(|m| m.reactions.iter().filter(|(_, _, mine)| *mine).map(|(k, ..)| k.clone()).collect()).unwrap_or_default()
    }
}
