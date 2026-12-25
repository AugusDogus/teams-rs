//! The activity feed: mentions, reactions and replies aimed at us. The
//! official client reads them from the `48:notifications` conversation, one
//! message per activity with `properties.activity` describing it; so do we.
//! Beside it, the mentions feed (`48:mentions`, each row's own read mark)
//! and the followed threads (`48:threads`, one row per thread we follow),
//! and what the bell's dot and the launcher's badge count.

use std::collections::HashMap;

use crate::api::models::Message;
use crate::reactions::{reaction_fallback, reaction_key};

/// The conversation the feed lives in.
pub const FEED_CONV: &str = "48:notifications";
/// The mentions feed: a row per mention of me, with its own read mark,
/// which the official client's Mentions view lists (a row without the
/// mark counts as unread there). Reading a mention here marks its row
/// read too, as the official client marks the two together.
pub const MENTIONS_CONV: &str = "48:mentions";
/// The stream of threads we follow, one row per thread, each with the
/// service's read mark: what the official client's Followed threads view
/// reads.
pub const THREADS_CONV: &str = "48:threads";

/// A row of the mentions feed.
#[derive(Clone, Debug)]
pub struct MentionRow {
    pub id: String,
    pub read: bool,
}

/// The mentions feed's rows by the message each is about.
pub fn build_mention_rows(msgs: &[Message]) -> HashMap<(String, String), MentionRow> {
    msgs.iter()
        .filter_map(|m| {
            let props = m.properties.as_ref()?;
            if props.get("deletetime").is_some() {
                return None;
            }
            let a = props.get("activity")?;
            let thread = a.get("sourceThreadId")?.as_str()?.to_string();
            let message = match a.get("sourceMessageId")? {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => return None,
            };
            let read = match props.get("isread") {
                Some(serde_json::Value::String(s)) => s == "true",
                Some(serde_json::Value::Bool(b)) => *b,
                _ => false,
            };
            Some(((thread, message), MentionRow { id: m.id.clone(), read }))
        })
        .collect()
}

/// What an activity is about, from `activityType` and `activitySubtype`.
#[derive(Clone, Debug, PartialEq)]
pub enum ActivityKind {
    /// `mention` (a channel) or `mentionInChat`; the subtype says who was
    /// named: "person", "everyone", "channel", "team".
    Mention { subtype: String },
    /// `reaction` or `reactionInChat`, with the reaction key.
    Reaction { key: String },
    /// `reply` to our post, or `replyToReply` in a thread we're in.
    Reply,
    /// `msGraph`: an app's notice, the Calendar's mostly.
    App { app: String, subtype: String },
    Other(String),
}

/// The Activity view's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityTab {
    /// The feed: mentions, reactions, replies, apps.
    #[default]
    Feed,
    /// The unread chats and followed threads the bell's dot counts.
    Unread,
    /// The meeting reminders: the ones ringing, and the snoozed ones.
    Alerts,
}

/// One row of the feed.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityVm {
    /// The feed message's id.
    pub id: String,
    /// When it happened, epoch ms: the feed's order and what "seen up to"
    /// is measured in (a reaction row is updated in place as more arrive,
    /// so its message id says when it first appeared).
    pub when_ms: i64,
    pub kind: ActivityKind,
    pub actor: String,
    /// The actor's object id, for their avatar.
    pub actor_id: Option<String>,
    /// When it happened, ISO-8601.
    pub when: String,
    /// The message's text as the service previews it.
    pub preview: String,
    pub parent: Option<String>,
    /// The chat or channel it happened in.
    pub thread_id: String,
    pub message_id: Option<String>,
    /// A channel post's root, which a reply's thread hangs off.
    pub reply_chain_id: Option<String>,
    /// The channel's or group's name, when the service names it.
    pub topic: Option<String>,
    /// The meeting a Calendar notice is about, from its deep link.
    pub meeting: Option<MeetingRef>,
    /// The service's read mark on the row (`isread`), the same one the
    /// official client shows and sets.
    pub read: bool,
    /// The row's clump item, the third part of the feed's consumption
    /// horizon.
    pub horizon_ref: String,
}

