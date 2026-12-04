//! The window's clock and its short timers, on rune's poll clock (plan
//! §2.5): a handler arms a timer at a time on that clock, and the poll,
//! which rune runs at the start of every frame with the clock, fires the
//! ones due and asks for a wake at the next. Headless (tests, `--snap`)
//! the clock is virtual, so a test steps past a timer with
//! `Runtime::frame`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rune::Tx;

use crate::state::Teams;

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
}

impl Timers {
    /// Fire `timer` at `at` on the clock.
    pub fn arm(&mut self, at: f64, timer: Timer) {
        self.seq += 1;
        self.due.insert((ms(at), self.seq), timer);
    }

    /// The timers due by `now`, taken out, earliest first.
    pub fn take_due(&mut self, now: f64) -> Vec<Timer> {
        let later = self.due.split_off(&(ms(now) + 1, 0));
        std::mem::replace(&mut self.due, later).into_values().collect()
    }

    /// Ask rune to poll again when the next timer is due, `now` being the
    /// clock (from the poll, where asking again each frame adds no polls).
    pub fn wake(&self, now: f64, tx: &mut Tx) {
        if let Some(&(at, _)) = self.due.keys().next() {
            tx.wake_after(Duration::from_millis(at.saturating_sub(ms(now))));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.due.is_empty()
    }
}

impl Teams {
    /// From a handler that may have armed a timer: ask rune to poll when
    /// the next one is due. The poll asks at its end, but rune runs it
    /// ahead of the frame's handlers, so a timer a handler arms would
    /// otherwise wait for a frame that a window at rest never runs.
    pub fn wake_for_timers(&self, tx: &mut Tx) {
        self.ui.timers.wake(self.ui.clock.now(), tx);
    }

    /// Fire the timers due at `now`: whether the view changed.
    pub fn fire_timers(&mut self, now: f64) -> bool {
        let mut changed = false;
        for timer in self.ui.timers.take_due(now) {
            changed |= match timer {
                Timer::TypingExpiry => self.expire_typists(now),
                Timer::FlashOver(pane) => self.end_flash(pane, now),
                Timer::LoadingShown => self.any_loading(),
                Timer::NoticeOver => self.notice_over(now),
                Timer::CopiedOver => self.copied_over(now),
                Timer::ToastOver(pane) => self.toast_over(pane, now),
                Timer::AnimFrame => {
                    // The poll plays them next (`Teams::play_media`).
                    self.m.write().media.anims.fired();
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
                Timer::HoverInstantOver => true,
            };
        }
        changed
    }
}

/// A time on the clock in whole milliseconds, rounded up so a timer never
/// fires before its time.
fn ms(t: f64) -> u64 {
    (t.max(0.0) * 1000.0).ceil() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
