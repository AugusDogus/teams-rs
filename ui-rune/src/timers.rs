//! The window's clock and its short timers, on rune's poll clock (plan
//! §2.5): a handler arms a timer at a time on that clock, and the poll,
//! which rune runs at the start of every frame with the clock, fires the
//! ones due and asks for a wake at the next. Headless (tests, `--snap`)
//! the clock is virtual, so a test steps past a timer with
//! `Runtime::frame`.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rune::Tx;

use crate::state::{Pane, Teams};

// Keyed wakes share one namespace per window. A replacement or cancellation
// must never disarm a different feature (in particular a stalled video tick).
pub(crate) const VIDEO_WAKE: rune::WakeKey = rune::WakeKey::new(1);
#[cfg(target_os = "linux")]
pub(crate) const GLIDE_WAKE: rune::WakeKey = rune::WakeKey::new(2);
pub(crate) const LOCAL_EMOJI_WAKE: rune::WakeKey = rune::WakeKey::new(3);

/// The poll clock, as of the last poll.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    /// The clock at the last poll, in seconds since the first frame.
    polled: f64,
    /// When that poll ran, for a window whose clock follows the wall: a
    /// handler between frames (a push landing while the window idles)
    /// reads the clock as it is then, not as the last frame left it.
    /// `None` headless, where the clock moves only with the frames.
    wall: Option<Instant>,
    /// What this clock read at its window's first frame: another
    /// window's clock, continued.
    base: f64,
}

impl Clock {
    /// A clock that moves with the frames alone: tests and scenes.
    pub fn frames() -> Clock {
        Clock::default()
    }

    /// A window's clock, which follows the wall between frames.
    pub fn wall() -> Clock {
        Clock { polled: 0.0, wall: Some(Instant::now()), base: 0.0 }
    }

    /// A clock for another window, reading as this one does now and going
    /// on from there (its own polls count from its first frame): the
    /// times the windows keep in the model they share are on one clock.
    pub fn continued(&self) -> Clock {
        let base = self.now();
        Clock { polled: base, wall: self.wall.map(|_| Instant::now()), base }
    }

    /// A poll ran at `t`.
    pub fn polled(&mut self, t: f64) {
        self.polled = self.base + t;
        if self.wall.is_some() {
            self.wall = Some(Instant::now());
        }
    }

    /// The clock now, in seconds since the first frame.
    pub fn now(&self) -> f64 {
        self.polled + self.wall.map_or(0.0, |at| at.elapsed().as_secs_f64())
    }
}

/// What a timer does when it fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    /// A typist may have timed out: the typing lines drop whoever has.
    TypingExpiry,
    /// A jumped-to message's flash in the pane has faded.
    FlashOver(crate::state::Pane),
    /// A sidebar or conversation load may have taken long enough for its
    /// spinner.
    LoadingShown,
    /// The notice has shown long enough.
    NoticeOver,
    /// A card's copy button has shown its tick long enough.
    CopiedOver,
    /// The pane's composer toast may have shown long enough.
    ToastOver(crate::state::Pane),
    /// An animation in view is due its next frame.
    AnimFrame,
    /// Typing in the GIF picker's search has paused: the search of this
    /// sequence number goes, if it is still the latest.
    GifSearch(u64),
    /// The calendar's minute: the now line moves.
    CalNow,
    /// The calendar search field's most recent edit has settled.
    CalFind(u64),
    /// The meeting reminders' half minute.
    Reminders,
    /// Typing in a new event's attendee field (the optional one when
    /// true) has paused: the lookup of this sequence number goes, if it
    /// is still the latest.
    AttendeeSearch(u64, bool),
    /// The call's tick: its state, roster and talk read.
    CallTick,
    /// A ringing call's tone has played out: it rings again, if it is
    /// still the ring of this number.
    Ring(u64),
    /// A running meeting's clock beside its chat's title.
    MeetingClock,
    /// The Recordings view follows the transcription queue.
    Recordings,
    /// A channel's or a team's mute for a while may have run out.
    MuteOver,
    /// The pointer may have rested on an avatar long enough for its card.
    ProfileOpen,
    /// The pointer may have stayed off a card and its avatar long enough
    /// for it to close.
    ProfileGrace,
    /// A "Seen by" list or a list of who reacted closed long enough ago
    /// that the next waits for the pointer's rest again: a redraw.
    HoverInstantOver,
}

