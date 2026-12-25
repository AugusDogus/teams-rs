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

use super::messages::{find_sorted_id, has_settleable_pending, message_id_key, normalize_conv_history, normalize_history};
use crate::state::{History, Pane, Teams};

/// What a burst asked for.
#[derive(Default)]
struct Burst {
    messages: usize,
    reads: usize,
    other: usize,
    /// The sidebar's rows changed.
    rows: bool,
    /// Recent's order may have changed and needs one sort after the burst.
    sort_recent: bool,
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
        if burst.sort_recent {
            self.m.write().sidebar.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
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
                self.note_pushed_message(&conv, &msg, !showing.is_empty(), burst);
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
                let again = self.m.write().status.pushes_on();
                burst.other += 1;
                burst.rows = true;
                burst.updates = true;
                // An open chat's poll is never far off; a channel's and the
                // feed's are. The first connection follows the start's own
                // reads.
                for pane in Pane::ALL {
                    burst.reload[pane.ix()] |= again && self.channel_shown(pane);
                }
                self.on_push_channel(surl);
                burst.activity |= again;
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
    fn note_pushed_message(&mut self, conv: &str, msg: &PushMessage, open: bool, burst: &mut Burst) {
        if msg.message_type == "Event/Call" {
            burst.rows |= self.m.write().call.note_chat_call(conv, &teams_model::parse_call_event(&msg.content));
            return;
        }
        if !shown_kind(msg) {
            return;
        }
        let from_me = msg.sender_mri == self.m.read().me.mri();
        let preview = Preview::for_message(Some(&msg.message_type), &msg.content, from_me);
        let time = sent_at(&msg.id);
        // (A poll can bring a message, and have it read, before its push.)
        let seen_here = (open && self.any_window_focused()) || self.marked_read_through(conv, Some(&msg.id));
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
            burst.rows = true;
            burst.sort_recent = true;
        }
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
        let failed = self.unsettled_row(pane).map(str::to_owned);
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane) else { return };
        // Only a channel reply names the post it is under: among the post's
        // replies in the channel, in the thread's own transcript when it is
        // the thread open (another post's reply isn't that thread's).
        let reply_to = msg.reply_to.as_deref().filter(|root| *root != msg.id);
        let track_preview = conv.net.preview_pushes.is_some();
        let (list, tail_only_pending, normalized_changed) = match (reply_to, thread) {
            (Some(root), None) => {
                let first_visit = conv.net.normalized_threads.insert(root.to_owned());
                let list = conv.threads.entry(root.to_owned()).or_default();
                let changed = if first_visit { normalize_history(list).0 } else { false };
                (list, false, changed)
            }
            (Some(root), Some(open)) if root != open => return,
            (None, Some(_)) => return,
            _ => {
                let changed = normalize_conv_history(conv);
                let tail_only = conv.net.history_normalized && !conv.net.early_pending;
                match &mut conv.history {
                    History::Known(messages) => (messages, tail_only, changed),
                    // Nothing shown yet: the page on its way brings it.
                    History::NotCached => return,
                }
            }
        };
        let parsed = vm.id.parse::<i64>().ok();
        let key = parsed.unwrap_or(i64::MAX);
        if find_sorted_id(list, &vm.id, key).is_some() {
            if normalized_changed {
                g.panes[pane.ix()].rev += 1;
            }
            return;
        }
        // Ours, sent from this box: the copy takes its pending row's place
        // (the page that settles it is still on its way, and both drawn
        // until it landed showed the message twice).
        if vm.from_me
            && let Some(copy) = parsed
            && has_settleable_pending(list, failed.as_deref(), tail_only_pending)
            && let Some(row) = teams_model::send::take_answered(list, copy, failed.as_deref())
        {
            log::info!("the pushed copy {copy} takes the place of {}", row.id);
        }
        let at = if list.last().is_none_or(|m| message_id_key(&m.id) < key) {
            list.len()
        } else {
            list.partition_point(|m| message_id_key(&m.id) < key)
        };
        let pushed_id = track_preview.then(|| vm.id.clone());
        list.insert(at, vm);
        if let (Some(pushes), Some(id)) = (&mut conv.net.preview_pushes, pushed_id) {
            pushes.insert(id);
        }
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use teams_model::MessageVm;

    use super::*;
    use crate::services::Cache;
    use crate::state::Me;

    fn sample_vm(id: &str, from_me: bool, pending: bool, sent_after: i64) -> MessageVm {
        let mut vm = build_message_list(
            "fx-me",
            vec![Message {
                id: id.to_owned(),
                from: Some(format!("https://x/v1/users/ME/contacts/8:orgid:{}", if from_me { "fx-me" } else { "fx-clara" })),
                imdisplayname: Some(if from_me { "Theo Hartley" } else { "Clara Whitmore" }.to_owned()),
                content: Some("<p>hi</p>".to_owned()),
                messagetype: Some("RichText/Html".to_owned()),
                composetime: Some("2026-10-29T10:00:00.000Z".to_owned()),
                kind: Some("Message".to_owned()),
                ..Default::default()
            }],
        )
        .remove(0);
        vm.pending = pending;
        vm.sent_after = sent_after;
        vm
    }

