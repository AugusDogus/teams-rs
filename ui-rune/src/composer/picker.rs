//! The picker over the composer while an `@query` or a `:query` is typed:
//! the people who match (the GPUI app's mention picker: the chat's
//! members, a channel's roster asked for once, everyone known in a chat
//! whose members aren't listed) or the emoji (`emoji.rs`). Up and Down
//! move the choice, Enter or Tab or a click put it in, Escape closes it.

use teams_core::util::Mention;
use teams_model::composer::{mention_matches, mention_query, named_people};

use super::emoji::{EmojiChoice, emoji_query};
use crate::state::{Pane, Teams};

/// The picker's state: where its query starts, what it offers, which is
/// chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub kind: PickerKind,
    /// The byte offset of the `@` or `:` in the box's text.
    pub at: usize,
    pub items: Vec<PickerItem>,
    pub selected: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerKind {
    Mention,
    Emoji,
}

/// One row of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerItem {
    /// A person: object id and name.
    Person { id: String, name: String },
    Emoji(EmojiChoice),
}

impl Teams {
    /// Who can be @mentioned in `pane`'s conversation, by name: a
    /// channel's (or its thread's) members once asked for; a 1:1's other
    /// person; a group's members; else everyone known by name (the GPUI
    /// app's `mention_candidates`).
    pub fn mention_candidates(&mut self, pane: Pane) -> Vec<(String, String)> {
        let Some(id) = self.open_id(pane).map(str::to_owned) else { return Vec::new() };
        let me = (self.m.me.id.clone(), self.m.me.name.clone());
        let channel = id.split(";messageid=").next().unwrap_or(&id).to_owned();
        if self.m.sidebar.team_of(&channel).is_some() {
            self.ensure_channel_members(&channel);
            let mut people: Vec<(String, String)> =
                self.m.compose.channel_members.get(&channel).map(|p| p.iter().filter(|(id, _)| *id != me.0).cloned().collect()).unwrap_or_default();
            people.sort_by_key(|a| a.1.to_lowercase());
            people.dedup_by(|a, b| a.0 == b.0);
            return people;
        }
        let names = &self.m.sidebar.names;
        let ids: Vec<String> = match self.m.sidebar.find(&id) {
            Some(c) if c.user_id.is_some() => c.user_id.clone().into_iter().collect(),
            Some(c) if !c.member_ids.is_empty() => c.member_ids.clone(),
            _ => names.keys().filter(|k| **k != me.0).cloned().collect(),
        };
        named_people(ids, names, (&me.0, &me.1))
    }