/// The armed timers, by when they fire.
#[derive(Default)]
pub struct Timers {
    /// By (due, in milliseconds on the clock; the order they were armed).
    due: BTreeMap<(u64, u64), Timer>,
    seq: u64,
    /// Earliest millisecond deadline already scheduled with Rune via `wake`,
    /// so repeated polls while waiting on the same timer don't pile up
    /// drifting sub-millisecond wakes.
    woke_at: Cell<Option<u64>>,
}

impl Timers {
    /// Fire `timer` at `at` on the clock, replacing any superseded timer of
    /// the same singleton or debounced slot and deduplicating exact matches.
    pub fn arm(&mut self, at: f64, timer: Timer) {
        let due = ceil_ms(at);
        self.due.retain(|&(existing_due, _), &mut existing| {
            !replaces(existing, timer) && !(existing_due == due && existing == timer)
        });
        self.seq += 1;
        self.due.insert((due, self.seq), timer);
    }

    /// The timers due by `now`, taken out, earliest first.
    pub fn take_due(&mut self, now: f64) -> Vec<Timer> {
        let now_ms = floor_ms(now);
        if self.woke_at.get().is_some_and(|at| at <= now_ms) {
            self.woke_at.set(None);
        }
        if self.due.keys().next().is_none_or(|&(at, _)| at > now_ms) {
            return Vec::new();
        }
        let later = self.due.split_off(&(now_ms + 1, 0));
        std::mem::replace(&mut self.due, later).into_values().collect()
    }

    /// Ask rune to poll again when the next timer is due, `now` being the
    /// clock (from the poll, where skipping an already-scheduled wake avoids
    /// piling up sub-millisecond deadlines across frames).
    pub fn wake(&self, now: f64, tx: &mut Tx) {
        let now_ms = floor_ms(now);
        if self.woke_at.get().is_some_and(|at| at <= now_ms) {
            self.woke_at.set(None);
        }
        if let Some(at) = self.schedule_wake(now, tx) {
            self.woke_at.set(Some(at));
        }
    }

    /// Only polls remember deadlines. A handler's wall clock can lead the
    /// frame's poll clock, so its delay is not a reliable absolute deadline.
    fn schedule_wake(&self, now: f64, tx: &mut Tx) -> Option<u64> {
        let &(at, _) = self.due.keys().next()?;
        if self.woke_at.get().is_some_and(|w| w <= at && w as f64 / 1000.0 - now > 0.005) {
            return None;
        }
        let wait = (at as f64 / 1000.0 - now.max(0.0)).max(0.0);
        tx.wake_after(Duration::from_secs_f64(wait));
        (wait > 0.0).then_some(at)
    }

    pub fn is_empty(&self) -> bool {
        self.due.is_empty()
    }
}

/// Whether arming `incoming` supersedes an already-armed `existing` timer
/// whose state holds only a single latest deadline or sequence number.
fn replaces(existing: Timer, incoming: Timer) -> bool {
    match (existing, incoming) {
        (Timer::FlashOver(a), Timer::FlashOver(b)) | (Timer::ToastOver(a), Timer::ToastOver(b)) => a == b,
        (Timer::NoticeOver, Timer::NoticeOver)
        | (Timer::CopiedOver, Timer::CopiedOver)
        | (Timer::AnimFrame, Timer::AnimFrame)
        | (Timer::GifSearch(_), Timer::GifSearch(_))
        | (Timer::CalNow, Timer::CalNow)
        | (Timer::CalFind(_), Timer::CalFind(_))
        | (Timer::Reminders, Timer::Reminders)
        | (Timer::AttendeeSearch(_, _), Timer::AttendeeSearch(_, _))
        | (Timer::CallTick, Timer::CallTick)
        | (Timer::Ring(_), Timer::Ring(_))
        | (Timer::MeetingClock, Timer::MeetingClock)
        | (Timer::Recordings, Timer::Recordings)
        | (Timer::ProfileOpen, Timer::ProfileOpen)
        | (Timer::ProfileGrace, Timer::ProfileGrace) => true,
        _ => false,
    }
}

impl Teams {
    /// From a handler that may have armed a timer: ask rune to poll when
    /// the next one is due. The poll asks at its end, but rune runs it
    /// ahead of the frame's handlers, so a timer a handler arms would
    /// otherwise wait for a frame that a window at rest never runs.
    pub fn wake_for_timers(&self, tx: &mut Tx) {
        self.ui.timers.schedule_wake(self.ui.clock.now(), tx);
    }

