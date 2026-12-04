//! The mention picker over the composer while an `@query` is typed (the
//! GPUI app's): the people who match (the chat's members, a channel's
//! roster asked for once, everyone known in a chat whose members aren't
//! listed). Up and Down move the choice, Enter or Tab or a click put it
//! in, Escape closes it; a press off it goes where it lands, the list
//! staying for its `@query` as the GPUI app's does. Emoji are the composer's emoji button's (the
//! emoji grid), as in the GPUI app, which has no `:` picker.

use teams_core::util::Mention;
use teams_model::composer::{mention_matches, mention_query, named_people};

use teams_model::emoji_completion::{emoji_closed, emoji_hits, emoji_query, in_code};

use crate::state::{Pane, Teams};

/// The picker's state: where its query starts and the caret was, what it
/// offers, which is chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    /// The byte offset of the `@` in the box's text.
    pub at: usize,
    /// Where the caret was when the picker was made for the text.
    pub caret: usize,
    pub items: Vec<PickerItem>,
    pub selected: usize,
}

/// One row of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerItem {
    /// A person: object id and name.
    Person { id: String, name: String },
    Emoji { id: String, name: String },
}

impl Teams {
    /// Who can be @mentioned in `pane`'s conversation, by name: a
    /// channel's (or its thread's) members once asked for; a 1:1's other
    /// person; a group's members; else everyone known by name (the GPUI
    /// app's `mention_candidates`).
    pub fn mention_candidates(&mut self, pane: Pane) -> Vec<(String, String)> {
        let Some(id) = self.open_id(pane) else { return Vec::new() };
        let me = (self.m.read().me.id.clone(), self.m.read().me.name.clone());
        if let Some(channel) = self.open_channel(pane) {
            self.ensure_channel_members(&channel);
            let mut people: Vec<(String, String)> =
                self.m.read().compose.channel_members.get(&channel).map(|p| p.iter().filter(|(id, _)| *id != me.0).cloned().collect()).unwrap_or_default();
            people.sort_by_key(|a| a.1.to_lowercase());
            people.dedup_by(|a, b| a.0 == b.0);
            return people;
        }
        let names = &self.m.read().sidebar.names;
        let ids: Vec<String> = match self.m.read().sidebar.find(&id) {
            Some(c) if c.user_id.is_some() => c.user_id.clone().into_iter().collect(),
            Some(c) if !c.member_ids.is_empty() => c.member_ids.clone(),
            _ => names.keys().filter(|k| **k != me.0).cloned().collect(),
        };
        named_people(ids, names, (&me.0, &me.1))
    }

    /// The channel open in `pane` (a thread's too), when it is one.
    fn open_channel(&self, pane: Pane) -> Option<String> {
        let id = self.open_id(pane)?;
        let channel = id.split(";messageid=").next().unwrap_or(&id);
        self.m.read().sidebar.team_of(channel).is_some().then(|| channel.to_owned())
    }

    /// A conversation opened in `pane`: a channel's roster is asked for
    /// now (the GPUI app's `select_conversation`), so its first `@` has
    /// the people to offer.
    pub(super) fn channel_opened(&mut self, pane: Pane) {
        if let Some(channel) = self.open_channel(pane) {
            self.ensure_channel_members(&channel);
        }
    }

    /// Ask for `channel`'s members once, for its picker, as the web
    /// client's picker reads them: the chat service's thread members (a
    /// read), named through the profile lookup (a read sent as a POST).
    fn ensure_channel_members(&mut self, channel: &str) {
        if self.m.read().compose.channel_members.contains_key(channel) || !self.m.write().compose.members_asked.insert(channel.to_owned()) {
            return;
        }
        let (c, done) = (channel.to_owned(), channel.to_owned());
        self.svc.spawn(
            move |client| async move {
                let ids = client.thread_members(&c).await?;
                let mris: Vec<String> = ids.iter().map(|id| format!("8:orgid:{id}")).collect();
                let names = client.fetch_profiles(&mris).await.unwrap_or_default();
                anyhow::Ok(ids.into_iter().map(|id| (names.get(&format!("8:orgid:{id}")).cloned().unwrap_or_default(), id)).collect::<Vec<_>>())
            },
            move |s: &mut Teams, result, _| s.on_channel_members(&done, result),
        );
    }

