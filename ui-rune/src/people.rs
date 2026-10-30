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
    /// observer never registers one). The 60 s read stays as the backstop.
    Live { surl: String, subscribed: HashSet<String> },
    /// The service turned the subscription away: the 60 s read alone keeps
    /// presence.
    Refused,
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
