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

use std::sync::Arc;

use rune::{El, Tx, col, row, text};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone};
use rune_kit::{Callout, ControlSize, CopyButton, CopyButtonState, IconButton, IconButtonVariant};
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
const COPIED_FOR: f64 = 1.5;

/// Why a notice is showing, so transient sync failures can clear themselves
/// when a later poll succeeds without dismissing unrelated notices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NoticeKind {
    #[default]
    General,
    UpdatesFailed,
    Downloading,
}

/// The notice showing.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    /// Chosen at render time, since the mode can change while a download runs.
    masked: Option<String>,
    /// When it goes, on the poll clock.
    pub until: f64,
    pub copy: CopyButtonState,
    pub kind: NoticeKind,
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

/// Transient confirmation belongs to the control, never to the error text.
pub fn error_copy(s: &Teams, message: &str, key: &'static str) -> anomaly_rune_ui::CopyButton<Teams> {
    let state = s.ui.menus.error_copies.get(key).cloned().unwrap_or_default();
    anomaly_rune_ui::CopyButton::new(key, message, &state, move |s: &mut Teams| s.ui.menus.error_copies.entry(key).or_default()).compact()
}

/// Keep the full service error selectable as well as offering one-click Copy.
pub fn error_callout(s: &Teams, message: &str, text_key: &'static str, copy_key: &'static str, t: &Look) -> El {
    let clean = teams_model::failure::sanitize_error_text(message);
    let k = &t.kit;
    let copy = error_copy(s, &clean, copy_key).show_label(true).build(t.paint()).help("Copy what went wrong");
    Callout::danger().role("alert").child(error_text(&clean, text_key, t)).action(copy).build(k)
}

fn error_text(message: &str, key: &'static str, t: &Look) -> El {
    text(message).key(key).font(t.kit.ty.ui).color(t.kit.c.text_base)
        .wrap().wrap_anywhere().w_full().selectable(true).selection_color(t.selection)
}

/// Scroll long service responses independently of a dialog's retry actions.
pub fn dialog_error(message: &str, key: &'static str, t: &Look) -> Callout {
    let clean = teams_model::failure::sanitize_error_text(message);
    let words = rune_kit::popover::fit_scroll(error_text(&clean, key, t)).max_h(120.0);
    Callout::danger().role("alert").child(words)
}

/// A notice or toast can disappear between drawing and activation. The kit's
/// bind requires a permanent state slot, so only trigger a still-mounted copy.
pub fn copy_button(
    text: &str,
    state: &CopyButtonState,
    access: impl Fn(&mut Teams) -> Option<&mut CopyButtonState> + 'static,
) -> CopyButton {
    CopyButton::new(text)
        .control_size(ControlSize::Small)
        .help("Copy")
        .copied_help("Copied")
        .copied(state.is_copied())
        .on_copy(move |s: &mut Teams, tx| {
            if let Some(state) = access(s) {
                state.trigger_tx(COPIED_FOR, tx);
            }
        })
}

/// Why a write from the window doesn't go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The window is offline, on the cache.
    Offline,
    /// An observer can change only messages in the notes chat. It never
    /// writes shared files.
    Observer,
    /// The live copy, but this change isn't in it yet.
    NotYet,
}