    /// Ask for `channel`'s members once, for its picker, as the web
    /// client's picker reads them: the chat service's thread members (a
    /// read), named through the profile lookup (a read sent as a POST).
    fn ensure_channel_members(&mut self, channel: &str) {
        if self.m.compose.channel_members.contains_key(channel) || !self.m.compose.members_asked.insert(channel.to_owned()) {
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
        self.m.compose.members_asked.remove(channel);
        let people = match result {
            Ok(people) => people,
            Err(e) => {
                log::warn!("channel members for {channel}: {e:#}");
                return false;
            }
        };
        let names = &self.m.sidebar.names;
        let people: Vec<(String, String)> = people
            .into_iter()
            .filter_map(|(name, id)| {
                let name = if name.is_empty() { names.get(&id).cloned().unwrap_or_default() } else { name };
                (!name.is_empty()).then_some((id, name))
            })
            .collect();
        self.learn_names(people.clone());
        self.m.compose.channel_members.insert(channel.to_owned(), people);
        for pane in Pane::ALL {
            self.update_picker(pane);
        }
        true
    }

    /// The picker from the box's text and caret: an `@query` offers the
    /// people it matches, a `:query` the emoji; anything else closes it.
    pub fn update_picker(&mut self, pane: Pane) {
        let (text, caret) = {
            let edit = &self.composer(pane).edit;
            (edit.text.clone(), edit.focus)
        };
        let mention = mention_query(&text, caret).map(|(at, q)| (at, q.to_owned()));
        let picker = match mention {
            Some((at, query)) => {
                let candidates = self.mention_candidates(pane);
                let picked: &[Mention] = &self.composer(pane).mentions;
                mention_matches(candidates, &query, picked).map(|people| Picker {
                    kind: PickerKind::Mention,
                    at,
                    items: people.into_iter().map(|(id, name)| PickerItem::Person { id, name }).collect(),
                    selected: 0,
                })
            }
            None => emoji_query(&text, caret).and_then(|(at, query)| {
                let items: Vec<PickerItem> = self.m.compose.emoji.matches(query).into_iter().map(PickerItem::Emoji).collect();
                (!items.is_empty()).then_some(Picker { kind: PickerKind::Emoji, at, items, selected: 0 })
            }),
        };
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

    /// The emoji rows' art, from the image loader.
    fn want_picker_art(&mut self, pane: Pane, items: &[PickerItem]) {
        let pics: Vec<crate::media::Pic> = items
            .iter()
            .filter_map(|item| match item {
                PickerItem::Emoji(e) if e.custom => Some(crate::media::Pic::CustomEmoji(e.key.clone())),
                PickerItem::Emoji(e) => Some(crate::media::Pic::Emoji(e.key.clone())),
                PickerItem::Person { id, .. } => Some(crate::media::Pic::Avatar(id.clone())),
            })
            .collect();
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.media.show(crate::media::Region::Picker(pane), pics);
    }

    /// Move the picker's choice `delta` rows, round the ends.
    pub fn move_picker(&mut self, pane: Pane, delta: isize) {
        if let Some(p) = &mut self.composer_mut(pane).picker {
            let n = p.items.len() as isize;
            p.selected = (p.selected as isize + delta).rem_euclid(n.max(1)) as usize;
        }
    }

    /// Put the picker's `ix`th row in over its query: a person as `@Name `
    /// (remembered for the send), an emoji as its glyph (the one picked
    /// kept, as the GPUI app's `insert_emoji_into_composer`) or a custom
    /// one's `:name:`.
    pub fn pick(&mut self, pane: Pane, ix: usize) {
        let Some(picker) = self.composer_mut(pane).picker.take() else { return };
        let Some(item) = picker.items.get(ix).cloned() else { return };
        let c = self.composer_mut(pane);
        let caret = c.edit.focus.max(picker.at);
        let insert = match item {
            PickerItem::Person { id, name } => {
                if !c.mentions.iter().any(|m| m.name == name) {
                    c.mentions.push(Mention { name: name.clone(), mri: format!("8:orgid:{id}") });
                }
                format!("@{name} ")
            }
            PickerItem::Emoji(e) => {
                if !e.custom {
                    c.emoji.insert(teams_model::html::bare_glyph(&e.insert), e.key.clone());
                }
                format!("{} ", e.insert)
            }
        };
        c.edit.set_selection(picker.at, caret);
        c.edit.insert(&insert);
        c.edit.focused = true;
        self.composer_changed(pane);
    }

    /// The emoji picked in the emoji grid for the composer (M8's picker):
    /// into the box at the caret, as the GPUI app's
    /// `insert_emoji_into_composer`; a custom emoji (`<name>;<document>`)
    /// as its `:name:`.
    pub fn insert_emoji_into_composer(&mut self, pane: Pane, key: &str, glyph: &str) {
        let c = self.composer_mut(pane);
        let text = match key.split_once(';') {
            Some((name, _)) => format!(":{name}:"),
            None => {
                c.emoji.insert(teams_model::html::bare_glyph(glyph), key.to_owned());
                glyph.to_owned()
            }
        };
        c.edit.insert(&text);
        c.edit.focused = true;
        self.composer_changed(pane);
    }
}