    fn push_event(conv: &str, id: i64, who: &str, html: &str, reply_to: Option<&str>) -> TrouterEvent {
        TrouterEvent {
            conversation_id: conv.to_owned(),
            kind: PushKind::Message(PushMessage {
                id: id.to_string(),
                sender_name: "Clara Whitmore".to_owned(),
                sender_mri: format!("8:orgid:{who}"),
                content: html.to_owned(),
                message_type: "RichText/Html".to_owned(),
                mentions: Vec::new(),
                reply_to: reply_to.map(str::to_owned),
            }),
        }
    }

    #[test]
    fn append_pushed_handles_tail_duplicates_mid_history_and_pending() {
        let conv_id = "19:fx-me_fx-clara@unq.gbl.spaces";
        let mut s = Teams::from_cache(Cache::Fixtures(HashMap::new()), None);
        s.m.write().me = Me { id: "fx-me".into(), name: "Theo Hartley".into() };
        s.open(Pane::Main, conv_id, Some("Clara Whitmore".into()));
        let mut rows: Vec<MessageVm> = (0..40).map(|i| sample_vm(&(10_000 + i * 10).to_string(), false, false, 0)).collect();
        rows.push(sample_vm("pending-1", true, true, 10_390));
        s.m.write().conv_mut(Pane::Main).expect("open").history = History::Known(rows);

        // Duplicate push of existing message is ignored without bumping rev.
        let rev0 = s.m.read().panes[Pane::Main.ix()].rev;
        s.on_pushes(vec![push_event(conv_id, 10_200, "fx-clara", "<p>dup</p>", None)]);
        assert_eq!(s.m.read().panes[Pane::Main.ix()].rev, rev0);

        // Out-of-order mid-history push inserts at exact sorted slot.
        s.on_pushes(vec![push_event(conv_id, 10_205, "fx-clara", "<p>mid</p>", None)]);
        {
            let m = s.m.read();
            let msgs = m.panes[Pane::Main.ix()].conv.as_ref().expect("open").messages();
            let pos = msgs.iter().position(|msg| msg.id == "10205").expect("inserted");
            assert_eq!((msgs[pos - 1].id.as_str(), msgs[pos + 1].id.as_str()), ("10200", "10210"));
        }

        // Own push settles the pending row and lands in sorted order.
        s.on_pushes(vec![push_event(conv_id, 10_500, "fx-me", "<p>sent</p>", None)]);
        {
            let m = s.m.read();
            let msgs = m.panes[Pane::Main.ix()].conv.as_ref().expect("open").messages();
            assert!(!msgs.iter().any(|msg| msg.pending));
            assert_eq!(msgs.last().map(|msg| msg.id.as_str()), Some("10500"));
        }

        // Newest tail push appends directly.
        s.on_pushes(vec![push_event(conv_id, 10_600, "fx-clara", "<p>latest</p>", None)]);
        assert_eq!(
            s.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().last()).map(|m| m.id.as_str()),
            Some("10600")
        );
    }

    #[test]
    fn append_pushed_normalizes_unsorted_cache_threads_and_i64_max_pending() {
        let conv_id = "19:fx-channel@thread.tacv2";
        let mut s = Teams::from_cache(Cache::Fixtures(HashMap::new()), None);
        s.m.write().me = Me { id: "fx-me".into(), name: "Theo Hartley".into() };
        s.open(Pane::Main, conv_id, Some("Channel".into()));
        let max_id = i64::MAX.to_string();
        {
            let mut m = s.m.write();
            let conv = m.conv_mut(Pane::Main).expect("open");
            conv.history = History::Known(vec![
                sample_vm("3000", false, false, 0),
                sample_vm("malformed", false, false, 0),
                sample_vm("1000", false, false, 0),
                sample_vm("pending-1", true, true, 1000),
                sample_vm("3000", false, false, 0),
                sample_vm(&max_id, false, false, 0),
            ]);
            conv.threads.insert("root-1".into(), vec![sample_vm("3000", false, false, 0), sample_vm("1000", false, false, 0)]);
        }

        // Duplicate push on unsorted cached history normalizes once and does not duplicate "3000".
        s.on_pushes(vec![push_event(conv_id, 3000, "fx-clara", "<p>dup</p>", None)]);
        {
            let m = s.m.read();
            let ids: Vec<&str> = m.panes[Pane::Main.ix()].conv.as_ref().expect("open").messages().iter().map(|m| m.id.as_str()).collect();
            assert_eq!(ids, vec!["1000", "3000", "malformed", "pending-1", max_id.as_str()]);
        }

        // Own push settles pending-1 even though i64::MAX sits behind it at the tail.
        s.on_pushes(vec![push_event(conv_id, 2000, "fx-me", "<p>mine</p>", None)]);
        {
            let m = s.m.read();
            let ids: Vec<&str> = m.panes[Pane::Main.ix()].conv.as_ref().expect("open").messages().iter().map(|m| m.id.as_str()).collect();
            assert_eq!(ids, vec!["1000", "2000", "3000", "malformed", max_id.as_str()]);
        }

        // Unsorted cached thread replies normalize on first push and dedup cleanly.
        s.on_pushes(vec![
            push_event(conv_id, 3000, "fx-clara", "<p>dup reply</p>", Some("root-1")),
            push_event(conv_id, 2000, "fx-clara", "<p>mid reply</p>", Some("root-1")),
        ]);
        let m = s.m.read();
        let reply_ids: Vec<&str> = m.panes[Pane::Main.ix()].conv.as_ref().expect("open").threads["root-1"].iter().map(|m| m.id.as_str()).collect();
        assert_eq!(reply_ids, vec!["1000", "2000", "3000"]);
    }
}
