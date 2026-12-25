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
    pub failed: Option<Failed>,
    /// The push channel has registered.
    pub pushes: bool,
}

/// A refresh that failed, and when.
pub struct Failed {
    /// What it said, cut to fit the line.
    pub brief: String,
    /// The whole of what it said, for the line's tooltip.
    pub whole: String,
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
            let at = now();
            link.failed = Some(Failed { brief: format!("{} at {at}", brief(error)), whole: format!("{} at {at}", self::whole(error)) });
        }
    }

    /// The push channel connected; whether it had before.
    pub fn pushes_on(&mut self) -> bool {
        self.link_mut().is_some_and(|link| std::mem::replace(&mut link.pushes, true))
    }

    /// Already online with a recorded refresh and no failure or partial
    /// warning to clear (so an empty silent delta changes nothing shown).
    pub fn is_steady_online(&self) -> bool {
        match self {
            Status::Offline => true,
            Status::Observer(link) | Status::Live(link) => {
                link.refreshed.is_some() && link.failed.is_none() && link.partial.is_none()
            }
        }
    }

    /// The line's text, when one shows: an observer's (offline and the
    /// live copy show none).
    pub fn line(&self) -> Option<String> {
        self.said(false)
    }

    /// The line with a failure's words whole: its tooltip, since the bar
    /// is one line and cuts what doesn't fit.
    pub fn tip(&self) -> Option<String> {
        self.said(true)
    }

    fn said(&self, whole: bool) -> Option<String> {
        let (mut parts, link) = match self {
            Status::Offline | Status::Live(_) => return None,
            Status::Observer(link) => (vec!["Observer, read-only".to_owned()], link),
        };
        let failed = link.failed.as_ref().map(|failed| if whole { &failed.whole } else { &failed.brief });
        match (failed, link.refreshed.is_some() || link.partial.is_some()) {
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
    let t = Look::current();
    let hidden = t.streamer && matches!(status, Status::Observer(link) if link.failed.is_some());
    let line = if hidden { "Observer, read-only · Offline. Details hidden in streamer mode.".to_owned() } else { status.line()? };
    let tip = if hidden { line.clone() } else { status.tip().unwrap_or_default() };
    // One line, cut where the bar ends: the whole of it under the pointer.
    let label = text(line).key("status-text").font(look::META).color(t.secondary).truncate().shrink().help(tip);
    // On the window's ground under the main card's frame, which parts it
    // from the window.
    let bar = row().w_full().h(24.0).px(18.0).gap(8.0).items_center().fill(t.sidebar).child(col().w(6.0).h(6.0).radius(3.0).fill(t.accent)).child(label);
    Some(col().key("status").w_full().child(bar))
}

fn now() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

/// An error's words whole, on one line: what a notice or a toast shows
/// of it and what its Copy copies (`notice::words`). The name is from when
/// it was the first line cut at 60 characters, which left a failure with
/// no way to read the rest of it; it stays for its callers.
pub fn short(error: &anyhow::Error) -> String {
    whole(error)
}

/// An error and what it came of, on one line, with any raw HTML stripped.
pub fn whole(error: &anyhow::Error) -> String {
    let cleaned = teams_model::failure::sanitize_error_text(&format!("{error:#}"));
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The status bar's short form. The tooltip carries the whole error.
fn brief(error: &anyhow::Error) -> String {
    let text = teams_model::failure::sanitize_error_text(&error.to_string());
    let line = text.lines().next().unwrap_or_default();
    match line.char_indices().nth(60) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_owned(),
    }
}
