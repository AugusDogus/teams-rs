//! Where the menus, the palette and the shortcuts hand over to work other
//! milestones own: each method here is what the GPUI app calls at that
//! point, declared so its entry point is wired. One that would change
//! something says in the notice that nothing did, as every write held;
//! the rest do nothing yet. The milestone that owns it replaces the body
//! (and, where it already has a method of that name, deletes this one).
//!
//! - `start_group_draft`: the GPUI app's opens a draft chat that the first
//!   message makes a group of, which needs the composer's send to take the
//!   new group's place (its `draft_became`).

use rune::Tx;
use teams_core::api::Change;
use teams_core::api::models::Person;

use crate::notice::Held;
use crate::state::Teams;

impl Teams {
    /// A new group of `people` and me, made when its first message is sent
    /// (the GPUI app's `start_group_draft`). Not in this copy yet: the
    /// notice says nothing was started (an observer's or an offline
    /// window's reason first, as the group's making is a change on the
    /// service).
    pub fn start_group_draft(&mut self, people: Vec<Person>, _tx: &mut Tx) {
        log::debug!("a new group of {} people: not in this copy yet", people.len());
        let why = self.held(Change::Other).unwrap_or(Held::NotYet);
        self.hold("Starting a group", why);
    }
}

