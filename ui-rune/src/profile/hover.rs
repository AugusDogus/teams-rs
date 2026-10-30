//! When a person's card opens and closes, as the GPUI app's hover intent
//! has it for the card (`src/ui/hover_intent.rs`, `profile.rs`'s
//! `person_anchor_hover` and `tick_profile_hover`): it opens once the
//! pointer has rested on their avatar for [`OPEN_AFTER`], at once within
//! [`INSTANT_WINDOW`] of another card closing, and in place of another's
//! when the pointer goes straight from one avatar to the next; it stays
//! while the pointer is on the avatar or the card and for [`GRACE`] after
//! it leaves both, so the pointer can cross the gap between them. The
//! times are the poll clock's, the waits its timers.

use std::time::Duration;

use super::ProfileCard;
use crate::layers::Layer;
use crate::state::Teams;
use crate::timers::Timer;

/// The pointer rests this long on an avatar before its card opens (the
/// GPUI app's `OPEN_DELAY`).
pub const OPEN_AFTER: Duration = Duration::from_millis(550);
/// The card stays this long once the pointer has left it and its avatar
/// (the GPUI app's hover intent's grace).
pub const GRACE: Duration = Duration::from_millis(250);
/// For this long after a card closes the next opens without the wait
/// (`HoverIntent::INSTANT_WINDOW`), as neighbouring tooltips do.
pub const INSTANT_WINDOW: Duration = Duration::from_millis(400);

/// Whether a hover panel that last closed at `last_closed` (on the poll
/// clock) closed within [`INSTANT_WINDOW`] of `now`: the next opens at
/// once and without its entrance, as the GPUI app's hover intents have it
/// (`HoverIntent::instant`) for the card, the "Seen by" list and the list
/// of who reacted.
pub fn in_instant_window(last_closed: Option<f64>, now: f64) -> bool {
    last_closed.is_some_and(|at| now - at < INSTANT_WINDOW.as_secs_f64())
}

/// A timer may fire within the millisecond its time rounds to.
const SLACK: f64 = 0.001;

/// Where the pointer stands with a person's card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileHover {
    /// The avatar the pointer is on, or whose card is open: whose card it
    /// opens, and where.
    pub pending: Option<ProfileCard>,
    /// When the pointer came onto it, on the poll clock (the wait's start).
    pub since: f64,
    /// The pointer is on that avatar.
    pub avatar: bool,
    /// The pointer is on the open card.
    pub card: bool,
    /// When the pointer left the avatar and the card both (the grace's
    /// start).
    pub gone_at: Option<f64>,
    /// When a card last closed (the instant window's start).
    pub last_closed: Option<f64>,
}

impl ProfileHover {
    /// A card closed a moment ago: the next opens at once.
    pub fn instant(&self, now: f64) -> bool {
        in_instant_window(self.last_closed, now)
    }

    /// The card closed: the pointer is forgotten, when it closed kept for
    /// the instant window.
    pub fn forget(&mut self) {
        *self = ProfileHover { last_closed: self.last_closed, ..ProfileHover::default() };
    }
}

impl Teams {
    /// A "Seen by" list or a list of who reacted closed: when that was on
    /// the poll clock, and a redraw armed for when its instant window has
    /// passed, so the anchors wait for the pointer's rest again.
    pub(crate) fn hover_list_closed(&mut self) -> f64 {
        let now = self.ui.clock.now();
        self.ui.timers.arm(now + INSTANT_WINDOW.as_secs_f64() + SLACK, Timer::HoverInstantOver);
        now
    }

    /// `user_id`'s card under the element keyed `anchor` (their avatar).
    /// My own avatar opens none, as in the GPUI app.
    pub fn open_profile(&mut self, user_id: &str, name: &str, anchor: &str) {
        if user_id.is_empty() || user_id == self.m.read().me.id {
            return;
        }
        self.ui.layers.profile_card = Some(ProfileCard { user_id: user_id.to_owned(), name: name.to_owned(), anchor: anchor.to_owned() });
        self.ensure_people_card(user_id, name);
    }

