//! The status line: what kind of copy this window is (and why it isn't
//! live when it was asked to be), whether it reaches the service, and when
//! the sidebar was last refreshed, so an observer beside the GPUI app is
//! never taken for it. The live copy is the GPUI app's own window, which
//! has no such bar: a refresh that fails says so in the notice instead
//! (`Teams::on_updates`).

use rune::{El, col, row, text};

use crate::look::{self, Look};

/// What the status line says.
pub enum Status {
    /// The cache only: scenes, snaps and tests, and `TEAMS_OFFLINE=1`.
    /// Nothing is shown, so a scene draws as it always has.
    Offline,
    /// An observer beside the GPUI app: it reads the service and changes
    /// nothing there.
    Observer(Link),
    /// The one live copy.
    Live(Link),
}

/// How an online window stands with the service.
#[derive(Default)]
pub struct Link {
    /// Why this copy is an observer though `TEAMS_RUNE_LIVE=1` asked for
    /// live.
    pub live_refused: Option<String>,
    /// When the sidebar was last rebuilt or updated from `/updates` (local
    /// time).
    pub refreshed: Option<String>,
    /// When `/updates` last answered with a partial list, which leaves the
    /// sidebar as it was; cleared by the next whole one.
    pub partial: Option<String>,
    /// The last refresh failed, with what it said; cleared by the next one
    /// that lands.
    pub failed: Option<String>,
    /// The push channel has registered.
    pub pushes: bool,
}

impl Status {
    /// How the window stands with the service, when it is online.
    fn link_mut(&mut self) -> Option<&mut Link> {
        match self {
            Status::Offline => None,
            Status::Observer(link) | Status::Live(link) => Some(link),
        }
    }

    /// A refresh landed now: applied, or `partial` and so kept out.
    pub fn refreshed(&mut self, partial: bool) {
        if let Some(link) = self.link_mut() {
            let at = Some(now());
            if partial {
                link.partial = at;
            } else {
                link.refreshed = at;
                link.partial = None;
            }
            link.failed = None;
        }
    }

    /// A refresh failed now.
    pub fn failed(&mut self, error: &anyhow::Error) {
        if let Some(link) = self.link_mut() {
            link.failed = Some(format!("{} at {}", short(error), now()));
        }
    }

    pub fn pushes_on(&mut self) {
        if let Some(link) = self.link_mut() {
            link.pushes = true;
        }
    }

    /// The line's text, when one shows: an observer's (offline and the
    /// live copy show none).
    pub fn line(&self) -> Option<String> {
        let (mut parts, link) = match self {
            Status::Offline | Status::Live(_) => return None,
            Status::Observer(link) => (vec!["Observer, read-only".to_owned()], link),
        };
        match (&link.failed, link.refreshed.is_some() || link.partial.is_some()) {
            (Some(failed), _) => parts.push(format!("offline: {failed}")),
            (None, true) => parts.push("online".to_owned()),
            (None, false) => parts.push("connecting".to_owned()),
        }
        if let Some(at) = &link.refreshed {
            parts.push(format!("refreshed {at}"));
        }
        if let Some(at) = &link.partial {
            parts.push(format!("partial list at {at}, sidebar kept"));
        }
        if link.pushes {
            parts.push("pushes on".to_owned());
        }
        if let Some(why) = &link.live_refused {
            parts.push(format!("not live: {why}"));
        }
        Some(parts.join(" · "))
    }
}

/// The bar along the window's bottom, under a hairline, when one shows.
pub fn view(status: &Status) -> Option<El> {
    let line = status.line()?;
    let t = Look::current();
    let label = text(line).key("status-text").font(look::META).color(t.secondary).truncate().shrink();
    // On the window's ground under the main card's frame, which parts it
    // from the window.
    let bar = row().w_full().h(24.0).px(18.0).gap(8.0).items_center().fill(t.sidebar).child(col().w(6.0).h(6.0).radius(3.0).fill(t.accent)).child(label);
    Some(col().key("status").w_full().child(bar))
}

fn now() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

/// An error's first line, short enough for a line of the window (the whole
/// of it is in the log).
pub fn short(error: &anyhow::Error) -> String {
    let text = error.to_string();
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(60) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_owned(),
    }
}
