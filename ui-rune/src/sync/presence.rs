//! Presence (the GPUI app's `refresh_presence` and its push handling in
//! `sync.rs`): read with `get_presence` for me and the sidebar's people
//! (and those in view as they come into view) every 60 s, and subscribed
//! to over the push
//! channel once it registers, so changes are pushed: me, the sidebar's
//! people (its folders' and the first 80 of Recent's), the open chat's
//! members and those in view, in one request when the channel registers
//! and then each 60 s for whoever is new, one request at a time, never
//! one per scroll. An observer registers no presence endpoint; the service
//! takes the subscription without one (logged as it answers); when it
//! doesn't, the 60 s read alone keeps presence.

use teams_core::api::models::{Presence, PresenceEntry};
use teams_core::realtime::PushPresence;
use teams_model::{AppView, SideRow};

use crate::host::Win;
use crate::people::Subscription;
use crate::services::Backend;
use crate::state::{Pane, Teams};

/// How many of Recent's chats, and of the open chat's members, have their
/// people subscribed to: the GPUI app's.
const RECENT_PEOPLE: usize = 80;
const OPEN_MEMBERS: usize = 40;

impl Teams {
    /// The people the window shows presence for are now `ids` (the sidebar
    /// rows in view) and the open chat's person: those not read yet are.
    /// (Their subscription goes with the next 60 s one.)
    pub fn note_visible_people(&mut self, mut ids: Vec<String>) {
        let open = self.open_id(Pane::Main);
        let (changed, fresh) = {
            let m = self.m.read();
            ids.extend(open.and_then(|id| m.sidebar.find(&id)).and_then(|c| c.user_id.clone()));
            ids.retain(|id| !id.is_empty() && *id != m.me.id);
            ids.sort();
            ids.dedup();
            (m.people.visible != ids, ids.iter().any(|id| !m.people.asked.contains(id)))
        };
        if changed {
            self.m.write_here().people.visible = ids;
        }
        if fresh {
            self.refresh_presence();
        }
    }

    /// Read the presence of the sidebar's people and mine (the 60 s poll's,
    /// and when new people come into view): as the GPUI app's
    /// `refresh_presence`, everyone [`Teams::presence_wanted`] names (each
    /// folder chat's person, the first 80 of Recent's, the open chat's
    /// first 40 members, and those in view), so New chat's Recent people
    /// and the palette's chat lines show their availability too. Offline
    /// nothing goes out.
    pub fn refresh_presence(&mut self) {
        if !self.svc.online() || self.m.read().me.id.is_empty() {
            return;
        }
        if !self.m.write_here().people.fetch.ask() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mris: Vec<String> = self.presence_wanted().into_iter().filter(|m| seen.insert(m.clone())).collect();
        {
            let asked = &mut self.m.write_here().people.asked;
            for id in mris.iter().filter_map(|m| m.strip_prefix("8:orgid:")) {
                if !asked.contains(id) {
                    asked.insert(id.to_owned());
                }
            }
        }
        if self.svc.spawn(move |client| async move { client.get_presence(&mris).await }, |s: &mut Teams, result, _| s.on_presence(result)) {
            self.m.write_here().people.fetch = crate::sync::Fetch::Busy;
        }
    }

    /// The presence read's answer. Whether the view changed.
    pub fn on_presence(&mut self, result: anyhow::Result<Vec<PresenceEntry>>) -> bool {
        let again = self.m.write_here().people.fetch.landed();
        let changed = match result {
            Ok(entries) => {
                let me = self.m.read().me.mri();
                // My status message and work location, for the avatar menu.
                let mine = entries.iter().find(|e| e.mri == me).is_some_and(|mine| self.note_my_presence(mine.presence.as_ref()));
                // Every entry applied, whichever changed.
                entries.into_iter().fold(mine, |changed, e| self.set_presence(&e.mri, e.presence.as_ref(), &me) | changed)
            }
            Err(e) => {
                log::warn!("presence: {e:#}");
                false
            }
        };
        if again {
            self.refresh_presence();
        }
        changed
    }

