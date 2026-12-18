//! The sidebar's rules for keeping its rows and the message caches in
//! step with the service, apart from any UI: which message a row is
//! previewed from, which rows' empty previews are filled from history,
//! and which chats' cached transcripts are stale enough to fetch ahead.

use std::collections::HashMap;

use crate::util::{html_to_text, short_time, Preview, PreviewIcon};
use crate::{ChatVm, FolderVm, MessageVm};

/// How many of Recent's chats have their caches kept warm, beside every
/// folder's.
pub const PREFETCH_RECENT: usize = 15;
/// How many stale chats are fetched after one `/updates`.
pub const PREFETCH_AT_ONCE: usize = 6;
/// How many messages a backfill or a prefetch asks for.
pub const PAGE: u32 = 50;

/// The message a chat's row is previewed from: the newest one that is a
/// message (not a call's or a membership change's line) and not one of
/// ours still on its way. A deleted message is gone from the list, so the
/// one before it is the newest still there.
pub fn preview_source(messages: &[MessageVm]) -> Option<&MessageVm> {
    messages.iter().rev().find(|m| !m.pending && m.call_event.is_none() && m.member_event.is_none())
}

/// A sidebar preview for a transcript message. The transcript strips a
/// message's pictures out of its HTML, so an image-only message has no
/// text left for the preview to see; its pictures are put back into the
/// reckoning, and a message of files alone is previewed by its first.
pub fn preview_of_message(msg: &MessageVm) -> Preview {
    let no_text = html_to_text(&msg.html).trim().is_empty();
    if no_text && msg.images.is_empty() {
        if let Some(file) = msg.files.first() {
            let prefix = if msg.from_me { "You: " } else { "" };
            return Preview { icon: Some(PreviewIcon::File), text: format!("{prefix}{}", file.name) };
        }
    }
    if no_text && !msg.images.is_empty() {
        let placeholders: String = msg.images.iter().map(|_| "<img>").collect();
        return Preview::line(&placeholders, msg.from_me);
    }
    Preview::line(&msg.html, msg.from_me)
}

/// `row` previewed from `msg`: its line, its mark, and its time when the
/// message has one.
pub fn take_preview(row: &mut ChatVm, msg: &MessageVm) {
    let preview = preview_of_message(msg);
    row.preview = preview.text;
    row.preview_icon = preview.icon;
    if !msg.iso.is_empty() {
        row.last_time = Some(msg.iso.clone());
    }
}

/// The chats whose preview is empty and whose history hasn't been read
/// for it at their last message yet, with that last message: `/updates`
/// never fills some chats' last message (the notes chat), and a chat
/// whose last message was deleted comes with nothing to show. `done` is
/// the last message each chat was backfilled at; a chat is asked for once
/// per last message.
pub fn backfill_wanted<'a>(chats: impl IntoIterator<Item = &'a ChatVm>, done: &HashMap<String, Option<String>>) -> Vec<(String, Option<String>)> {
    let mut wanted: Vec<(String, Option<String>)> = Vec::new();
    for c in chats {
        if c.preview.is_empty() && done.get(&c.id) != Some(&c.last_id) && !wanted.iter().any(|(id, _)| *id == c.id) {
            wanted.push((c.id.clone(), c.last_id.clone()));
        }
    }
    wanted
}

/// The chats whose caches are kept warm: every folder's and the first
/// [`PREFETCH_RECENT`] of Recent's, but the one `open` (whose cache the
/// open path keeps), each with its last message's time as a cached
/// transcript's newest would show it.
pub fn prefetch_candidates(folders: &[FolderVm], recent: &[ChatVm], open: &dyn Fn(&str) -> bool) -> Vec<(String, String)> {
    folders
        .iter()
        .flat_map(|f| f.chats.iter())
        .chain(recent.iter().take(PREFETCH_RECENT))
        .filter(|c| !open(&c.id))
        .filter_map(|c| c.last_time.as_deref().map(|iso| (c.id.clone(), short_time(iso))))
        .collect()
}

