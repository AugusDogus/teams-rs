//! The push channel's events (Trouter), a burst at a time: a new message
//! moves its chat to the top as unread and goes into an open transcript at
//! once, a read elsewhere clears the badge, and one delta `/updates` and
//! one refresh of each open chat follow the burst. The GPUI app's
//! `on_trouter_event`, `note_pushed_message` and `note_read_elsewhere`.
//! The live copy notifies of a new message as the GPUI app does
//! (`desktop.rs`); an observer never does.

use teams_core::api::models::Message;
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_core::util::Preview;
use teams_model::activity::FEED_CONV;
use teams_model::vm::build_message_list;

use crate::state::{History, Pane, Teams};

/// What a burst asked for.
#[derive(Default)]
struct Burst {
    messages: usize,
    reads: usize,
    other: usize,
    /// The sidebar's rows changed.
    rows: bool,
    /// A delta `/updates` is due (cold once the sidebar met a conversation
    /// it doesn't have).
    updates: bool,
    /// Each pane's conversation changed on the service.
    reload: [bool; Pane::COUNT],
    /// An open chat's typing line changed.
    typing: bool,
    /// Someone's presence changed.
    presence: bool,
    /// The activity feed changed.
    activity: bool,
    followed: bool,
}

impl Teams {
    /// A burst of pushes, as one state update.
    pub fn on_pushes(&mut self, batch: Vec<TrouterEvent>) -> bool {
        let mut burst = Burst::default();
        let n = batch.len();
        for ev in batch {
            self.on_push(ev, &mut burst);
        }
        if burst.messages + burst.reads + burst.other > 0 {
            log::info!("pushes: {n} in one update ({} new messages, {} read elsewhere, {} other)", burst.messages, burst.reads, burst.other);
        }
        if burst.rows {
            self.refresh_sidebar();
        }
        if burst.updates {
            self.load_updates(true);
        }
        for pane in Pane::ALL.into_iter().filter(|p| burst.reload[p.ix()]) {
            self.load_messages(pane, true);
        }
        if burst.followed {
            self.load_followed_threads();
        }
        if burst.activity {
            self.load_activity();
        }
        burst.rows || burst.typing || burst.presence || burst.reload.iter().any(|r| *r)
    }

    fn on_push(&mut self, ev: TrouterEvent, burst: &mut Burst) {
        let conv = ev.conversation_id;
        if matches!(ev.kind, PushKind::Message(_) | PushKind::Update) {
            self.m.write_here().invalidate_direct(|id| id == conv);
        }
        // The activity feed is a conversation of its own: a push on it is a
        // new activity (or one read elsewhere), which the sidebar's stack
        // and the bell show once the feed is fetched again.
        if conv == teams_model::activity::THREADS_CONV {
            burst.followed = true;
            return;
        }
        if conv == FEED_CONV {
            burst.activity = true;
            return;
        }
        // A conversation the sidebar doesn't have (a group just made): the
        // next delta may not name it for a while, so a whole list is asked
        // for.
        let about_a_conv = !matches!(ev.kind, PushKind::Connected { .. } | PushKind::Presence(_));
        if about_a_conv && !conv.is_empty() && self.m.read().sidebar.find(&conv).is_none() {
            log::info!("push for a conversation the sidebar doesn't have ({conv}): refreshing the list");
            self.m.write().sync.updates.cold_wanted = true;
            burst.updates = true;
        }
        let showing = self.panes_showing(&conv);
        match ev.kind {
            PushKind::Message(msg) => {
                burst.messages += 1;
                burst.typing |= self.typist_sent(&conv, &msg.sender_mri);
                if let Ok(id) = msg.id.parse::<i64>() {
                    let mut m = self.m.write();
                    let seen = m.sync.newest_seen.entry(conv.clone()).or_default();
                    *seen = (*seen).max(id);
                }
                for pane in &showing {
                    burst.reload[pane.ix()] = true;
                    self.append_pushed(*pane, &msg);
                }
                self.note_call_chat_push(&conv, &msg.sender_mri);
                burst.rows |= self.note_pushed_message(&conv, &msg, !showing.is_empty());
                burst.updates = true;
                self.maybe_notify(&conv, msg, !showing.is_empty());
            }
            PushKind::Update => {
                burst.other += 1;
                for pane in &showing {
                    burst.reload[pane.ix()] = true;
                }
            }
            PushKind::Read { last_read_id } => {
                burst.reads += 1;
                burst.rows |= self.note_read_elsewhere(&conv, last_read_id);
            }
            PushKind::Connected { surl } => {
                self.m.write_here().invalidate_direct(|_| true);
                // Whatever was sent while the channel was down is only to be
                // had by asking; presence is subscribed to afresh.
                log::info!("push channel connected: asking what changed meanwhile");
                self.m.write().status.pushes_on();
                burst.other += 1;
                burst.rows = true;
                burst.updates = true;
                self.on_push_channel(surl);
                burst.followed = true;
            }
            PushKind::Typing { sender_mri, sender_name, active } => {
                burst.typing |= self.note_typing(&conv, &sender_mri, &sender_name, active);
            }
            PushKind::Presence(people) => {
                burst.presence |= self.on_presence_pushed(people);
            }
        }
    }

