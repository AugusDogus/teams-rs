//! The app's view models: what a sidebar row, a message and a calendar
//! event hold, as the UI draws them and the on-disk cache keeps them.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::api::models::ForwardContext;
use crate::util::{PreviewIcon, RecordingCard, ReplyContext};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppView {
    Chat,
    Calendar,
    Activity,
    Recordings,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatVm {
    pub id: String,
    pub title: String,
    pub preview: String,
    /// Drawn before the preview's text when the last message was media.
    #[serde(default)]
    pub preview_icon: Option<PreviewIcon>,
    pub unread: bool,
    /// Where I'd read up to, per the service (message arrival time in
    /// ms): the "new messages" divider goes after it.
    #[serde(default)]
    pub read_until: Option<i64>,
    /// The person's AAD object id for 1:1 chats (used for avatar + stable color).
    pub user_id: Option<String>,
    /// Bot MRIs stay intact. They do not identify people in the directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_mri: Option<String>,
    /// Other members' object ids, for naming/avataring unnamed group chats.
    pub member_ids: Vec<String>,
    /// The title came from the server (a named group, channel or 1:1)
    /// rather than being made up from the members: never re-titled.
    #[serde(default)]
    pub titled: bool,
    /// The members' names joined ("A, B, C +2"), as resolved so far; a
    /// group's title when it has no name of its own, and where the
    /// overlapped avatars' initials come from either way.
    #[serde(default)]
    pub members_label: String,
    /// ISO timestamp of the last message, for the relative-age label.
    #[serde(default)]
    pub last_time: Option<String>,
    /// Id of the last message, for marking the chat read.
    #[serde(default)]
    pub last_id: Option<String>,
    /// Notifications off for this chat.
    #[serde(default)]
    pub muted: bool,
    /// A private (locked) or shared channel, drawn with a lock.
    #[serde(default)]
    pub private_channel: bool,
    /// A channel's team as Graph names it (the AAD group).
    #[serde(default)]
    pub group_id: Option<String>,
    /// A meeting chat's join link.
    #[serde(default)]
    pub meeting_join_url: Option<String>,
    /// The meeting organizer's object id.
    #[serde(default)]
    pub meeting_organizer_id: Option<String>,
    /// The meeting's calendar uid, which its notes are keyed by.
    #[serde(default)]
    pub meeting_ical_uid: Option<String>,
}

impl ChatVm {
    /// The chat of a meeting (its id says so).
    pub fn is_meeting(&self) -> bool {
        self.id.starts_with("19:meeting_")
    }

    /// A group chat: not a 1:1 (or the notes chat), not a meeting's. It
    /// can be named and its members changed.
    pub fn is_group(&self) -> bool {
        self.user_id.is_none() && self.bot_mri.is_none() && !self.is_meeting()
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct FolderVm {
    pub id: String,
    pub name: String,
    pub chats: Vec<ChatVm>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TeamVm {
    pub id: String,
    pub name: String,
    pub channels: Vec<ChatVm>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventVm {
    /// The service's object id (unique per occurrence).
    pub id: String,
    pub subject: String,
    pub location: String,
    pub organizer: String,
    pub online: bool,
    pub start: Option<chrono::DateTime<chrono::Local>>,
    pub end: Option<chrono::DateTime<chrono::Local>>,
    pub all_day: bool,
    /// Called off by its organizer.
    pub cancelled: bool,
    /// Teams meeting join link, when the event is an online meeting.
    pub join_url: Option<String>,
    /// Part of a recurring series.
    pub series: bool,
    /// Our RSVP as the service words it ("Accepted", "Declined", …).
    pub response: Option<String>,
    /// The meeting chat's conversation id, for the Chat button.
    pub chat_id: Option<String>,
    /// The invite body as plain text (meeting id, passcode, dial-in…).
    pub body_preview: String,
    /// Which calendar it came from when not the user's own default one (a
    /// shared department calendar, a colleague's): its name, and its id,
    /// which its changes are addressed through.
    pub calendar: Option<String>,
    pub calendar_id: Option<String>,
}

/// An inline (AMS) image attached to a message. `w`/`h` are the display size
/// declared in the message HTML; they let us reserve layout space before the
/// bytes arrive so the transcript doesn't shift when images load.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct MsgImage {
    pub id: String,
    pub w: Option<f32>,
    pub h: Option<f32>,
    /// A picture hosted elsewhere (a Giphy GIF, say): drawn straight from
    /// its URL, with `id` being that URL; not an AMS object.
    #[serde(default)]
    pub url: Option<String>,
}

impl MessageVm {
    /// Cache freshness compares the original short time. Only reformat it
    /// for display, leaving legacy messages without an ISO time intact.
    pub fn display_time(&self) -> std::borrow::Cow<'_, str> {
        if !teams_core::clock::is_24_hour() {
            return self.time.as_str().into();
        }
        match chrono::DateTime::parse_from_rfc3339(&self.iso) {
            Ok(dt) => dt.with_timezone(&chrono::Local).format(teams_core::clock::dated()).to_string().into(),
            Err(_) => self.time.as_str().into(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct MessageVm {
    pub id: String,
    pub sender: String,
    /// Their object id: none for a bot, or someone with no work account.
    pub sender_id: Option<String>,
    /// Whoever sent it as the service names them (`8:orgid:…`, `28:…` for
    /// a bot).
    #[serde(default)]
    pub sender_mri: Option<String>,
    pub html: String,
    pub time: String,
    pub from_me: bool,
    /// `(emoji, count, mine)` reaction badges.
    pub reactions: Vec<(String, usize, bool)>,
    /// Who reacted, by reaction key (object ids).
    #[serde(default)]
    pub reaction_users: HashMap<String, Vec<String>>,
    /// AMS object ids of inline images in this message.
    pub images: Vec<MsgImage>,
    /// Who each mention in `html` stands for, for an edit to send back.
    #[serde(default)]
    pub mentions: Vec<crate::util::SentMention>,
    /// The properties an edit sends back as they are (see
    /// `util::edit_properties`).
    #[serde(default)]
    pub kept_properties: serde_json::Map<String, serde_json::Value>,
    /// Present if this message was forwarded from elsewhere.
    pub forwarded: Option<ForwardContext>,
    /// A meeting/call recording, drawn as a playable tile.
    #[serde(default)]
    pub recording: Option<RecordingCard>,
    /// The compose time as sent (RFC 3339), for the day separators.
    #[serde(default)]
    pub iso: String,
    /// Channels: the id of the thread (root post) this message belongs to;
    /// the root's own id on the root itself.
    #[serde(default)]
    pub thread_root: Option<String>,
    /// The emoticon keys, in order, when the message is nothing but emoji
    /// on one line (see `html::emoji_run`): each is drawn large and
    /// animated, like Teams.
    #[serde(default)]
    pub only_emoji: Vec<String>,
    /// The colours the message's markup forces on its text or behind it
    /// (`util::forced_colors`): the transcript draws none of them, and
    /// says so under the message.
    #[serde(default)]
    pub forced_colors: Vec<String>,
    /// The quoted message this one replies to, drawn as a card above the body.
    #[serde(default)]
    pub reply: Option<ReplyContext>,
    /// A meeting's call starting or ending (an `Event/Call` message), drawn
    /// as a line of its own rather than a bubble.
    #[serde(default)]
    pub call_event: Option<CallEvent>,
    /// Someone added to or removed from the chat, drawn as a line of its
    /// own, as the official client tells it.
    #[serde(default)]
    pub member_event: Option<MemberEvent>,
    /// A channel post's title.
    #[serde(default)]
    pub subject: Option<String>,
    /// Files shared with the message (OneDrive), drawn as cards.
    #[serde(default)]
    pub files: Vec<crate::util::FileCard>,
    /// The message's link previews, drawn as cards under the text.
    #[serde(default)]
    pub links: Vec<crate::util::LinkPreview>,
    /// The `links` property as the service holds it, for turning a preview
    /// off (the whole list goes back with that link's preview disabled).
    #[serde(default)]
    pub links_raw: Option<String>,
    /// Ours, shown the moment it was sent, until the service's copy lands
    /// (or the send fails). Its id is `pending-<ms>`.
    #[serde(default)]
    pub pending: bool,
    /// On a pending one: the id of our newest message the service had
    /// when this was sent (0 for none). The service's copy of it is a
    /// later one of ours.
    #[serde(default)]
    pub sent_after: i64,
}

/// The prefix of a not-yet-confirmed message's id, followed by the send
/// time in ms.
pub const PENDING_ID: &str = "pending-";

pub fn pending_created_ms(id: &str) -> Option<i64> {
    id.strip_prefix(PENDING_ID)?.parse().ok()
}

/// A call in a meeting chat starting or ending.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct CallEvent {
    pub call_id: String,
    pub ended: bool,
    /// How long the call ran, once ended.
    pub duration_secs: Option<u64>,
    /// The call's signaling URL, where its roster can be read.
    #[serde(default)]
    pub conversation_url: Option<String>,
}

/// A membership change posted into a chat (see `vm::parse_member_event`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MemberEvent {
    /// Added (else removed).
    pub added: bool,
    /// Who did it (an object id), when the service said.
    pub initiator: Option<String>,
    /// Who it was done to (object ids).
    pub targets: Vec<String>,
    /// For an addition, the `shareHistoryTime` given: 0 for none, -1 for
    /// all, else the epoch ms history is shared from.
    pub history: Option<i64>,
}

/// Read an `Event/Call` message's XML-ish body.
pub fn parse_call_event(content: &str) -> CallEvent {
    let between = |open: &str, close: &str| {
        let start = content.find(open)? + open.len();
        let end = content[start..].find(close)? + start;
        Some(content[start..end].to_string())
    };
    CallEvent {
        call_id: between("<callId>", "</callId>").unwrap_or_default(),
        ended: content.contains("<ended/>") || content.contains("callEnded"),
        duration_secs: between("<duration>", "</duration>").and_then(|d| d.trim().parse().ok()),
        conversation_url: between("<conversationUrl>", "</conversationUrl>").map(|u| u.replace("&amp;", "&")),
    }
}

/// One rendered row of the (virtualized) sidebar list.
#[derive(Clone, PartialEq)]
pub enum SideRow {
    /// Small-caps section divider (PINNED, Larkspur, RECENT, TEAMS AND CHANNELS…).
    Section { key: String, label: String, expanded: bool },
    /// A chat or direct message.
    Conv(ChatVm),
    /// An expandable team row; `unread` when one of its channels is (and
    /// not muted), so a collapsed team says where the bell's dot comes from.
    Team { id: String, name: String, expanded: bool, unread: bool, muted: bool },
    /// A channel nested under a team.
    Channel(ChatVm),
    /// A "Show more" affordance for the Recent list.
    ShowMore { remaining: usize },
    /// A thread of the channel above it that is still going.
    Thread(ThreadRowVm),
    /// An unsent message or a chat with suggestions, under "Drafts".
    Draft(DraftRowVm),
}

/// A draft as the sidebar lists it.
#[derive(Clone, PartialEq)]
pub struct DraftRowVm {
    pub conversation: String,
    /// Open the exact composer and read its current preview from the drafts.
    pub unsent: bool,
    /// The chat, where the sidebar knows it.
    pub chat: Option<ChatVm>,
    /// Its first draft's title or first words.
    pub line: String,
    /// That draft answers a message.
    pub reply: bool,
    /// How many drafts wait for this chat.
    pub count: usize,
}

/// A channel thread you follow that is still going (replied to lately, or
/// holding replies you haven't read), as the sidebar lists it under its
/// channel.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadRowVm {
    pub channel_id: String,
    pub channel_title: String,
    /// The post the thread hangs off.
    pub root_id: String,
    /// The post's subject, or its first words.
    pub title: String,
    /// Who replied last, and when (ISO-8601).
    pub actor: String,
    pub latest_time: String,
    pub unread: bool,
    /// It is the thread open beside its channel.
    pub open: bool,
    /// The last of its channel's: the line down the channel's threads
    /// turns into it and ends.
    pub last: bool,
}

/// Where a chat dragged in the sidebar was let go.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatDrop {
    /// On another chat in a section: before it, or after it when the chat
    /// was dragged down the list onto it.
    OnChat { section: String, chat: String, after: bool },
    /// On a section's header: the top of that section.
    SectionTop(String),
    /// On Recent: out of its section.
    OutOfSections,
}

/// On-disk snapshot of the sidebar and last session state, persisted to the
/// local cache so startup is instant instead of blank.
#[derive(Serialize, Deserialize, Default)]
pub struct SidebarSnapshot {
    #[serde(default)]
    pub folders: Vec<FolderVm>,
    #[serde(default)]
    pub recent: Vec<ChatVm>,
    #[serde(default)]
    pub teams: Vec<TeamVm>,
    #[serde(default)]
    pub names: HashMap<String, String>,
    #[serde(default)]
    pub expanded: HashMap<String, bool>,
    #[serde(default)]
    pub selected: Option<String>,
    #[serde(default)]
    pub selected_title: String,
    /// Where `/updates` stood when this was saved; `None` when the list
    /// owes a cold refresh.
    #[serde(default)]
    pub sync: Option<SidebarSync>,
}

/// The `/updates` cursor of a saved sidebar, so the next start asks for
/// what changed since instead of the whole list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SidebarSync {
    /// Whose list it is (an AAD object id): another account never resumes
    /// from it.
    pub user: String,
    pub token: String,
}

pub fn initials(title: &str) -> String {
    let mut out = String::new();
    // Words, not punctuation: "Development - Larkspur Golden" is "DL", not "D-".
    for word in title.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).take(2) {
        if let Some(c) = word.chars().find(|c| c.is_alphanumeric()) {
            out.push(c.to_ascii_uppercase());
        }
    }
    if out.is_empty() {
        out.push('#');
    }
    out
}

/// The hue (0 to 1) of an avatar's background, stable per key (a user id
/// where available, so two people with the same initials still differ).
pub fn avatar_hue(seed: &str) -> f32 {
    // FNV-1a for a good spread across the hue circle.
    let hash = seed
        .bytes()
        .fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    (hash % 360) as f32 / 360.0
}

/// A channel's conversation id (a team's or a channel's thread).
pub fn is_channel(conv_id: &str) -> bool {
    conv_id.ends_with("@thread.tacv2") || conv_id.ends_with("@thread.skype")
}

#[cfg(test)]
mod initials_tests {
    use super::*;

    #[test]
    fn initials_come_from_words_not_punctuation() {
        assert_eq!(initials("Development - Larkspur Golden Triangle"), "DL");
        assert_eq!(initials("Ask Larkspur"), "AL");
        assert_eq!(initials("(Old) Pricing"), "OP");
        assert_eq!(initials("- -"), "#");
    }
}