    /// Presence the service pushed. Whether the view changed.
    pub fn on_presence_pushed(&mut self, people: Vec<PushPresence>) -> bool {
        let pushes = {
            let p = &mut self.m.write_here().people;
            p.pushes += 1;
            p.pushes
        };
        if pushes == 1 {
            log::info!("presence: the first push came ({} people): the subscription without a presence endpoint delivers", people.len());
        }
        let me = self.m.read().me.mri();
        people.into_iter().fold(false, |changed, p| self.set_presence(&p.mri, Some(&p.presence), &me) | changed)
    }

    /// My status message and work location, from my presence. Whether the
    /// open presence menu needs a redraw.
    fn note_my_presence(&mut self, presence: Option<&teams_core::api::models::Presence>) -> bool {
        let note = presence.and_then(|p| p.note.as_ref()).map(|n| teams_core::util::html_to_text(&n.message).trim().to_owned()).filter(|n| !n.is_empty());
        let location = presence.and_then(|p| p.work_location.as_ref()).and_then(|w| w.location.clone());
        let changed = {
            let people = &self.m.read().people;
            people.my_note != note || people.my_location != location
        };
        if !changed {
            return false;
        }
        let people = &mut self.m.write_here().people;
        (people.my_note, people.my_location) = (note, location);
        self.ui.layers.presence_menu.is_some()
    }

    /// Whether `id`'s `last_active` timestamp is drawn in this window now.
    fn showing_last_active(&self, id: &str) -> bool {
        self.ui.layers.profile_card.as_ref().is_some_and(|card| card.user_id == id)
            || self.ui.layers.org_modal.as_ref().is_some_and(|org| org.tab == crate::OrgTab::Overview && org.person.0 == id)
    }

    /// Whether `id`'s availability can appear in this window now.
    fn showing_presence(&self, id: &str) -> bool {
        if self.ui.palette.open || self.ui.layers.org_modal.is_some() {
            return true;
        }
        if self.ui.layers.profile_card.as_ref().is_some_and(|card| card.user_id == id) {
            return true;
        }
        let m = self.m.read();
        if self.ui.layers.members_menu.as_ref().and_then(|menu| m.sidebar.find(&menu.conv)).is_some_and(|c| c.member_ids.iter().any(|member| member == id)) {
            return true;
        }
        if self.m.win() != Win::Main || self.ui.settings.page.is_some() || self.call_drawn_here() {
            return false;
        }
        if self.ui.shell.view == AppView::Chat
            && let Some(open) = m.open_id(Pane::Main).and_then(|conv| m.sidebar.find(conv))
        {
            if open.user_id.as_deref() == Some(id) {
                return true;
            }
            if self.members_panel_shown() && open.member_ids.iter().any(|member| member == id) {
                return true;
            }
        }
        let agenda_open = self.ui.shell.view == AppView::Calendar
            && m.sidebar.shown_team(&m.prefs).is_none()
            && m.prefs.calendar_agenda_open.unwrap_or(false);
        !agenda_open && m.sidebar.rows.iter().any(|row| matches!(row, SideRow::Conv(c) if c.user_id.as_deref() == Some(id)))
    }

    /// `mri` shows as `availability` (`me` is mine). Whether this window
    /// needs a redraw.
    fn set_presence(&mut self, mri: &str, presence: Option<&Presence>, me: &str) -> bool {
        let availability = presence.and_then(Presence::shown_availability);
        if mri == me {
            let (changed, notify_sibling) = {
                let m = self.m.read();
                (m.people.mine != availability, m.windows.meeting.as_ref().is_none_or(|l| l.shown))
            };
            if !changed {
                return false;
            }
            if notify_sibling {
                self.m.write().people.mine = availability;
            } else {
                self.m.write_here().people.mine = availability;
            }
            return true;
        }
        let Some(id) = mri.strip_prefix("8:orgid:") else { return false };
        let last = presence.and_then(|p| p.last_active_time.as_ref());
        let (last_changed, availability_changed, notify_sibling) = {
            let m = self.m.read();
            let last_changed = last.is_some_and(|t| m.people.last_active.get(id) != Some(t));
            let availability_changed = availability.as_deref().is_some_and(|v| m.people.presence.get(id).map(String::as_str) != Some(v));
            let notify_sibling = m.windows.meeting.as_ref().is_none_or(|l| l.shown);
            (last_changed, availability_changed, notify_sibling)
        };
        if !last_changed && !availability_changed {
            return false;
        }
        {
            let mut model = if availability_changed && notify_sibling { self.m.write() } else { self.m.write_here() };
            if let Some(last) = last.filter(|_| last_changed) {
                model.people.last_active.insert(id.to_owned(), last.clone());
            }
            if let Some(value) = availability.filter(|_| availability_changed) {
                model.people.presence.insert(id.to_owned(), value);
            }
        }
        (availability_changed && self.showing_presence(id)) || (last_changed && self.showing_last_active(id))
    }

