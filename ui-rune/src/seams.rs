//! Where the menus, the palette and the shortcuts hand over to work other
//! milestones own: each method here is what the GPUI app calls at that
//! point, declared so its entry point is wired, and does nothing yet. The
//! milestone that owns it replaces the body (and, where it already has
//! a method of that name, deletes this one).
//!
//! - M5 (composer and send): `forward_to`, `start_group_draft`.
//! - M8 (reactions): `quick_reactions`.
//! - M10 (calendar): `open_new_event`. M11 (settings): `open_settings`.

use rune::Tx;
use teams_core::api::models::Person;

use crate::state::Teams;

impl Teams {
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
