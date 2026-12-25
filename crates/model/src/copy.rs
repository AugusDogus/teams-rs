//! What copying a transcript puts on the clipboard: a message's heading
//! (name and time), the quoted lines a forward or a reply adds, the
//! placeholders its pictures copy as, and the whole message as "Copy
//! message" puts it; and how a selection's pieces are joined, each message
//! headed once. The GPUI app's copy builders (`messages.rs`) and the
//! heading rules of its selection patch, apart from any UI framework.

use std::collections::HashMap;

use crate::api::models::ForwardContext;
use crate::html::split_pictures;
use crate::types::MessageVm;
use crate::util::{html_to_text, RecordingCard, ReplyContext};

/// A message's name-and-time line, as its heading and as a drag from its
/// name copies it.
pub fn header_line(name: &str, time: &str) -> String {
    format!("{name} · {time}")
}

/// A message's heading in a copy: who sent it (us by `my_name`) and when.
pub fn message_heading(msg: &MessageVm, my_name: &str) -> String {
    let name = if msg.from_me { my_name } else { msg.sender.as_str() };
    header_line(name, &msg.display_time())
}

/// The key every piece of a message shares in a copy, so its heading goes
/// out once ahead of them: its id (an arrival time), else a hash of it.
pub fn heading_key(msg: &MessageVm) -> u64 {
    msg.id.parse().unwrap_or_else(|_| {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        msg.id.hash(&mut h);
        h.finish()
    })
}

/// The quoted line naming where a forward came from: its sender by
/// `names` (object id to display name), and when it was first sent.
pub fn forwarded_copy_line(fwd: &ForwardContext, names: &HashMap<String, String>) -> String {
    let who = names.get(&fwd.sender_id).cloned().unwrap_or_else(|| "someone".into());
    let when = fwd.time.as_deref().map(teams_core::clock::short_time).unwrap_or_default();
    let when = if when.is_empty() { String::new() } else { format!(" · {when}") };
    format!("> ↪ Forwarded from **{who}**{when}")
}

/// The quoted line of the message a reply answers.
pub fn reply_copy_line(reply: &ReplyContext) -> String {
    let preview: String = reply.preview.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect();
    format!("> ↩ Replying to **{}**: {preview}", reply.author)
}

/// A recording card's line in a copy.
pub fn recording_copy_line(card: &RecordingCard) -> String {
    let duration = card.duration.as_deref().map(|d| format!(" ({d})")).unwrap_or_default();
    format!("[Meeting recording: {}]({}){duration}", card.title, card.href)
}

/// What a message's `n`th picture (of `count`) copies as: `[Image]`, or
/// `[Image 1]`, `[Image 2]` when the message has several.
pub fn image_placeholder(n: usize, count: usize) -> String {
    if count > 1 {
        format!("[Image {}]", n + 1)
    } else {
        "[Image]".to_string()
    }
}

/// What a message contributes to a copy spanning messages beyond its body,
/// ahead of its first piece: the forwarded-from line.
pub fn message_copy_context(msg: &MessageVm, names: &HashMap<String, String>) -> String {
    match &msg.forwarded {
        Some(fwd) => format!("{}\n", forwarded_copy_line(fwd, names)),
        None => String::new(),
    }
}

/// The whole message as "Copy message" puts it on the clipboard: its
/// heading, the forwarded-from line, the quoted reply, then the text with
/// each picture's placeholder where the text has it (any it has no place
/// for after it), or a recording's line.
pub fn message_copy_text(msg: &MessageVm, my_name: &str, names: &HashMap<String, String>) -> String {
    let mut out = message_heading(msg, my_name);
    out.push('\n');
    if let Some(fwd) = &msg.forwarded {
        out.push_str(&forwarded_copy_line(fwd, names));
        out.push('\n');
    }
    if let Some(r) = &msg.reply {
        out.push_str(&reply_copy_line(r));
        out.push('\n');
    }
    if let Some(card) = &msg.recording {
        out.push_str(&recording_copy_line(card));
        return out;
    }
    let pieces = split_pictures(&msg.html);
    let mut text = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        if i > 0 && i - 1 < msg.images.len() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&image_placeholder(i - 1, msg.images.len()));
            text.push('\n');
        }
        text.push_str(html_to_text(piece).trim());
    }
    for n in pieces.len().saturating_sub(1)..msg.images.len() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&image_placeholder(n, msg.images.len()));
    }
    out.push_str(text.trim());
    out
}

/// The heading of the message (or other piece of content) a [`CopyPiece`]
/// belongs to: every piece of one message carries the same key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyHeading {
    pub key: u64,
    pub text: String,
}

/// One participant of a selection, in document order: a stretch of a
/// message's text, its quoted reply, a picture standing in for its text,
/// its header row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyPiece {
    /// What it copies on its own: the part of it selected.
    pub text: String,
    /// What it copies whole within a wider selection (a structured form of
    /// itself, as markdown), when it has one.
    pub spanning: Option<String>,
    /// The selection covers all of it.
    pub whole: bool,
    pub heading: Option<CopyHeading>,
    /// It is its message's header row on screen: a selection reaching it
    /// copies the heading, whatever else it covers.
    pub heading_row: bool,
}