    /// The pointer came onto (`inside`) or left the avatar keyed `anchor`
    /// of `user_id`: the wait for their card starts (or it opens at once
    /// in the instant window), another's card giving way to it; leaving
    /// starts the grace, or before the card opened, forgets it.
    pub fn note_avatar_hover(&mut self, user_id: &str, name: &str, anchor: &str, inside: bool) {
        if user_id.is_empty() || user_id == self.m.read().me.id {
            return;
        }
        let now = self.ui.clock.now();
        if !inside {
            let h = &mut self.ui.menus.profile_hover;
            if h.pending.as_ref().is_none_or(|p| p.anchor != anchor) {
                return;
            }
            h.avatar = false;
            if self.ui.layers.profile_card.is_none() {
                // Left before it opened: nothing to keep or to close.
                h.pending = None;
            } else if !h.card {
                self.start_grace(now);
            }
            return;
        }
        // Straight from one avatar to another: the card follows.
        if self.ui.layers.profile_card.as_ref().is_some_and(|c| c.anchor != anchor) {
            self.close_profile_card(now);
        }
        let h = &mut self.ui.menus.profile_hover;
        if h.pending.as_ref().is_none_or(|p| p.anchor != anchor) {
            h.since = now;
        }
        h.pending = Some(ProfileCard { user_id: user_id.to_owned(), name: name.to_owned(), anchor: anchor.to_owned() });
        h.avatar = true;
        h.gone_at = None;
        if self.ui.layers.profile_card.is_some() {
            return;
        }
        if h.instant(now) {
            self.open_profile(user_id, name, anchor);
        } else {
            let at = h.since + OPEN_AFTER.as_secs_f64();
            self.ui.timers.arm(at, Timer::ProfileOpen);
        }
    }

    /// The pointer came onto the open card, or left it.
    pub fn note_card_hover(&mut self, inside: bool) {
        let h = &mut self.ui.menus.profile_hover;
        h.card = inside;
        if inside {
            h.gone_at = None;
        } else if !h.avatar && self.ui.layers.profile_card.is_some() {
            let now = self.ui.clock.now();
            self.start_grace(now);
        }
    }

    /// The pointer left the avatar and the card both, at `now`.
    fn start_grace(&mut self, now: f64) {
        let h = &mut self.ui.menus.profile_hover;
        if h.gone_at.is_none() {
            h.gone_at = Some(now);
            self.ui.timers.arm(now + GRACE.as_secs_f64(), Timer::ProfileGrace);
        }
    }

    /// The wait on an avatar may be over (its timer): the card opens if
    /// the pointer is still there. Whether the view changed.
    pub(crate) fn profile_open_due(&mut self, now: f64) -> bool {
        let h = &self.ui.menus.profile_hover;
        let Some(p) = h.pending.clone().filter(|_| h.avatar) else { return false };
        if self.ui.layers.profile_card.is_some() || now + SLACK < h.since + OPEN_AFTER.as_secs_f64() {
            return false;
        }
        self.open_profile(&p.user_id, &p.name, &p.anchor);
        true
    }

    /// The grace may be over (its timer): the card closes if the pointer
    /// stayed off it and its avatar. Whether the view changed.
    pub(crate) fn profile_grace_due(&mut self, now: f64) -> bool {
        let h = &self.ui.menus.profile_hover;
        let over = h.gone_at.is_some_and(|at| now + SLACK >= at + GRACE.as_secs_f64()) && !h.avatar && !h.card;
        if !over || self.ui.layers.profile_card.is_none() {
            return false;
        }
        self.close_profile_card(now);
        true
    }

    /// The card closes at `now`, which starts the instant window.
    fn close_profile_card(&mut self, now: f64) {
        self.close_layer(Layer::ProfileCard);
        self.ui.menus.profile_hover.last_closed = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_instant_window_runs_four_tenths_of_a_second_from_a_close() {
        let mut h = ProfileHover { last_closed: Some(10.0), avatar: true, ..ProfileHover::default() };
        assert!(h.instant(10.39));
        assert!(!h.instant(10.4));
        h.forget();
        assert_eq!(h, ProfileHover { last_closed: Some(10.0), ..ProfileHover::default() }, "the pointer forgotten, the close kept");
    }
}