/// An unread activity as the sidebar's notification stack shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityCard {
    pub id: String,
    pub actor: String,
    /// The actor's object id, for their avatar.
    pub actor_id: String,
    /// "Clara Whitmore mentioned you in Design Review".
    pub line: String,
    pub preview: String,
    /// When it happened, ISO-8601.
    pub when: String,
    pub kind: CardKind,
}

/// What a stack card is: an activity (someone did something), or a meeting
/// about to start, with Join and Snooze beside its Dismiss.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    Activity,
    Meeting,
}

/// Where opening an activity goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    /// A Calendar notice: the meeting it names, else the calendar.
    Meeting(Option<MeetingRef>),
    /// The conversation `conv`, landing on `jump` (a channel's post, a
    /// chat's message), with the thread of `thread` (a post's root) open
    /// beside it for a reply inside a channel post's thread.
    Message { conv: String, jump: Option<String>, thread: Option<String> },
    /// Nothing to open: the row names no conversation.
    Nowhere,
}

impl ActivityVm {
    /// Whether the source is a channel (posts with threads) rather than a chat.
    pub fn in_channel(&self) -> bool {
        self.thread_id.ends_with("@thread.tacv2") || self.thread_id.ends_with("@thread.skype")
    }

    /// Where it happened, as the row words it: the chat's or channel's
    /// title as the sidebar has it (`title`), else the service's topic.
    pub fn place(&self, title: Option<&str>) -> String {
        if let Some(title) = title.filter(|t| !t.is_empty()) {
            return title.to_string();
        }
        match &self.topic {
            Some(topic) => topic.clone(),
            None if self.in_channel() => "a channel".into(),
            None => "a chat".into(),
        }
    }

    /// How the row reads after the actor's name ("mentioned you in
    /// Design Review"), and the reaction key when it was one. A 1:1 chat
    /// (`one_on_one`) needs no naming: the actor is the chat.
    pub fn verb(&self, one_on_one: bool, place: &str) -> (String, Option<String>) {
        let in_place = if one_on_one { String::new() } else { format!(" in {place}") };
        match &self.kind {
            ActivityKind::Mention { subtype } => (
                match subtype.as_str() {
                    "everyone" => format!("mentioned everyone{in_place}"),
                    "channel" | "team" => format!("mentioned {place}"),
                    _ => format!("mentioned you{in_place}"),
                },
                None,
            ),
            ActivityKind::Reaction { key } => (format!("reacted to your message{in_place}"), Some(key.clone())),
            ActivityKind::Reply => (format!("replied{in_place}"), None),
            ActivityKind::App { app, subtype } => (
                match subtype.as_str() {
                    "privateMeetingCreated" => format!("invited you to a meeting ({app})"),
                    "privateMeetingUpdated" | "delegateMeetingUpdated" => format!("updated a meeting ({app})"),
                    "privateMeetingCanceled" => format!("canceled a meeting ({app})"),
                    _ => format!("sent a notice ({app})"),
                },
                None,
            ),
            ActivityKind::Other(kind) => (kind.clone(), None),
        }
    }

    /// The row as a card of the sidebar's stack, worded by [`Self::verb`]
    /// (a reaction's emoji after it).
    pub fn card(&self, one_on_one: bool, place: &str) -> ActivityCard {
        let (verb, reaction) = self.verb(one_on_one, place);
        let line = match reaction {
            Some(key) => format!("{} {verb} {}", self.actor, reaction_fallback(&reaction_key(&key))),
            None => format!("{} {verb}", self.actor),
        };
        ActivityCard {
            id: self.id.clone(),
            actor: self.actor.clone(),
            actor_id: self.actor_id.clone().unwrap_or_default(),
            line,
            preview: self.preview.clone(),
            when: self.when.clone(),
            kind: CardKind::Activity,
        }
    }

