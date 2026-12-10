//! People's presence as the window knows it, and how the GPUI app draws it
//! (`presence_color`, `availability_label` in `src/ui/app.rs`): a dot on a
//! person's avatar in the sidebar, mine in the footer, and the open chat's
//! person's in the top bar with its label.

use std::collections::{HashMap, HashSet};

use rune::{Color, El, icon, row};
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

/// The dot's colour for `availability` (unknown: the ghost text colour),
/// as the GPUI app's `presence_color`: Teams' own hues, never the
/// palette's, since a theme's danger or accent can be the unread badge's.
pub fn color(availability: Option<&str>, t: &Look) -> Color {
    match availability {
        Some("Available") => look::color(Rgba::hsla(0.36, 0.7, 0.42, 1.0)),
        // The official client's busy red: on a dark ground the truer red
        // it has there (#D13438, read off its window on 2026-11-30;
        // #C4314B on a light one), which stands further from the
        // out-of-office mark.
        Some("Busy") | Some("DoNotDisturb") if t.dark => look::color(Rgba::hex(0xD13438)),
        Some("Busy") | Some("DoNotDisturb") => look::color(Rgba::hsla(0.972, 0.6, 0.48, 1.0)),
        Some("BeRightBack") | Some("Away") => look::color(Rgba::hsla(0.12, 0.9, 0.5, 1.0)),
        // The official client's out-of-office purple: #D161C4 on a dark
        // ground (read off its window the same day), #B4009E on a light.
        Some("OutOfOffice") if t.dark => look::color(Rgba::hex(0xD161C4)),
        Some("OutOfOffice") => look::color(Rgba::hsla(0.84, 1.0, 0.353, 1.0)),
        _ => t.ghost,
    }
}

/// The presence mark for `availability`, `across` wide (the GPUI app's
/// `presence_dot`): a dot of its colour, and for out of office the
/// official client's ring, what is under it showing through, with its
/// arrow where there is room for one. (As a dot it was told from busy by
/// its hue alone.)
pub fn dot(availability: Option<&str>, across: f32, t: &Look) -> El {
    let color = color(availability, t);
    let dot = row().size(across, across).radius(across / 2.0).shrink_by(0.0);
    if availability != Some("OutOfOffice") {
        return dot.fill(color);
    }
    let ring = dot.border(2.0, color).center();
    if across >= 11.0 { ring.child(icon(&crate::icons::ARROW_LEFT, across - 5.0).color(color)) } else { ring }
}

/// [`dot`] on a disc of the `ground` it sits on, two points of it showing
/// around the dot: the mark at an avatar's corner (the GPUI app's
/// `presence_badge`). `across` is the disc's width.
pub fn badge(availability: Option<&str>, across: f32, ground: Color, t: &Look) -> El {
    row().size(across, across).radius(across / 2.0).shrink_by(0.0).fill(ground).center().child(dot(availability, across - 4.0, t))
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
    fn busy_and_out_of_office_keep_teams_hues_whatever_the_theme() {
        let same = |a: Color, b: Rgba| a == look::color(b);
        let dark = Look::opencode(true, teams_model::theme::Look { contrast: 100, glass_opacity: 100 }, false, 0);
        let light = Look::opencode(false, teams_model::theme::Look { contrast: 100, glass_opacity: 100 }, false, 0);
        assert!(same(color(Some("Busy"), &dark), Rgba::hex(0xD13438)) && same(color(Some("DoNotDisturb"), &dark), Rgba::hex(0xD13438)));
        assert!(same(color(Some("OutOfOffice"), &dark), Rgba::hex(0xD161C4)));
        assert!(same(color(Some("Busy"), &light), Rgba::hsla(0.972, 0.6, 0.48, 1.0)));
        assert!(same(color(Some("OutOfOffice"), &light), Rgba::hsla(0.84, 1.0, 0.353, 1.0)));
        assert_ne!(color(Some("Busy"), &dark), dark.danger, "not the palette's danger");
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
