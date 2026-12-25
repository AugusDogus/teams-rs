//! What copying a selection in a transcript puts on the clipboard, in the
//! GPUI app's format (`teams_model::copy`): each message reached headed
//! once by its name and time, a blank line between messages, a message
//! covered whole copied as markdown (its forwarded-from line first, its
//! quoted reply as a quote line, its pictures as placeholders), the
//! messages at the selection's ends as much of them as is selected. The
//! selection's texts are told apart by their keys (`hdr…`, `q`, `b<n>.<k>`,
//! `i<k>`, `e`, `r`) and the row they are in (`m-<id>`); rows outside the
//! virtual window are built for the copy by rune.

use std::collections::HashMap;

use rune::TextSelection;
use teams_core::util::html_to_markdown;
use teams_model::MessageVm;
use teams_model::copy::{
    CopyHeading, CopyPiece, assemble, heading_key, image_placeholder, message_copy_context, message_heading, recording_copy_line, reply_copy_line,
};

use super::body;

/// What a copy reads of a conversation: its messages as they were when
/// the transcript was last drawn, who we are, and the names forwards are
/// told by.
pub struct CopyBook {
    messages: Vec<MessageVm>,
    index: HashMap<String, usize>,
    my_name: String,
    names: HashMap<String, String>,
}

impl CopyBook {
    pub fn new(messages: &[MessageVm], my_name: &str, names: &HashMap<String, String>) -> CopyBook {
        CopyBook::from_owned(messages.to_vec(), my_name.to_owned(), names, false)
    }

    /// [`CopyBook::new`] for streamer mode: every name it copies
    /// scrambled, the `known` ones in quotes and subjects too.
    pub fn redacted(messages: &[MessageVm], my_name: &str, names: &HashMap<String, String>, known: &[String]) -> CopyBook {
        let messages: Vec<MessageVm> = messages.iter().map(|m| crate::streamer::redacted_message(m, known)).collect();
        CopyBook::from_owned(messages, teams_model::streamer::scramble(my_name), names, true)
    }

    fn from_owned(messages: Vec<MessageVm>, my_name: String, names: &HashMap<String, String>, scramble_names: bool) -> CopyBook {
        let index = messages.iter().enumerate().map(|(i, m)| (m.id.clone(), i)).collect();
        // Only the names a forwarded-from line needs.
        let mut forwarded_names = HashMap::new();
        for f in messages.iter().filter_map(|m| m.forwarded.as_ref()) {
            if !forwarded_names.contains_key(&f.sender_id)
                && let Some(n) = names.get(&f.sender_id)
            {
                let shown = if scramble_names { teams_model::streamer::scramble(n) } else { n.clone() };
                forwarded_names.insert(f.sender_id.clone(), shown);
            }
        }
        CopyBook { messages, index, my_name, names: forwarded_names }
    }

    fn message(&self, id: &str) -> Option<&MessageVm> {
        self.messages.get(*self.index.get(id)?)
    }

    /// A message's heading; ours by our name, or by the sender's when we
    /// don't know ours (offline).
    fn heading(&self, m: &MessageVm) -> CopyHeading {
        let me = if self.my_name.is_empty() { m.sender.as_str() } else { self.my_name.as_str() };
        CopyHeading { key: heading_key(m), text: message_heading(m, me) }
    }
}

/// The part of a message a selectable text belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The name and time (ours: the time under the bubble).
    Header,
    /// The quoted reply.
    Quote,
    /// Piece `n` of the body (see `body::segments`).
    Body(usize),
    /// Picture `k`.
    Picture(usize),
    /// A message that is one emoji.
    Emoji,
    Recording,
}

fn part_of(key: &str) -> Option<Part> {
    Some(match key {
        _ if key.starts_with("hdr") => Part::Header,
        "q" => Part::Quote,
        "e" => Part::Emoji,
        "r" => Part::Recording,
        _ => {
            if let Some(n) = key.strip_prefix('b') {
                Part::Body(n.split('.').next()?.parse().ok()?)
            } else {
                Part::Picture(key.strip_prefix('i')?.parse().ok()?)
            }
        }
    })
}

/// The message a text's path runs through: its row is keyed `m-<id>`.
pub(super) fn message_of(path: &str) -> Option<&str> {
    path.split('/').find_map(|seg| seg.strip_prefix("m-"))
}

/// The table row a text's path runs through, when it is a table's cell
/// (`html_view`'s rows are keyed `tr:…`).
fn table_row_of(path: &str) -> Option<&str> {
    path.split('/').find(|seg| seg.starts_with(crate::html_view::TABLE_ROW))
}

/// One selected text: what is selected of it, the table row it is a cell
/// of, and the text it is a word of when streamer mode draws a text word
/// by word (`streamer::word_key`).
struct Selected<'a> {
    text: &'a str,
    row: Option<&'a str>,
    word_of: Option<(&'a str, &'a str)>,
}