impl Held {
    /// What the notice says of `what` (a phrase: "Muting a chat") held for
    /// this reason: that it didn't happen, why, and where to make it.
    pub fn notice(self, what: &str) -> String {
        match self {
            #[cfg(target_arch = "wasm32")]
            Held::Offline => format!("{what} requires a connected account. Open the desktop app to do this."),
            #[cfg(not(target_arch = "wasm32"))]
            Held::Offline => format!("{what} wasn't sent: this window is offline, so nothing changed. Try again in the live app."),
            Held::Observer => {
                format!("{what} wasn't sent: this copy is read-only, so nothing changed. Make the change in the live app.")
            }
            Held::NotYet => format!("{what} isn't in this copy yet, so nothing changed. Use a build that supports this action."),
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
        self.show_notice(text.into(), None, NoticeKind::General);
    }

    pub(crate) fn notify_private(&mut self, text: String, masked: impl Into<String>) {
        self.show_notice(text, Some(masked.into()), NoticeKind::General);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn notify_loading(&mut self, text: String, masked: impl Into<String>) {
        self.show_notice(text, Some(masked.into()), NoticeKind::Downloading);
    }

    pub(crate) fn notify_updates_failed(&mut self, text: String, masked: impl Into<String>) {
        self.show_notice(text, Some(masked.into()), NoticeKind::UpdatesFailed);
    }

    /// Clear a chat-list sync failure notice once a later poll succeeds,
    /// leaving any unrelated notice untouched.
    pub(crate) fn clear_updates_failed_notice(&mut self) -> bool {
        if self.ui.menus.notice.as_ref().is_some_and(|n| n.kind == NoticeKind::UpdatesFailed) {
            self.ui.menus.notice = None;
            true
        } else {
            false
        }
    }

    fn show_notice(&mut self, text: String, masked: Option<String>, kind: NoticeKind) {
        let text = teams_model::failure::sanitize_error_text(&text);
        if self.ui.menus.notice.as_ref().is_some_and(|n| n.text == text && n.masked == masked && n.kind == kind) {
            return;
        }
        let until = self.ui.clock.now() + shown_for(&text);
        self.ui.menus.notice = Some(Notice { text, masked, until, copy: CopyButtonState::new(), kind });
        self.ui.timers.arm(until, Timer::NoticeOver);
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
        F: crate::services::Request<Output = anyhow::Result<T>> + 'static,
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
                    s.notify_private(
                        format!("{what} failed: {}\nNothing else changed; try again.", crate::status::whole(e)),
                        format!("{what} failed. Try again."),
                    );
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
        let over = !self.has_downloads() && self.ui.menus.notice.as_ref().is_some_and(|n| n.until <= now + 0.001);
        if over {
            self.ui.menus.notice = None;
        }
        over
    }

    pub(crate) fn poll_copy_buttons(&mut self, now: f64) -> bool {
        let mut changed = self.ui.menus.notice.as_mut().is_some_and(|n| n.copy.poll(now));
        changed |= self.ui.layers.event_modal.as_mut().is_some_and(|m| m.link_copy.poll(now));
        changed |= self.ui.layers.video_player.as_mut().is_some_and(|v| v.error_copy.poll(now));
        self.ui.menus.error_copies.retain(|_, state| {
            changed |= state.poll(now);
            state.is_copied()
        });
        for composer in &mut self.ui.composer {
            changed |= composer.toast.as_mut().is_some_and(|t| t.copy.poll(now));
        }
        changed
    }
}

/// The notice over the main card's foot (or the lightbox's, which draws
/// it while open), centred, its foot `bottom` points up, while one shows:
/// deadbolt's status pill (`chrome::notice_pill`, a stand-in for the kit's
/// Toast, gap G15) with the kit's close. It rises 12 points into place
/// with a fade and leaves the way it came; the row it rides in on carries
/// the motion, as a child mounted with its parent rides in with it.
pub fn view(s: &Teams, bottom: f32) -> Option<El> {
    view_in(s, bottom, 0.0)
}

/// Leave the panel beside the composer out of the centering area.
pub(crate) fn view_in(s: &Teams, bottom: f32, right: f32) -> Option<El> {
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
    let shown = if t.streamer { notice.masked.as_deref().unwrap_or(&notice.text) } else { &notice.text };
    let words = words(shown, "notice-text", &t);
    let action = s.calendar_history_action().map(|redo| {
        Button::new(if redo { "Redo" } else { "Undo" }).tone(ButtonTone::GhostMuted)
            .size(ButtonSize::Small).on_press(move |s: &mut Teams| s.repeat_calendar_move(redo))
            .build(t.paint()).key("calendar-move-action")
    });
    // A failure, or words too long for a glance: a button copies them
    // whole (the service's answer, for whoever looks into it).
    let copy = long(shown).then(|| {
        copy_button(shown, &notice.copy, |s| s.ui.menus.notice.as_mut().map(|n| &mut n.copy))
            .build(k).key("notice-copy")
    });
    let spinner = (notice.kind == NoticeKind::Downloading)
        .then(|| crate::sidebar::loader(s, "notice-loading", 14.0, &t).a11y_hidden());
    let pill = chrome::notice_pill(&t, "notice", row().gap(10.0).items_center().max_w(560.0).children(spinner).child(words).children(action).children(copy).child(close));
    Some(row().key("notice-row").pin(Some(0.0), None, Some(right), Some(bottom)).px(16.0).justify_center().transition(chrome::rise()).child(pill))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_write_says_what_didnt_happen_why_and_where_to_make_it() {
        let observer = Held::Observer.notice("Muting a chat");
        assert!(observer.starts_with("Muting a chat wasn't sent: this copy is read-only"), "{observer}");
        assert!(observer.contains("nothing changed") && observer.ends_with("Make the change in the live app."), "{observer}");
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
