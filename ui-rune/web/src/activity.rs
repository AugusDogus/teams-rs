//! The offline workspace has no notification service. Derive its inbox and
//! follows from the same messages and meetings the visitor can open.
use crate::{Pane, Teams};
use std::collections::HashMap;
use teams_core::{api::models::Message, util::html_to_text};
use teams_model::{ChatVm, EventVm, MessageVm, activity::FollowedThread, vm::ThreadFollow};

fn notice(id: String, read: bool, activity: serde_json::Value) -> Message {
    Message { id, properties: Some(serde_json::json!({ "isread": read, "activity": activity })), ..Message::default() }
}

pub(super) fn invitations(events: &[EventVm]) -> Vec<Message> {
    let now = chrono::Utc::now().to_rfc3339();
    events.iter().filter(|event| !event.cancelled && event.response.as_deref() == Some("NotResponded"))
        .map(|event| notice(format!("invite-{}", event.id), false, serde_json::json!({
            "activityType": "msGraph", "activitySubtype": "privateMeetingCreated", "sourceAppDisplayName": "Calendar",
            "sourceUserImDisplayName": event.organizer, "messagePreview": event.subject, "activityTimestamp": now,
            "customTapAction": format!("https://teams.microsoft.com/l/meeting/details/?eventId={}", event.id)
        }))).collect()
}

pub(super) fn chat_events(
    feed: &mut Vec<Message>, chat: &ChatVm, rows: &[MessageVm], names: &HashMap<String, String>, me: &str,
) {
    let mri = format!("8:orgid:{me}");
    let answered = rows.iter().rposition(|row| row.from_me);
    for (i, row) in rows.iter().enumerate() {
        let read = answered.is_some_and(|last| i < last);
        if !row.from_me && row.mentions.iter().any(|mention| mention.mri == mri) {
            feed.push(notice(format!("mention-{}-{}", chat.id, row.id), read, serde_json::json!({
                "activityType": "mentionInChat", "activitySubtype": "person", "activityTimestamp": row.iso,
                "sourceThreadId": chat.id, "sourceMessageId": row.id, "messagePreview": html_to_text(&row.html),
                "sourceUserId": row.sender_id.as_ref().map(|id| format!("8:orgid:{id}")), "sourceUserImDisplayName": row.sender
            })));
        }
        if row.from_me {
            for (key, people) in &row.reaction_users {
                for actor in people.iter().filter(|id| id.as_str() != me) {
                    let Some(name) = names.get(actor) else { continue };
                    feed.push(notice(format!("reaction-{}-{}-{key}-{actor}", chat.id, row.id), read, serde_json::json!({
                        "activityType": "reactionInChat", "activitySubtype": key, "activityTimestamp": row.iso,
                        "sourceThreadId": chat.id, "sourceMessageId": row.id, "messagePreview": html_to_text(&row.html),
                        "sourceUserId": format!("8:orgid:{actor}"), "sourceUserImDisplayName": name
                    })));
                }
            }
        }
    }
}

// Participation starts an implicit follow. An explicit Unfollow survives
// further replies. Sending always advances the read position, never back.
pub(super) fn followed(
    follows: &mut HashMap<String, ThreadFollow>, channel: &str, name: &str, post: &MessageVm, replies: &[MessageVm],
) -> Option<FollowedThread> {
    let mine = std::iter::once(post).chain(replies).rfind(|row| row.from_me).and_then(|row| row.id.parse::<i64>().ok());
    let follow = match follows.entry(post.id.clone()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => entry.insert(ThreadFollow { state: "implicitFollow".into(), read_until: mine? }),
    };
    if let Some(sent) = mine {
        follow.read_until = follow.read_until.max(sent);
    }
    if !follow.following() { return None }
    let latest = replies.last().unwrap_or(post);
    let latest_id = latest.id.parse().ok()?;
    Some(FollowedThread {
        feed_id: crate::threads::thread_conv(channel, &post.id), channel_id: channel.into(), channel_name: name.into(),
        root_id: post.id.clone(), title: post.subject.clone().unwrap_or_else(|| html_to_text(&post.html)),
        latest_ms: chrono::DateTime::parse_from_rfc3339(&latest.iso).ok()?.timestamp_millis(), latest_id,
        latest_time: latest.time.clone(), actor: latest.sender.clone(), preview: html_to_text(&latest.html),
        unread: !latest.from_me && !replies.is_empty() && latest_id > follow.read_until,
    })
}

pub(super) fn replies(feed: &mut Vec<Message>, thread: &FollowedThread, post: &MessageVm, replies: &[MessageVm]) {
    let mut participating = post.from_me;
    let answered = replies.iter().rposition(|row| row.from_me);
    for (i, row) in replies.iter().enumerate() {
        if row.from_me {
            participating = true;
        } else if participating {
            feed.push(notice(format!("reply-{}-{}", thread.feed_id, row.id), answered.is_some_and(|last| i < last), serde_json::json!({
                "activityType": if post.from_me { "reply" } else { "replyToReply" }, "activityTimestamp": row.iso,
                "sourceThreadId": thread.channel_id, "sourceReplyChainId": post.id, "sourceMessageId": row.id,
                "sourceUserId": row.sender_id.as_ref().map(|id| format!("8:orgid:{id}")), "sourceUserImDisplayName": row.sender,
                "sourceThreadTopic": thread.channel_name, "parentMessageSubject": thread.title, "messagePreview": html_to_text(&row.html)
            })));
        }
    }
}

impl Teams {
    // Dismiss and Mark all read do not open a transcript. Advance the same
    // read position when the last outstanding reply is acknowledged there.
    pub(crate) fn sync_sample_read_marks(&mut self) {
        let mut model = self.m.write();
        let m = &mut *model;
        let mut changed = false;
        for thread in m.activity.followed.iter_mut().filter(|t| t.unread) {
            if m.activity.rows.iter().any(|a| !a.read && a.thread_id == thread.channel_id && a.reply_chain_id.as_ref() == Some(&thread.root_id)) {
                continue;
            }
            if let Some(follow) = m.follows.get_mut(&thread.root_id) {
                follow.read_until = follow.read_until.max(thread.latest_id);
                thread.unread = false;
                changed = true;
            }
        }
        drop(model);
        if changed { self.refresh_sidebar() }
    }

    pub(crate) fn sync_sample_thread(&mut self, root: &str) {
        let mut model = self.m.write();
        let m = &mut *model;
        let Some(chat) = &m.panes[Pane::Main.ix()].conv else { return };
        let id = crate::threads::thread_conv(&chat.id, root);
        m.activity.followed.retain(|thread| thread.feed_id != id);
        if let Some(post) = chat.messages().iter().find(|row| row.id == root) {
            let replies = chat.threads.get(root).map_or(&[][..], Vec::as_slice);
            if let Some(seen) = m.sync.read_marked.get(&id) && let Some(follow) = m.follows.get_mut(root) {
                follow.read_until = follow.read_until.max(*seen);
            }
            if let Some(thread) = followed(&mut m.follows, &chat.id, &chat.title, post, replies) {
                m.activity.followed.insert(0, thread);
            }
        } else {
            m.follows.remove(root);
            m.activity.rows.retain(|a| a.thread_id != chat.id || a.reply_chain_id.as_deref() != Some(root));
            m.activity.rev += 1;
        }
        drop(model);
        self.refresh_sidebar();
    }
}