/// The path of what holds the element at `path`.
fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// The texts of one participant, run together.
struct Run<'a> {
    at: Option<(&'a str, Part)>,
    selected: Vec<Selected<'a>>,
    whole: bool,
}

impl Run<'_> {
    /// The selected texts one per line, the cells of a table's row on one
    /// line between spaces, as the renderer's plain copy joins them; the
    /// words of one text as they were (each holds its own space).
    fn text(&self) -> String {
        let mut out = String::new();
        for (i, t) in self.selected.iter().enumerate() {
            if i > 0 {
                let prev = &self.selected[i - 1];
                if t.word_of.is_some() && t.word_of == prev.word_of {
                    // Run on.
                } else if t.row.is_some() && t.row == prev.row {
                    out.push(' ');
                } else {
                    out.push('\n');
                }
            }
            out.push_str(t.text);
        }
        out
    }
}

/// The clipboard's text for `sel`, or `None` to copy it as drawn (a
/// selection that reaches no message). The stand-ins in `lit` copy as
/// reached whole though none of their text is selected (the selection's
/// end inside a picture, `stand_in`), as the GPUI app's `CopyStandIn`
/// gives its placeholder to a selection that reaches it.
pub fn copy(book: &CopyBook, lit: &super::stand_in::Lit, sel: &TextSelection) -> Option<String> {
    let mut runs: Vec<Run> = Vec::new();
    for t in sel.texts() {
        let (key, word) = t.key().map(crate::streamer::unworded).map_or((None, false), |(k, w)| (Some(k), w));
        let at = message_of(t.path()).zip(key.and_then(part_of));
        let joins = runs.last().is_some_and(|r| r.at.is_some() && r.at == at);
        if !joins {
            runs.push(Run { at, selected: Vec::new(), whole: true });
        }
        let Some(run) = runs.last_mut() else { continue };
        let reached = !t.is_selected() && super::stand_in::reached_by(lit, t);
        run.whole &= t.is_whole() || reached;
        if t.is_selected() || reached {
            let word_of = key.filter(|_| word).map(|k| (parent_of(t.path()), k));
            run.selected.push(Selected { text: t.text(), row: table_row_of(t.path()), word_of });
        }
    }
    runs.retain(|r| !r.selected.is_empty());
    if runs.iter().all(|r| r.at.is_none()) {
        return None;
    }
    let pieces: Vec<CopyPiece> = runs.iter().map(|r| piece(book, r)).collect();
    Some(assemble(&pieces))
}

fn piece(book: &CopyBook, run: &Run) -> CopyPiece {
    let text = run.text();
    let Some((m, part)) = run.at.and_then(|(id, part)| Some((book.message(id)?, part))) else {
        return CopyPiece { text, spanning: None, whole: run.whole, heading: None, heading_row: false };
    };
    let text = if matches!(part, Part::Body(_)) { whole_addresses(text, m) } else { text };
    let lead = message_copy_context(m, &book.names);
    let spanning = match part {
        Part::Header => None,
        Part::Quote => m.reply.as_ref().map(reply_copy_line),
        Part::Body(n) => body::spanning(m, n, &lead),
        Part::Picture(k) => {
            let label = image_placeholder(k, m.images.len());
            Some(if k == 0 && body::image_only(m) { format!("{lead}{label}") } else { label })
        }
        Part::Emoji => Some(format!("{lead}{}", html_to_markdown(&m.html))),
        Part::Recording => m.recording.as_ref().map(|c| format!("{lead}{}", recording_copy_line(c))),
    };
    CopyPiece {
        // The header row copies nothing of its own: the heading stands
        // for it.
        text: if part == Part::Header { String::new() } else { text },
        spanning,
        whole: run.whole,
        heading: Some(book.heading(m)),
        heading_row: part == Part::Header,
    }
}

/// `text`, copied out of `m`'s body as drawn, with every address drawn
/// short in it written out whole (`address::shortened_links`): what is
/// copied is the address itself (the GPUI app's `expand_short_links`).
fn whole_addresses(text: String, m: &MessageVm) -> String {
    let mut pairs = super::address::shortened_links(&m.html).1;
    pairs.retain(|(short, _)| !short.is_empty());
    // The longest that starts at a place, and nothing written looked at
    // again: a short form is part of its own address, and of others'.
    pairs.sort_by_key(|(short, _)| std::cmp::Reverse(short.len()));
    let (mut out, mut from, mut at) = (String::with_capacity(text.len()), 0, 0);
    while let Some((found, (short, full))) = pairs.iter().filter_map(|pair| Some((at + text[at..].find(&pair.0)?, pair))).min_by_key(|(found, _)| *found) {
        let end = found + short.len();
        if stands_alone(&text[..found], &text[end..]) {
            out.push_str(&text[from..found]);
            out.push_str(full);
            from = end;
        }
        at = end;
    }
    out + &text[from..]
}

