//! Presence for the people in view (the GPUI app's `refresh_presence` and
//! its push handling in `sync.rs`): read with `get_presence` as they come
//! into view and every 60 s, mine with theirs, and subscribed to over the
//! push channel once it registers, so changes are pushed. An observer
//! registers no presence endpoint, so whether the service accepts the
//! subscription without one is logged as it answers; when it doesn't, the
//! 60 s read alone keeps presence.

use std::collections::HashSet;

use teams_core::api::models::PresenceEntry;
use teams_core::realtime::PushPresence;

use crate::people::Subscription;
use crate::services::Backend;
use crate::state::Teams;

impl Teams {
    /// The people the window shows presence for are now `ids` (the sidebar
    /// rows in view) and the open chat's person: those not asked for yet
    /// are, and subscribed to.
    pub fn note_visible_people(&mut self, mut ids: Vec<String>) {
        let open = self.open_id(crate::state::Pane::Main).and_then(|id| self.m.sidebar.find(id)).and_then(|c| c.user_id.clone());
        ids.extend(open);
        ids.retain(|id| !id.is_empty() && *id != self.m.me.id);
        ids.sort();
        ids.dedup();
        let fresh = ids.iter().any(|id| !self.m.people.asked.contains(id));
        self.m.people.visible = ids;
        if fresh {
            self.refresh_presence();
            self.subscribe_presence(false);
        }
    }

    /// Read the presence of the people in view, and mine (the 60 s poll's,
    /// and when new people come into view). Offline nothing goes out.
    pub fn refresh_presence(&mut self) {
        if !self.svc.online() || self.m.me.id.is_empty() || !self.m.people.fetch.ask() {
            return;
        }
        let people = &mut self.m.people;
        people.asked.extend(people.visible.iter().cloned());
        let mut mris = vec![self.m.me.mri()];
        mris.extend(people.visible.iter().map(|id| format!("8:orgid:{id}")));
        if self.svc.spawn(move |client| async move { client.get_presence(&mris).await }, |s: &mut Teams, result, _| s.on_presence(result)) {
            self.m.people.fetch = crate::sync::Fetch::Busy;
        }
    }

    /// The presence read's answer. Whether the view changed.
    pub fn on_presence(&mut self, result: anyhow::Result<Vec<PresenceEntry>>) -> bool {
        let again = self.m.people.fetch.landed();
        let changed = match result {
            Ok(entries) => {
                let me = self.m.me.mri();
                // Every entry applied, whichever changed.
                entries.into_iter().fold(false, |changed, e| self.set_presence(&e.mri, e.presence.and_then(|p| p.shown_availability()), &me) | changed)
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
        self.m.people.pushes += 1;
        if self.m.people.pushes == 1 {
            log::info!("presence: the first push came ({} people): the subscription without a presence endpoint delivers", people.len());
        }
        let me = self.m.me.mri();
        people.into_iter().fold(false, |changed, p| self.set_presence(&p.mri, p.presence.shown_availability(), &me) | changed)
    }

    /// `mri` shows as `availability` (`me` is mine). Whether it changed.
    fn set_presence(&mut self, mri: &str, availability: Option<String>, me: &str) -> bool {
        let people = &mut self.m.people;
        if mri == me {
            return std::mem::replace(&mut people.mine, availability.clone()) != availability;
        }
        let (Some(id), Some(availability)) = (mri.strip_prefix("8:orgid:"), availability) else { return false };
        people.presence.insert(id.to_owned(), availability.clone()) != Some(availability)
    }

    /// The push channel registered at `surl`: subscriptions made before it
    /// went with the old registration, so everyone in view is subscribed
    /// again (dropping what was).
    pub fn on_push_channel(&mut self, surl: String) {
        if self.m.people.subscription == Subscription::Refused {
            return;
        }
        self.m.people.subscription = Subscription::Live { surl, subscribed: HashSet::new() };
        self.subscribe_presence(true);
    }

    /// Subscribe whoever in view (and me) isn't yet, `purge` dropping what
    /// was subscribed before.
    fn subscribe_presence(&mut self, purge: bool) {
        let Backend::Online(online) = &self.svc.backend else { return };
        let Some(endpoint) = online.push_endpoint.clone() else { return };
        let me = self.m.me.mri();
        let people = &mut self.m.people;
        let Subscription::Live { surl, subscribed } = &mut people.subscription else { return };
        let fresh: Vec<String> =
            std::iter::once(me).chain(people.visible.iter().map(|id| format!("8:orgid:{id}"))).filter(|m| !subscribed.contains(m)).collect();
        if fresh.is_empty() {
            return;
        }
        subscribed.extend(fresh.iter().cloned());
        let surl = surl.clone();
        let count = fresh.len();
        self.svc.spawn(
            move |client| async move { client.subscribe_presence(&endpoint, &surl, &fresh, purge).await },
            move |s: &mut Teams, result, _| s.on_presence_subscribed(count, result),
        );
    }

    /// The subscription's answer, for `count` people.
    pub fn on_presence_subscribed(&mut self, count: usize, result: anyhow::Result<()>) -> bool {
        match result {
            Ok(()) => log::info!("presence: subscribed {count} people over the push channel, with no presence endpoint registered"),
            Err(e) => {
                log::warn!("presence: the service refused the subscription without a presence endpoint ({e:#}); reading presence every 60 s instead");
                self.m.people.subscription = Subscription::Refused;
            }
        }
        false
    }
}
