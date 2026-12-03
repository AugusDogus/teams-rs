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
//! `id`, `text` and a chat are needed; the rest is optional. The chat is
//! `conversation`, or a Teams link in `destination_link`
//! (`msteams:/l/chat/<id>/0`, or `/l/message/<id>/<message>` for a reply).
//! A reply in a channel is to a post, in its thread: `reply_to` is the
//! post's id, or `conversation` the thread's (`<channel>;messageid=<post>`).

use crate::link::TeamsLink;
use serde::Deserialize;

/// One suggested message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedDraft {
    pub id: String,
    /// The chat or channel it is for.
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
    /// The box this draft's words are already in, going by the words each
    /// box was left holding (`left`: a chat's or a thread's id to its
    /// unsent text): its chat's, or the thread's of the post it answers.
    /// For a draft put in a box before the app last closed, which is
    /// otherwise suggested a second time over its own words.
    pub fn box_holding<'a>(&self, left: &'a std::collections::HashMap<String, String>) -> Option<&'a str> {
        let words = self.text.trim();
        let thread = self.reply_to.as_ref().map(|post| format!("{}{THREAD_MARK}{post}", self.conversation));
        [Some(self.conversation.clone()), thread].into_iter().flatten().find_map(|id| left.get_key_value(&id).filter(|(_, text)| !words.is_empty() && text.contains(words)).map(|(id, _)| id.as_str()))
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

/// A feed as read: who it is from, its usable drafts, and how many of its
/// entries were left out for lacking an id, words or a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub source: String,
    pub drafts: Vec<SuggestedDraft>,
    pub left_out: usize,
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
    drafts: Vec<RawDraft>,
}

#[derive(Deserialize)]
struct RawDraft {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    conversation: Option<String>,
    #[serde(default)]
    destination_link: Option<String>,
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
        let listed = raw.drafts.len();
        let filled = |s: Option<String>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let drafts: Vec<SuggestedDraft> = raw
            .drafts
            .into_iter()
            .filter_map(|draft| {
                let id = filled(draft.id)?;
                let text = draft.text.filter(|t| !t.trim().is_empty())?;
                // The chat, and the message answered: said outright, or in a Teams link.
                let linked = filled(draft.destination_link).and_then(|link| match TeamsLink::parse(&link) {
                    Some(TeamsLink::Conversation { id, message }) => Some((id, message)),
                    _ => None,
                });
                let (conversation, reply_to) = match (filled(draft.conversation), linked) {
                    (Some(conversation), linked) => (conversation, filled(draft.reply_to).or(linked.and_then(|(_, message)| message))),
                    (None, Some((conversation, message))) => (conversation, filled(draft.reply_to).or(message)),
                    (None, None) => return None,
                };
                // A channel's thread named whole is its channel and the
                // post it is under, which is what is answered there.
                let (conversation, reply_to) = match conversation.split_once(THREAD_MARK) {
                    Some((channel, post)) => (channel.to_string(), Some(post.to_string())),
                    None => (conversation, reply_to),
                };
                // Only a web link is opened from the app.
                let link = filled(draft.link).filter(|link| link.starts_with("https://"));
                let attachments = draft.attachments.into_iter().map(|file| Some(DraftFile { name: filled(file.name)?, url: filled(file.url)?, size: file.size })).collect::<Option<Vec<_>>>()?;
                Some(SuggestedDraft { id, conversation, reply_to, text, title: filled(draft.title), link, attachments })
            })
            .collect();
        Ok(Feed { source: filled(raw.source).unwrap_or_else(|| "A draft feed".into()), left_out: listed - drafts.len(), drafts })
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
            SuggestedDraft { id: "n1".into(), conversation: "19:abc@thread.v2".into(), reply_to: Some("1796".into()), text: "Here's the list.\n\n- one".into(), title: Some("ProdCal list".into()), link: Some("https://studio.larkspur.example/n/n1".into()), attachments: vec![] }
        );
        // A Teams link names the chat, and the message answered.
        assert_eq!((feed.drafts[1].conversation.as_str(), feed.drafts[1].reply_to.as_deref()), ("19:def@thread.v2", Some("1797")));
        assert_eq!((feed.drafts[2].conversation.as_str(), feed.drafts[2].reply_to.as_deref(), feed.drafts[2].link.as_deref()), ("19:ghi@unq.gbl.spaces", None, None));
        assert_eq!((feed.drafts[0].summary(), feed.drafts[1].summary()), ("ProdCal list".to_string(), "Thanks!".to_string()));
    }

    #[test]
    fn a_draft_left_in_a_box_is_found_there() {
        let draft = |conversation: &str, reply_to: Option<&str>, text: &str| SuggestedDraft {
            id: "d".into(),
            conversation: conversation.into(),
            reply_to: reply_to.map(str::to_string),
            text: text.into(),
            title: None,
            link: None,
            attachments: vec![],
        };
        let left: std::collections::HashMap<String, String> = [
            ("19:chat@thread.v2", "Earlier words.\n\nThe test link has been updated."),
            ("19:chan@thread.tacv2;messageid=42", "In the thread: done."),
            ("19:other@thread.v2", ""),
        ]
        .into_iter()
        .map(|(id, text)| (id.to_string(), text.to_string()))
        .collect();
        assert_eq!(draft("19:chat@thread.v2", None, " The test link has been updated.\n").box_holding(&left), Some("19:chat@thread.v2"));
        assert_eq!(draft("19:chan@thread.tacv2", Some("42"), "In the thread: done.").box_holding(&left), Some("19:chan@thread.tacv2;messageid=42"));
        // Other words, another chat, or a box with nothing in it.
        assert_eq!(draft("19:chat@thread.v2", None, "Something else.").box_holding(&left), None);
        assert_eq!(draft("19:nobody@thread.v2", None, "The test link has been updated.").box_holding(&left), None);
        assert_eq!(draft("19:other@thread.v2", None, "  ").box_holding(&left), None);
    }

    #[test]
    fn a_changed_draft_takes_the_place_of_its_old_words_unless_they_were_edited() {
        let draft = SuggestedDraft { id: "d".into(), conversation: "19:c@thread.v2".into(), reply_to: None, text: " Deployment complete - 6032 is live.\n".into(), title: None, link: None, attachments: vec![] };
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
}