/// Whether what is between `before` and `after` is an address of its own,
/// not the end of an e-mail address or part of a longer address.
fn stands_alone(before: &str, after: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '@' | '/' | '-' | '_');
    let mut next = after.chars();
    let goes_on = match next.next() {
        Some('.' | ':' | '?' | '#') => next.next().is_some_and(char::is_alphanumeric),
        Some(c) => part(c),
        None => false,
    };
    !goes_on && !before.chars().next_back().is_some_and(|c| part(c) || matches!(c, '.' | ':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_addresses_are_whole_once_each() {
        let long = "https://larkspur.example/chat/00000000-0000-4000-8000-0000000e6b66";
        let m: MessageVm = serde_json::from_value(serde_json::json!({
            "id": "1", "sender": "Clara Whitmore", "time": "", "from_me": false, "reactions": [], "images": [],
            "html": format!(r#"<p><a href="https://larkspur.example">https://larkspur.example</a> and <a href="{long}">{long}</a></p>"#)
        })).expect("fixture message");
        assert_eq!(whole_addresses("larkspur.example and larkspur.example/chat/…e6b66".into(), &m), format!("https://larkspur.example and {long}"));
        assert_eq!(whole_addresses("larkspur.example".into(), &m), "https://larkspur.example");
        // Other text that holds the site's name is left as it reads.
        for other in ["help@larkspur.example", "curl https://larkspur.example/api", "larkspur.example/api", "docs.larkspur.example"] {
            assert_eq!(whole_addresses(other.into(), &m), other);
        }
        assert_eq!(whole_addresses("(larkspur.example).".into(), &m), "(https://larkspur.example).");
        let empty: MessageVm = serde_json::from_value(serde_json::json!({
            "id": "1", "sender": "Clara Whitmore", "time": "", "from_me": false, "reactions": [], "images": [],
            "html": r#"<p><a href="https://">https://</a> ends</p>"#
        })).expect("fixture message");
        assert_eq!(whole_addresses(" ends".into(), &empty), " ends");
    }

    #[test]
    fn keys_name_their_parts() {
        assert_eq!(part_of("hdr"), Some(Part::Header));
        assert_eq!(part_of("hdr.time"), Some(Part::Header));
        assert_eq!(part_of("b3.12"), Some(Part::Body(3)));
        assert_eq!(part_of("i1"), Some(Part::Picture(1)));
        assert_eq!(part_of("day"), None);
        assert_eq!(message_of("messages/m-17/#0/#2/b0.1"), Some("17"));
        assert_eq!(message_of("#3/b0.1"), None);
        assert_eq!(table_row_of("messages/m-17/#0/#2/tr:b0.0.1/#0/b0.4"), Some("tr:b0.0.1"));
        assert_eq!(table_row_of("messages/m-17/#0/#2/b0.1"), None);
        assert_eq!(crate::streamer::unworded("q~3"), ("q", true));
        assert_eq!(crate::streamer::unworded("b2.0~1").0, "b2.0");
        assert_eq!(part_of(crate::streamer::unworded("b2.0~1").0), Some(Part::Body(2)));
    }

    #[test]
    fn a_texts_words_run_together_and_the_next_text_takes_a_line() {
        let word = |text| Selected { text, row: None, word_of: Some(("m-1/#0", "q")) };
        let run = Run { at: None, selected: vec![word("ask "), word("Xyzw Qrs"), word(" today"), Selected { text: "next", row: None, word_of: None }], whole: true };
        assert_eq!(run.text(), "ask Xyzw Qrs today\nnext");
    }

    #[test]
    fn redacted_copy_book_keeps_only_referenced_forwarded_names() {
        let m: MessageVm = serde_json::from_value(serde_json::json!({
            "id": "100",
            "sender": "Clara Whitmore",
            "sender_id": "fx-lena",
            "html": "<p>Forwarded note</p>",
            "time": "10:00 AM",
            "iso": "2026-10-28T15:00:00.000Z",
            "from_me": false,
            "reactions": [],
            "images": [],
            "forwarded": { "sender_id": "fx-mira", "time": "2026-10-20T14:00:00.000Z" }
        }))
        .expect("fixture message");
        let mut names = HashMap::new();
        names.insert("fx-mira".to_owned(), "Sloane Avery".to_owned());
        names.insert("fx-sam".to_owned(), "Felix Calder".to_owned());
        let book = CopyBook::redacted(&[m], "Theo Hartley", &names, &["Sloane Avery".to_owned()]);
        assert_eq!(book.my_name, teams_model::streamer::scramble("Theo Hartley"));
        assert_eq!(book.names.len(), 1);
        assert_eq!(book.names.get("fx-mira").map(String::as_str), Some(teams_model::streamer::scramble("Sloane Avery").as_str()));
        assert!(!book.names.contains_key("fx-sam"));
        assert_eq!(book.message("100").map(|m| m.sender.as_str()), Some(teams_model::streamer::scramble("Clara Whitmore").as_str()));
    }
}
