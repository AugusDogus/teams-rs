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
//! - M10 (calendar): `open_new_event`; and for the Activity view and the
//!   sidebar's stack (`activity/`): the meetings about to start as the
//!   stack's cards (`meeting_cards`, ids `meeting:<event id>`), what a
//!   press and a dismiss on one do (`open_meeting_alert`,
//!   `dismiss_meeting_alert`), how many ring (`ringing_alert_count`, the
//!   Alerts tab's count) and that tab's body (`alerts_tab`), a Calendar
//!   notice opened (`open_meeting_notice`) and new ones come
//!   (`calendar_notices_changed`). M11 (settings): `open_settings`.

use rune::{El, Tx, col, text};
use teams_core::api::Change;
use teams_core::api::models::Person;
use teams_model::AppView;
use teams_model::activity::{ActivityCard, MeetingRef};

use crate::look::{self, Look};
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

    /// A new meeting's form (the palette's New meeting, after the calendar
    /// shows). M10.
    pub fn open_new_event(&mut self) {
        log::debug!("a new meeting: the calendar's (M10)");
    }

    /// Settings (Ctrl+, and the palette's Open settings). M11.
    pub fn open_settings(&mut self) {
        log::debug!("settings: M11's");
    }

    /// The meetings about to start, as the sidebar stack's cards ahead of
    /// the activities (the GPUI app's `meeting_cards`). M10.
    pub fn meeting_cards(&self) -> Vec<ActivityCard> {
        Vec::new()
    }

    /// A meeting card pressed (the GPUI app's `open_meeting_alert`). M10.
    pub fn open_meeting_alert(&mut self, event_id: &str) {
        log::debug!("meeting alert {event_id}: the calendar's (M10)");
    }

    /// A meeting card's dismiss (the GPUI app's `dismiss_meeting_alert`).
    /// M10.
    pub fn dismiss_meeting_alert(&mut self, event_id: &str) {
        log::debug!("meeting alert {event_id} dismissed: the calendar's (M10)");
    }

    /// How many meeting reminders ring, the Alerts tab's count (the GPUI
    /// app's `ringing_alert_count`). M10.
    pub fn ringing_alert_count(&self) -> usize {
        0
    }

    /// A Calendar notice opened from the feed: the GPUI app's goes to the
    /// meeting's day and opens its dialog (`open_meeting_notice`), else
    /// shows the calendar. M10 draws them; until then, the calendar's view.
    pub fn open_meeting_notice(&mut self, meeting: Option<MeetingRef>) {
        log::debug!("a meeting notice ({}): the calendar's (M10)", if meeting.is_some() { "names its event" } else { "names none" });
        self.show_view(AppView::Calendar);
    }

    /// A Calendar notice came that wasn't in the feed before: the GPUI
    /// app's calendar reads its grid again (`load_calendar`). M10.
    pub fn calendar_notices_changed(&mut self) {
        log::debug!("new calendar notices: the calendar's to reload (M10)");
    }
}

/// The Activity view's Alerts tab: the meeting reminders ringing and the
/// snoozed ones (the GPUI app's `render_alerts_tab`). M10.
pub fn alerts_tab(_s: &Teams, t: &Look) -> El {
    let note = text("Meeting reminders aren't in this copy yet; teams-client has them.").font(look::NOTE).color(t.tertiary);
    col().key("activity-alerts").w_full().grow(1.0).min_h(0.0).center().child(note)
}
