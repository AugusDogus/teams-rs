//! The window's notice (the GPUI app's status toast: a line over the
//! transcript's foot that goes by itself after eight seconds, thirty for
//! a failed request or words too long for a glance, which also have a
//! button that copies them) and the gate every write from a menu or
//! dialog goes through.
//!
//! A write goes only when this copy may make it: the live copy makes any;
//! an observer beside teams-client only messages in the notes chat, as
//! teams-core's gate has it; offline, none. One that may not go is never
//! asked for: the notice says what didn't happen and why, once (the same
//! notice again keeps the one showing), so a menu pressed twice is one
//! notice and no request, never a refusal per press. Signing out is held
//! the same way but in the live copy (it deletes the session teams-client
//! signs in with). A setting a menu changes (a local mute, a notification
//! level) and Settings' own controls apply in the window and are kept as
//! `Teams::prefs_keep` says.

use std::future::Future;
use std::sync::Arc;

use rune::{El, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use teams_core::api::{Change, Refused, TeamsClient};
use teams_model::failure::Failure;

use crate::chrome;
use crate::look::{self, Look};
use crate::services::Backend;
use crate::state::Teams;
use crate::timers::Timer;

/// How long a notice shows, in seconds (the GPUI app's `SHOWN_FOR`).
pub const SHOWN_FOR: f64 = 8.0;
/// How long one that takes reading shows: a failed request, or more than
/// [`GLANCE`] characters (the GPUI app's `render_toast`).
pub const SHOWN_LONG: f64 = 30.0;
/// The most characters taken in at a glance.
const GLANCE: usize = 80;
/// How long the Copy button shows its tick, in seconds.
pub const COPIED_FOR: f64 = 1.5;

/// The notice showing.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    /// When it goes, on the poll clock.
    pub until: f64,
    /// Its Copy was pressed: the button shows a tick until then.
    pub copied: Option<f64>,
}

/// The failed request `said` tells of, if it does: its first line, read
/// as the GPUI app's toast reads it (`<what>: <request> returned <status>:
/// <answer>`). A line after it is what to do about it.
fn failure(said: &str) -> Option<Failure> {
    Failure::read(said.lines().next()?)
}

/// Whether `said` takes reading: a failed request, or too long for a
/// glance. Such a notice or toast stays [`SHOWN_LONG`] and has Copy.
pub fn long(said: &str) -> bool {
    failure(said).is_some() || said.chars().count() > GLANCE
}

/// How long a notice or a toast saying `said` shows, in seconds.
pub fn shown_for(said: &str) -> f64 {
    if long(said) { SHOWN_LONG } else { SHOWN_FOR }
}

/// A notice's or a toast's words (the GPUI app's `render_toast`), keyed
/// `key`: a failed request as what failed, why in a sentence and the
/// service's codes, each quieter than the last, never the service's
/// answer as it came (Copy has that); any other words whole, wrapped, a
/// second line (what to do about it) quieter under the first.
pub fn words(said: &str, key: &str, t: &Look) -> El {
    let k = &t.kit;
    let (head, rest) = said.split_once('\n').map_or((said, None), |(head, rest)| (head, Some(rest.trim()).filter(|rest| !rest.is_empty())));
    let quiet = |words: &str, part: &str, color| text(words.to_owned()).key(format!("{key}-{part}")).font(k.ty.small).color(color).wrap();
    match failure(said) {
        Some(failure) => col()
            .max_w(420.0)
            .min_w(0.0)
            .shrink()
            .gap(2.0)
            .child(text(failure.what).key(key).font(k.ty.ui_medium).color(k.c.text_base).wrap())
            .children(failure.reason.map(|reason| quiet(&reason, "reason", t.secondary)))
            .children(rest.map(|rest| quiet(rest, "rest", t.secondary)))
            .child(quiet(&failure.codes, "codes", t.tertiary)),
        None => col()
            .max_w(520.0)
            .min_w(0.0)
            .shrink()
            .gap(2.0)
            .child(text(head.to_owned()).key(key).font(look::NOTE).color(k.c.text_base).wrap())
            .children(rest.map(|rest| quiet(rest, "rest", t.tertiary))),
    }
}

/// The button that copies a notice's or a toast's words whole, keyed
/// `key`: a tick while `copied`. Its press is the caller's.
pub fn copy_button(key: &str, copied: bool, t: &Look) -> El {
    let k = &t.kit;
    let glyph = if copied { &crate::icons::CHECK } else { &crate::icons::COPY };
    let label = if copied { "Copied" } else { "Copy" };
    IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Small).label(label).help(label).build(k).key(key)
}

