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

use crate::people::Subscription;
use crate::services::Backend;
use crate::state::Teams;

/// How many of Recent's chats, and of the open chat's members, have their
/// people subscribed to: the GPUI app's.
const RECENT_PEOPLE: usize = 80;
const OPEN_MEMBERS: usize = 40;

impl Teams {
    /// The people the window shows presence for are now `ids` (the sidebar
    /// rows in view) and the open chat's person: those not read yet are.
    /// (Their subscription goes with the next 60 s one.)
    pub fn note_visible_people(&mut self, mut ids: Vec<String>) {
        let open = self.open_id(crate::state::Pane::Main);
        let fresh = {
            let m = self.m.read();
            ids.extend(open.and_then(|id| m.sidebar.find(&id)).and_then(|c| c.user_id.clone()));
            ids.retain(|id| !id.is_empty() && *id != m.me.id);
            ids.sort();
            ids.dedup();
            ids.iter().any(|id| !m.people.asked.contains(id))
        };
        self.m.write().people.visible = ids;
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
        if !self.m.write().people.fetch.ask() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mris: Vec<String> = self.presence_wanted().into_iter().filter(|m| seen.insert(m.clone())).collect();
        self.m.write().people.asked.extend(mris.iter().filter_map(|m| m.strip_prefix("8:orgid:")).map(str::to_owned));
        if self.svc.spawn(move |client| async move { client.get_presence(&mris).await }, |s: &mut Teams, result, _| s.on_presence(result)) {
            self.m.write().people.fetch = crate::sync::Fetch::Busy;
        }
    }

    /// The presence read's answer. Whether the view changed.
    pub fn on_presence(&mut self, result: anyhow::Result<Vec<PresenceEntry>>) -> bool {
        let again = self.m.write().people.fetch.landed();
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
        self.m.write().people.pushes += 1;
        if self.m.read().people.pushes == 1 {
            log::info!("presence: the first push came ({} people): the subscription without a presence endpoint delivers", people.len());
        }
        let me = self.m.read().me.mri();
        people.into_iter().fold(false, |changed, p| self.set_presence(&p.mri, Some(&p.presence), &me) | changed)
    }

    /// My status message and work location, from my presence. Whether
    /// either changed.
    fn note_my_presence(&mut self, presence: Option<&teams_core::api::models::Presence>) -> bool {
        let note = presence.and_then(|p| p.note.as_ref()).map(|n| teams_core::util::html_to_text(&n.message).trim().to_owned()).filter(|n| !n.is_empty());
        let location = presence.and_then(|p| p.work_location.as_ref()).and_then(|w| w.location.clone());
        let people = &mut self.m.write().people;
        let changed = people.my_note != note || people.my_location != location;
        (people.my_note, people.my_location) = (note, location);
        changed
    }

    /// `mri` shows as `availability` (`me` is mine). Whether it changed.
    fn set_presence(&mut self, mri: &str, presence: Option<&Presence>, me: &str) -> bool {
        let people = &mut self.m.write().people;
        let availability = presence.and_then(Presence::shown_availability);
        if mri == me {
            return std::mem::replace(&mut people.mine, availability.clone()) != availability;
        }
        let Some(id) = mri.strip_prefix("8:orgid:") else { return false };
        let last = presence.and_then(|p| p.last_active_time.as_ref());
        let last_changed = last.is_some_and(|last| people.last_active.insert(id.to_owned(), last.clone()).as_ref() != Some(last));
        let availability_changed = availability.is_some_and(|value| people.presence.insert(id.to_owned(), value.clone()) != Some(value));
        last_changed || availability_changed
    }

    /// The push channel registered at `surl`: subscriptions made before it
    /// went with the old registration, so everyone in view is subscribed
    /// again (dropping what was).
    pub fn on_push_channel(&mut self, surl: String) {
        if self.m.read().people.subscription == Subscription::Refused {
            return;
        }
        self.m.write().people.subscription = Subscription::live(surl);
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
        if let Some(open) = m.open_id(crate::state::Pane::Main).and_then(|id| sidebar.find(id)) {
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
        let wanted = self.presence_wanted();
        let Some((surl, fresh)) = self.m.write().people.subscription.batch(wanted) else { return };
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
                self.m.write().people.subscription.answered(surl);
            }
            Err(e) => {
                log::warn!("presence: the service refused the subscription without a presence endpoint ({e:#}); reading presence every 60 s instead");
                self.m.write().people.subscription = Subscription::Refused;
            }
        }
        false
    }
}