    /// A channel's members, `(name, object id)`: those without a name
    /// take the one the sidebar knows, those with none at all are left
    /// out, and a picker open on the channel fills in.
    pub fn on_channel_members(&mut self, channel: &str, result: anyhow::Result<Vec<(String, String)>>) -> bool {
        self.m.write().compose.members_asked.remove(channel);
        let people = match result {
            Ok(people) => people,
            Err(e) => {
                log::warn!("channel members for {channel}: {e:#}");
                return false;
            }
        };
        let people: Vec<(String, String)> = {
            let m = self.m.read();
            let names = &m.sidebar.names;
            people
                .into_iter()
                .filter_map(|(name, id)| {
                    let name = if name.is_empty() { names.get(&id).cloned().unwrap_or_default() } else { name };
                    (!name.is_empty()).then_some((id, name))
                })
                .collect()
        };
        self.learn_names(people.clone());
        self.m.write().compose.channel_members.insert(channel.to_owned(), people);
        for pane in Pane::ALL {
            self.update_picker(pane);
        }
        true
    }

    /// Recognize the names that are pasted or inserted into the composer.
    pub fn note_named_mentions(&mut self, pane: Pane, words: &str) {
        if !words.contains('@') {
            return;
        }
        let candidates = self.mention_candidates(pane);
        let mentions = &mut self.composer_mut(pane).mentions;
        for mention in teams_model::composer::mentions_named(words, &candidates) {
            if !mentions.iter().any(|have| have.name == mention.name && have.mri == mention.mri) {
                mentions.push(mention);
            }
        }
    }

    /// The picker from the box's text and caret: an `@query` offers the
    /// people it matches; anything else closes it.
    pub fn update_picker(&mut self, pane: Pane) {
        let (text, caret) = {
            let edit = &self.composer(pane).edit;
            (edit.text.clone(), edit.focus)
        };
        let mention = mention_query(&text, caret).map(|(at, q)| (at, q.to_owned()));
        let picker = mention.and_then(|(at, query)| {
            let candidates = self.mention_candidates(pane);
            let picked: &[Mention] = &self.composer(pane).mentions;
            mention_matches(candidates, &query, picked).map(|people| Picker {
                at,
                caret,
                items: people.into_iter().map(|(id, name)| PickerItem::Person { id, name }).collect(),
                selected: 0,
            })
        }).or_else(|| self.emoji_picker(&text, caret));
        // The choice stays on the same row while the list stays the same.
        let c = self.composer_mut(pane);
        let picker = match (c.picker.take(), picker) {
            (Some(old), Some(mut new)) if old.items == new.items => {
                new.selected = old.selected;
                Some(new)
            }
            (_, new) => new,
        };
        c.picker = picker;
        if let Some(items) = self.composer(pane).picker.as_ref().map(|p| p.items.clone()) {
            self.want_picker_art(pane, &items);
        }
    }

    /// The people's pictures, from the image loader.
    fn want_picker_art(&mut self, pane: Pane, items: &[PickerItem]) {
        let pics: Vec<crate::media::Pic> = items
            .iter()
            .map(|item| match item {
                PickerItem::Person { id, .. } => crate::media::Pic::Avatar(id.clone()),
                PickerItem::Emoji { id, .. } => crate::reactions::reaction_pic(id),
            })
            .collect();
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(crate::media::Region::Picker(pane), pics);
    }

    /// Move the picker's choice `delta` rows, round the ends.
    pub fn move_picker(&mut self, pane: Pane, delta: isize) {
        if let Some(p) = &mut self.composer_mut(pane).picker {
            let n = p.items.len() as isize;
            p.selected = (p.selected as isize + delta).rem_euclid(n.max(1)) as usize;
        }
    }

    /// Whether the picker is up for the `@query` the caret ends now. One
    /// the caret has moved from since (a click or a key moving it changes
    /// no text, so the picker wasn't made again) closes here, its keys the
    /// box's again, so a pick never replaces the text the caret moved over.
    pub(crate) fn picker_current(&mut self, pane: Pane) -> bool {
        let c = self.composer_mut(pane);
        let Some(caret) = c.picker.as_ref().map(|p| p.caret) else { return false };
        if c.edit.focus == caret {
            return true;
        }
        c.picker = None;
        false
    }

