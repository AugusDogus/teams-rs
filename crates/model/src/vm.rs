//! The view models built from the API's payloads: the sidebar from
//! `/updates`, a transcript from a page of messages, a channel's threads,
//! the calendar's events; and the small rules they are kept by.

use std::collections::HashMap;

use crate::api::models::{CalendarEvent, Chat, Message, UpdatesResponse};
use crate::html::process_message_html;
use crate::reactions::reaction_key;
use crate::types::{parse_call_event, ChatVm, EventVm, FolderVm, MemberEvent, MessageVm, TeamVm};
use crate::util::{html_to_text, short_time, split_reply, Preview};

pub fn build_sidebar(
    my_id: &str,
    my_name: &str,
    names: &HashMap<String, String>,
    updates: UpdatesResponse,
) -> (Vec<FolderVm>, Vec<ChatVm>, Vec<TeamVm>) {
    let my_mri = format!("8:orgid:{my_id}");

    // Index every chat (including hidden ones, since foldered/favorited chats are
    // frequently marked hidden so they don't also appear under Recent).
    let mut chat_by_id: HashMap<String, ChatVm> = HashMap::new();
    for c in &updates.chats {
        chat_by_id.insert(c.id.clone(), build_chat_vm(&my_mri, my_name, c, names));
    }

    // Assign chats to their folders in the given order.
    let order = &updates.conversation_folders.conversation_folder_order;
    let folder_by_id: HashMap<&str, &crate::api::models::Folder> = updates
        .conversation_folders
        .conversation_folders
        .iter()
        .map(|f| (f.id.as_str(), f))
        .collect();

    let mut foldered: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut folders = Vec::new();
    // Only user-visible folder types with members.
    let visible = |ft: Option<&str>| {
        matches!(
            ft,
            Some("Favorites") | Some("UserCreated")
        )
    };
    for fid in order {
        let Some(folder) = folder_by_id.get(fid.as_str()) else {
            continue;
        };
        if !visible(folder.folder_type.as_deref()) {
            continue;
        }
        let mut chats = Vec::new();
        for item in &folder.conversation_folder_items {
            foldered.insert(item.conversation_id.clone());
            if let Some(vm) = chat_by_id.get(&item.conversation_id) {
                chats.push(vm.clone());
            } else {
                // Folder references a conversation not present in the chat list
                // (e.g. the self "notes" chat). Synthesize a minimal entry.
                chats.push(synthesize_chat(&item.conversation_id, my_id, my_name));
            }
        }
        if chats.is_empty() {
            continue;
        }
        folders.push(FolderVm {
            id: folder.id.clone(),
            name: folder.name.clone().unwrap_or_else(|| "Folder".into()),
            chats,
        });
    }

    // Everything not in a folder becomes "Recent", newest first: every
    // chat with a message, unless the user hid it and nothing came since.
    let mut recent: Vec<(String, ChatVm)> = updates
        .chats
        .iter()
        .filter(|c| c.listed() && !foldered.contains(&c.id))
        .filter_map(|c| {
            let key = c
                .last_message
                .as_ref()
                .and_then(|m| m.compose_time.clone())
                .unwrap_or_default();
            chat_by_id.get(&c.id).map(|vm| (key, vm.clone()))
        })
        .collect();
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    let mut recent: Vec<ChatVm> = recent.into_iter().map(|(_, vm)| vm).collect();
    dedup_chats(&mut recent);

    // Teams and their channels. In a delta payload the full channel set is the
    // union of hydrated `channels` and stub `availableChannels`; dedup by id and
    // sort with General first, then alphabetically.
    let teams = updates
        .teams
        .iter()
        .filter(|t| !t.is_deleted)
        .map(|t| {
            let mut seen = std::collections::HashSet::new();
            // Private and shared channels aren't in the team's own lists;
            // they're in the top-level channels, keyed to the team.
            let extra = updates
                .channels
                .iter()
                .filter(|c| c.parent_team_id.as_deref() == Some(t.id.as_str()) && c.is_member);
            let mut channels: Vec<ChatVm> = t
                .channels
                .iter()
                .chain(t.available_channels.iter())
                .chain(extra)
                .filter(|c| !c.is_deleted)
                .filter(|c| seen.insert(c.id.clone()))
                .map(|c| ChatVm {
                    id: c.id.clone(),
                    title: c.display_name.clone().unwrap_or_else(|| "Channel".into()),
                    preview: if c.is_general { "general".into() } else { String::new() },
                    preview_icon: None,
                    unread: !c.is_message_read,
                    read_until: None,
                    user_id: None,
                    bot_mri: None,
                    member_ids: Vec::new(),
                    titled: true,
                    members_label: String::new(),
                    last_time: c.last_message.as_ref().and_then(|m| m.compose_time.clone()),
                    last_id: c.last_message.as_ref().and_then(|m| m.id.clone()),
                    muted: c.is_muted,
                    private_channel: c.channel_type != 0,
                    group_id: c.group_id.clone(),
                    meeting_join_url: None,
                    meeting_organizer_id: None,
            meeting_ical_uid: None,
                })
                .collect();
            channels.sort_by(|a, b| {
                let ga = a.preview == "general";
                let gb = b.preview == "general";
                gb.cmp(&ga).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
            // A stub channel comes without its team's group: it is every
            // channel's, so a sibling's serves.
            if let Some(group) = channels.iter().find_map(|c| c.group_id.clone()) {
                for c in channels.iter_mut().filter(|c| c.group_id.is_none()) {
                    c.group_id = Some(group.clone());
                }
            }
            TeamVm {
                id: t.id.clone(),
                name: t.display_name.clone().unwrap_or_else(|| "Team".into()),
                channels,
            }
        })
        .collect();

    (folders, recent, teams)
}

/// Fold one chat from a delta `/updates` into the sidebar: update it where it
/// lives (keeping a preview the delta doesn't carry and a title the delta
/// can't name), or add it to the top of Recent when it's new. Recent stays
/// newest-first.
/// One row per chat: the service can list a chat twice in one payload (it
/// did after a member was added, on 2026-09-29), and a row that stays is
/// the first, the newest.
pub fn dedup_chats(chats: &mut Vec<ChatVm>) {
    let mut seen = std::collections::HashSet::new();
    chats.retain(|c| seen.insert(c.id.clone()));
}

pub fn merge_chat_delta(folders: &mut [FolderVm], recent: &mut Vec<ChatVm>, fresh: ChatVm, hidden: bool) {
    let mut found = false;
    for existing in folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(recent.iter_mut()) {
        if existing.id != fresh.id {
            continue;
        }
        found = true;
        existing.unread = fresh.unread;
        if fresh.read_until.is_some() {
            existing.read_until = fresh.read_until;
        }
        existing.muted = fresh.muted;
        // A delta that names a different last message replaces the preview
        // even with an empty one (the message was deleted: the row is then
        // filled from history); one that names none keeps what we show.
        let last_changed = fresh.last_id.is_some() && fresh.last_id != existing.last_id;
        if fresh.last_id.is_some() {
            existing.last_id = fresh.last_id.clone();
        }
        if !fresh.preview.is_empty() || last_changed {
            existing.preview = fresh.preview.clone();
            existing.preview_icon = fresh.preview_icon;
            existing.last_time = fresh.last_time.clone();
        }
        if !fresh.title.is_empty() && !matches!(fresh.title.as_str(), "Direct chat" | "Group chat")
            && !(fresh.bot_mri.is_some() && fresh.title == "Bot")
        {
            existing.title = fresh.title.clone();
        }
        if fresh.bot_mri.is_some() {
            existing.bot_mri = fresh.bot_mri.clone();
        }
        if fresh.user_id.is_some() {
            existing.user_id = fresh.user_id.clone();
        }
        if !fresh.member_ids.is_empty() {
            existing.member_ids = fresh.member_ids.clone();
            existing.members_label = fresh.members_label.clone();
        }
        existing.titled = fresh.titled;
    }
    if !found && !hidden {
        recent.insert(0, fresh);
    }
    recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
    dedup_chats(recent);
}

/// Fold a delta page of messages into the loaded list: edits and deletions
/// come back under their original id and replace it; new ones are appended;
/// the result stays in id order. Messages older than what's loaded are
/// dropped: a delta page can reach further back than our window, and
/// prepending content above the viewport shifts what the user is looking at
/// to older messages (the "scroll jumped way up" bug).
pub fn merge_message_delta(mut existing: Vec<MessageVm>, delta: Vec<MessageVm>) -> Vec<MessageVm> {
    let floor = existing.first().and_then(|m| m.id.parse::<i64>().ok());
    for m in delta {
        let id = m.id.parse::<i64>().ok();
        if let (Some(floor), Some(id)) = (floor, id) {
            if id < floor && !existing.iter().any(|e| e.id == m.id) {
                continue;
            }
        }
        match existing.iter_mut().find(|e| e.id == m.id) {
            Some(e) => *e = m,
            None => existing.push(m),
        }
    }
    existing.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
    existing
}

/// Build a placeholder chat for a folder item with no entry in the chat list.
pub fn synthesize_chat(conv_id: &str, my_id: &str, my_name: &str) -> ChatVm {
    let is_self = conv_id == "48:notes" || conv_id.starts_with("48:");
    let title = if is_self {
        if my_name.is_empty() {
            "You".to_string()
        } else {
            format!("{my_name} (You)")
        }
    } else {
        "Chat".to_string()
    };
    ChatVm {
        id: conv_id.to_string(),
        title,
        preview: String::new(),
        preview_icon: None,
        unread: false,
        read_until: None,
        user_id: is_self.then(|| my_id.to_string()),
        bot_mri: None,
        member_ids: Vec::new(),
        titled: true,
        members_label: String::new(),
        last_time: None,
        last_id: None,
        muted: false,
        private_channel: false,
        group_id: None,
        meeting_join_url: None,
        meeting_organizer_id: None,
            meeting_ical_uid: None,
    }
}

/// "A, B, C +2": the first three members' names as resolved so far, with a
/// count of the rest; `None` until any is known.
pub fn members_label(member_ids: &[String], names: &HashMap<String, String>) -> Option<String> {
    let resolved: Vec<&str> = member_ids
        .iter()
        .filter_map(|id| names.get(id).map(|s| s.as_str()))
        .collect();
    if resolved.is_empty() {
        return None;
    }
    let shown: Vec<&str> = resolved.iter().take(3).copied().collect();
    let mut label = shown.join(", ");
    if resolved.len() > 3 {
        label.push_str(&format!(" +{}", resolved.len() - 3));
    }
    Some(label)
}

pub fn build_chat_vm(my_mri: &str, my_name: &str, c: &Chat, names: &HashMap<String, String>) -> ChatVm {
    // The notes/self chat: ours, titled like the official client.
    if c.id.starts_with("48:") {
        let mut vm = synthesize_chat(&c.id, my_mri.strip_prefix("8:orgid:").unwrap_or(""), my_name);
        vm.unread = !c.is_read;
        vm.muted = c.is_muted;
        if let Some(m) = c.last_message.as_ref() {
            vm.last_id = m.id.clone();
            if let Some(content) = m.content.as_deref() {
                let p = Preview::for_message(m.message_type.as_deref(), content, true);
                vm.preview = p.text;
                vm.preview_icon = p.icon;
                vm.last_time = m.compose_time.clone();
            }
        }
        return vm;
    }
    let last = c.last_message.as_ref();
    let other_mri = if c.is_one_on_one {
        c.members
            .iter()
            .find(|m| m.mri != my_mri && !m.mri.is_empty())
            .map(|m| m.mri.clone())
    } else {
        None
    };
    let bot_mri = other_mri.as_ref().filter(|mri| mri.starts_with("28:") && mri.len() > 3).cloned();
    let user_id = other_mri
        .as_deref()
        .and_then(|m| m.strip_prefix("8:orgid:"))
        .map(|s| s.to_string());

    // Other members' object ids: group chats show them as overlapped
    // avatars, and unnamed ones are also named from them.
    let member_ids: Vec<String> = if c.is_one_on_one {
        Vec::new()
    } else {
        c.members
            .iter()
            .filter(|m| m.mri != my_mri)
            .filter_map(|m| m.mri.strip_prefix("8:orgid:").map(|s| s.to_string()))
            .collect()
    };

    // Group chats with no explicit title are named after their members.
    let group_name = members_label(&member_ids, names);
    let explicit_title = c.title.clone().filter(|t| !t.is_empty());
    let titled = explicit_title.is_some();

    let title = explicit_title
        .or_else(|| {
            // 1:1: prefer a cached resolved name for stability across rebuilds.
            user_id.as_ref().or(bot_mri.as_ref()).and_then(|uid| names.get(uid).cloned())
        })
        .or_else(|| group_name.clone())
        .or_else(|| {
            last.and_then(|m| {
                if let Some(bot) = &bot_mri {
                    let sender = m.from.as_deref()?.rsplit('/').next()?;
                    return (sender == bot).then(|| m.im_display_name.clone()).flatten().filter(|name| !name.trim().is_empty());
                }
                if c.is_one_on_one && !c.is_last_message_from_me {
                    m.im_display_name.clone()
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| {
            if bot_mri.is_some() {
                "Bot".into()
            } else if c.is_one_on_one {
                "Direct chat".into()
            } else {
                "Group chat".into()
            }
        });
    let mut preview = last
        .and_then(|m| m.content.as_deref().map(|html| Preview::for_message(m.message_type.as_deref(), html, c.is_last_message_from_me)))
        .unwrap_or_default();
    if c.is_empty_group() {
        preview.text = "No messages yet".into();
    }
    ChatVm {
        id: c.id.clone(),
        title,
        preview: preview.text,
        preview_icon: preview.icon,
        unread: !c.is_read,
        read_until: c.consumption_horizon.as_ref().map(|h| h.original_arrival_time).filter(|t| *t > 0),
        user_id,
        bot_mri,
        member_ids,
        titled,
        members_label: group_name.unwrap_or_default(),
        last_time: last.and_then(|m| m.compose_time.clone()).or_else(|| {
            c.is_empty_group().then_some(c.version).flatten().and_then(|v| chrono::DateTime::<chrono::Utc>::from_timestamp_millis(v as i64)).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        }),
        last_id: last.and_then(|m| m.id.clone()),
        muted: c.is_muted,
        private_channel: false,
        group_id: None,
        meeting_join_url: c.meeting_information.as_ref().and_then(|m| m.meeting_join_url.clone()),
        meeting_organizer_id: c.meeting_information.as_ref().and_then(|m| m.organizer_id.clone()),
        meeting_ical_uid: c.meeting_information.as_ref().and_then(|m| m.ical_uid.clone()),
    }
}

/// True for links that should open the embedded meeting window instead of the
/// system browser.
pub fn is_meeting_link(url: &str) -> bool {
    url.contains("teams.microsoft.com/l/meetup-join")
        || url.contains("teams.microsoft.com/meet/")
        || url.contains("teams.live.com/meet")
}

/// The day a message was sent, as the transcript's separators label it:
/// "Today", "Yesterday", else "Mon, Sep 1" (with the year once it's not
/// this one).
pub fn day_label(iso: &str) -> Option<String> {
    let sent = chrono::DateTime::parse_from_rfc3339(iso).ok()?.with_timezone(&chrono::Local).date_naive();
    let today = chrono::Local::now().date_naive();
    Some(if sent == today {
        "Today".to_string()
    } else if sent == today.pred_opt().unwrap_or(today) {
        "Yesterday".to_string()
    } else if sent.format("%Y").to_string() == today.format("%Y").to_string() {
        sent.format("%a, %b %-d").to_string()
    } else {
        sent.format("%b %-d, %Y").to_string()
    })
}

/// Compact relative age like Waku's sidebar: "now", "5m", "2h", "3d", "4w".
pub fn rel_time(iso: &str) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(iso).ok()?;
    let secs = (chrono::Utc::now() - then.with_timezone(&chrono::Utc)).num_seconds();
    Some(match secs {
        i64::MIN..=59 => "now".into(),
        60..=3_599 => format!("{}m", secs / 60),
        3_600..=86_399 => format!("{}h", secs / 3_600),
        86_400..=604_799 => format!("{}d", secs / 86_400),
        _ => format!("{}w", secs / 604_800),
    })
}

/// A channel's roots, its replies by root, and what each thread is followed as.
pub type ThreadView = (Vec<MessageVm>, HashMap<String, Vec<MessageVm>>, HashMap<String, ThreadFollow>);

/// A channel's posts as the threads view shows them: the feed holds only
/// the roots, in the order they were posted (ids are timestamps; replies
/// bump the pill's time, not the post); replies live in a map for the
/// thread panel. Every message carries its root.
pub fn build_thread_view(my_id: &str, mut posts: Vec<crate::api::models::ChannelPost>) -> ThreadView {
    posts.sort_by_key(|p| p.id.parse::<i64>().unwrap_or(i64::MAX));
    let mut roots = Vec::new();
    let mut threads = HashMap::new();
    let mut follows = HashMap::new();
    for post in posts {
        let root_id = post.id.clone();
        if let Some(rc) = post.rc_metadata_response.as_ref().and_then(|r| r.rc_metadata.as_ref()) {
            follows.insert(root_id.clone(), ThreadFollow { state: rc.follow_state.clone(), read_until: rc.l2ch.unwrap_or(0) });
        }
        let tag = |mut vms: Vec<MessageVm>| {
            for vm in &mut vms {
                vm.thread_root = Some(root_id.clone());
            }
            vms
        };
        let mut root = tag(build_message_list(my_id, post.message.into_iter().collect()));
        let replies = tag(build_message_list(my_id, post.replies.into_iter().flat_map(|r| r.messages).collect()));
        if let Some(root) = root.pop() {
            roots.push(root);
            threads.insert(root_id, replies);
        }
    }
    (roots, threads, follows)
}

/// Our relation to a channel thread, from its rcMetadata.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ThreadFollow {
    /// "none", "implicitFollow" or "explicitFollow".
    pub state: String,
    /// The id of the last reply we have read.
    pub read_until: i64,
}

impl ThreadFollow {
    pub fn following(&self) -> bool {
        self.state.ends_with("Follow")
    }
}

/// A message's reactions as badges (key, count, mine) and who gave each,
/// keyed alike: Teams' keys normalised to the ones we draw (`yes` is a
/// like, `love` a heart) on both, and reactions that fold into one key
/// merged. The badge found its people under the raw key before, so a
/// like given as `yes` had no one to show on hover.
type ReactionBadges = Vec<(String, usize, bool)>;
type ReactionPeople = HashMap<String, Vec<String>>;

fn normalized_reactions(m: &Message, my_id: &str) -> (ReactionBadges, ReactionPeople) {
    let mut badges: Vec<(String, usize, bool)> = Vec::new();
    for (key, count, mine) in m.reactions(&format!("8:orgid:{my_id}")) {
        let key = reaction_key(&key);
        match badges.iter_mut().find(|(k, ..)| *k == key) {
            Some(badge) => {
                badge.1 += count;
                badge.2 |= mine;
            }
            None => badges.push((key, count, mine)),
        }
    }
    let mut users: HashMap<String, Vec<String>> = HashMap::new();
    for (key, ids) in m.reaction_users() {
        users.entry(reaction_key(&key)).or_default().extend(ids);
    }
    (badges, users)
}

pub fn build_message_list(my_id: &str, msgs: Vec<Message>) -> Vec<MessageVm> {
    let mut vms: Vec<MessageVm> = msgs.into_iter()
        .filter(|m| {
            matches!(m.messagetype.as_deref(), Some("Event/Call"))
                || parse_member_event(m).is_some()
                || (matches!(m.kind.as_deref(), Some("Message"))
                    && matches!(
                        m.messagetype.as_deref(),
                        Some("RichText/Html") | Some("Text") | Some("RichText/Media_Card") | Some("RichText/Media_CallRecording")
                    ))
        })
        .filter_map(|m| {
            let content = m.content.clone().unwrap_or_default();
            let content = if m.messagetype.as_deref() == Some("RichText/Media_Card") && !content.is_empty() {
                crate::util::cards::message(&content)
            } else {
                content
            };
            let call_event = matches!(m.messagetype.as_deref(), Some("Event/Call")).then(|| parse_call_event(&content));
            let member_event = parse_member_event(&m);
            let content = if call_event.is_some() || member_event.is_some() { String::new() } else { content };
            let is_recording = matches!(m.messagetype.as_deref(), Some("RichText/Media_CallRecording"));
            let recording = is_recording.then(|| crate::util::parse_recording_card(&content)).flatten();
            if is_recording && recording.is_none() {
                // An interim chunk with nothing to play yet.
                return None;
            }
            let (html, images) = process_message_html(&content);
            let (html, mut reply) = split_reply(&html);
            // (The quote an edit sends back is the service's own, not the
            // one made ready to draw.)
            if let (Some(reply), (_, Some(sent))) = (reply.as_mut(), split_reply(&content)) {
                reply.quote = sent.quote;
            }
            // Skip messages with neither visible text nor images (control
            // markup); an emoji-only message reads as its characters.
            let files = crate::util::parse_file_cards(m.properties.as_ref());
            let links = crate::util::parse_link_previews(m.properties.as_ref());
            if recording.is_none() && call_event.is_none() && member_event.is_none() && html_to_text(&html).trim().is_empty() && images.is_empty() && !html.contains("<img") && files.is_empty()
            {
                return None;
            }
            let from_me = m.from_user_id().as_deref() == Some(my_id);
            let (reactions, reaction_users) = normalized_reactions(&m, my_id);
            // (A picture, a file or a card beside them, and the official
            // client draws the emoji small, in the message.)
            let only_emoji = if images.is_empty() && files.is_empty() && links.is_empty() { super::html::emoji_run(&html) } else { Vec::new() };
            Some(MessageVm {
                id: m.id.clone(),
                sender: m.imdisplayname.clone().unwrap_or_else(|| "Unknown".into()),
                sender_id: m.from_user_id(),
                sender_mri: m.from.as_deref().and_then(|from| from.rsplit('/').next()).filter(|mri| !mri.is_empty()).map(str::to_owned),
                html,
                time: m.composetime.as_deref().map(short_time).unwrap_or_default(),
                iso: m.composetime.clone().unwrap_or_default(),
                from_me,
                reactions,
                reaction_users,
                call_event,
                member_event,
                subject: m
                    .properties
                    .as_ref()
                    .and_then(|p| p.get("subject"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(String::from),
                pending: false,
                sent_after: 0,
                images,
                mentions: crate::util::parse_mentions(m.properties.as_ref()),
                kept_properties: crate::util::kept_properties(m.properties.as_ref()),
                files,
                links,
                links_raw: m.properties.as_ref().and_then(|p| p.get("links")).and_then(|v| v.as_str()).map(String::from),
                forwarded: m.forward_context(),
                recording,
                thread_root: None,
                only_emoji,
                forced_colors: m.content.as_deref().map(crate::util::forced_colors).unwrap_or_default(),
                reply,
            })
        })
        .collect();
    // One order everywhere (ids are arrival timestamps): the service lists
    // near-simultaneous messages in a slightly different order than
    // `merge_message_delta` does, and a reorder between a cached page and a
    // fresh one would otherwise read as a block of messages replaced.
    vms.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
    vms
}

pub fn build_event(e: CalendarEvent) -> EventVm {
    let all_day_event = e.is_all_day_event;
    let fmt = |iso: &Option<String>| {
        let dt = chrono::DateTime::parse_from_rfc3339(iso.as_deref()?).ok()?;
        // An all-day event is a date, given as UTC midnight: it starts at
        // local midnight of that date, not the evening before.
        if all_day_event {
            dt.naive_utc().date().and_hms_opt(0, 0, 0)?.and_local_timezone(chrono::Local).single()
        } else {
            Some(dt.with_timezone(&chrono::Local))
        }
    };
    let start = fmt(&e.start_time);
    let end = fmt(&e.end_time);
    // Treat multi-hour spans covering (almost) a whole day as all-day.
    let all_day = all_day_event
        || match (start, end) {
            (Some(s), Some(en)) => (en - s) >= chrono::Duration::hours(22),
            _ => false,
        };
    EventVm {
        id: e.object_id.clone().unwrap_or_else(|| format!("{:?}-{:?}", e.subject, e.start_time)),
        subject: e.subject.unwrap_or_else(|| "(no subject)".into()),
        location: e.location.unwrap_or_default(),
        organizer: e.organizer_name.unwrap_or_default(),
        online: e.is_online_meeting,
        start,
        end,
        all_day,
        cancelled: e.is_cancelled,
        join_url: e.short_online_meeting_join_url.or(e.skype_teams_meeting_url),
        series: e.series_master_id.is_some() || matches!(e.event_type.as_deref(), Some("Occurrence" | "Exception" | "SeriesMaster")),
        response: e.my_response_type,
        chat_id: e.skype_teams_data_object.and_then(|d| d.cid),
        body_preview: e.body_preview.unwrap_or_default(),
        calendar: None,
        calendar_id: None,
    }
}

/// A Graph event (from a shared calendar) in the calendar's terms.
pub fn build_event_from_graph(e: crate::api::models::GraphEvent, calendar: Option<&crate::api::models::GraphCalendar>) -> EventVm {
    let all_day = e.is_all_day;
    let parse = |dt: &Option<crate::api::models::GraphDateTime>| {
        let dt = dt.as_ref()?;
        // Graph gives "2026-09-01T14:00:00.0000000" in the zone we asked for
        // (UTC via the Prefer header). An all-day event is a date, given as
        // midnight: it starts at local midnight of that date, not at UTC
        // midnight shifted into our zone (which lands it on the day before).
        let naive = chrono::NaiveDateTime::parse_from_str(&dt.date_time, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
        if all_day {
            naive.and_local_timezone(chrono::Local).single()
        } else {
            Some(naive.and_utc().with_timezone(&chrono::Local))
        }
    };
    let start = parse(&e.start);
    let end = parse(&e.end);
    let join_url = e.online_meeting.as_ref().and_then(|m| m.join_url.clone());
    let chat_id = join_url.as_deref().and_then(thread_from_meetup_link);
    EventVm {
        id: e.id.clone(),
        subject: if e.subject.is_empty() { "(no subject)".into() } else { e.subject.clone() },
        location: e.location.as_ref().map(|l| l.display_name.clone()).unwrap_or_default(),
        organizer: e.organizer.as_ref().map(|o| o.email_address.name.clone()).unwrap_or_default(),
        online: e.is_online_meeting,
        start,
        end,
        cancelled: e.is_cancelled,
        all_day: all_day || matches!((start, end), (Some(s), Some(en)) if (en - s) >= chrono::Duration::hours(22)),
        join_url,
        series: e.series_master_id.is_some(),
        response: Some(match e.response_status.response.as_str() {
            "accepted" => "Accepted",
            "tentativelyAccepted" => "TentativelyAccepted",
            "declined" => "Declined",
            "organizer" => "Organizer",
            _ => "NotResponded",
        }
        .to_string()),
        chat_id,
        body_preview: e.body_preview.clone(),
        calendar: calendar.map(|c| c.name.clone()),
        calendar_id: calendar.map(|c| c.id.clone()),
    }
}

/// The meeting thread id inside a classic `/l/meetup-join/<thread>/…` link.
pub fn thread_from_meetup_link(url: &str) -> Option<String> {
    let rest = url.split("/l/meetup-join/").nth(1)?;
    let segment = rest.split(['/', '?']).next()?;
    let decoded = segment.replace("%3a", ":").replace("%3A", ":").replace("%40", "@");
    decoded.starts_with("19:").then_some(decoded)
}

/// A channel's link, as the official client's "Copy link" makes it.
pub fn channel_link(channel_id: &str, name: &str, group_id: &str, tenant_id: &str) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    format!(
        "https://teams.cloud.microsoft/l/channel/{}/{}?groupId={}&tenantId={}&ngc=true",
        enc(channel_id),
        enc(name),
        enc(group_id),
        enc(tenant_id)
    )
}

/// Where a channel message lives, for its link: the team and channel it is
/// posted in and the post it answers (itself, for a post).
pub struct ChannelPlace<'a> {
    pub tenant_id: &'a str,
    pub group_id: &'a str,
    pub team_name: &'a str,
    pub channel_name: &'a str,
    pub parent_id: &'a str,
}

/// A link to a message, as the official client's "Copy link" makes it (as
/// captured): a chat's names the chat, a channel's its team and channel
/// and the post it is in.
pub fn message_link(conversation_id: &str, message_id: &str, channel: Option<&ChannelPlace>) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    match channel {
        Some(c) => format!(
            "https://teams.cloud.microsoft/l/message/{conversation_id}/{message_id}?tenantId={}&groupId={}&parentMessageId={}&teamName={}&channelName={}&createdTime={message_id}&ngc=true",
            enc(c.tenant_id),
            enc(c.group_id),
            enc(c.parent_id),
            enc(c.team_name),
            enc(c.channel_name),
        ),
        None => format!("https://teams.microsoft.com/l/message/{conversation_id}/{message_id}?context=%7B%22contextType%22%3A%22chat%22%7D"),
    }
}

/// The channel id inside a `/l/channel/<id>/<name>` link, from either of
/// Teams' hosts.
pub fn channel_from_link(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.host_str(), Some("teams.cloud.microsoft" | "teams.microsoft.com")) {
        return None;
    }
    let mut path = u.path_segments()?;
    let (Some("l"), Some("channel"), Some(id)) = (path.next(), path.next(), path.next()) else {
        return None;
    };
    let id = id.replace("%3a", ":").replace("%3A", ":").replace("%40", "@");
    id.starts_with("19:").then_some(id)
}

/// How Graph words an RSVP, for grouping attendees.
pub fn response_group(response: &str) -> &'static str {
    match response {
        "accepted" | "organizer" => "Accepted",
        "tentativelyAccepted" => "Tentative",
        "declined" => "Declined",
        _ => "Didn't respond",
    }
}

/// How an RSVP reads in the UI.
pub fn response_label(response: Option<&str>) -> (&'static str, bool) {
    match response {
        Some("Accepted") => ("Accepted", true),
        Some("TentativelyAccepted") => ("Tentative", true),
        Some("Declined") => ("Declined", false),
        Some("Organizer") => ("Organizer", true),
        _ => ("Not responded", false),
    }
}

/// The deterministic 1:1 thread id for two users (their org ids, sorted).
pub fn one_on_one_thread_id(a: &str, b: &str) -> String {
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    format!("19:{x}_{y}@unq.gbl.spaces")
}

#[cfg(test)]
mod delta_tests {
    use super::*;

    #[test]
    fn a_delta_moves_the_read_position() {
        let mut old = chat("19:a@thread.v2", "hi", Some("2026-08-01T00:00:00Z"));
        old.read_until = Some(100);
        let mut recent = vec![old];
        let mut fresh = chat("19:a@thread.v2", "new", Some("2026-08-02T00:00:00Z"));
        (fresh.unread, fresh.read_until) = (true, Some(200));
        merge_chat_delta(&mut [], &mut recent, fresh, false);
        assert_eq!(recent[0].read_until, Some(200));
        // One that names no read position keeps the one known.
        merge_chat_delta(&mut [], &mut recent, chat("19:a@thread.v2", "newer", Some("2026-08-03T00:00:00Z")), false);
        assert_eq!(recent[0].read_until, Some(200));
    }

    fn chat(id: &str, preview: &str, time: Option<&str>) -> ChatVm {
        ChatVm {
            id: id.into(),
            title: "T".into(),
            preview: preview.into(),
            preview_icon: None,
            unread: false,
            read_until: None,
            user_id: None,
            bot_mri: None,
            member_ids: Vec::new(),
            titled: false,
            members_label: String::new(),
            last_time: time.map(String::from),
            last_id: None,
            muted: false,
            private_channel: false,
        group_id: None,
            meeting_join_url: None,
            meeting_organizer_id: None,
            meeting_ical_uid: None,
        }
    }

    #[test]
    fn delta_updates_parse_and_fold_into_the_sidebar() {
        // A real delta `/updates` response: two changed chats, no folder tree.
        let updates: UpdatesResponse =
            serde_json::from_str(include_str!("../../../tests/fixtures/updates_delta.json")).expect("parse");
        assert!(updates.conversation_folders.conversation_folders.is_empty());
        assert_eq!(updates.chats.len(), 2);
        assert!(updates.metadata.sync_token.is_some());

        let my_mri = "8:orgid:4f49b3d7-33bf-411d-b945-3c521eb05b76";
        let names = HashMap::new();
        let mut folders = vec![FolderVm {
            id: "f".into(),
            name: "Larkspur".into(),
            chats: vec![chat(&updates.chats[1].id, "old preview", Some("2026-01-01T00:00:00Z"))],
        }];
        let mut recent = vec![chat("19:other@thread.v2", "x", Some("2026-08-01T00:00:00Z"))];
        for c in &updates.chats {
            let fresh = build_chat_vm(my_mri, "Me", c, &names);
            merge_chat_delta(&mut folders, &mut recent, fresh, !c.listed());
        }
        // The foldered chat was updated in place (not duplicated into Recent).
        assert_eq!(folders[0].chats.len(), 1);
        assert_eq!(folders[0].chats[0].id, updates.chats[1].id);
        assert_eq!(folders[0].chats[0].title, "Larkspur Design Review");
        assert!(recent.iter().all(|c| c.id != updates.chats[1].id));
        // The other changed chat is a group with no message yet (its
        // `hidden` flag means nothing: active chats carry it too): listed,
        // as an empty group is, so it surfaces in Recent; an unknown chat
        // with a timed message does too, newest-first.
        assert!(updates.chats[0].hidden && !updates.chats[0].hidden_by_user());
        assert!(updates.chats[0].listed());
        assert!(recent.iter().any(|c| c.id == updates.chats[0].id));
        merge_chat_delta(&mut folders, &mut recent, chat("19:new@thread.v2", "hello", Some("2026-08-28T00:00:00Z")), false);
        assert_eq!(recent[0].id, "19:new@thread.v2");
        assert!(recent.windows(2).all(|w| w[0].last_time >= w[1].last_time));
        // A delta with no last message keeps the preview; one naming a
        // newer last message with nothing to show (deleted) clears it.
        let mut same = chat("19:new@thread.v2", "", Some("2026-08-28T00:00:00Z"));
        same.last_id = None;
        merge_chat_delta(&mut folders, &mut recent, same, false);
        assert_eq!(recent[0].preview, "hello");
        let mut deleted = chat("19:new@thread.v2", "", Some("2026-08-29T00:00:00Z"));
        deleted.last_id = Some("2".into());
        merge_chat_delta(&mut folders, &mut recent, deleted, false);
        assert_eq!(recent[0].preview, "");
    }

    #[test]
    fn a_bot_is_neither_a_directory_user_nor_a_group() {
        let chat: Chat = serde_json::from_value(serde_json::json!({
            "id": "19:fx-studio", "isOneOnOne": true,
            "members": [{"mri":"8:orgid:fx-me"},{"mri":"28:fx-studio"}],
            "lastMessage": {"from":"8:orgid:fx-me","imDisplayName":"Theo Hartley"}
        })).unwrap();
        let make = |names| build_chat_vm("8:orgid:fx-me", "Theo Hartley", &chat, &names);
        let unknown = make(HashMap::new());
        assert_eq!(unknown.bot_mri.as_deref(), Some("28:fx-studio"));
        assert!(unknown.user_id.is_none() && !unknown.is_group());
        assert_eq!(unknown.title, "Bot");
        let named = make(HashMap::from([("28:fx-studio".into(), "Larkspur Studio".into())]));
        let mut recent = vec![named];
        merge_chat_delta(&mut [], &mut recent, unknown, false);
        assert_eq!(recent[0].title, "Larkspur Studio");
    }

    #[test]
    fn a_named_group_keeps_its_name_once_its_members_are_known() {
        let updates: UpdatesResponse =
            serde_json::from_str(include_str!("../../../tests/fixtures/updates_delta.json")).expect("parse");
        let c = &updates.chats[1];
        let my_mri = "8:orgid:4f49b3d7-33bf-411d-b945-3c521eb05b76";
        let names: HashMap<String, String> = c
            .members
            .iter()
            .filter(|m| m.mri != my_mri)
            .enumerate()
            .map(|(i, m)| (m.mri.trim_start_matches("8:orgid:").to_string(), format!("Member {i}")))
            .collect();
        let vm = build_chat_vm(my_mri, "Me", c, &names);
        assert_eq!(vm.title, "Larkspur Design Review");
        assert!(vm.titled);
        assert!(vm.member_ids.len() >= 2, "{:?}", vm.member_ids);
        // The overlapped avatars still get the members' own initials.
        assert!(vm.members_label.starts_with("Member 0, Member 1"), "{}", vm.members_label);
    }

    #[test]
    fn delta_with_empty_preview_keeps_the_existing_one() {
        let mut folders = vec![FolderVm { id: "f".into(), name: "F".into(), chats: vec![chat("48:notes", "You: hi", Some("2026-08-01T00:00:00Z"))] }];
        let mut recent = Vec::new();
        merge_chat_delta(&mut folders, &mut recent, chat("48:notes", "", None), false);
        assert_eq!(folders[0].chats[0].preview, "You: hi");
        assert_eq!(folders[0].chats[0].last_time.as_deref(), Some("2026-08-01T00:00:00Z"));
    }

    #[test]
    fn message_delta_replaces_edits_and_appends_new_in_order() {
        let mk = |id: &str, html: &str| {
            build_message_list(
                "me",
                vec![Message {
                    id: id.into(),
                    kind: Some("Message".into()),
                    content: Some(html.into()),
                    messagetype: Some("RichText/Html".into()),
                    ..Default::default()
                }],
            )
            .remove(0)
        };
        let existing = vec![mk("100", "a"), mk("200", "b")];
        // "50" is older than anything loaded: a delta page reaching past our
        // window must not grow content above the viewport.
        let delta = vec![mk("300", "c"), mk("100", "a-edited"), mk("50", "ancient")];
        let merged = merge_message_delta(existing, delta);
        assert_eq!(merged.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["100", "200", "300"]);
        assert_eq!(merged[0].html, "a-edited");
    }

    #[test]
    fn meeting_chat_sidebar_previews_transcript_and_call_events_cleanly() {
        let escaped_transcript = r#"{\"scopeId\":\"11111111-2222-3333-4444-555555555555\",\"storageId\":\"66666666-7777-8888-9999-aaaaaaaaaaaa@bbbbbbbb-cccc-dddd-eeee-ffffffffffff\",\"callId\":\"12345678-1234-1234-1234-1234567890ab\",\"isDeleted\":false,\"isExportedToOdsp\":true}"#;
        let chat: Chat = serde_json::from_value(serde_json::json!({
            "id": "19:meeting_larkspur@thread.v2",
            "title": "Larkspur Daily Scrum",
            "lastMessage": {
                "id": "1797951618878",
                "content": escaped_transcript,
                "messageType": "RichText/Media_CallTranscript",
                "composeTime": "2026-12-22T15:00:18.878Z"
            }
        }))
        .expect("a meeting chat");
        let vm = build_chat_vm("8:orgid:me", "Theo Hartley", &chat, &HashMap::new());
        assert_eq!(vm.preview, "Meeting transcript");
        assert_eq!(vm.preview_icon, None);

        // The same system message is omitted from the message transcript list.
        let transcript_msg: Message = serde_json::from_value(serde_json::json!({
            "id": "1797951618878",
            "type": "Message",
            "messagetype": "RichText/Media_CallTranscript",
            "content": escaped_transcript,
            "composetime": "2026-12-22T15:00:18.878Z",
            "properties": { "s2spartnername": "recorder" }
        }))
        .expect("a transcript message");
        assert!(build_message_list("me", vec![transcript_msg]).is_empty());
    }
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn a_channel_link_is_the_official_clients_and_reads_back() {
        let id = "19:YE4GrjM66xPsydTCdEEQH4g6Mc1dZXOxn4BFvFdM9EvB@thread.tacv2";
        let link = channel_link(id, "Previews", "bba6bfe7-34a7-45f6-b262-6b7861e15d3f", "260954b1-221d-4084-8d22-48012f167824");
        assert_eq!(
            link,
            "https://teams.cloud.microsoft/l/channel/19%3AYE4GrjM66xPsydTCdEEQH4g6Mc1dZXOxn4BFvFdM9EvB%40thread.tacv2/Previews?groupId=bba6bfe7-34a7-45f6-b262-6b7861e15d3f&tenantId=260954b1-221d-4084-8d22-48012f167824&ngc=true"
        );
        assert_eq!(channel_from_link(&link).as_deref(), Some(id));
        assert_eq!(channel_link(id, "Q&A 2", "g", "t").split('/').nth(6), Some("Q%26A%202?groupId=g&tenantId=t&ngc=true"));
        let classic = "https://teams.microsoft.com/l/channel/19%3aabc%40thread.skype/General?groupId=g&tenantId=t&ngc=true";
        assert_eq!(channel_from_link(classic).as_deref(), Some("19:abc@thread.skype"));
        assert_eq!(channel_from_link("https://example.com/l/channel/19%3Aabc%40thread.tacv2/x"), None);
        assert_eq!(channel_from_link("https://teams.cloud.microsoft/l/meetup-join/19%3Aabc%40thread.v2/0"), None);
    }

    #[test]
    fn a_message_link_is_the_official_clients() {
        // As the official client's Copy link made them (captured).
        assert_eq!(
            message_link("19:01a8fc480f4367163d9b4d98ab84db71@thread.v2", "1765413124876", None),
            "https://teams.microsoft.com/l/message/19:01a8fc480f4367163d9b4d98ab84db71@thread.v2/1765413124876?context=%7B%22contextType%22%3A%22chat%22%7D"
        );
        let place = ChannelPlace { tenant_id: "t", group_id: "g", team_name: "Ask Larkspur", channel_name: "Technical Development", parent_id: "1785952212465" };
        assert_eq!(
            message_link("19:JkKSV6jH6fg1ZE3EkmlVR8uMOrjTpKSGgMOyF0Az9vus@thread.tacv2", "1785952212465", Some(&place)),
            "https://teams.cloud.microsoft/l/message/19:JkKSV6jH6fg1ZE3EkmlVR8uMOrjTpKSGgMOyF0Az9vus@thread.tacv2/1785952212465?tenantId=t&groupId=g&parentMessageId=1785952212465&teamName=Ask%20Larkspur&channelName=Technical%20Development&createdTime=1785952212465&ngc=true"
        );
    }
}

#[cfg(test)]
mod reaction_tests {
    use super::*;

    #[test]
    fn a_reaction_keyed_yes_is_the_like_badge_with_its_people() {
        let m: Message = serde_json::from_value(serde_json::json!({
            "id": "1", "type": "Message", "messagetype": "RichText/Html", "content": "<p>hi</p>",
            "from": "https://x/v1/users/ME/contacts/8:orgid:aaa", "composetime": "2026-09-18T10:00:00Z",
            "properties": {"emotions": [
                {"key": "yes", "users": [{"mri": "8:orgid:bbb", "time": 1, "value": "1"}]},
                {"key": "like", "users": [{"mri": "8:orgid:ccc", "time": 2, "value": "2"}]}
            ]}
        }))
        .expect("a message");
        let vms = build_message_list("me", vec![m]);
        let vm = &vms[0];
        assert_eq!(vm.reactions, vec![("like".to_string(), 2, false)]);
        assert_eq!(vm.reaction_users["like"], vec!["bbb".to_string(), "ccc".to_string()]);
    }
}

/// A membership change the service posted into the chat (a
/// `ThreadActivity/AddMember` or `DeleteMember` message): who did it, to
/// whom, and how much history the added were given.
pub fn parse_member_event(m: &Message) -> Option<MemberEvent> {
    let added = match m.messagetype.as_deref() {
        Some("ThreadActivity/AddMember") => true,
        Some("ThreadActivity/DeleteMember") => false,
        _ => return None,
    };
    let content = m.content.as_deref().unwrap_or("");
    let between = |open: &str, close: &str| {
        content.find(open).and_then(|i| {
            let start = i + open.len();
            content[start..].find(close).map(|j| content[start..start + j].to_string())
        })
    };
    let person = |s: &str| s.trim().trim_start_matches("8:orgid:").to_string();
    let initiator = between("<initiator>", "</initiator>").map(|s| person(&s)).filter(|s| !s.is_empty());
    let mut targets = Vec::new();
    let mut rest = content;
    while let Some(i) = rest.find("<target>") {
        let start = i + "<target>".len();
        let Some(j) = rest[start..].find("</target>") else { break };
        let id = person(&rest[start..start + j]);
        if !id.is_empty() && !targets.contains(&id) {
            targets.push(id);
        }
        rest = &rest[start + j..];
    }
    let history = between("<sharehistorytime>", "</sharehistorytime>").and_then(|s| s.trim().parse::<i64>().ok());
    Some(MemberEvent { added, initiator, targets, history })
}
