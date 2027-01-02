//! Messages suggested for a chat by something outside the app: a *draft
//! feed* (`teams_core::draft_feed`) lists them as JSON, the app shows each
//! over the box of the chat it is for, and the user puts it in the box and
//! sends it, or dismisses it. Nothing here sends anything.
//!
//! The feed, version 1 (agreed with Larkspur Studio's, 2026-12-02; any service
//! can serve one):
//!
//! ```json
//! { "version": 1, "source": "Larkspur Studio", "drafts": [ {
//!     "id": "a stable id", "conversation": "19:...@thread.v2",
//!     "text": "the message, as markdown", "title": "a short label",
//!     "reply_to": "a message id", "link": "https://...",
//!     "updated": "2026-12-02T21:28:26Z",
//!     "attachments": [ { "id": "f1", "name": "home.png",
//!       "content_type": "image/png", "size": 4641,
//!       "url": "<the feed's address>/<draft id>/files/f1" } ] } ] }
//! ```
//!
//! Beside `drafts` a feed may list `edits`: changes proposed to messages
//! already sent, which the app shows under the message for a yes or no
//! (agreed with Larkspur Studio's, 2026-12-03). An edit is never among the
//! drafts, so a build that knows none cannot send one as a new message:
//!
//! ```json
//! "edits": [ { "id": "a stable id", "conversation": "19:...@thread.v2",
//!     "message_id": "the message to change",
//!     "thread_id": "a channel reply's thread: its first post",
//!     "text": "the message's whole new text, as markdown",
//!     "reason": "why, in a line", "title": "a short label",
//!     "link": "https://...", "updated": "2026-12-03T21:00:00Z" } ]
//! ```
//!
//! `id`, `text` and a chat are needed; the rest is optional. The chat is
//! `conversation`, or a Teams link in `destination_link`
//! (`msteams:/l/chat/<id>/0`, or `/l/message/<id>/<message>` for a reply).
//! A new chat has a null conversation and target_users, or a where_link
//! like msteams:/l/chat/0/0?users=clara@larkspur.example.
//! A reply in a channel is to a post, in its thread: `reply_to` is the
//! post's id, or `conversation` the thread's (`<channel>;messageid=<post>`).
//!
//! The optional `reactions` list uses an edit's `id`, `conversation`,
//! `message_id` and optional `thread_id`. Instead of text it carries a
//! standard Teams `reaction` key and may include a `reason` and `title`.

mod new_chat;
pub use new_chat::NewChat;
mod reactions;
#[cfg(test)]
mod reaction_tests;

pub use reactions::{Reaction, SuggestedReaction};

use crate::link::TeamsLink;
use serde::Deserialize;

/// One suggested message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedDraft {
    pub id: String,
    /// Optional target account (id, tenant_id, org, or email) for multi-account feeds.
    pub account: Option<String>,
    /// Address-only requests retain their recipients across feed revisions.
    pub new_chat: Option<NewChat>,
    /// Chat or channel id, or a local row key until recipients resolve.
    pub conversation: String,
    /// The message it answers, if it is a reply.
    pub reply_to: Option<String>,
    pub text: String,
    pub title: Option<String>,
    /// Where the suggestion can be read at its source.
    pub link: Option<String>,
    /// The files it comes with, which go into the box with its words.
    pub attachments: Vec<DraftFile>,
}

/// Whether an optional feed `account` / `tenant_id` selector matches this account.
/// `None` matches every account so single-account feeds stay unchanged.
pub fn matches_account(selector: Option<&str>, account_id: &str, tenant_id: &str, org: &str, email: &str) -> bool {
    let Some(q) = selector.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    (!account_id.is_empty() && account_id.eq_ignore_ascii_case(q))
        || (!tenant_id.is_empty() && tenant_id.eq_ignore_ascii_case(q))
        || (!email.is_empty() && email.eq_ignore_ascii_case(q))
        || (!org.is_empty() && org.eq_ignore_ascii_case(q))
}