    /// A press on the mention list's row for person `id`: put in.
    pub fn pick_mention(&mut self, pane: Pane, id: &str) {
        let ix = self.composer(pane).picker.as_ref().and_then(|p| p.items.iter().position(|item| matches!(item, PickerItem::Person { id: who, .. } | PickerItem::Emoji { id: who, .. } if who == id)));
        if let Some(ix) = ix {
            self.pick(pane, ix);
        }
    }

    /// Put the picker's `ix`th row in over its query: a person as `@Name `
    /// (remembered for the send). A picker the caret has left puts nothing
    /// in.
    pub fn pick(&mut self, pane: Pane, ix: usize) {
        if !self.picker_current(pane) {
            return;
        }
        let Some(picker) = self.composer_mut(pane).picker.take() else { return };
        let Some(item) = picker.items.get(ix).cloned() else { return };
        let caret = self.composer(pane).edit.focus.max(picker.at);
        let insert = match item {
            PickerItem::Person { id, name } => {
                let c = self.composer_mut(pane);
                if !c.mentions.iter().any(|m| m.name == name) {
                    c.mentions.push(Mention::person(name.clone(), format!("8:orgid:{id}")));
                }
                format!("@{name} ")
            }
            PickerItem::Emoji { id, .. } => self.composed_emoji(&id),
        };
        let c = self.composer_mut(pane);
        c.edit.set_selection(picker.at, caret);
        c.edit.insert(&insert);
        c.edit.focused = true;
        self.composer_changed(pane);
    }

    fn emoji_picker(&self, text: &str, caret: usize) -> Option<Picker> {
        let (at, query) = emoji_query(text, caret).filter(|(at, _)| !in_code(text, *at))?;
        let model = self.m.read();
        let book = &model.emoji;
        let emojis = book.custom.iter().chain(book.catalog.iter().flat_map(|category| &category.emoticons));
        let hits = emoji_hits(&query.to_ascii_lowercase(), emojis, 10);
        if hits.is_empty() {
            return None;
        }
        Some(Picker { at, caret, items: hits.into_iter().map(|hit| PickerItem::Emoji { id: hit.key, name: hit.name }).collect(), selected: 0 })
    }

    pub(super) fn complete_emoji(&mut self, pane: Pane) {
        let composer = self.composer(pane);
        let words = composer.edit.text.clone();
        if composer.completed_shortcode.as_ref() == Some(&words) {
            return;
        }
        let end = composer.edit.focus;
        let Some((start, name)) = emoji_closed(&words, end).filter(|(start, _)| !in_code(&words, *start)) else { return };
        let result = {
            let model = self.m.read();
            let catalog = model.emoji.catalog.iter().flat_map(|category| &category.emoticons);
            emoji_hits(&name.to_ascii_lowercase(), catalog, 1).into_iter().find(|hit| hit.name.eq_ignore_ascii_case(name))
        };
        if let Some(result) = result {
            let emoji = self.composed_emoji(&result.key);
            let composer = self.composer_mut(pane);
            composer.completed_shortcode = Some(words);
            composer.edit.undo_group(|edit| {
                edit.set_selection(start, end);
                edit.insert(&emoji);
            });
        }
    }

    fn composed_emoji(&self, key: &str) -> String {
        if let Some((name, _)) = key.split_once(';') {
            return format!(":{name}:");
        }
        let model = self.m.read();
        let glyph = model.emoji.typed(key);
        model.emoji.glyphs.marked(&glyph, key)
    }

    /// The emoji picked in the emoji grid for the composer (M8's picker):
    /// into the box at the caret, as the GPUI app's
    /// `insert_emoji_into_composer`; a custom emoji (`<name>;<document>`)
    /// as its `:name:`.
    pub fn insert_emoji_into_composer(&mut self, pane: Pane, key: &str, glyph: &str) {
        let text = match key.split_once(';') {
            Some((name, _)) => format!(":{name}:"),
            None => self.m.read().emoji.glyphs.marked(glyph, key),
        };
        let c = self.composer_mut(pane);
        c.edit.insert(&text);
        c.edit.focused = true;
        self.composer_changed(pane);
    }
}