    /// Whether reading `conv` (a chat, a channel's posts, or a channel
    /// thread as `<channel>;messageid=<root>`) up to message `newest` has
    /// shown this activity: a reply inside a channel post's thread is seen
    /// in that thread; a post, a mention in one, or anything in a chat is
    /// seen in the conversation itself.
    pub fn seen_reading(&self, conv: &str, newest: i64) -> bool {
        if self.message_id.as_deref().and_then(|m| m.parse::<i64>().ok()).is_none_or(|m| m > newest) {
            return false;
        }
        let reply_in_thread = self.in_channel() && self.reply_chain_id.is_some() && self.reply_chain_id != self.message_id;
        match (reply_in_thread, &self.reply_chain_id) {
            (true, Some(root)) => conv == format!("{};messageid={root}", self.thread_id),
            _ => conv == self.thread_id,
        }
    }

    /// Where opening the row goes: the message in its chat, a post in its
    /// channel (a reply's thread open beside it), or the meeting a
    /// Calendar notice names.
    pub fn opens(&self) -> Opens {
        if let ActivityKind::App { .. } = self.kind {
            return Opens::Meeting(self.meeting.clone());
        }
        if self.thread_id.is_empty() {
            return Opens::Nowhere;
        }
        let root = self.reply_chain_id.clone().or_else(|| self.message_id.clone());
        let jump = if self.in_channel() { root.clone() } else { self.message_id.clone() };
        let thread = (self.in_channel() && self.message_id.is_some() && self.message_id != root).then_some(root).flatten();
        Opens::Message { conv: self.thread_id.clone(), jump, thread }
    }
}

/// The meeting a Calendar notice (an invite, an update, a cancellation)
/// points at: the feed's `customTapAction` is the web client's deep link,
/// `…/l/meeting/details/?eventId=<Graph event id>&…`, and the notice's
/// `activityContext.location` holds the meeting's time as a
/// `<DateTimeRange>`.
#[derive(Clone, Debug, PartialEq)]
pub struct MeetingRef {
    pub event_id: String,
    pub start: Option<chrono::DateTime<chrono::Utc>>,
}

fn meeting_ref(a: &serde_json::Value) -> Option<MeetingRef> {
    let link = a.get("customTapAction")?.as_str()?;
    let query = link.split_once('?')?.1;
    let event_id = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("eventId="))
        .map(crate::util::percent_decode)
        .filter(|id| !id.is_empty())?;
    let start = a
        .get("activityContext")
        .and_then(|c| c.get("location"))
        .and_then(|l| l.as_str())
        .and_then(|l| {
            let s = l.split_once("<StartDateTime>")?.1.split_once("</StartDateTime>")?.0;
            chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&chrono::Utc))
        });
    Some(MeetingRef { event_id, start })
}

/// Feed messages to rows, newest first; deleted ones and ones without an
/// activity are left out.
pub fn build_activity_list(msgs: Vec<Message>) -> Vec<ActivityVm> {
    let mut rows: Vec<ActivityVm> = msgs.iter().filter_map(activity_row).collect();
    rows.sort_by_key(|a| std::cmp::Reverse(a.when_ms));
    rows
}

/// `rows` with what changed on the feed since: a row marked read or
/// updated takes its old one's place, a deleted one goes, and the `keep`
/// newest stay.
pub fn fold_activity(rows: &mut Vec<ActivityVm>, changed: &[Message], keep: usize) {
    rows.retain(|row| !changed.iter().any(|m| m.id == row.id));
    rows.extend(changed.iter().filter_map(activity_row));
    rows.sort_by_key(|a| std::cmp::Reverse(a.when_ms));
    rows.truncate(keep);
}

/// The mentions feed's rows with what changed on it since.
pub fn fold_mention_rows(rows: &mut HashMap<(String, String), MentionRow>, changed: &[Message]) {
    rows.retain(|_, row| !changed.iter().any(|m| m.id == row.id));
    rows.extend(build_mention_rows(changed));
}

