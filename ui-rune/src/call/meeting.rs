//! A meeting chat whose call is running, beside its title (the GPUI app's
//! `live_meeting`, `sync_meeting_peek`, `start_live_call` and the header's
//! clock and faces): the call found from the main pane's call events, its
//! clock ticking each second, a peek attached to its call through the
//! dialer (the live copy's teams-call roster peek; where calls aren't
//! joined, none) for who is in it and for the context its Join joins
//! with, at the call's own conversation.

use std::collections::HashSet;

use teams_model::call::live_call;
use teams_model::{CallEvent, MessageVm};

use super::{CallModel, JoinTarget, Participant, PeekAt};
use crate::state::{Pane, Teams};
use crate::timers::Timer;

/// A chat can host overlapping calls. Keep ended IDs for this session so
/// an older page or a repeated push cannot bring back a finished call.
#[derive(Default)]
pub(super) struct ChatCalls {
    running: HashSet<String>,
    ended: HashSet<String>,
}

impl CallModel {
    pub(crate) fn chat_is_live(&self, chat: &str) -> bool {
        self.chat_calls.get(chat).is_some_and(|calls| !calls.running.is_empty())
    }

    /// Whether the sidebar mark changed. Only the open meeting attaches
    /// to the call service, independently of these events.
    pub(crate) fn note_chat_call(&mut self, chat: &str, event: &CallEvent) -> bool {
        if event.call_id.is_empty() {
            return false;
        }
        let calls = self.chat_calls.entry(chat.to_owned()).or_default();
        let was_empty = calls.running.is_empty();
        if event.ended {
            calls.running.remove(&event.call_id);
            calls.ended.insert(event.call_id.clone());
        } else if !calls.ended.contains(&event.call_id) {
            calls.running.insert(event.call_id.clone());
        }
        was_empty != calls.running.is_empty()
    }

    pub(crate) fn note_page_calls(&mut self, chat: &str, messages: &[MessageVm]) -> bool {
        let was_live = self.chat_is_live(chat);
        for event in messages.iter().filter_map(|m| m.call_event.as_ref()) {
            self.note_chat_call(chat, event);
        }
        was_live != self.chat_is_live(chat)
    }
}

impl Teams {
    /// The Join beside a meeting chat's title, its call running (the GPUI
    /// app's `start_live_call`): that call is joined at its own
    /// conversation, with the context the peek attached to it returned,
    /// as the official client does; resolving the link afresh would start
    /// a second call in the thread and leave us alone in it. While that
    /// context is on its way (the attach answers within a moment of the
    /// chat opening), Join asks to be pressed again rather than join by
    /// the link. A meeting not running is joined by its link.
    pub fn start_live_call(&mut self, url: &str) {
        if let Some(why) = self.call_held() {
            self.hold("Joining a meeting", why);
            return;
        }
        let Some(live) = self.m.read().call.live_meeting.clone() else { return self.start_call(url, None) };
        let attached = {
            let m = self.m.read();
            m.call.peeking.as_deref() == Some(live.call_id.as_str()) && m.call.dialer.as_ref().is_some_and(|d| d.peeked().attached)
        };
        match live.conversation_url.filter(|_| attached) {
            Some(conversation_url) => {
                let title = self.call_name(url);
                self.open_prejoin(JoinTarget::Running { url: url.to_owned(), call_id: live.call_id, conversation_url }, title);
            }
            None => {
                log::warn!("not joining the running meeting yet: its call's context hasn't arrived");
                // (One that failed is only made again here, or when the
                // chat next changes.)
                self.sync_meeting_peek();
                self.notify("Still connecting to the running meeting. Try Join again in a moment.");
            }
        }
    }

    /// The poll's part: the main pane's running meeting, found again when
    /// its messages changed, its clock ticking each second while there is
    /// one, a peek attached to its call. Whether the top bar changes.
    pub fn sync_live_meeting(&mut self) -> bool {
        let rev = self.m.read().panes[Pane::Main.ix()].rev;
        if self.m.read().call.live_meeting_rev == Some(rev) {
            return false;
        }
        let mut changed = {
            let mut g = self.m.write();
            let m = &mut *g;
            m.call.live_meeting_rev = Some(rev);
            let conv = m.panes[Pane::Main.ix()].conv.as_ref();
            let marked = conv.is_some_and(|c| m.call.note_page_calls(&c.id, c.messages()));
            let live = conv.and_then(|c| live_call(c.messages().iter().filter_map(|m| m.call_event.as_ref().map(|e| (m.id.as_str(), e)))));
            let changed = marked || live != m.call.live_meeting;
            m.call.live_meeting = live;
            changed
        };
        changed |= self.sync_meeting_peek();
        let start_clock = {
            let mut g = self.m.write();
            let m = &mut *g;
            let start = m.call.live_meeting.is_some() && !m.call.meeting_ticking;
            m.call.meeting_ticking |= start;
            start
        };
        if start_clock {
            changed |= self.tick_meeting_clock();
        }
        changed
    }

