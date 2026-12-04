//! People's presence as the window knows it, and how the GPUI app draws it
//! (`presence_color`, `availability_label` in `src/ui/app.rs`): a dot on a
//! person's avatar in the sidebar, mine in the footer, and the open chat's
//! person's in the top bar with its label.

use std::collections::{HashMap, HashSet};

use rune::Color;
use teams_model::theme::Rgba;

use crate::look::{self, Look};
use crate::sync::Fetch;

/// Presence, by person.
#[derive(Default)]
pub struct People {
    /// What each person shows as (`Presence::shown_availability`), by
    /// object id; absent until the service has said.
    pub presence: HashMap<String, String>,
    /// Mine.
    pub mine: Option<String>,
    pub last_active: HashMap<String, String>,
    /// My status message, as text, and my work location ("Office",
    /// "Remote"), when set: the avatar menu shows them.
    pub my_note: Option<String>,
    pub my_location: Option<String>,
    /// Those whose presence the window shows now: the people of the
    /// sidebar rows in view, and the open chat's.
    pub visible: Vec<String>,
    /// Whose presence has been asked for this session.
    pub asked: HashSet<String>,
    /// The presence read (`get_presence`).
    pub fetch: Fetch,
    /// Pushed presence over the push channel.
    pub subscription: Subscription,
    /// How many presence pushes have come, for the log's first one.
    pub pushes: u64,
}

/// Whether presence changes are pushed to this copy.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Subscription {
    /// The push channel hasn't registered yet (or this copy is offline).
    #[default]
    Waiting,
    /// Subscribed through the push channel's callback root `surl` for the
    /// people `subscribed` (with no presence endpoint registered: an
    /// observer never registers one), `asking` while a request is on its
    /// way. The 60 s read stays as the backstop.
    Live { surl: String, subscribed: HashSet<String>, asking: bool },
    /// The service turned the subscription away: the 60 s read alone keeps
    /// presence.
    Refused,
}

impl Subscription {
    /// Subscribed through the registration at `surl`, to no one yet.
    pub fn live(surl: String) -> Subscription {
        Subscription::Live { surl, subscribed: HashSet::new(), asking: false }
    }

    /// The MRIs of `wanted` not subscribed yet, to go in one request
    /// through the registration's callback root (returned with them), now
    /// counted as subscribed, the request as on its way. None while one is
    /// on its way (they go with the next), or when no one is new: one
    /// request at a time, as the GPUI app's 60 s refresh sends one.
    pub fn batch(&mut self, wanted: impl IntoIterator<Item = String>) -> Option<(String, Vec<String>)> {
        let Subscription::Live { surl, subscribed, asking } = self else { return None };
        if *asking {
            return None;
        }
        let fresh: Vec<String> = wanted.into_iter().filter(|mri| subscribed.insert(mri.clone())).collect();
        if fresh.is_empty() {
            return None;
        }
        *asking = true;
        Some((surl.clone(), fresh))
    }

    /// The request through `surl` was answered: the next may go. One made
    /// through a registration since replaced changes nothing.
    pub fn answered(&mut self, through: &str) {
        if let Subscription::Live { surl, asking, .. } = self
            && surl == through
        {
            *asking = false;
        }
    }

    /// Whether this is a subscription through `through`.
    pub fn is_through(&self, through: &str) -> bool {
        matches!(self, Subscription::Live { surl, .. } if surl == through)
    }
}

impl People {
    /// What `id` shows as, when the service has said.
    pub fn of(&self, id: &str) -> Option<&str> {
        self.presence.get(id).map(String::as_str)
    }
}

/// The dot's colour for `availability` (unknown: the ghost text colour).
pub fn color(availability: Option<&str>, t: &Look) -> Color {
    match availability {
        Some("Available") => look::color(Rgba::hsla(0.36, 0.7, 0.42, 1.0)),
        Some("Busy") | Some("DoNotDisturb") => t.danger,
        Some("BeRightBack") | Some("Away") => look::color(Rgba::hsla(0.12, 0.9, 0.5, 1.0)),
        // The official client's out-of-office purple (#B4009E).
        Some("OutOfOffice") => look::color(Rgba::hsla(0.84, 1.0, 0.353, 1.0)),
        _ => t.ghost,
    }
}

/// How `availability` reads beside a chat's title.
pub fn label(availability: Option<&str>) -> &'static str {
    match availability {
        Some("Available") => "Available",
        Some("Busy") => "Busy",
        Some("DoNotDisturb") => "Do not disturb",
        Some("BeRightBack") => "Be right back",
        Some("Away") => "Away",
        Some("Offline") => "Offline",
        Some("OutOfOffice") => "Out of office",
        _ => "Unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mris(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| format!("8:orgid:{id}")).collect()
    }

    #[test]
    fn subscriptions_go_one_request_at_a_time_and_only_for_whoever_is_new() {
        let mut sub = Subscription::Waiting;
        assert_eq!(sub.batch(mris(&["ana"])), None, "nothing before the push channel registers");
        sub = Subscription::live("https://trouter.example/a/".into());
        assert_eq!(sub.batch(mris(&["me", "ana", "ben", "ana"])), Some(("https://trouter.example/a/".into(), mris(&["me", "ana", "ben"]))));
        // People coming into view while it is on its way wait for the next.
        assert_eq!(sub.batch(mris(&["cy"])), None);
        assert_eq!(sub.batch(mris(&["dee"])), None);
        sub.answered("https://trouter.example/a/");
        assert_eq!(sub.batch(mris(&["me", "ana", "cy", "dee"])), Some(("https://trouter.example/a/".into(), mris(&["cy", "dee"]))));
        sub.answered("https://trouter.example/a/");
        assert_eq!(sub.batch(mris(&["me", "ana", "cy"])), None, "no one new, no request");
        // A new registration (the channel reconnected, which drops every
        // subscription) subscribes everyone again, whoever was asked before.
        sub = Subscription::live("https://trouter.example/b/".into());
        sub.answered("https://trouter.example/a/");
        assert_eq!(sub.batch(mris(&["me", "ana"])), Some(("https://trouter.example/b/".into(), mris(&["me", "ana"]))));
        sub.answered("https://trouter.example/a/");
        assert_eq!(sub.batch(mris(&["eve"])), None, "an old registration's answer doesn't free the new one's");
    }
}