fn activity_row(m: &Message) -> Option<ActivityVm> {
    let props = m.properties.as_ref()?;
    if props.get("deletetime").is_some() {
        return None;
    }
    let a = props.get("activity")?;
    // "isread" comes as the string "true"/"false" (or, on older rows, a
    // bool); a row without it has nothing to read.
    let read = match props.get("isread") {
        Some(serde_json::Value::String(s)) => s != "false",
        Some(serde_json::Value::Bool(b)) => *b,
        _ => true,
    };
    let horizon_ref = m
        .secondary_reference_id
        .as_deref()
        .and_then(|r| r.rsplit("_I_").next().filter(|tail| tail.chars().all(|c| c.is_ascii_digit())))
        .map(str::to_string)
        .unwrap_or_else(|| m.id.clone());
    // Ids come as numbers or strings depending on the activity.
    let field = |k: &str| -> Option<String> {
        match a.get(k)? {
            serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
            serde_json::Value::Number(n) => Some(n.to_string()),
            _ => None,
        }
    };
    let kind_name = field("activityType").unwrap_or_default();
    let subtype = field("activitySubtype").unwrap_or_default();
    let kind = match kind_name.as_str() {
        "mention" | "mentionInChat" => ActivityKind::Mention { subtype },
        "reaction" | "reactionInChat" => ActivityKind::Reaction { key: subtype },
        "reply" | "replyToReply" => ActivityKind::Reply,
        "msGraph" => ActivityKind::App { app: field("sourceAppDisplayName").unwrap_or_else(|| "App".into()), subtype },
        other => ActivityKind::Other(other.to_string()),
    };
    let actor_mri = field("sourceUserId").unwrap_or_default();
    let actor_id = actor_mri.strip_prefix("8:orgid:").map(str::to_string);
    let actor = field("sourceUserImDisplayName").unwrap_or_else(|| "Someone".into());
    let when = field("activityTimestamp").or_else(|| m.composetime.clone()).unwrap_or_default();
    let when_ms = chrono::DateTime::parse_from_rfc3339(&when)
        .map(|t| t.timestamp_millis())
        .unwrap_or_else(|_| m.id.parse().unwrap_or(0));
    Some(ActivityVm {
        id: m.id.clone(),
        when_ms,
        kind,
        actor,
        actor_id,
        when,
        preview: field("messagePreview").unwrap_or_default().replace("\r\n", " ").split_whitespace().collect::<Vec<_>>().join(" "),
        parent: field("parentMessageSubject").or_else(|| field("parentMessagePreview")),
        thread_id: field("sourceThreadId").unwrap_or_default(),
        message_id: field("sourceMessageId").filter(|id| id != "1"),
        reply_chain_id: field("sourceReplyChainId"),
        topic: field("sourceThreadTopic"),
        meeting: meeting_ref(a),
        read,
        horizon_ref,
    })
}

/// The row with the newest feed message id: the feed's consumption
/// horizon is set to it (its id and clump item).
pub fn newest(activity: &[ActivityVm]) -> Option<&ActivityVm> {
    activity.iter().max_by_key(|a| a.id.parse::<i64>().unwrap_or(0))
}

/// The unread rows of the feed.
pub fn unread_count(activity: &[ActivityVm]) -> usize {
    activity.iter().filter(|a| !a.read).count()
}

/// A thread we follow, as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct FollowedThread {
    /// The stream row's id, whose read mark is the thread's.
    pub feed_id: String,
    pub channel_id: String,
    pub channel_name: String,
    pub root_id: String,
    pub title: String,
    pub latest_ms: i64,
    /// The newest reply's id and time.
    pub latest_id: i64,
    pub latest_time: String,
    /// Who replied last, and the reply's text.
    pub actor: String,
    pub preview: String,
    pub unread: bool,
}

/// The followed-threads stream's messages as its rows, newest first, each
/// channel named by `title` (the sidebar's), else by the service's topic.
pub fn followed_threads(msgs: Vec<Message>, title: &dyn Fn(&str) -> Option<String>) -> Vec<FollowedThread> {
    build_activity_list(msgs)
        .into_iter()
        .filter(|a| !a.thread_id.is_empty())
        .map(|a| FollowedThread {
            channel_name: title(&a.thread_id).or_else(|| a.topic.clone()).unwrap_or_else(|| "a channel".into()),
            feed_id: a.id.clone(),
            channel_id: a.thread_id.clone(),
            root_id: a.reply_chain_id.clone().or_else(|| a.message_id.clone()).unwrap_or_default(),
            title: a.parent.as_deref().unwrap_or(&a.preview).split_whitespace().collect::<Vec<_>>().join(" "),
            latest_ms: a.when_ms,
            latest_id: a.message_id.as_deref().and_then(|m| m.parse().ok()).unwrap_or(0),
            latest_time: a.when.clone(),
            actor: a.actor.clone(),
            preview: a.preview.clone(),
            unread: !a.read,
        })
        .collect()
}