/// The pieces a selection reaches, joined as the GPUI app copies them: in
/// a selection of more than one piece, a piece it covers whole copies its
/// spanning text, the pieces at its ends what is selected of them; each
/// message's heading goes once ahead of its text when the selection covers
/// it whole, reaches its header row, or spans more than one message; a
/// blank line goes between messages.
pub fn assemble(pieces: &[CopyPiece]) -> String {
    let spanning = pieces.len() > 1;
    let resolved: Vec<(&CopyPiece, &str)> = pieces
        .iter()
        .map(|p| {
            let text = match &p.spanning {
                Some(whole) if spanning && p.whole => whole.as_str(),
                _ => p.text.as_str(),
            };
            (p, text)
        })
        .collect();
    let participating = |p: &CopyPiece, text: &str| p.heading_row || !text.trim().is_empty();
    // The messages covered, with whether each is covered whole and whether
    // its header row is reached.
    let mut messages: Vec<(u64, bool, bool)> = Vec::new();
    for (p, text) in &resolved {
        let Some(heading) = &p.heading else { continue };
        if !participating(p, text) {
            continue;
        }
        match messages.iter_mut().find(|(key, _, _)| *key == heading.key) {
            Some((_, whole, row)) => {
                *whole &= p.whole;
                *row |= p.heading_row;
            }
            None => messages.push((heading.key, p.whole, p.heading_row)),
        }
    }
    let several = messages.len() > 1;
    let mut out: Vec<String> = Vec::new();
    let mut headed: Vec<u64> = Vec::new();
    let mut current: Option<Option<u64>> = None;
    for (p, text) in resolved {
        if !participating(p, text) {
            continue;
        }
        let key = p.heading.as_ref().map(|h| h.key);
        if current.is_some_and(|c| c != key) && !out.is_empty() {
            out.push(String::new());
        }
        current = Some(key);
        if let Some(heading) = &p.heading {
            let wanted = messages.iter().any(|(k, whole, row)| *k == heading.key && (several || *whole || *row));
            if wanted && !headed.contains(&heading.key) {
                headed.push(heading.key);
                out.push(heading.text.clone());
            }
        }
        if !text.trim().is_empty() {
            out.push(text.trim_end().to_string());
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, sender: &str, html: &str) -> MessageVm {
        MessageVm {
            id: id.into(),
            sender: sender.into(),
            sender_id: None,
            sender_mri: None,
            html: html.into(),
            time: "Oct 28, 9:00 AM".into(),
            from_me: false,
            reactions: Vec::new(),
            reaction_users: HashMap::new(),
            images: Vec::new(),
            forwarded: None,
            recording: None,
            iso: String::new(),
            thread_root: None,
            only_emoji: Vec::new(),
            mentions: Vec::new(),
            kept_properties: Default::default(),
            forced_colors: Vec::new(),
            sent_after: 0,
            reply: None,
            call_event: None,
            member_event: None,
            subject: None,
            files: Vec::new(),
            links: Vec::new(),
            links_raw: None,
            pending: false,
        }
    }

    fn piece(text: &str, whole: bool, key: u64, row: bool) -> CopyPiece {
        CopyPiece {
            text: text.into(),
            spanning: (whole && !row).then(|| format!("**{text}**")),
            whole,
            heading: Some(CopyHeading { key, text: format!("Person {key} · 9:00 AM") }),
            heading_row: row,
        }
    }

    #[test]
    fn a_selection_inside_one_message_copies_just_what_is_selected() {
        assert_eq!(assemble(&[piece("half a line", false, 1, false)]), "half a line");
    }

    #[test]
    fn a_selection_across_messages_heads_each_once_with_a_blank_line_between() {
        let pieces = [
            piece("end of the first", false, 1, false),
            piece("", true, 2, true),
            piece("the second whole", true, 2, false),
            piece("start of the third", false, 3, false),
        ];
        assert_eq!(
            assemble(&pieces),
            "Person 1 · 9:00 AM\nend of the first\n\nPerson 2 · 9:00 AM\n**the second whole**\n\nPerson 3 · 9:00 AM\nstart of the third"
        );
    }

    #[test]
    fn reaching_the_header_row_heads_a_single_message() {
        let pieces = [piece("", true, 7, true), piece("all of it", true, 7, false)];
        assert_eq!(assemble(&pieces), "Person 7 · 9:00 AM\n**all of it**");
    }

    #[test]
    fn copy_message_puts_the_forward_the_reply_and_each_picture_in_place() {
        let mut m = message("1", "Clara Fixture", "<p>see</p><!--picture--><p>and after</p>");
        m.images = vec![
            crate::MsgImage { id: "a".into(), w: None, h: None, url: None },
            crate::MsgImage { id: "b".into(), w: None, h: None, url: None },
        ];
        m.forwarded = Some(ForwardContext { sender_id: "fx-ana".into(), time: None, thread_id: None, message_id: None });
        m.reply = Some(ReplyContext { author: "Lila Fixture".into(), author_id: None, preview: "the   quoted\nline".into(), quote: String::new() });
        let names = HashMap::from([("fx-ana".to_string(), "Lila Fixture".to_string())]);
        assert_eq!(
            message_copy_text(&m, "Me", &names),
            "Clara Fixture · Oct 28, 9:00 AM\n> ↪ Forwarded from **Lila Fixture**\n> ↩ Replying to **Lila Fixture**: the quoted line\nsee\n[Image 1]\nand after\n[Image 2]"
        );
    }

    #[test]
    fn our_own_message_is_headed_with_our_name() {
        let mut m = message("1", "Theo Fixture", "<p>hi</p>");
        m.from_me = true;
        assert_eq!(message_heading(&m, "Theo F."), "Theo F. · Oct 28, 9:00 AM");
    }
}