    /// Fire the timers due at `now`: whether the view changed.
    pub fn fire_timers(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        for timer in self.ui.timers.take_due(now) {
            let fired = match timer {
                Timer::TypingExpiry => self.expire_typists(now),
                Timer::FlashOver(pane) => self.end_flash(pane, now),
                Timer::LoadingShown => self.any_loading() && (self.updates_loading() || Pane::ALL.into_iter().any(|pane| self.conv_loading(pane))),
                Timer::NoticeOver => self.notice_over(now),
                Timer::CopiedOver => self.copied_over(now),
                Timer::ToastOver(pane) => self.toast_over(pane, now),
                Timer::AnimFrame => {
                    // The poll plays them next (`Teams::play_media`).
                    self.m.write_here().media.anims.fired();
                    false
                }
                Timer::GifSearch(seq) => self.gif_search_due(seq),
                Timer::CalNow => self.tick_calendar_clock(),
                Timer::CalFind(seq) => self.calendar_find_due(seq),
                Timer::Reminders => self.tick_reminders(),
                Timer::AttendeeSearch(seq, optional) => self.attendee_search_due(seq, optional),
                Timer::CallTick => self.call_tick_due(),
                Timer::Ring(number) => self.ring_again(number),
                Timer::MeetingClock => self.tick_meeting_clock(),
                Timer::Recordings => self.tick_recordings(),
                Timer::MuteOver => self.prune_mutes(),
                Timer::ProfileOpen => self.profile_open_due(now),
                Timer::ProfileGrace => self.profile_grace_due(now),
                Timer::HoverInstantOver => self.hover_instant_over(now),
            };
            if fired && matches!(timer, Timer::NoticeOver | Timer::ToastOver(_) | Timer::ProfileOpen | Timer::ProfileGrace) {
                tx.animated();
            }
            changed |= fired;
        }
        changed
    }

    /// A "Seen by" or reaction-people hover list's instant window may have
    /// expired: clear any that have passed so anchors wait for hover rest
    /// again, and redraw only when at least one actually ended.
    fn hover_instant_over(&mut self, now: f64) -> bool {
        let mut expired = false;
        if let Some(at) = self.ui.reacts.people.last_closed
            && !crate::profile::in_instant_window(Some(at), now)
        {
            self.ui.reacts.people.last_closed = None;
            expired = true;
        }
        for slot in &mut self.ui.transcript.seen_closed {
            if let Some(at) = *slot
                && !crate::profile::in_instant_window(Some(at), now)
            {
                *slot = None;
                expired = true;
            }
        }
        expired
    }
}

/// A time on the clock in whole milliseconds, rounded up so a timer never
/// fires before its time.
fn ceil_ms(t: f64) -> u64 {
    (t.max(0.0) * 1000.0).ceil() as u64
}