/// Of `candidates`, the first [`PREFETCH_AT_ONCE`] whose cached
/// transcript's newest message (`cached`, by chat) isn't at the time the
/// sidebar says, in order.
pub fn stale_chats(candidates: Vec<(String, String)>, mut cached: impl FnMut(&str) -> Option<String>) -> Vec<(String, String)> {
    candidates.into_iter().filter(|(id, expected)| cached(id).as_deref() != Some(expected.as_str())).take(PREFETCH_AT_ONCE).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, preview: &str, last_id: Option<&str>, last_time: Option<&str>) -> ChatVm {
        ChatVm {
            id: id.into(),
            title: id.into(),
            preview: preview.into(),
            preview_icon: None,
            unread: false,
            read_until: None,
            user_id: None,
            bot_mri: None,
            member_ids: Vec::new(),
            titled: true,
            members_label: String::new(),
            last_time: last_time.map(str::to_owned),
            last_id: last_id.map(str::to_owned),
            muted: false,
            private_channel: false,
            group_id: None,
            meeting_join_url: None,
            meeting_organizer_id: None,
            meeting_ical_uid: None,
        }
    }

    fn message(id: &str, html: &str) -> MessageVm {
        let json = serde_json::json!({
            "id": id, "sender": "Lila", "sender_id": null, "html": html, "time": "", "from_me": false,
            "reactions": [], "images": [], "forwarded": null, "iso": "2026-10-30T09:00:00Z"
        });
        serde_json::from_value(json).unwrap_or_else(|e| panic!("a message: {e}"))
    }

    #[test]
    fn a_row_is_previewed_from_its_newest_real_message() {
        let mut call = message("3", "");
        call.call_event = Some(crate::CallEvent { call_id: "c".into(), ended: true, duration_secs: None, conversation_url: None });
        let mut pending = message("4", "<p>on its way</p>");
        pending.pending = true;
        let messages = vec![message("1", "<p>older</p>"), message("2", "<p>newest</p>"), call, pending];
        assert_eq!(preview_source(&messages).map(|m| m.id.as_str()), Some("2"));
        let mut row = chat("19:a", "", None, None);
        take_preview(&mut row, &messages[1]);
        assert_eq!((row.preview.as_str(), row.last_time.as_deref()), ("newest", Some("2026-10-30T09:00:00Z")));
        assert!(preview_source(&[]).is_none());
    }

    #[test]
    fn an_empty_preview_is_backfilled_once_per_last_message() {
        let chats = [chat("48:notes", "", Some("10"), None), chat("19:b", "hi", Some("11"), None), chat("19:c", "", None, None), chat("48:notes", "", Some("10"), None)];
        let mut done = HashMap::new();
        assert_eq!(backfill_wanted(&chats, &done), vec![("48:notes".to_owned(), Some("10".to_owned())), ("19:c".to_owned(), None)]);
        done.insert("48:notes".to_owned(), Some("10".to_owned()));
        done.insert("19:c".to_owned(), None);
        assert!(backfill_wanted(&chats, &done).is_empty(), "each asked for once");
        let moved = [chat("48:notes", "", Some("12"), None)];
        assert_eq!(backfill_wanted(&moved, &done).len(), 1, "a new last message asks again");
    }

    #[test]
    fn the_stale_folder_and_recent_chats_are_prefetched_six_at_a_time() {
        let at = "2026-10-30T09:00:00Z";
        let folders = vec![FolderVm { id: "f".into(), name: "Pinned".into(), chats: vec![chat("19:pinned", "x", None, Some(at)), chat("19:open", "x", None, Some(at))] }];
        let recent: Vec<ChatVm> = (0..20).map(|i| chat(&format!("19:r{i}"), "x", None, if i == 3 { None } else { Some(at) })).collect();
        let candidates = prefetch_candidates(&folders, &recent, &|id| id == "19:open");
        let ids: Vec<&str> = candidates.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids.len(), 1 + PREFETCH_RECENT - 1, "the folder's but the open one, the first 15 of Recent but the one with no time");
        assert!(!ids.contains(&"19:open") && !ids.contains(&"19:r3") && !ids.contains(&"19:r15"));
        let expected = short_time(at);
        let fresh = expected.clone();
        let stale = stale_chats(candidates, |id| (id == "19:pinned" || id == "19:r0").then(|| fresh.clone()));
        assert_eq!(stale.len(), PREFETCH_AT_ONCE);
        assert_eq!(stale[0], ("19:r1".to_owned(), expected), "a chat cached at the sidebar's time is left alone");
    }
}