/// Why a write from the window doesn't go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The window is offline, on the cache.
    Offline,
    /// An observer beside teams-client, which changes nothing on the
    /// service but messages in the notes chat, and none of the files it
    /// shares with teams-client.
    Observer,
    /// The live copy, but this change isn't in it yet.
    NotYet,
}

impl Held {
    /// What the notice says of `what` (a phrase: "Muting a chat") held for
    /// this reason: that it didn't happen, why, and where to make it.
    pub fn notice(self, what: &str) -> String {
        match self {
            Held::Offline => format!("{what} wasn't sent: this window is offline, showing teams-client's cache, so nothing changed."),
            Held::Observer => {
                format!("{what} wasn't sent: this copy is read-only beside teams-client, so nothing changed. Make the change in teams-client.")
            }
            Held::NotYet => format!("{what} isn't in this copy yet, so nothing changed. Make the change in teams-client."),
        }
    }
}

impl Teams {
    /// Whether a write changing `change` may go from this window: `None`
    /// when it may, else why not (teams-core's gate, asked before any
    /// request).
    pub fn held(&self, change: Change<'_>) -> Option<Held> {
        match &self.svc.backend {
            Backend::Offline => Some(Held::Offline),
            Backend::Online(online) if online.client.mode().permits(change) => None,
            Backend::Online(_) => Some(Held::Observer),
        }
    }

    /// Whether this is the live copy: online as it, or offline judged as
    /// it (`Services::offline_mode`, for tests of the live copy).
    pub fn live_copy(&self) -> bool {
        match &self.svc.backend {
            Backend::Online(online) => online.role == crate::services::Role::Live,
            Backend::Offline => self.svc.offline_mode == teams_core::api::Mode::Live,
        }
    }

    /// Why a change to a setting kept in prefs.json doesn't go: an
    /// observer's or an offline window's reason, else that this copy
    /// doesn't write the file yet.
    pub fn held_setting(&self) -> Held {
        self.held(Change::Other).unwrap_or(Held::NotYet)
    }

    /// Show `text` for [`SHOWN_FOR`] seconds, or [`SHOWN_LONG`] where it
    /// takes reading ([`long`]). The same text while it shows keeps the
    /// one notice, its time unchanged.
    pub fn notify(&mut self, text: impl Into<String>) {
        let text = text.into();
        if self.ui.menus.notice.as_ref().is_some_and(|n| n.text == text) {
            return;
        }
        let until = self.ui.clock.now() + shown_for(&text);
        self.ui.menus.notice = Some(Notice { text, until, copied: None });
        self.ui.timers.arm(until, Timer::NoticeOver);
    }

    /// The notice's Copy: its words whole on the clipboard, the button a
    /// tick for a moment.
    fn copy_notice(&mut self, tx: &mut Tx) {
        let until = self.ui.clock.now() + COPIED_FOR;
        let Some(notice) = self.ui.menus.notice.as_mut() else { return };
        tx.copy(notice.text.clone());
        notice.copied = Some(until);
        self.ui.timers.arm(until, Timer::NoticeOver);
        self.wake_for_timers(tx);
    }

    /// What the notice says, if one shows.
    pub fn notice_text(&self) -> Option<&str> {
        self.ui.menus.notice.as_ref().map(|n| n.text.as_str())
    }

    /// `what` was held for `why`: the notice says so.
    pub fn hold(&mut self, what: &'static str, why: Held) {
        log::info!("write held ({why:?}): {what}");
        self.notify(why.notice(what));
    }

    /// Ask for `what` (a phrase, "Muting a chat"), which changes `change`:
    /// when this copy may make it, `request` goes on the runtime and
    /// `done` gets its answer, a failure already shown as the notice;
    /// else the notice says why not and nothing goes. Whether it went.
    pub fn write<T, F>(
        &mut self,
        what: &'static str,
        change: Change<'_>,
        request: impl FnOnce(Arc<TeamsClient>) -> F,
        done: impl FnOnce(&mut Teams, anyhow::Result<T>, &mut Tx) -> bool + Send + 'static,
    ) -> bool
    where
        F: Future<Output = anyhow::Result<T>> + Send + 'static,
        T: Send + 'static,
    {
        if let Some(why) = self.held(change) {
            self.hold(what, why);
            return false;
        }
        self.svc.spawn(request, move |s: &mut Teams, result: anyhow::Result<T>, tx| {
            match &result {
                Ok(_) => {}
                // teams-core's gate refused it after all: said once, as
                // any held write.
                Err(e) if e.downcast_ref::<Refused>().is_some() => s.hold(what, Held::Observer),
                // What failed and the service's answer on the first line
                // (read apart by `words`), what to do about it under it.
                Err(e) => {
                    log::warn!("{what} failed: {e:#}");
                    s.notify(format!("{what} failed: {}\nNothing else changed; try again.", crate::status::whole(e)));
                }
            }
            done(s, result, tx);
            true
        })
    }

