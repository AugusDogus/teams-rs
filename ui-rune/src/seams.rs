//! Where the menus, the palette and the shortcuts hand over to work other
//! milestones own: each method here is what the GPUI app calls at that
//! point, declared so its entry point is wired, and does nothing yet. The
//! milestone that owns it replaces the body (and, where it already has
//! a method of that name, deletes this one).
//!
//! - M5 (composer and send): `begin_reply`, `begin_edit`, `ask_delete`,
//!   `forward_to`, `start_group_draft`.
//! - M7's search palette: `start_forward`, `open_add_people`.
//! - M8 (reactions): `toggle_reaction`, `open_reaction_picker`,
//!   `quick_reactions`.
//! - M10 (calendar): `open_new_event`. M11 (settings): `open_settings`.

use rune::Tx;
use teams_core::api::models::Person;

use crate::layers::PickerFor;
use crate::state::{Pane, Teams};

impl Teams {
    /// Reply to message `msg_id` in `pane` (the GPUI app's `start_reply`:
    /// a chat's quotes it in the composer; a channel post's opens its
    /// thread). M5.
    pub fn begin_reply(&mut self, pane: Pane, msg_id: &str) {
        log::debug!("reply to {msg_id} in {pane:?}: the composer's (M5)");
    }

    /// Edit our message `msg_id` in `pane` in the composer (the GPUI
    /// app's `start_edit`). M5.
    pub fn begin_edit(&mut self, pane: Pane, msg_id: &str) {
        log::debug!("edit {msg_id} in {pane:?}: the composer's (M5)");
    }

    /// Delete our message `msg_id` in `pane` (the GPUI app's
    /// `delete_own_message`, a write through the gate). M5.
    pub fn ask_delete(&mut self, pane: Pane, msg_id: &str) {
        log::debug!("delete {msg_id} in {pane:?}: the composer's (M5)");
    }

    /// Forward message `msg_id` of `pane`'s chat: the palette on the chats
    /// to forward it to (the GPUI app's `start_forward`). The palette's.
    pub fn start_forward(&mut self, pane: Pane, msg_id: &str) {
        log::debug!("forward {msg_id} in {pane:?}: the palette's");
    }

    /// Add people to `conv` (the members' Add people, a 1:1's button): the
    /// palette on people for it (the GPUI app's `open_add_people`). The
    /// palette's.
    pub fn open_add_people(&mut self, conv: &str) {
        log::debug!("add people to {conv}: the palette's");
    }

    /// Forward message `msg_id` of conversation `from` to `conv` (the GPUI
    /// app's `forward_to`, a send through the gate). M5.
    pub fn forward_to(&mut self, from: Option<String>, conv: &str, msg_id: &str) {
        log::debug!("forward {msg_id} from {from:?} to {conv}: the composer's (M5)");
    }

    /// A new group of `people` and me, made when its first message is sent
    /// (the GPUI app's `start_group_draft`). M5.
    pub fn start_group_draft(&mut self, people: Vec<Person>, _tx: &mut Tx) {
        log::debug!("a new group of {} people: the composer's (M5)", people.len());
    }

    /// React to message `msg_id` in `pane` with `key`, or take ours back
    /// (`on` false) (the GPUI app's `toggle_reaction`, a write through the
    /// gate). M8.
    pub fn toggle_reaction(&mut self, pane: Pane, msg_id: &str, key: &str, on: bool) {
        log::debug!("reaction {key} {on} on {msg_id} in {pane:?}: the reactions' (M8)");
    }

    /// The emoji picker for `target`, anchored to the element keyed
    /// `anchor` (the GPUI app's `open_reaction_picker`: `Layer::ReactionPicker`).
    /// M8.
    pub fn open_reaction_picker(&mut self, pane: Pane, target: PickerFor, anchor: String) {
        log::debug!("the emoji picker for {target:?} at {anchor} in {pane:?}: the reactions' (M8)");
    }

    /// The reactions a message's menu offers up top: the GPUI app's
    /// `top_reactions` (the official client's recent ones topped up from
    /// local usage), which before either is known are the first three of
    /// the reaction set. M8 gives the recent ones.
    pub fn quick_reactions(&self) -> Vec<String> {
        teams_model::reactions::REACTION_SET.iter().take(3).map(|(key, _)| (*key).to_owned()).collect()
    }

    /// A new meeting's form (the palette's New meeting, after the calendar
    /// shows). M10.
    pub fn open_new_event(&mut self) {
        log::debug!("a new meeting: the calendar's (M10)");
    }

    /// Settings (Ctrl+, and the palette's Open settings). M11.
    pub fn open_settings(&mut self) {
        log::debug!("settings: M11's");
    }
}