/// The followed threads with what changed on their stream since.
pub fn fold_followed(rows: &mut Vec<FollowedThread>, changed: Vec<Message>, title: &dyn Fn(&str) -> Option<String>) {
    rows.retain(|row| !changed.iter().any(|m| m.id == row.feed_id));
    rows.extend(followed_threads(changed, title));
    rows.sort_by_key(|f| std::cmp::Reverse(f.latest_ms));
}

/// What the launcher's badge counts, and the sidebar's bell dot: the
/// unread chats the sidebar shows (`unread_chats`, see
/// [`crate::sidebar::SidebarTree::unread_chats`]), the unread activity,
/// and the followed threads with unread replies.
pub fn badge_count(unread_chats: usize, activity: &[ActivityVm], followed: &[FollowedThread]) -> u64 {
    (unread_chats + unread_count(activity) + followed.iter().filter(|f| f.unread).count()) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_message(id: &str, activity: serde_json::Value) -> Message {
        Message { id: id.into(), properties: Some(serde_json::json!({ "activity": activity })), ..Message::default() }
    }

    /// Rows shaped as captured: a mention in a group chat and a reaction
    /// in a channel thread, whose ids are strings there.
    #[test]
    fn feed_messages_become_rows_newest_first() {
        let rows = build_activity_list(vec![
            feed_message(
                "1787694603999",
                serde_json::json!({
                    "activityType": "reaction", "activitySubtype": "like",
                    "activityTimestamp": "2026-08-25T22:04:06.308Z",
                    "sourceThreadId": "19:fx-builds@thread.tacv2", "sourceMessageId": "1787694603183",
                    "sourceReplyChainId": "1787668541887", "sourceUserId": "8:orgid:fx-tomas",
                    "sourceUserImDisplayName": "Oliver Sterling", "messagePreview": "It won't be ready today.",
                    "sourceThreadTopic": "Builds"
                }),
            ),
            feed_message(
                "1788274511925",
                serde_json::json!({
                    "activityType": "mentionInChat", "activitySubtype": "person",
                    "activityTimestamp": "2026-09-01T14:55:10.972Z",
                    "sourceThreadId": "19:fx-review@thread.v2", "sourceMessageId": 1788274510972i64,
                    "sourceReplyChainId": 1788274510972i64, "sourceUserId": "8:orgid:fx-lena",
                    "sourceUserImDisplayName": "Clara Whitmore",
                    "messagePreview": "How I imagine Theo Fixture feels\r\nabout August", "sourceThreadTopic": "Design Review"
                }),
            ),
        ]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].actor, "Clara Whitmore");
        assert_eq!(rows[0].kind, ActivityKind::Mention { subtype: "person".into() });
        assert_eq!(rows[0].message_id.as_deref(), Some("1788274510972"));
        assert_eq!(rows[0].preview, "How I imagine Theo Fixture feels about August");
        assert!(!rows[0].in_channel());
        assert_eq!(rows[1].kind, ActivityKind::Reaction { key: "like".into() });
        assert_eq!(rows[1].actor_id.as_deref(), Some("fx-tomas"));
        assert_eq!(rows[1].reply_chain_id.as_deref(), Some("1787668541887"));
        assert!(rows[1].in_channel());
    }

    /// The service's read mark: a string on recent rows, a bool on older
    /// ones, absent on some.
    #[test]
    fn mention_rows_are_keyed_by_their_message_and_unread_without_a_mark() {
        let row = |id: &str, isread: Option<serde_json::Value>, msg: serde_json::Value| {
            let mut props = serde_json::json!({ "activity": { "activityType": "mentions", "sourceThreadId": "19:m@thread.v2", "sourceMessageId": msg } });
            if let Some(v) = isread {
                props["isread"] = v;
            }
            Message { id: id.into(), properties: Some(props), ..Default::default() }
        };
        let rows = build_mention_rows(&[row("10", None, serde_json::json!(1791296372838u64)), row("11", Some(serde_json::json!("true")), serde_json::json!("1700000000000"))]);
        let a = &rows[&("19:m@thread.v2".to_string(), "1791296372838".to_string())];
        assert_eq!((a.id.as_str(), a.read), ("10", false));
        let b = &rows[&("19:m@thread.v2".to_string(), "1700000000000".to_string())];
        assert_eq!((b.id.as_str(), b.read), ("11", true));
    }

    #[test]
    fn read_marks_come_from_isread() {
        let row = |isread: serde_json::Value| Message {
            id: "5".into(),
            secondary_reference_id: Some("G_ef56c0de_I_3473054595905681".into()),
            properties: Some(serde_json::json!({ "isread": isread, "activity": { "activityType": "reply", "sourceThreadId": "19:x@thread.tacv2" } })),
            ..Message::default()
        };
        assert!(!build_activity_list(vec![row(serde_json::Value::from("false"))])[0].read);
        assert!(build_activity_list(vec![row(serde_json::Value::from("true"))])[0].read);
        assert!(!build_activity_list(vec![row(serde_json::Value::Bool(false))])[0].read);
        assert_eq!(build_activity_list(vec![row(serde_json::Value::from("true"))])[0].horizon_ref, "3473054595905681");
    }

    #[test]
    fn deleted_and_meeting_notices_are_handled() {
        let rows = build_activity_list(vec![
            Message { id: "1".into(), properties: Some(serde_json::json!({ "deletetime": 1788273072549i64 })), ..Message::default() },
            feed_message(
                "2",
                serde_json::json!({
                    "activityType": "msGraph", "activitySubtype": "privateMeetingCreated",
                    "sourceThreadId": "", "sourceMessageId": "1",
                    "sourceUserId": "28:app:fx", "sourceUserImDisplayName": "Clara Whitmore",
                    "messagePreview": "Fixture sync", "sourceAppDisplayName": "Calendar",
                    "customTapAction": "https://teams.microsoft.com/l/meeting/details/?eventId=AAMkFX%2BQ%3D&orderBy=1790173672422&context=%7b%22providerType%22%3a0%7d",
                    "activityContext": {
                        "location": "{\"Custom\":\"<DateTimeRange><StartDateTime>2026-09-23T16:00:00Z</StartDateTime><EndDateTime>2026-09-23T16:15:00Z</EndDateTime></DateTimeRange>\"}"
                    }
                }),
            ),
        ]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, ActivityKind::App { app: "Calendar".into(), subtype: "privateMeetingCreated".into() });
        assert_eq!(rows[0].message_id, None);
        assert_eq!(rows[0].actor_id, None);
        let m = rows[0].meeting.clone().expect("the notice names its meeting");
        assert_eq!(m.event_id, "AAMkFX+Q=");
        assert_eq!(m.start.map(|t| t.to_rfc3339()), Some("2026-09-23T16:00:00+00:00".into()));
        assert_eq!(rows[0].opens(), Opens::Meeting(Some(m)));
    }

    fn row(kind: ActivityKind, thread: &str, message: Option<&str>, chain: Option<&str>) -> ActivityVm {
        ActivityVm {
            id: "9".into(),
            when_ms: 0,
            kind,
            actor: "Clara Whitmore".into(),
            actor_id: Some("fx-lena".into()),
            when: String::new(),
            preview: String::new(),
            parent: None,
            thread_id: thread.into(),
            message_id: message.map(str::to_owned),
            reply_chain_id: chain.map(str::to_owned),
            topic: Some("Builds".into()),
            meeting: None,
            read: false,
            horizon_ref: "9".into(),
        }
    }

    #[test]
    fn a_row_is_worded_by_where_it_happened() {
        let mention = row(ActivityKind::Mention { subtype: "person".into() }, "19:fx-review@thread.v2", Some("5"), None);
        assert_eq!(mention.place(Some("Design Review")), "Design Review");
        assert_eq!(mention.place(None), "Builds");
        assert_eq!(mention.verb(false, "Design Review").0, "mentioned you in Design Review");
        // A 1:1 chat is the actor: no place named.
        assert_eq!(mention.verb(true, "Clara Whitmore").0, "mentioned you");
        let channel = row(ActivityKind::Mention { subtype: "channel".into() }, "19:fx-builds@thread.tacv2", Some("5"), Some("5"));
        assert_eq!(channel.verb(false, "Builds").0, "mentioned Builds");
        let reaction = row(ActivityKind::Reaction { key: "like".into() }, "19:fx-review@thread.v2", Some("5"), None);
        let card = reaction.card(false, "Design Review");
        assert!(card.line.starts_with("Clara Whitmore reacted to your message in Design Review "), "{}", card.line);
        assert_eq!(card.kind, CardKind::Activity);
    }

    #[test]
    fn a_reply_in_a_thread_opens_the_post_with_its_thread_and_is_seen_there() {
        let channel = "19:fx-builds@thread.tacv2";
        let reply = row(ActivityKind::Reply, channel, Some("20"), Some("10"));
        assert_eq!(reply.opens(), Opens::Message { conv: channel.into(), jump: Some("10".into()), thread: Some("10".into()) });
        assert!(reply.seen_reading(&format!("{channel};messageid=10"), 20));
        assert!(!reply.seen_reading(channel, 20), "a reply in a thread is seen in the thread");
        assert!(!reply.seen_reading(&format!("{channel};messageid=10"), 19), "not read that far");
        // A post itself: its channel, no thread.
        let post = row(ActivityKind::Mention { subtype: "person".into() }, channel, Some("10"), Some("10"));
        assert_eq!(post.opens(), Opens::Message { conv: channel.into(), jump: Some("10".into()), thread: None });
        assert!(post.seen_reading(channel, 10));
        // A chat's message.
        let chat = row(ActivityKind::Reply, "19:fx-review@thread.v2", Some("7"), Some("7"));
        assert_eq!(chat.opens(), Opens::Message { conv: "19:fx-review@thread.v2".into(), jump: Some("7".into()), thread: None });
        assert_eq!(row(ActivityKind::Reply, "", None, None).opens(), Opens::Nowhere);
    }

    #[test]
    fn followed_threads_and_the_badge_count_what_is_unread() {
        let stream = vec![
            Message {
                id: "31".into(),
                properties: Some(serde_json::json!({ "isread": "false", "activity": {
                    "activityType": "replyToReply", "sourceThreadId": "19:fx-builds@thread.tacv2", "sourceMessageId": "40",
                    "sourceReplyChainId": "30", "sourceUserImDisplayName": "Oliver Sterling", "messagePreview": "Done", "activityTimestamp": "2026-09-02T10:00:00Z"
                }})),
                ..Message::default()
            },
            Message {
                id: "32".into(),
                properties: Some(serde_json::json!({ "isread": "true", "activity": {
                    "activityType": "replyToReply", "sourceThreadId": "19:fx-ops@thread.tacv2", "sourceMessageId": "50",
                    "sourceThreadTopic": "Rota", "activityTimestamp": "2026-09-01T10:00:00Z"
                }})),
                ..Message::default()
            },
        ];
        let followed = followed_threads(stream, &|id| (id == "19:fx-builds@thread.tacv2").then(|| "Builds".to_owned()));
        assert_eq!(followed.len(), 2);
        assert_eq!((followed[0].channel_name.as_str(), followed[0].root_id.as_str(), followed[0].latest_id, followed[0].unread), ("Builds", "30", 40, true));
        assert_eq!((followed[1].channel_name.as_str(), followed[1].unread), ("Rota", false));
        let activity = vec![row(ActivityKind::Reply, "19:a@thread.v2", Some("1"), None), ActivityVm { read: true, ..row(ActivityKind::Reply, "19:a@thread.v2", Some("2"), None) }];
        assert_eq!(unread_count(&activity), 1);
        assert_eq!(badge_count(3, &activity, &followed), 5);
    }
}
