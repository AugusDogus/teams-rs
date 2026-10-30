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
        let index = messages.iter().enumerate().map(|(i, m)| (m.id.clone(), i)).collect();
        // Only the names a forwarded-from line needs.
        let names = messages
            .iter()
            .filter_map(|m| m.forwarded.as_ref())
            .filter_map(|f| names.get(&f.sender_id).map(|n| (f.sender_id.clone(), n.clone())))
            .collect();
        CopyBook { messages: messages.to_vec(), index, my_name: my_name.to_owned(), names }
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
fn message_of(path: &str) -> Option<&str> {
    path.split('/').find_map(|seg| seg.strip_prefix("m-"))
}

/// The table row a text's path runs through, when it is a table's cell
/// (`html_view`'s rows are keyed `tr:…`).
fn table_row_of(path: &str) -> Option<&str> {
    path.split('/').find(|seg| seg.starts_with(crate::html_view::TABLE_ROW))
}

/// The texts of one participant, run together: each selected text, and
/// the table row it is a cell of.
struct Run<'a> {
    at: Option<(&'a str, Part)>,
    selected: Vec<(&'a str, Option<&'a str>)>,
    whole: bool,
}

impl Run<'_> {
    /// The selected texts one per line, the cells of a table's row on one
    /// line between spaces, as the renderer's plain copy joins them.
    fn text(&self) -> String {
        let mut out = String::new();
        for (i, (text, row)) in self.selected.iter().enumerate() {
            if i > 0 {
                let same_row = row.is_some() && *row == self.selected[i - 1].1;
                out.push(if same_row { ' ' } else { '\n' });
            }
            out.push_str(text);
        }
        out
    }
}

/// The clipboard's text for `sel`, or `None` to copy it as drawn (a
/// selection that reaches no message).
pub fn copy(book: &CopyBook, sel: &TextSelection) -> Option<String> {
    let mut runs: Vec<Run> = Vec::new();
    for t in sel.texts() {
        let at = message_of(t.path()).zip(t.key().and_then(part_of));
        let joins = runs.last().is_some_and(|r| r.at.is_some() && r.at == at);
        if !joins {
            runs.push(Run { at, selected: Vec::new(), whole: true });
        }
        let Some(run) = runs.last_mut() else { continue };
        run.whole &= t.is_whole();
        if t.is_selected() {
            run.selected.push((t.text(), table_row_of(t.path())));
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

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