    /// The push channel registered at `surl`: subscriptions made before it
    /// went with the old registration, so everyone in view is subscribed
    /// again (dropping what was).
    pub fn on_push_channel(&mut self, surl: String) {
        if self.m.read().people.subscription == Subscription::Refused {
            return;
        }
        self.m.write_here().people.subscription = Subscription::live(surl);
        self.subscribe_presence(true);
    }

    /// Whom presence is subscribed for: me, the people of the sidebar's
    /// folders and of the first 80 of Recent's chats, the open chat's
    /// members (40 at most) and those in view, as MRIs.
    pub fn presence_wanted(&self) -> Vec<String> {
        let m = self.m.read();
        let sidebar = &m.sidebar;
        let chats = sidebar.folders.iter().flat_map(|f| &f.chats).chain(sidebar.recent.iter().take(RECENT_PEOPLE));
        let mut ids: Vec<&str> = chats.filter_map(|c| c.user_id.as_deref()).collect();
        if let Some(open) = m.open_id(Pane::Main).and_then(|id| sidebar.find(id)) {
            ids.extend(open.member_ids.iter().take(OPEN_MEMBERS).map(String::as_str));
        }
        ids.extend(m.people.visible.iter().map(String::as_str));
        let me = m.me.id.as_str();
        std::iter::once(m.me.mri()).chain(ids.into_iter().filter(|id| !id.is_empty() && *id != me).map(|id| format!("8:orgid:{id}"))).collect()
    }

    /// Subscribe whoever [`Teams::presence_wanted`] names and isn't yet, in
    /// one request, `purge` dropping what was subscribed before; while one
    /// is on its way, those wait for the next 60 s one.
    pub(super) fn subscribe_presence(&mut self, purge: bool) {
        let Backend::Online(online) = &self.svc.backend else { return };
        let Some(endpoint) = online.push_endpoint.clone() else { return };
        if !matches!(self.m.read().people.subscription, Subscription::Live { asking: false, .. }) {
            return;
        }
        let wanted = self.presence_wanted();
        let Some((surl, fresh)) = self.m.write_here().people.subscription.batch(wanted) else { return };
        let (through, count) = (surl.clone(), fresh.len());
        self.svc.spawn(
            move |client| async move { client.subscribe_presence(&endpoint, &surl, &fresh, purge).await },
            move |s: &mut Teams, result, _| s.on_presence_subscribed(&through, count, result),
        );
    }

