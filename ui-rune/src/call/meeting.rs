//! A meeting chat whose call is running, beside its title (the GPUI app's
//! `live_meeting`, `sync_meeting_peek`, `start_live_call` and the header's
//! clock and faces): the call found from the main pane's call events, its
//! clock ticking each second, a peek attached to its call through the
//! dialer (the live copy's teams-call roster peek; where calls aren't
//! joined, none) for who is in it and for the context its Join joins
//! with, at the call's own conversation.

use teams_model::call::live_call;

use super::{JoinTarget, Participant, PeekAt};
use crate::state::{Pane, Teams};
use crate::timers::Timer;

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
        let Some(live) = self.m.call.live_meeting.clone() else { return self.start_call(url, None) };
        let attached = self.m.call.peeking.as_deref() == Some(live.call_id.as_str()) && self.m.call.dialer.as_ref().is_some_and(|d| d.peeked().attached);
        match live.conversation_url.filter(|_| attached) {
            Some(conversation_url) => {
                let title = self.call_name(url);
                self.open_prejoin(JoinTarget::Running { url: url.to_owned(), call_id: live.call_id, conversation_url }, title);
            }
            None => {
                log::warn!("not joining the running meeting yet: its call's context hasn't arrived");
                self.notify("Still connecting to the running meeting. Try Join again in a moment.");
            }
        }
    }

    /// The poll's part: the main pane's running meeting, found again when
    /// its messages changed, its clock ticking each second while there is
    /// one, a peek attached to its call. Whether the top bar changes.
    pub fn sync_live_meeting(&mut self) -> bool {
        let pane = &self.m.panes[Pane::Main.ix()];
        if self.m.call.live_meeting_rev == Some(pane.rev) {
            return false;
        }
        self.m.call.live_meeting_rev = Some(pane.rev);
        let messages = pane.conv.as_ref().map(|c| c.messages()).unwrap_or_default();
        let live = live_call(messages.iter().filter_map(|m| m.call_event.as_ref().map(|e| (m.id.as_str(), e))));
        let mut changed = live != self.m.call.live_meeting;
        self.m.call.live_meeting = live;
        changed |= self.sync_meeting_peek();
        if self.m.call.live_meeting.is_some() && !self.m.call.meeting_ticking {
            self.m.call.meeting_ticking = true;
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
        let wanted = match (&self.m.call.live_meeting, self.open_id(Pane::Main)) {
            (Some(live), Some(conv)) if self.call_held().is_none() => live.conversation_url.as_ref().map(|url| PeekAt {
                call_id: live.call_id.clone(),
                conversation_url: url.clone(),
                thread_id: conv.to_owned(),
                organizer_id: self.m.sidebar.find(conv).and_then(|c| c.meeting_organizer_id.clone()),
            }),
            _ => None,
        };
        if wanted.as_ref().map(|w| &w.call_id) == self.m.call.peeking.as_ref() {
            return false;
        }
        self.m.call.peeking = wanted.as_ref().map(|w| w.call_id.clone());
        if let Some(dialer) = &self.m.call.dialer {
            dialer.peek(wanted);
        }
        !std::mem::take(&mut self.m.call.meeting_roster).is_empty()
    }

    /// The running meeting's clock, each second while there is one, and
    /// who its peek sees in its call. Whether the header's people changed.
    pub fn tick_meeting_clock(&mut self) -> bool {
        let Some(live) = &self.m.call.live_meeting else {
            self.m.call.meeting_ticking = false;
            return false;
        };
        let elapsed = (chrono::Utc::now().timestamp_millis() - live.started_ms).max(0) / 1000;
        self.m.call.meeting_clock.set(teams_model::call::meeting_clock(elapsed));
        let at = self.ui.clock.now() + 1.0;
        self.ui.timers.arm(at, Timer::MeetingClock);
        self.read_meeting_peek()
    }

    /// Who the peek sees in the running meeting's call now; a peek that
    /// ended is let go (the next change to the chat attaches again).
    /// Whether that changed.
    fn read_meeting_peek(&mut self) -> bool {
        let Some(dialer) = self.m.call.dialer.as_ref().filter(|_| self.m.call.peeking.is_some()) else { return false };
        let peeked = dialer.peeked();
        if peeked.ended {
            dialer.peek(None);
            self.m.call.peeking = None;
        }
        let roster: Vec<Participant> = if peeked.ended { Vec::new() } else { peeked.roster.into_iter().filter(|p| p.active).collect() };
        if roster == self.m.call.meeting_roster {
            return false;
        }
        let faces: Vec<String> = roster.iter().take(2).filter_map(|p| p.user_id().map(str::to_owned)).collect();
        self.m.call.meeting_roster = roster;
        for face in faces {
            self.want_picture(&crate::media::Pic::Avatar(face));
        }
        true
    }
}