/// A file a draft comes with: its name, and where the feed gives its
/// bytes (asked for with the feed's token; `teams_core::draft_feed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFile {
    pub name: String,
    pub url: String,
    /// Its size in bytes, where the feed says.
    pub size: Option<u64>,
}

impl DraftFile {
    /// Whether the composer sets it in the message as a picture (the
    /// kinds it stages as one); anything else goes as a file.
    pub fn is_picture(&self) -> bool {
        is_picture_name(&self.name)
    }
}

/// Whether a file of this name is one the composer stages as a picture.
pub fn is_picture_name(name: &str) -> bool {
    std::path::Path::new(name).extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"))
}

impl SuggestedDraft {
    /// What a row or card says of it: its title, else its first words, on
    /// one line.
    pub fn summary(&self) -> String {
        let said = self.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(&self.text);
        said.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Whether a pane showing `selected` is somewhere this draft is
    /// written: its chat or channel, or the thread of the channel's post
    /// it answers (`<channel>;messageid=<post>`).
    pub fn is_for(&self, selected: &str) -> bool {
        match selected.split_once(THREAD_MARK) {
            None => selected == self.conversation,
            Some((channel, post)) => channel == self.conversation && self.reply_to.as_deref() == Some(post),
        }
    }
}

impl SuggestedDraft {
    /// A box's `words` with this draft's words in place of the ones it was
    /// put there with (`placed`), for a draft its feed has since changed:
    /// what else the box holds stays. `None` where the box no longer has
    /// those words as they were put (they have been edited there), so
    /// nothing written by hand is overwritten.
    pub fn swapped_into(&self, words: &str, placed: &str) -> Option<String> {
        let placed = placed.trim();
        (!placed.is_empty() && words.contains(placed)).then(|| words.replacen(placed, self.text.trim(), 1))
    }
}

/// Between a channel's id and a post's in a thread's id.
const THREAD_MARK: &str = ";messageid=";

fn matches_conversation(selected: &str, conversation: &str, thread: Option<&str>) -> bool {
    match thread {
        Some(root) => selected.split_once(THREAD_MARK) == Some((conversation, root)),
        None => selected == conversation,
    }
}

/// A change proposed to a message already sent: its whole new text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedEdit {
    pub id: String,
    /// Optional target account (id, tenant_id, org, or email) for multi-account feeds.
    pub account: Option<String>,
    /// The chat or channel the message is in.
    pub conversation: String,
    /// The message to change.
    pub message: String,
    /// A channel reply's thread (its first post), where it is one.
    pub thread: Option<String>,
    pub text: String,
    /// Why, in a line.
    pub reason: Option<String>,
    pub title: Option<String>,
}

impl SuggestedEdit {
    pub fn matches(&self, conversation: &str, message: &str) -> bool {
        self.message == message && matches_conversation(conversation, &self.conversation, self.thread.as_deref())
    }

    /// Whether a pane showing `selected` holds this edit's message: its
    /// chat or channel, or a thread of that channel.
    pub fn is_in(&self, selected: &str) -> bool {
        match selected.split_once(THREAD_MARK) {
            None => selected == self.conversation,
            Some((channel, _)) => channel == self.conversation,
        }
    }