    /// The answer to a subscription for `count` people through the
    /// registration at `surl`. A refusal stops them for the session; an
    /// answer for a registration since replaced changes nothing.
    pub fn on_presence_subscribed(&mut self, surl: &str, count: usize, result: anyhow::Result<()>) -> bool {
        if !self.m.read().people.subscription.is_through(surl) {
            return false;
        }
        match result {
            Ok(()) => {
                log::info!("presence: subscribed {count} people over the push channel, with no presence endpoint registered");
                self.m.write_here().people.subscription.answered(surl);
            }
            Err(e) => {
                log::warn!("presence: the service refused the subscription without a presence endpoint ({e:#}); reading presence every 60 s instead");
                self.m.write_here().people.subscription = Subscription::Refused;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_core::api::models::{PresenceNote, WorkLocation};

    fn entry(mri: &str, availability: &str, last_active: Option<&str>) -> PresenceEntry {
        PresenceEntry {
            mri: mri.to_owned(),
            presence: Some(Presence {
                availability: Some(availability.to_owned()),
                last_active_time: last_active.map(str::to_owned),
                ..Presence::default()
            }),
        }
    }

    fn fixture_teams() -> Teams {
        let mut s = crate::testing::fixtures();
        s.m.write().me = crate::testing::fixture_me();
        s
    }

    #[test]
    fn last_active_only_updates_skip_redraw_until_profile_card_opens() {
        let mut s = fixture_teams();
        // Initial availability for a listed colleague redraws.
        assert!(s.on_presence(Ok(vec![entry("8:orgid:fx-mira", "Available", Some("2026-12-13T17:00:00Z"))])));
        let writes = s.m.writes_by(Win::Main);

        // Identical poll does nothing and does not bump sibling writes.
        assert!(!s.on_presence(Ok(vec![entry("8:orgid:fx-mira", "Available", Some("2026-12-13T17:00:00Z"))])));
        assert_eq!(s.m.writes_by(Win::Main), writes);

        // A new last_active_time alone updates the cache without redrawing or waking sibling.
        assert!(!s.on_presence(Ok(vec![entry("8:orgid:fx-mira", "Available", Some("2026-12-13T17:01:00Z"))])));
        assert_eq!(s.m.read().people.last_active.get("fx-mira").map(String::as_str), Some("2026-12-13T17:01:00Z"));
        assert_eq!(s.m.writes_by(Win::Main), writes);

        // While that colleague's profile card is open, a last_active change does redraw.
        s.ui.layers.profile_card = Some(crate::ProfileCard { user_id: "fx-mira".into(), name: "Sloane Avery".into(), anchor: "a".into() });
        assert!(s.on_presence(Ok(vec![entry("8:orgid:fx-mira", "Available", Some("2026-12-13T17:02:00Z"))])));
        assert_eq!(s.m.read().people.last_active.get("fx-mira").map(String::as_str), Some("2026-12-13T17:02:00Z"));
    }

    #[test]
    fn my_note_and_location_redraw_only_while_presence_menu_is_open() {
        let mut s = fixture_teams();
        assert!(s.on_presence(Ok(vec![entry("8:orgid:fx-me", "Available", None)])));
        let writes = s.m.writes_by(Win::Main);

        let with_note = PresenceEntry {
            mri: "8:orgid:fx-me".into(),
            presence: Some(Presence {
                availability: Some("Available".into()),
                note: Some(PresenceNote { message: "<p>In focus time</p>".into(), expiry: None }),
                work_location: Some(WorkLocation { location: Some("Remote".into()), expiry: None }),
                ..Presence::default()
            }),
        };
        assert!(!s.on_presence(Ok(vec![with_note.clone()])), "presence menu closed: store silently");
        assert_eq!(s.m.read().people.my_note.as_deref(), Some("In focus time"));
        assert_eq!(s.m.read().people.my_location.as_deref(), Some("Remote"));
        assert_eq!(s.m.writes_by(Win::Main), writes);

        // Open presence menu and update location: redraws.
        s.open_presence_menu();
        let moved = PresenceEntry {
            mri: "8:orgid:fx-me".into(),
            presence: Some(Presence {
                availability: Some("Available".into()),
                note: Some(PresenceNote { message: "<p>In focus time</p>".into(), expiry: None }),
                work_location: Some(WorkLocation { location: Some("Office".into()), expiry: None }),
                ..Presence::default()
            }),
        };
        assert!(s.on_presence(Ok(vec![moved])));
        assert_eq!(s.m.read().people.my_location.as_deref(), Some("Office"));
    }

    #[test]
    fn unlisted_or_covered_availability_updates_model_without_redrawing() {
        let mut s = fixture_teams();
        // Someone not in sidebar.rows, open chat, or overlays updates silently.
        assert!(!s.on_presence(Ok(vec![entry("8:orgid:fx-unlisted", "Busy", None)])));
        assert_eq!(s.m.read().people.of("fx-unlisted"), Some("Busy"));

        // While Settings covers the main window (with no palette/modal open), sidebar changes don't redraw.
        s.ui.settings.page = Some(crate::SettingsPage::General);
        assert!(!s.on_presence(Ok(vec![entry("8:orgid:fx-mira", "Away", None)])));
        assert_eq!(s.m.read().people.of("fx-mira"), Some("Away"));

        // Leaving Settings and changing again redraws because Sloane is listed in sidebar.rows.
        s.ui.settings.page = None;
        assert!(s.on_presence(Ok(vec![entry("8:orgid:fx-mira", "Busy", None)])));
    }
}