/// The current clock time in whole milliseconds, rounded down (with a tiny
/// representation epsilon) so timers armed with [`ceil_ms`] never fire early.
fn floor_ms(t: f64) -> u64 {
    (t.max(0.0) * 1000.0 + 1e-5).floor() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::Cache;

    #[test]
    fn timers_fire_once_when_due_in_order() {
        let mut timers = Timers::default();
        timers.arm(22.05, Timer::TypingExpiry);
        timers.arm(10.0, Timer::TypingExpiry);
        assert!(timers.take_due(9.999).is_empty());
        assert_eq!(timers.take_due(10.0), vec![Timer::TypingExpiry]);
        assert!(timers.take_due(22.0).is_empty());
        assert_eq!(timers.take_due(30.0), vec![Timer::TypingExpiry]);
        assert!(timers.is_empty());
    }

    #[test]
    fn a_clock_of_frames_stands_still_between_them() {
        let mut clock = Clock::frames();
        clock.polled(4.5);
        assert_eq!(clock.now(), 4.5);
    }

    #[test]
    fn timers_never_fire_before_their_sub_millisecond_deadline() {
        let mut timers = Timers::default();
        timers.arm(10.0408, Timer::AnimFrame);
        assert!(timers.take_due(10.0401).is_empty(), "must not fire 0.7 ms early");
        assert!(timers.take_due(10.0409).is_empty(), "waits for its rounded ms");
        assert_eq!(timers.take_due(10.041), vec![Timer::AnimFrame]);
        assert!(timers.is_empty());

        // IEEE-754 value whose `* 1000.0` sits just below an integer (10289.999999999998).
        timers.arm(10.29, Timer::NoticeOver);
        assert_eq!(timers.take_due(10.29), vec![Timer::NoticeOver]);
    }

    #[test]
    fn singleton_and_debounce_timers_replace_stale_entries_while_multi_timers_stay() {
        let mut timers = Timers::default();
        timers.arm(1.3, Timer::GifSearch(1));
        timers.arm(1.4, Timer::GifSearch(2));
        timers.arm(1.5, Timer::GifSearch(3));
        assert_eq!(timers.due.len(), 1);
        assert!(timers.take_due(1.45).is_empty());
        assert_eq!(timers.take_due(1.5), vec![Timer::GifSearch(3)]);

        timers.arm(2.0, Timer::FlashOver(Pane::Main));
        timers.arm(2.5, Timer::FlashOver(Pane::Thread));
        timers.arm(3.0, Timer::FlashOver(Pane::Main));
        assert_eq!(timers.due.len(), 2, "per-pane flash timers stay independent");
        assert_eq!(timers.take_due(2.5), vec![Timer::FlashOver(Pane::Thread)]);
        assert_eq!(timers.take_due(3.0), vec![Timer::FlashOver(Pane::Main)]);

        timers.arm(5.0, Timer::ProfileOpen);
        timers.arm(5.2, Timer::ProfileOpen);
        assert_eq!(timers.due.len(), 1);
        assert!(timers.take_due(5.0).is_empty());
        assert_eq!(timers.take_due(5.2), vec![Timer::ProfileOpen]);

        // Multi-instance timers keep distinct deadlines, deduplicating exact duplicates.
        timers.arm(10.0, Timer::MuteOver);
        timers.arm(10.0, Timer::MuteOver);
        timers.arm(20.0, Timer::MuteOver);
        assert_eq!(timers.due.len(), 2);
        assert_eq!(timers.take_due(10.0), vec![Timer::MuteOver]);
        assert_eq!(timers.take_due(20.0), vec![Timer::MuteOver]);
    }

    #[test]
    fn wake_caches_the_scheduled_deadline_and_rearms_for_earlier_timers() {
        let mut timers = Timers::default();
        let mut tx = Tx::default();
        timers.arm(40.0, Timer::Reminders);
        timers.wake(10.0, &mut tx);
        assert_eq!(timers.woke_at.get(), Some(40_000));

        // Later frames keep the same cached wake.
        timers.wake(15.0, &mut tx);
        assert_eq!(timers.woke_at.get(), Some(40_000));

        // An earlier timer supersedes the cached wake immediately.
        timers.arm(15.55, Timer::ProfileOpen);
        timers.wake(15.0, &mut tx);
        assert_eq!(timers.woke_at.get(), Some(15_550));

        // Once fired, the cached wake clears and re-arms for the remaining timer.
        assert_eq!(timers.take_due(15.55), vec![Timer::ProfileOpen]);
        assert_eq!(timers.woke_at.get(), None);
        timers.wake(15.55, &mut tx);
        assert_eq!(timers.woke_at.get(), Some(40_000));
    }

    #[test]
    fn hover_instant_over_redraws_only_when_an_instant_window_actually_ends() {
        let mut s = Teams::from_cache(Cache::Fixtures(Default::default()), None);
        s.ui.clock.polled(1.0);
        s.ui.reacts.people.last_closed = Some(1.0);
        s.ui.timers.arm(1.401, Timer::HoverInstantOver);

        // A second close extends the window before the first timer fires.
        s.ui.reacts.people.last_closed = Some(1.2);
        s.ui.timers.arm(1.601, Timer::HoverInstantOver);

        // First timer fires while the extended window is still active: no redraw.
        s.ui.clock.polled(1.401);
        assert!(!s.fire_timers(1.401, &mut Tx::default()));
        assert_eq!(s.ui.reacts.people.last_closed, Some(1.2));

        // Second timer fires after the extended window passes: redraws and clears.
        s.ui.clock.polled(1.601);
        assert!(s.fire_timers(1.601, &mut Tx::default()));
        assert_eq!(s.ui.reacts.people.last_closed, None);
    }

    #[test]
    fn loading_shown_skips_redraw_while_only_a_fresh_load_is_within_delay() {
        let mut s = Teams::from_cache(Cache::Fixtures(Default::default()), None);
        s.ui.clock.polled(0.0);
        s.begin_loading_updates();
        // First load finished quickly, then a later load began before the old timer fires.
        s.ui.clock.polled(0.2);
        s.begin_loading_updates();
        s.ui.clock.polled(0.26);
        assert!(!s.fire_timers(0.26, &mut Tx::default()), "stale timer must not redraw while the fresh load is within LOADING_DELAY");
        s.ui.clock.polled(0.46);
        assert!(s.fire_timers(0.46, &mut Tx::default()), "fresh load crossed LOADING_DELAY");
    }
}