    /// What a row says of it: its title, else its reason, else its first
    /// words, on one line.
    pub fn summary(&self) -> String {
        let said = [self.title.as_deref(), self.reason.as_deref()].into_iter().flatten().map(str::trim).find(|said| !said.is_empty()).unwrap_or(&self.text);
        said.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// The parts of `new` that `old` has not, as byte ranges of `new`: its
/// words held against `old`'s in order (a longest common run of words),
/// each stretch of new or changed words one range, the spaces between
/// two of them with them. For marking what a proposed edit would change.
pub fn added_ranges(old: &str, new: &str) -> Vec<std::ops::Range<usize>> {
    fn words(text: &str) -> Vec<(usize, &str)> {
        let mut out = Vec::new();
        let mut start = None;
        for (at, c) in text.char_indices() {
            match (c.is_whitespace(), start) {
                (false, None) => start = Some(at),
                (true, Some(from)) => {
                    out.push((from, &text[from..at]));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some(from) = start {
            out.push((from, &text[from..]));
        }
        out
    }
    let (a, b) = (words(old), words(new));
    // (Past this the table is too big to be worth it: all of it is new.)
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        return std::iter::once(0..new.len()).collect();
    }
    // lcs[i][j]: the longest common run of a[i..] and b[j..].
    let width = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * width + j] = if a[i].1 == b[j].1 { lcs[(i + 1) * width + j + 1] + 1 } else { lcs[(i + 1) * width + j].max(lcs[i * width + j + 1]) };
        }
    }
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut i, mut j, mut last_added) = (0, 0, None::<usize>);
    while j < b.len() {
        if i < a.len() && a[i].1 == b[j].1 {
            (i, j) = (i + 1, j + 1);
        } else if i < a.len() && lcs[(i + 1) * width + j] >= lcs[i * width + j + 1] {
            i += 1;
        } else {
            let (from, word) = b[j];
            match (out.last_mut(), last_added) {
                // (The word before it was added too: one range, space and all.)
                (Some(range), Some(before)) if before + 1 == j => range.end = from + word.len(),
                _ => out.push(from..from + word.len()),
            }
            last_added = Some(j);
            j += 1;
        }
    }
    out
}

/// A feed as read: who it is from, its drafts, edits and reactions,
/// and how many of its entries were left out for lacking an id, words or
/// a chat (or, of an edit, its message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub source: String,
    pub drafts: Vec<SuggestedDraft>,
    pub edits: Vec<SuggestedEdit>,
    pub reactions: Vec<SuggestedReaction>,
    pub left_out: usize,
    /// The drafts that are there but could not be read (`left_out` too):
    /// not withdrawn, so one already in a box stays as it is.
    pub unreadable: Vec<String>,
}

/// Why a feed's answer could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedError {
    /// Not the JSON a feed is: what the parser said.
    Malformed(String),
    /// A version this app does not read.
    Version(u64),
}

impl std::fmt::Display for FeedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FeedError::Malformed(why) => write!(f, "its answer is not a draft feed ({why})"),
            FeedError::Version(version) => write!(f, "it speaks version {version} of the draft feed, and this app reads version {}", Feed::VERSION),
        }
    }
}

#[derive(Deserialize)]
struct RawFeed {
    #[serde(default)]
    version: Option<u64>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    drafts: Vec<serde_json::Value>,
    #[serde(default)]
    edits: Vec<serde_json::Value>,
    #[serde(default)]
    reactions: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawEdit {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    tenant_id: Option<String>,
    #[serde(default)]
    conversation: Option<String>,
    #[serde(default)]
    message_id: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Deserialize)]
struct RawDraft {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    tenant_id: Option<String>,
    #[serde(default)]
    conversation: Option<String>,
    #[serde(default)]
    destination_link: Option<String>,
    where_link: Option<String>,
    new_chat: Option<bool>,
    target_users: Option<serde_json::Value>,
    chat_topic: Option<String>,
    #[serde(default)]
    reply_to: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    attachments: Vec<RawFile>,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

impl Feed {
    pub const VERSION: u64 = 1;