    /// A pushed message reaches the sidebar at once: the chat's preview,
    /// time and unread badge (unless it is ours, or it arrived in the open
    /// chat while the window has the focus) come from the push, and Recent
    /// is sorted again, so the chat moves to its top. Whether a row changed.
    fn note_pushed_message(&mut self, conv: &str, msg: &PushMessage, open: bool) -> bool {
        if msg.message_type == "Event/Call" {
            return self.m.write().call.note_chat_call(conv, &teams_model::parse_call_event(&msg.content));
        }
        if !shown_kind(msg) {
            return false;
        }
        let from_me = msg.sender_mri == self.m.read().me.mri();
        let preview = Preview::line(&msg.content, from_me);
        let time = sent_at(&msg.id);
        let seen_here = open && self.any_window_focused();
        let mut found = false;
        for c in self.m.write().sidebar.rows_of_mut(conv) {
            found = true;
            c.preview = preview.text.clone();
            c.preview_icon = preview.icon;
            c.last_time = Some(time.clone());
            c.last_id = Some(msg.id.clone());
            if !from_me && !seen_here {
                c.unread = true;
            }
        }
        if found {
            self.m.write().sidebar.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        }
        found
    }

    /// A pushed message goes into `pane`'s transcript at once (a channel
    /// reply among its root's replies); the refresh that follows the burst
    /// puts the service's own copy over it. One of ours takes the place of
    /// the pending row it answers.
    fn append_pushed(&mut self, pane: Pane, msg: &PushMessage) {
        if !shown_kind(msg) {
            return;
        }
        let message = Message {
            id: msg.id.clone(),
            from: Some(msg.sender_mri.clone()),
            imdisplayname: Some(msg.sender_name.clone()).filter(|n| !n.is_empty()),
            content: Some(msg.content.clone()),
            messagetype: Some(msg.message_type.clone()),
            composetime: Some(sent_at(&msg.id)),
            kind: Some("Message".to_owned()),
            ..Message::default()
        };
        let Some(vm) = build_message_list(&self.m.read().me.id, vec![message]).pop() else { return };
        let thread = self.thread_root().filter(|_| pane == Pane::Thread);
        let failed = self.failed_row(pane).map(str::to_owned);
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane) else { return };
        // Only a channel reply names the post it is under: among the post's
        // replies in the channel, in the thread's own transcript when it is
        // the thread open (another post's reply isn't that thread's).
        let reply_to = msg.reply_to.as_deref().filter(|root| *root != msg.id);
        let list = match (reply_to, thread) {
            (Some(root), None) => conv.threads.entry(root.to_owned()).or_default(),
            (Some(root), Some(open)) if root != open => return,
            (None, Some(_)) => return,
            _ => match &mut conv.history {
                History::Known(messages) => messages,
                // Nothing shown yet: the page on its way brings it.
                History::NotCached => return,
            },
        };
        if list.iter().any(|m| m.id == vm.id) {
            return;
        }
        if let Some(pushes) = &mut conv.net.preview_pushes {
            pushes.insert(vm.id.clone());
        }
        // Ours, sent from this box: the copy takes its pending row's place
        // (the page that settles it is still on its way, and both drawn
        // until it landed showed the message twice).
        if vm.from_me
            && let Ok(copy) = vm.id.parse::<i64>()
            && let Some(row) = teams_model::send::take_answered(list, copy, failed.as_deref())
        {
            log::info!("the pushed copy {copy} takes the place of {}", row.id);
        }
        let at = list.partition_point(|m| m.id.parse::<i64>().unwrap_or(i64::MAX) < vm.id.parse::<i64>().unwrap_or(i64::MAX));
        list.insert(at, vm);
        g.panes[pane.ix()].rev += 1;
    }

    /// The chat's read position moved on another device (or the GPUI app
    /// read it here): once it covers the chat's last message the chat is
    /// read everywhere, so its badge clears. Whether a row changed.
    fn note_read_elsewhere(&mut self, conv: &str, last_read_id: i64) -> bool {
        let Some((unread, covered)) = self
            .m
            .read()
            .sidebar
            .find(conv)
            .map(|chat| (chat.unread, chat.last_id.as_deref().and_then(|id| id.parse::<i64>().ok()).is_none_or(|last| last <= last_read_id)))
        else {
            return false;
        };
        if !unread || !covered {
            return false;
        }
        log::info!("{conv} read elsewhere up to {last_read_id}");
        // Its notification goes with the badge, as the official client's.
        self.dismiss_notification(conv);
        self.m.write().sidebar.set_unread(conv, false)
    }
}

/// The kinds of message a chat shows (not a call's or a member's event).
fn shown_kind(msg: &PushMessage) -> bool {
    matches!(msg.message_type.as_str(), "RichText/Html" | "Text" | "RichText/Media_Card")
}

/// When a message was sent: Teams message ids are the send time in epoch
/// milliseconds.
fn sent_at(id: &str) -> String {
    id.parse::<i64>()
        .ok()
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .unwrap_or_else(chrono::Utc::now)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