    /// The notice's time is up (its timer, which fires within the
    /// millisecond the clock rounds to; a notice shown since keeps its own).
    /// While a save to Downloads is on its way the notice stays, as the
    /// GPUI app holds its toast: what the save ends with replaces it.
    pub(crate) fn notice_over(&mut self, now: f64) -> bool {
        let over = self.ui.menus.downloads_active == 0 && self.ui.menus.notice.as_ref().is_some_and(|n| n.until <= now + 0.001);
        if over {
            self.ui.menus.notice = None;
            return true;
        }
        // Or its Copy's tick has shown long enough (the same timer).
        match self.ui.menus.notice.as_mut().filter(|n| n.copied.is_some_and(|until| until <= now + 0.001)) {
            Some(notice) => {
                notice.copied = None;
                true
            }
            None => false,
        }
    }
}

/// The notice over the main card's foot (or the lightbox's, which draws
/// it while open), centred, its foot `bottom` points up, while one shows:
/// deadbolt's status pill (`chrome::notice_pill`, a stand-in for the kit's
/// Toast, gap G15) with the kit's close. It rises 12 points into place
/// with a fade and leaves the way it came; the row it rides in on carries
/// the motion, as a child mounted with its parent rides in with it.
pub fn view(s: &Teams, bottom: f32) -> Option<El> {
    let notice = s.ui.menus.notice.as_ref()?;
    let t = Look::current();
    let k = &t.kit;
    let close = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label("Dismiss")
        .help("Dismiss")
        .on_press(|s: &mut Teams| s.ui.menus.notice = None)
        .build(k)
        .key("notice-close");
    let words = words(&notice.text, "notice-text", &t);
    let action = s.calendar_history_action().map(|redo| {
        Button::new(if redo { "Redo" } else { "Undo" }).variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small).on_press(move |s: &mut Teams| s.repeat_calendar_move(redo))
            .build(k).key("calendar-move-action")
    });
    // A failure, or words too long for a glance: a button copies them
    // whole (the service's answer, for whoever looks into it).
    let copy = long(&notice.text).then(|| copy_button("notice-copy", notice.copied.is_some(), &t).on_press_tx(|s: &mut Teams, tx: &mut Tx| s.copy_notice(tx)));
    let pill = chrome::notice_pill(&t, "notice", row().gap(10.0).items_center().max_w(560.0).child(words).children(action).children(copy).child(close));
    Some(row().key("notice-row").pin(Some(0.0), None, Some(0.0), Some(bottom)).px(16.0).justify_center().transition(chrome::rise()).child(pill))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_write_says_what_didnt_happen_why_and_where_to_make_it() {
        let observer = Held::Observer.notice("Muting a chat");
        assert!(observer.starts_with("Muting a chat wasn't sent: this copy is read-only"), "{observer}");
        assert!(observer.contains("nothing changed") && observer.ends_with("Make the change in teams-client."), "{observer}");
        assert!(Held::Offline.notice("Hiding a chat").contains("offline"));
        assert!(Held::NotYet.notice("Signing out").starts_with("Signing out isn't in this copy yet"));
    }

    #[test]
    fn a_failure_and_long_words_stay_to_be_read() {
        let refused = r#"Send failed: send message returned 403 Forbidden: {"errorCode":209}"#;
        assert!(long(refused) && shown_for(refused) == SHOWN_LONG);
        // What to do about it, on a line of its own, is no part of the answer.
        assert!(failure(&format!("{refused}\nNothing else changed; try again.")).is_some_and(|f| f.codes == "403 Forbidden · 209"));
        assert!(!long("Added :party_parrot:") && shown_for("Saved to Downloads") == SHOWN_FOR);
        assert!(long(&"word ".repeat(17)));
    }
}