    /// A feed's answer as its drafts. An entry without an id, words or a
    /// chat is left out and counted, so one bad entry does not hide the
    /// rest; so is one with a file that has no name or address, which
    /// could only be sent without it.
    pub fn parse(json: &str) -> Result<Feed, FeedError> {
        let raw: RawFeed = serde_json::from_str(json).map_err(|e| FeedError::Malformed(e.to_string()))?;
        match raw.version {
            Some(Self::VERSION) => {}
            Some(other) => return Err(FeedError::Version(other)),
            None => return Err(FeedError::Malformed("it names no version".into())),
        }
        let listed = raw.drafts.len() + raw.edits.len() + raw.reactions.len();
        let filled = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let mut unreadable = Vec::new();
        let drafts: Vec<SuggestedDraft> = raw
            .drafts
            .into_iter()
            .filter_map(|draft| {
                let id = draft.get("id").and_then(|id| id.as_str()).map(str::to_owned);
                let draft: RawDraft = serde_json::from_value(draft).inspect_err(|_| unreadable.extend(id)).ok()?;
                // where_link is also present for existing chats. In those
                // entries an absent reply_to deliberately means a new post.
                let explicit = draft.conversation.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != "0");
                let link = match (draft.new_chat, explicit) {
                    (Some(true), _) => None,
                    (_, Some(_)) => draft.destination_link.as_ref(),
                    (_, None) => draft.destination_link.as_ref().or(draft.where_link.as_ref()),
                };
                let linked = link.and_then(|link| match TeamsLink::parse(link) {
                    Some(TeamsLink::Conversation { id, message }) => Some((id, message)),
                    _ => None,
                });
                if explicit.is_some_and(|id| id.starts_with("new-chat:") || id.starts_with("draft:")) {
                    return None;
                }
                let (conversation, reply_to, new_chat) = match (explicit, linked) {
                    (Some(id), linked) => (id.to_owned(), filled(draft.reply_to).or(linked.and_then(|(_, message)| message)), None),
                    (None, Some((id, message))) => (id, filled(draft.reply_to).or(message), None),
                    (None, None) => (format!("new-chat:{}", draft.id.as_ref()?.trim()), None, Some(NewChat::parse(&draft)?)),
                };
                let id = filled(draft.id)?;
                let text = draft.text.filter(|t| !t.trim().is_empty())?;
                // A channel's thread named whole is its channel and the
                // post it is under, which is what is answered there.
                let (conversation, reply_to) = match conversation.split_once(THREAD_MARK).filter(|_| new_chat.is_none()) {
                    Some((channel, post)) => (channel.to_string(), Some(post.to_string())),
                    None => (conversation, reply_to),
                };
                // Only a web link is opened from the app.
                let link = filled(draft.link).filter(|link| link.starts_with("https://"));
                let attachments = draft.attachments.into_iter().map(|file| Some(DraftFile { name: filled(file.name)?, url: filled(file.url)?, size: file.size })).collect::<Option<Vec<_>>>()?;
                let account = filled(draft.account).or_else(|| filled(draft.tenant_id));
                Some(SuggestedDraft { id, account, conversation, new_chat, reply_to, text, title: filled(draft.title), link, attachments })
            })
            .collect();
        let edits: Vec<SuggestedEdit> = raw
            .edits
            .into_iter()
            .filter_map(|edit| {
                let edit: RawEdit = serde_json::from_value(edit).ok()?;
                Some(SuggestedEdit {
                    id: filled(edit.id)?,
                    account: filled(edit.account).or_else(|| filled(edit.tenant_id)),
                    conversation: filled(edit.conversation)?,
                    message: filled(edit.message_id)?,
                    thread: filled(edit.thread_id),
                    text: edit.text.filter(|t| !t.trim().is_empty())?,
                    reason: filled(edit.reason),
                    title: filled(edit.title),
                })
            })
            .collect();
        let mut reactions = Vec::new();
        if !raw.reactions.is_empty() {
            // Reports address an item by id alone, across all three lists.
            let mut ids: std::collections::HashSet<_> = drafts.iter().map(|d| d.id.clone()).chain(edits.iter().map(|e| e.id.clone())).collect();
            reactions.extend(raw.reactions.into_iter().filter_map(SuggestedReaction::parse).filter(|r| ids.insert(r.id.clone())));
        }
        let left_out = listed - drafts.len() - edits.len() - reactions.len();
        Ok(Feed { source: filled(raw.source).unwrap_or_else(|| "A draft feed".into()), left_out, unreadable, drafts, edits, reactions })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feed_reads_as_its_drafts() {
        let feed = Feed::parse(
            r#"{"version":1,"source":"Larkspur Studio","drafts":[
                {"id":"n1","conversation":"19:abc@thread.v2","text":"Here's the list.\n\n- one","title":"ProdCal list","reply_to":"1796","link":"https://studio.larkspur.example/n/n1","updated":"2026-12-02T21:28:26Z"},
                {"id":"n2","destination_link":"msteams:/l/message/19:def@thread.v2/1797","text":"Thanks!"},
                {"id":"n3","destination_link":"msteams:/l/chat/19:ghi@unq.gbl.spaces/0","text":"Hello","link":"javascript:alert(1)"}
            ]}"#,
        )
        .unwrap();
        assert_eq!((feed.source.as_str(), feed.left_out, feed.drafts.len()), ("Larkspur Studio", 0, 3));
        assert_eq!(
            feed.drafts[0],
            SuggestedDraft { account: None, new_chat: None, id: "n1".into(), conversation: "19:abc@thread.v2".into(), reply_to: Some("1796".into()), text: "Here's the list.\n\n- one".into(), title: Some("ProdCal list".into()), link: Some("https://studio.larkspur.example/n/n1".into()), attachments: vec![] }
        );
        // A Teams link names the chat, and the message answered.
        assert_eq!((feed.drafts[1].conversation.as_str(), feed.drafts[1].reply_to.as_deref()), ("19:def@thread.v2", Some("1797")));
        assert_eq!((feed.drafts[2].conversation.as_str(), feed.drafts[2].reply_to.as_deref(), feed.drafts[2].link.as_deref()), ("19:ghi@unq.gbl.spaces", None, None));
        assert_eq!((feed.drafts[0].summary(), feed.drafts[1].summary()), ("ProdCal list".to_string(), "Thanks!".to_string()));
    }

    #[test]
    fn a_feed_lists_edits_apart_from_its_drafts() {
        let feed = Feed::parse(
            r#"{"version":1,"drafts":[{"id":"d1","conversation":"19:abc@thread.v2","text":"A draft."}],"edits":[
                {"id":"e1","conversation":"19:abc@thread.v2","message_id":"1796","text":"The new words.","reason":" 6143 was pulled ","title":"Launch chat"},
                {"id":"e2","conversation":"19:chan@thread.tacv2","message_id":"1800","thread_id":"1797","text":"In the thread."},
                {"id":"e3","conversation":"19:abc@thread.v2","text":"No message named."},
                {"id":"e4","conversation":"19:abc@thread.v2","message_id":"1","text":"  "}
            ]}"#,
        )
        .unwrap();
        assert_eq!((feed.drafts.len(), feed.edits.len(), feed.left_out), (1, 2, 2));
        let first = &feed.edits[0];
        assert_eq!((first.message.as_str(), first.thread.as_deref(), first.reason.as_deref(), first.summary()), ("1796", None, Some("6143 was pulled"), "Launch chat".to_string()));
        assert!(first.is_in("19:abc@thread.v2") && !first.is_in("19:abcd@thread.v2"));
        let reply = &feed.edits[1];
        assert_eq!((reply.thread.as_deref(), reply.summary()), (Some("1797"), "In the thread.".to_string()));
        assert!(reply.is_in("19:chan@thread.tacv2") && reply.is_in("19:chan@thread.tacv2;messageid=1797"));
        // A feed that lists none has none.
        assert!(Feed::parse(r#"{"version":1,"drafts":[]}"#).unwrap().edits.is_empty());
    }

    #[test]
    fn an_edits_new_words_are_found() {
        let marked = |old: &str, new: &str| added_ranges(old, new).into_iter().map(|range| new[range].to_string()).collect::<Vec<_>>();
        assert_eq!(
            marked("Deployment complete! 6032, 6121 and 6143 are live, so Brea is good to go.", "Deployment complete! 6032 and 6121 are live. 6143 is held, so Brea is good to go."),
            // ("and" is in both, so it is not marked; "6032," lost its comma.)
            ["6032", "6121", "live. 6143 is held,"]
        );
        assert_eq!(marked("on the test link now.", "on the preview link now."), ["preview"]);
        assert_eq!(marked("same words", "same words"), Vec::<String>::new());
        assert_eq!(marked("", "all new\nwords"), ["all new\nwords"]);
        assert_eq!(marked("gone entirely", ""), Vec::<String>::new());
        // Words taken out leave nothing to mark; what is left is as it was.
        assert_eq!(marked("one two three", "one three"), Vec::<String>::new());
        // Ranges are of the new text's bytes, whatever its characters.
        assert_eq!(marked("café ouvert", "café très ouvert"), ["très"]);
    }

    #[test]
    fn a_changed_draft_takes_the_place_of_its_old_words_unless_they_were_edited() {
        let draft = SuggestedDraft { account: None, new_chat: None, id: "d".into(), conversation: "19:c@thread.v2".into(), reply_to: None, text: " Deployment complete - 6032 is live.\n".into(), title: None, link: None, attachments: vec![] };
        let placed = "Deployment complete! 6032 is live.";
        assert_eq!(draft.swapped_into(placed, placed).as_deref(), Some("Deployment complete - 6032 is live."));
        // What else the box holds stays where it is.
        assert_eq!(draft.swapped_into(&format!("Hi all.\n\n{placed}\n[image 1]"), placed).as_deref(), Some("Hi all.\n\nDeployment complete - 6032 is live.\n[image 1]"));
        // Edited by hand, or gone: left alone.
        assert_eq!(draft.swapped_into("Deployment complete! 6032 and 6121 are live.", placed), None);
        assert_eq!(draft.swapped_into("", placed), None);
        assert_eq!(draft.swapped_into("anything", "  "), None);
    }

    #[test]
    fn a_draft_comes_with_its_files() {
        let feed = Feed::parse(
            r#"{"version":1,"drafts":[
                {"id":"f1","conversation":"19:abc@thread.v2","text":"Logos attached.","attachments":[
                    {"id":"nyf_1","name":"home.PNG","content_type":"image/png","size":4641,"url":"https://feed.example/feed/f1/files/nyf_1"},
                    {"id":"nyf_2","name":"terms.pdf","url":"https://feed.example/feed/f1/files/nyf_2"}]},
                {"id":"f2","conversation":"19:abc@thread.v2","text":"None.","attachments":[]},
                {"id":"f3","conversation":"19:abc@thread.v2","text":"A file with no address.","attachments":[{"name":"lost.pdf"}]}
            ]}"#,
        )
        .unwrap();
        assert_eq!((feed.drafts.len(), feed.left_out), (2, 1));
        let files = &feed.drafts[0].attachments;
        assert_eq!(files.iter().map(|f| (f.name.as_str(), f.size, f.is_picture())).collect::<Vec<_>>(), [("home.PNG", Some(4641), true), ("terms.pdf", None, false)]);
        assert_eq!(files[0].url, "https://feed.example/feed/f1/files/nyf_1");
        assert!(feed.drafts[1].attachments.is_empty());
    }

    #[test]
    fn a_channel_thread_is_its_channel_and_the_post_answered() {
        let feed = Feed::parse(
            r#"{"version":1,"drafts":[
                {"id":"t1","conversation":"19:abc@thread.tacv2;messageid=1796","text":"In the thread."},
                {"id":"t2","conversation":"19:abc@thread.tacv2;messageid=1796","reply_to":"1799","text":"To a reply of it."},
                {"id":"t3","conversation":"19:abc@thread.tacv2","reply_to":"1796","text":"The same thread, said the other way."}
            ]}"#,
        )
        .unwrap();
        assert_eq!(feed.drafts.iter().map(|d| (d.conversation.as_str(), d.reply_to.as_deref())).collect::<Vec<_>>(), [("19:abc@thread.tacv2", Some("1796")); 3]);
        assert!(feed.drafts[0].is_for("19:abc@thread.tacv2") && feed.drafts[0].is_for("19:abc@thread.tacv2;messageid=1796"));
        assert!(!feed.drafts[0].is_for("19:abc@thread.tacv2;messageid=1797") && !feed.drafts[0].is_for("19:abcd@thread.tacv2"));
    }

    #[test]
    fn an_entry_that_cannot_be_used_is_left_out_and_counted() {
        let feed = Feed::parse(
            r#"{"version":1,"drafts":[
                {"id":"a","text":"no chat"},
                {"conversation":"19:abc@thread.v2","text":"no id"},
                {"id":"c","conversation":"19:abc@thread.v2","text":"  "},
                {"id":"d","destination_link":"https://example.com/x","text":"not a Teams link"},
                {"id":"e","conversation":"19:abc@thread.v2","text":"fine"}
            ]}"#,
        )
        .unwrap();
        assert_eq!((feed.source.as_str(), feed.left_out), ("A draft feed", 4));
        assert_eq!(feed.drafts.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["e"]);
        assert_eq!(Feed::parse(r#"{"version":1}"#).unwrap().drafts, []);
    }

    #[test]
    fn an_answer_that_is_no_feed_says_why() {
        assert_eq!(Feed::parse(r#"{"version":2,"drafts":[]}"#), Err(FeedError::Version(2)));
        assert!(FeedError::Version(2).to_string().contains("version 2"));
        assert!(matches!(Feed::parse("<html>Sign in</html>"), Err(FeedError::Malformed(_))));
        assert!(matches!(Feed::parse(r#"{"drafts":[]}"#), Err(FeedError::Malformed(why)) if why.contains("no version")));
    }

    #[test]
    fn an_entry_of_the_wrong_shape_hides_only_itself() {
        let feed = Feed::parse(
            r#"{"version":1,"source":"x","drafts":[{"id":"a","conversation":"19:a@thread.v2","text":"hi"},{"id":"b","conversation":"19:b@thread.v2","text":"hi","attachments":null},7],
                "edits":[{"id":"e","conversation":"19:a@thread.v2","message_id":12,"text":"x"}]}"#,
        )
        .unwrap();
        assert_eq!((feed.drafts.len(), feed.drafts[0].id.as_str(), feed.edits.len(), feed.left_out), (1, "a", 0, 3));
        assert_eq!(feed.unreadable, ["b"], "there, though not to be read");
    }

    #[test]
    fn account_and_tenant_selectors_filter_multi_account_feeds() {
        let feed = Feed::parse(
            r#"{"version":1,"drafts":[
                {"id":"d1","account":"Alder Works","conversation":"19:a@thread.v2","text":"Hi Alder"},
                {"id":"d2","tenant_id":"tid-larkspur","conversation":"19:b@thread.v2","text":"Hi Larkspur"},
                {"id":"d3","conversation":"19:c@thread.v2","text":"Untagged"}
            ],"edits":[
                {"id":"e1","account":"theo@alderworks.example","conversation":"19:a@thread.v2","message_id":"100","text":"Updated"}
            ],"reactions":[
                {"id":"r1","tenant_id":"tid-alder","conversation":"19:a@thread.v2","message_id":"100","reaction":"like"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(feed.drafts[0].account.as_deref(), Some("Alder Works"));
        assert_eq!(feed.drafts[1].account.as_deref(), Some("tid-larkspur"));
        assert_eq!(feed.drafts[2].account, None);
        assert_eq!(feed.edits[0].account.as_deref(), Some("theo@alderworks.example"));
        assert_eq!(feed.reactions[0].account.as_deref(), Some("tid-alder"));
        assert!(matches_account(feed.drafts[0].account.as_deref(), "alder", "tid-alder", "Alder Works", "theo@alderworks.example"));
        assert!(!matches_account(feed.drafts[0].account.as_deref(), "larkspur", "tid-larkspur", "Larkspur", "theo@larkspur.example"));
        assert!(matches_account(feed.drafts[2].account.as_deref(), "larkspur", "tid-larkspur", "Larkspur", "theo@larkspur.example"));
    }
}