    /// Keep a peek attached to the main pane's running meeting's call
    /// while there is one, and none otherwise (the GPUI app's
    /// `sync_meeting_peek`): who is in it for the header, and the context
    /// its Join joins with. Only where calls are joined. Whether the
    /// header's people changed.
    fn sync_meeting_peek(&mut self) -> bool {
        let (open, joins) = (self.open_id(Pane::Main), self.call_held().is_none());
        let mut g = self.m.write();
        let m = &mut *g;
        let wanted = match (&m.call.live_meeting, open) {
            (Some(live), Some(conv)) if joins => live.conversation_url.as_ref().map(|url| PeekAt {
                call_id: live.call_id.clone(),
                conversation_url: url.clone(),
                organizer_id: m.sidebar.find(&conv).and_then(|c| c.meeting_organizer_id.clone()),
                thread_id: conv,
            }),
            _ => None,
        };
        if wanted.as_ref().map(|w| &w.call_id) == m.call.peeking.as_ref() {
            return false;
        }
        m.call.peeking = wanted.as_ref().map(|w| w.call_id.clone());
        if let Some(dialer) = &m.call.dialer {
            dialer.peek(wanted);
        }
        !std::mem::take(&mut m.call.meeting_roster).is_empty()
    }

    /// The running meeting's clock, each second while there is one, and
    /// who its peek sees in its call. Whether the header's people changed.
    pub fn tick_meeting_clock(&mut self) -> bool {
        let started = self.m.read().call.live_meeting.as_ref().map(|live| live.started_ms);
        let Some(started_ms) = started else {
            self.m.write().call.meeting_ticking = false;
            return false;
        };
        let elapsed = (chrono::Utc::now().timestamp_millis() - started_ms).max(0) / 1000;
        self.m.read().call.meeting_clock.set(live_elapsed(elapsed));
        let at = self.ui.clock.now() + 1.0;
        self.ui.timers.arm(at, Timer::MeetingClock);
        self.read_meeting_peek()
    }

    /// Who the peek sees in the running meeting's call now; a peek that
    /// ended is let go (the next change to the chat attaches again).
    /// Whether that changed.
    fn read_meeting_peek(&mut self) -> bool {
        let faces = {
            let mut g = self.m.write();
            let m = &mut *g;
            let Some(dialer) = m.call.dialer.as_ref().filter(|_| m.call.peeking.is_some()) else { return false };
            let peeked = dialer.peeked();
            if peeked.ended {
                dialer.peek(None);
                m.call.peeking = None;
            }
            let roster: Vec<Participant> = if peeked.ended { Vec::new() } else { peeked.roster.into_iter().filter(|p| p.active).collect() };
            if roster == m.call.meeting_roster {
                return false;
            }
            let faces: Vec<String> = roster.iter().take(2).filter_map(|p| p.user_id().map(str::to_owned)).collect();
            m.call.meeting_roster = roster;
            faces
        };
        for face in faces {
            self.want_picture(&crate::media::Pic::Avatar(face));
        }
        true
    }
}

/// How long a running call has been on, in words, as the GPUI app's
/// header and its transcript's line say it ("17 min", "1 h 5 min"): the
/// header's "Live" line and the meeting's started line show it.
pub fn live_elapsed(secs: i64) -> String {
    let secs = secs.max(0);
    match (secs / 3600, (secs % 3600) / 60) {
        (0, 0) => "just started".to_owned(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::live_elapsed;

    #[test]
    fn a_running_calls_time_is_said_in_words() {
        assert_eq!(live_elapsed(0), "just started");
        assert_eq!(live_elapsed(59), "just started");
        assert_eq!(live_elapsed(17 * 60 + 5), "17 min");
        assert_eq!(live_elapsed(3900), "1 h 5 min");
    }
}
