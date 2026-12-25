//! The composer's rules, apart from any text box: the `@query` being
//! typed and who it matches, what Backspace does right after a chip, the
//! markers a selection is wrapped in, a URL pasted over a selection, the
//! slots a staged picture's token leaves in a message going out, which of
//! our messages Up edits, and what a reply quotes. Both apps' composers
//! keep their text as the markdown they send, with each picked person's
//! `@name` and each staged picture's `[image N]` in it; these work on that
//! text.

use std::collections::HashMap;
use std::ops::Range;

use crate::types::MessageVm;
use crate::util::{html_to_text, image_tokens, mention_spans, Mention};

/// How many people the mention picker lists at most.
pub const MENTION_PICKS: usize = 8;

/// The `@query` the caret at byte `cursor` is at the end of, as `(offset
/// of the '@', query)`: an `@` at the start of a line or after whitespace,
/// with no line break since.
pub fn mention_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let at = before[line_start..].rfind('@').map(|i| i + line_start)?;
    if at > line_start && !before[..at].ends_with(char::is_whitespace) {
        return None;
    }
    Some((at, &before[at + 1..]))
}

/// Whether a person's `name` matches a lowercased mention `query_lower`:
/// empty matches everyone; otherwise the name, or any whitespace-separated
/// word of it, starts with `query_lower` (case-insensitively).
fn mention_name_matches(name: &str, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if query_lower.is_ascii() && name.is_ascii() {
        let q = query_lower.as_bytes();
        return (name.len() >= q.len() && name.as_bytes()[..q.len()].eq_ignore_ascii_case(q))
            || name
                .split_whitespace()
                .any(|w| w.len() >= q.len() && w.as_bytes()[..q.len()].eq_ignore_ascii_case(q));
    }
    let name = name.to_lowercase();
    name.starts_with(query_lower) || name.split_whitespace().any(|w| w.starts_with(query_lower))
}

/// Stably sort `items` by lowercased display name without allocating a
/// lowercase copy on every comparison (zero allocations when all names are
/// ASCII; one per item otherwise).
fn sort_by_name<T>(items: &mut [T], name: impl Fn(&T) -> &str) {
    if items.iter().all(|item| name(item).is_ascii()) {
        items.sort_by(|a, b| {
            name(a)
                .bytes()
                .map(|c| c.to_ascii_lowercase())
                .cmp(name(b).bytes().map(|c| c.to_ascii_lowercase()))
        });
    } else {
        items.sort_by_cached_key(|item| name(item).to_lowercase());
    }
}

/// Who of `candidates` (`(object id, name)`) the picker offers for
/// `query`, the text after the `@`: those whose name, or a word of it,
/// starts with it (everyone for an empty one), at most
/// [`MENTION_PICKS`]. None when nobody matches, or when the query is a
/// name just picked (it sits complete after its `@`).
pub fn mention_matches(candidates: Vec<(String, String)>, query: &str, picked: &[Mention]) -> Option<Vec<(String, String)>> {
    let query = query.trim_end();
    if picked.iter().any(|m| m.name == query) {
        return None;
    }
    let query_lower = if query.is_empty() { String::new() } else { query.to_lowercase() };
    let items: Vec<(String, String)> = candidates
        .into_iter()
        .filter(|(_, name)| mention_name_matches(name, &query_lower))
        .take(MENTION_PICKS)
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Name resolution for both pasted mentions (the full roster) and a
/// live picker (only matching names, capped at `MENTION_PICKS`). Filter
/// and sort borrowed names before copying the ones the caller will use.
pub fn mention_people<'a>(
    candidates: impl IntoIterator<Item = (&'a str, &'a str)>,
    query: Option<&str>,
) -> Vec<(String, String)> {
    let limit = if query.is_some() { MENTION_PICKS } else { usize::MAX };
    let lower = query.unwrap_or_default().trim_end().to_lowercase();
    let mut matched: Vec<_> = candidates.into_iter().filter(|(_, name)| mention_name_matches(name, &lower)).collect();
    sort_by_name(&mut matched, |(_, name)| name);
    matched.dedup_by(|a, b| a.0 == b.0);
    matched.into_iter().take(limit).map(|(id, name)| (id.to_owned(), name.to_owned())).collect()
}

/// Who can be @mentioned among `ids`: those `names` knows (me by
/// `me.1` when my id is among them), by name, each once.
pub fn named_people(ids: impl IntoIterator<Item = String>, names: &HashMap<String, String>, me: (&str, &str)) -> Vec<(String, String)> {
    let mut people: Vec<(String, String)> = ids
        .into_iter()
        .filter_map(|id| {
            let name = names.get(&id).cloned().or_else(|| (id == me.0).then(|| me.1.to_string()))?;
            Some((id, name))
        })
        .collect();
    sort_by_name(&mut people, |(_, name)| name.as_str());
    people.dedup_by(|a, b| a.0 == b.0);
    people
}

/// What Backspace does with the caret right after a chip.
#[derive(Debug, PartialEq)]
pub enum ChipBackspace {
    /// Put this text over the chip's: a mention of several words trimmed
    /// to its first (the chip stays, for that name), a single word taken
    /// out, as the official client's box has it.
    Replace(Range<usize>, String),
    /// Take the picture token out, and the Nth picture (from 1) with it.
    RemoveImage(Range<usize>, usize),
}

/// The edit Backspace makes with the caret at `cursor`, when that is right
/// after a chip; elsewhere Backspace is the box's own.
pub fn backspace_into_chip(text: &str, cursor: usize, mentions: &[Mention]) -> Option<ChipBackspace> {
    let before = text.get(..cursor)?;
    if !mentions.is_empty()
        && mentions.iter().any(|m| {
            !m.name.is_empty()
                && before.len() > m.name.len()
                && before.ends_with(m.name.as_str())
                && before.as_bytes()[before.len() - m.name.len() - 1] == b'@'
        })
    {
        if let Some((range, ix)) = mention_spans(text, mentions).into_iter().find(|(range, _)| range.end == cursor) {
            let name = &mentions[ix].name;
            let first = name.split_whitespace().next().filter(|first| first.len() < name.trim().len());
            return Some(ChipBackspace::Replace(range, first.map(|first| format!("@{first}")).unwrap_or_default()));
        }
    }
    if before.ends_with(']') {
        let (range, n) = image_tokens(text).into_iter().find(|(range, _)| range.end == cursor)?;
        return Some(ChipBackspace::RemoveImage(range, n));
    }
    None
}

/// The people picked once `replacement` goes over `range` of `text` (a
/// [`ChipBackspace::Replace`]): a mention trimmed to its first name is
/// picked under that name too, for the same person.
pub fn trimmed_mention(text: &str, range: &Range<usize>, replacement: &str, mentions: &mut Vec<Mention>) {
    let Some(first) = replacement.strip_prefix('@') else { return };
    if mentions.iter().any(|m| m.name == first) {
        return;
    }
    let whole = text.get(range.clone()).and_then(|t| t.strip_prefix('@'));
    if let Some(trimmed) = mentions.iter().find(|m| whole == Some(m.name.as_str())).map(|m| Mention { name: first.to_owned(), ..m.clone() }) {
        mentions.push(trimmed);
    }
}

/// The slot a staged picture's token leaves in the text being sent, for
/// the upload to fill with the picture's tag: a character no one types,
/// around the picture's index.
pub fn image_slot(n: usize) -> String {
    format!("\u{FFFC}{n}\u{FFFC}")
}

/// `text` with the token of each of the `count` pictures replaced by its
/// slot; a token with no picture behind it stays as typed.
pub fn image_tokens_to_slots(text: &str, count: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, n) in image_tokens(text) {
        out.push_str(&text[from..range.start]);
        if (1..=count).contains(&n) {
            out.push_str(&image_slot(n - 1));
        } else {
            out.push_str(&text[range.clone()]);
        }
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

/// A composed body, its pictures still slots ([`image_slot`]), with each
/// picture a paragraph of its own, which is how the official client posts
/// one (`<p>words</p><p><img ...></p>`, in every post of its own in the
/// captures: its editor has no picture inside a line). A picture left in
/// the paragraph of the words around it is drawn beside them by the
/// official client, the words at its foot (Augie's "Silly me" of
/// 2026-12-11, a picture pasted after a line's last word). The words
/// either side of a picture become paragraphs of their own, a blank line
/// between words and a picture stays one, and a paragraph whose picture
/// is inside bold or a link is left as it is.
pub fn pictures_in_their_own_paragraphs(html: &str) -> String {
    const OPEN: &str = "<p>";
    const CLOSE: &str = "</p>";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(OPEN) {
        let Some(len) = rest[at..].find(CLOSE) else { break };
        let inner = &rest[at + OPEN.len()..at + len];
        out.push_str(&rest[..at]);
        match paragraphs_around_pictures(inner) {
            Some(split) => out.push_str(&split),
            None => out.push_str(&rest[at..at + len + CLOSE.len()]),
        }
        rest = &rest[at + len + CLOSE.len()..];
    }
    out.push_str(rest);
    out
}

/// A paragraph's `inner` as the paragraphs its pictures part it into, or
/// None where it has no picture, nothing but one, or one inside a tag.
fn paragraphs_around_pictures(inner: &str) -> Option<String> {
    const SLOT: char = '\u{FFFC}';
    const BREAK: &str = "<br>";
    const BLANK: &str = "<p>&nbsp;</p>";
    // The words and the slots, in turn: an even piece is words.
    let pieces: Vec<&str> = inner.split(SLOT).collect();
    let slots = pieces.len() / 2;
    let numbered = pieces.iter().skip(1).step_by(2).all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    if slots == 0 || pieces.len().is_multiple_of(2) || !numbered {
        return None;
    }
    let words = || pieces.iter().step_by(2);
    if words().all(|w| w.trim().is_empty()) && slots == 1 || !words().all(|w| closes_its_tags(w)) {
        return None;
    }
    // A line break ends the line; each one more is a blank line.
    let blanks = |breaks: usize| BLANK.repeat(breaks.saturating_sub(1));
    let mut out = String::new();
    for (n, piece) in pieces.iter().enumerate() {
        if n % 2 == 1 {
            out.push_str(&format!("<p>{SLOT}{piece}{SLOT}</p>"));
            continue;
        }
        let (first, last) = (n == 0, n == pieces.len() - 1);
        let (mut text, mut before, mut after) = (piece.trim_matches(' '), 0, 0);
        while let Some(cut) = text.strip_prefix(BREAK).filter(|_| !first) {
            (text, before) = (cut.trim_start_matches(' '), before + 1);
        }
        while let Some(cut) = text.strip_suffix(BREAK).filter(|_| !last) {
            (text, after) = (cut.trim_end_matches(' '), after + 1);
        }
        if text.is_empty() {
            // Nothing but line breaks between two pictures.
            if !first && !last {
                out.push_str(&blanks(before + after));
            }
            continue;
        }
        out.push_str(&blanks(before));
        out.push_str(&format!("<p>{text}</p>"));
        out.push_str(&blanks(after));
    }
    Some(out)
}

/// Whether every tag `html` opens it also closes (a line break opens none).
fn closes_its_tags(html: &str) -> bool {
    let mut open = 0usize;
    for tag in html.split('<').skip(1) {
        if tag.starts_with('/') {
            let Some(left) = open.checked_sub(1) else { return false };
            open = left;
        } else if !tag.starts_with("br") && !tag.starts_with("img") {
            open += 1;
        }
    }
    open == 0
}

/// The markers Ctrl+B and the like wrap a selection in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wrap {
    Bold,
    Italic,
    Underline,
    Strike,
    /// Red, the official client's font colour (`teams_core::util::RED`).
    Red,
}

impl Wrap {
    pub fn delimiter(self) -> &'static str {
        match self {
            Wrap::Bold => "**",
            Wrap::Italic => "*",
            Wrap::Underline => "__",
            Wrap::Strike => "~~",
            Wrap::Red => "==",
        }
    }

    /// `text` with `selection` (either way round) wrapped in the markers,
    /// and the selection that keeps the same text selected inside them, as
    /// Discord's box has it; an empty selection gets a pair with the caret
    /// between.
    pub fn apply(self, text: &str, selection: Range<usize>) -> (String, Range<usize>) {
        let delim = self.delimiter();
        let (start, end) = (selection.start.min(selection.end), selection.start.max(selection.end));
        let inner = text.get(start..end).unwrap_or("");
        let (Some(head), Some(tail)) = (text.get(..start), text.get(end..)) else {
            return (text.to_string(), selection);
        };
        let wrapped = format!("{head}{delim}{inner}{delim}{tail}");
        (wrapped, start + delim.len()..start + delim.len() + inner.len())
    }
}

/// The markdown link `pasted` makes of `selection`, when `pasted` is one
/// URL and `selection` is text that can be a label: on one line, with no
/// brackets of its own (the link's parser takes none in a label).
pub fn link_over_selection(selection: &str, pasted: &str) -> Option<String> {
    let url = pasted.trim();
    let is_url = (url.starts_with("http://") || url.starts_with("https://"))
        && url.len() > "https://".len()
        && !url.contains(char::is_whitespace)
        && !url.contains(')');
    let label = selection.trim();
    let is_label = !label.is_empty() && !label.contains(['\n', '[', ']']);
    (is_url && is_label).then(|| format!("[{label}]({url})"))
}

/// Copied HTML worth taking as markdown rather than as its plain text: it
/// carries links or formatting.
pub fn html_has_markup(html: &str) -> bool {
    ["<a ", "<strong", "<b>", "<em", "<i>", "<code", "<li", "<blockquote", "<s>", "<del"].iter().any(|t| html.contains(t))
}

/// Which of `messages` Up in an empty composer edits: our newest that is
/// neither a recording nor still on its way.
pub fn last_editable(messages: &[MessageVm]) -> Option<usize> {
    messages.iter().rposition(|m| m.from_me && m.recording.is_none() && !m.pending)
}

/// What a composed reply quotes, for the card over the composer and the
/// blockquote the message is sent with.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReplyTo {
    pub id: String,
    pub author: String,
    pub mri: String,
    pub preview: String,
}

impl ReplyTo {
    /// A reply to `msg`, ours named `me` (`(object id, name)`): its
    /// first 150 characters of text quoted ([`Self::preview_of`]).
    pub fn to(msg: &MessageVm, me: (&str, &str)) -> ReplyTo {
        let author = if msg.from_me { me.1.to_string() } else { msg.sender.clone() };
        // (None known for someone else's: the quote then names no one,
        // rather than us.)
        let mri = match (&msg.sender_mri, &msg.sender_id) {
            (Some(mri), _) => mri.clone(),
            (None, Some(id)) => format!("8:orgid:{id}"),
            (None, None) if msg.from_me => format!("8:orgid:{}", me.0),
            (None, None) => String::new(),
        };
        ReplyTo { id: msg.id.clone(), author, mri, preview: ReplyTo::preview_of(msg) }
    }

    /// What a quote of `msg` shows: its first 150 characters of text; for
    /// a message of pictures alone the camera the official client quotes
    /// one with (`teams_core::util::QUOTED_PICTURE`); for one of files
    /// alone the first file's name (ours: the official client's quote of
    /// a file has not been seen). Never empty where there is one of
    /// these: the official client draws an empty quote as a bare name
    /// with no time (Augie's reply to Henry's screenshots, 2026-12-10).
    pub fn preview_of(msg: &MessageVm) -> String {
        let text: String = html_to_text(&msg.html).trim().chars().take(150).collect();
        if !text.is_empty() {
            text
        } else if !msg.images.is_empty() {
            crate::util::QUOTED_PICTURE.to_owned()
        } else {
            msg.files.first().map(|file| file.name.clone()).unwrap_or_default()
        }
    }

    /// The quote block official clients render as a reply card (the exact
    /// shape they send; see `split_reply`'s test fixture), before `body`.
    pub fn quote(&self, body: &str) -> String {
        format!(
            "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{id}\">\r\n<strong itemprop=\"mri\" itemid=\"{mri}\">{author}</strong><span itemprop=\"time\" itemid=\"{id}\"></span>\r\n<p itemprop=\"preview\">{preview}</p>\r\n</blockquote>\r\n{body}",
            id = self.id,
            mri = self.mri,
            author = crate::html::escape_text(&self.author),
            preview = crate::html::escape_text(&self.preview),
        )
    }
}

/// Resolve pasted mention names against members of the conversation.
pub fn mentions_named(text: &str, candidates: &[(String, String)]) -> Vec<Mention> {
    let ends_word = |rest: &str| !rest.chars().next().is_some_and(char::is_alphanumeric);
    // The one person among these, if they are one.
    let only = |ids: Vec<&str>| match ids.split_first() {
        Some((first, rest)) if rest.iter().all(|id| id == first) => Some(first.to_string()),
        _ => None,
    };
    let mut out: Vec<Mention> = Vec::new();
    for (at, _) in text.match_indices('@') {
        if text[..at].chars().next_back().is_some_and(char::is_alphanumeric) {
            continue;
        }
        let after = &text[at + 1..];
        let whole: Vec<&(String, String)> = candidates.iter().filter(|(_, name)| !name.is_empty() && after.starts_with(name.as_str()) && ends_word(&after[name.len()..])).collect();
        let named = match whole.iter().map(|(_, name)| name.len()).max() {
            Some(longest) => {
                let of_it: Vec<&&(String, String)> = whole.iter().filter(|(_, name)| name.len() == longest).collect();
                only(of_it.iter().map(|(id, _)| id.as_str()).collect()).map(|id| (after[..longest].to_string(), id))
            }
            None => {
                let word = &after[..after.find(|c: char| !(c.is_alphanumeric() || c == '-')).unwrap_or(after.len())];
                let with_it: Vec<&str> = candidates.iter().filter(|(_, name)| !word.is_empty() && name.split_whitespace().next() == Some(word)).map(|(id, _)| id.as_str()).collect();
                only(with_it).map(|id| (word.to_string(), id))
            }
        };
        if let Some((name, id)) = named {
            if !out.iter().any(|m| m.name == name) {
                out.push(Mention::person(name, format!("8:orgid:{id}")));
            }
        }
    }
    out
}


#[cfg(test)]
mod tests {
    use super::*;

    fn people() -> Vec<Mention> {
        vec![Mention::person("Clara Whitmore", "8:orgid:fx-lena"), Mention::person("Clara", "8:orgid:fx-lena")]
    }

    #[test]
    fn pasted_words_mention_the_people_they_name() {
        let people: Vec<(String, String)> = [("k", "Julian Ashford"), ("d", "Henry Langford"), ("d2", "Henry Moreland"), ("a", "Nora Ellison")].into_iter().map(|(id, name)| (id.to_string(), name.to_string())).collect();
        let named = |text: &str| mentions_named(text, &people).into_iter().map(|m| (m.name, m.mri)).collect::<Vec<_>>();
        let person = |name: &str, id: &str| (name.to_string(), format!("8:orgid:{id}"));
        // By the whole name, wherever it stands, and once.
        assert_eq!(named("@Julian Ashford, could you look? cc @Nora Ellison\n(@Julian Ashford again)"), [person("Julian Ashford", "k"), person("Nora Ellison", "a")]);
        // By a first name only one of them has; two Henrys are neither.
        assert_eq!(named("Thanks @Julian's team and @Henry."), [person("Julian", "k")]);
        assert_eq!(named("@Henry Langford and @Henry Moreland"), [person("Henry Langford", "d"), person("Henry Moreland", "d2")]);
        // Not an address, not a longer word, not someone who isn't here.
        assert_eq!(named("mail julian@Julian.example or @Julianne or @Nobody Here or @ alone"), []);
    }

    #[test]
    fn backspace_trims_a_mention_to_its_first_name_then_takes_it_out() {
        use ChipBackspace::*;
        let people = people();
        let text = "hey @Clara Whitmore and @Clara [image 2]";
        assert_eq!(backspace_into_chip(text, 19, &people), Some(Replace(4..19, "@Clara".to_string())));
        assert_eq!(backspace_into_chip(text, 30, &people), Some(Replace(24..30, String::new())));
        assert_eq!(backspace_into_chip(text, 40, &people), Some(RemoveImage(31..40, 2)));
        // Elsewhere, Backspace is the box's own.
        assert_eq!(backspace_into_chip(text, 18, &people), None);
        assert_eq!(backspace_into_chip(text, 23, &people), None);
        assert_eq!(backspace_into_chip(text, 39, &people), None);
    }

    #[test]
    fn a_mention_trimmed_to_its_first_name_stays_picked_for_the_same_person() {
        let mut picked = vec![Mention::person("Clara Whitmore", "8:orgid:fx-lena")];
        trimmed_mention("hey @Clara Whitmore", &(4..19), "@Clara", &mut picked);
        assert_eq!(picked[1], Mention::person("Clara", "8:orgid:fx-lena"));
        // Taken out whole, nobody new is picked.
        trimmed_mention("hey @Clara", &(4..10), "", &mut picked);
        assert_eq!(picked.len(), 2);
    }

    #[test]
    fn tokens_with_a_picture_become_slots_and_survive_the_html() {
        let text = image_tokens_to_slots("see\n[image 1]\nand [image 2] here, not [image 3]", 2);
        assert_eq!(text, format!("see\n{}\nand {} here, not [image 3]", image_slot(0), image_slot(1)));
        let html = crate::util::compose_html(&text);
        assert_eq!(html, format!("<p>see<br>{}<br>and {} here, not [image 3]</p>", image_slot(0), image_slot(1)));
    }

    #[test]
    fn a_picture_goes_out_in_a_paragraph_of_its_own() {
        let (a, b) = (image_slot(0), image_slot(1));
        let sent = |text: &str| pictures_in_their_own_paragraphs(&crate::util::compose_html(text));
        // Augie's message of 2026-12-11: a picture pasted after the words,
        // which the official client drew beside them.
        assert_eq!(sent(&format!("Silly me thinking {a}")), format!("<p>Silly me thinking</p><p>{a}</p>"));
        // What the official client posts for words, a picture and more words.
        assert_eq!(sent(&format!("see {a} here")), format!("<p>see</p><p>{a}</p><p>here</p>"));
        // On a line of its own, as a draft's pictures are set: no blank line made.
        assert_eq!(sent(&format!("words\nmore\n{a}\n{b}")), format!("<p>words<br>more</p><p>{a}</p><p>{b}</p>"));
        // A blank line typed between them stays one.
        assert_eq!(sent(&format!("words\n\n{a}\n\n\nafter")), format!("<p>words</p><p>&nbsp;</p><p>{a}</p><p>&nbsp;</p><p>&nbsp;</p><p>after</p>"));
        assert_eq!(sent(&format!("{a}\n\n{b}")), format!("<p>{a}</p><p>&nbsp;</p><p>{b}</p>"));
        // Alone already, in a quote, and beside formatted words.
        assert_eq!(sent(&a), format!("<p>{a}</p>"));
        assert_eq!(sent(&format!("> quoted {a}")), format!("<blockquote><p>quoted</p><p>{a}</p></blockquote>"));
        assert_eq!(sent(&format!("**bold** {a} and `code`")), format!("<p><strong>bold</strong></p><p>{a}</p><p>and <code>code</code></p>"));
        // Inside bold it stays where it is, and a message with no picture is untouched.
        assert_eq!(sent(&format!("**in {a} bold**")), format!("<p><strong>in {a} bold</strong></p>"));
        assert_eq!(sent("no picture\nhere"), "<p>no picture<br>here</p>");
        assert_eq!(sent(&format!("- item\n\nafter {a}")), format!("<ul><li>item</li></ul><p>after</p><p>{a}</p>"));
    }

    #[test]
    fn a_url_pasted_over_text_links_it() {
        assert_eq!(link_over_selection("the docs", "https://x.dev/a?b=1\n"), Some("[the docs](https://x.dev/a?b=1)".to_string()));
        assert_eq!(link_over_selection(" docs ", "http://x.dev"), Some("[docs](http://x.dev)".to_string()));
    }

    #[test]
    fn anything_else_pastes_as_usual() {
        assert_eq!(link_over_selection("", "https://x.dev"), None);
        assert_eq!(link_over_selection("   ", "https://x.dev"), None);
        assert_eq!(link_over_selection("docs", "see https://x.dev"), None);
        assert_eq!(link_over_selection("docs", "https://"), None);
        assert_eq!(link_over_selection("docs", "x.dev"), None);
        assert_eq!(link_over_selection("two\nlines", "https://x.dev"), None);
        assert_eq!(link_over_selection("a [b]", "https://x.dev"), None);
        assert_eq!(link_over_selection("docs", "https://x.dev/a)b"), None);
    }

    #[test]
    fn the_query_is_an_at_at_a_word_start_on_the_caret_line() {
        assert_eq!(mention_query("hi @ka", 6), Some((3, "ka")));
        assert_eq!(mention_query("@", 1), Some((0, "")));
        assert_eq!(mention_query("mail me@ka", 10), None);
        assert_eq!(mention_query("@ka\nnext", 8), None);
        assert_eq!(mention_query("hi @Clara Ho", 12), Some((3, "Clara Ho")));
    }

    #[test]
    fn matches_are_by_name_or_a_word_of_it_and_a_name_just_picked_closes_the_picker() {
        let all = vec![("a".to_string(), "Lila Fixture".to_string()), ("b".to_string(), "Ben Lindgren".to_string()), ("c".to_string(), "Cy".to_string())];
        let ids = |m: Option<Vec<(String, String)>>| m.map(|m| m.into_iter().map(|(id, _)| id).collect::<Vec<_>>());
        assert_eq!(ids(mention_matches(all.clone(), "li", &[])), Some(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(ids(mention_matches(all.clone(), "", &[])), Some(vec!["a".to_string(), "b".to_string(), "c".to_string()]));
        assert_eq!(mention_matches(all.clone(), "zz", &[]), None);
        let picked = [Mention::person("Cy", "8:orgid:c")];
        assert_eq!(mention_matches(all, "Cy ", &picked), None);
    }

    #[test]
    fn a_wrap_keeps_the_text_selected_inside_its_markers() {
        assert_eq!(Wrap::Bold.apply("say hi now", 4..6), ("say **hi** now".to_string(), 6..8));
        let backwards = Range { start: 6, end: 4 };
        assert_eq!(Wrap::Strike.apply("say hi now", backwards), ("say ~~hi~~ now".to_string(), 6..8));
        assert_eq!(Wrap::Italic.apply("ab", 1..1), ("a**b".to_string(), 2..2));
    }

    #[test]
    fn people_are_named_by_name_each_once() {
        let names: HashMap<String, String> = [("b".to_string(), "Ben".to_string()), ("a".to_string(), "ana".to_string())].into();
        let people = named_people(["b".to_string(), "a".to_string(), "me".to_string(), "x".to_string(), "a".to_string()], &names, ("me", "Me Myself"));
        assert_eq!(people, vec![("a".into(), "ana".into()), ("b".into(), "Ben".into()), ("me".into(), "Me Myself".into())]);
    }

    #[test]
    fn mention_people_matches_named_people_across_ascii_unicode_and_caps() {
        let roster: Vec<(String, String)> = [
            ("1", "Sloane Avery"),
            ("2", "Clara Whitmore"),
            ("3", "Élodie Fixture"),
            ("4", "felix calder"),
            ("5", "Julian Ashford"),
            ("6", "Henry Langford"),
            ("7", "Nora Ellison"),
            ("8", "Theo Hartley"),
            ("9", "Avery Fixture"),
            ("10", "İstanbul Fixture"),
            ("2", "Clara Whitmore"),
        ]
        .into_iter()
        .map(|(id, name)| (id.to_string(), name.to_string()))
        .collect();
        let mut sorted = roster.clone();
        sorted.sort_by_key(|a| a.1.to_lowercase());
        sorted.dedup_by(|a, b| a.0 == b.0);
        let candidates = || roster.iter().map(|(id, name)| (id.as_str(), name.as_str()));
        assert_eq!(mention_people(candidates(), None), sorted);
        for query in ["", "cl", "av", "él", "ÉL", "mo", "i", "Clara Whitmore ", "Clara Whitmore, and a long sentence after it", "zz"] {
            let expected = mention_matches(sorted.clone(), query, &[]).unwrap_or_default();
            let actual = mention_people(candidates(), Some(query));
            assert_eq!(actual, expected, "query {query:?}");
        }
    }

    #[test]
    fn backspace_into_chip_fast_path_handles_edges_and_prefix_overlaps() {
        use ChipBackspace::*;
        let people = people();
        // Cursor at 0, out of bounds, or inside a multi-byte char.
        assert_eq!(backspace_into_chip("héllo", 0, &people), None);
        assert_eq!(backspace_into_chip("héllo", 2, &people), None);
        assert_eq!(backspace_into_chip("héllo", 99, &people), None);
        // Mention name at start with no leading '@' must not underflow.
        assert_eq!(backspace_into_chip("Clara", 5, &people), None);
        // Caret right after `@Clara` inside `@Clara Whitmore` does not split the longer match.
        let overlap = "hi @Clara Whitmore";
        assert_eq!(backspace_into_chip(overlap, 9, &people), None);
        assert_eq!(backspace_into_chip(overlap, overlap.len(), &people), Some(Replace(3..18, "@Clara".to_string())));
        // Non-image bracket text ending in `]` is left alone; ordinary text in a long draft returns None.
        let long = format!("{} [not an image] plain tail", "word ".repeat(500));
        assert_eq!(backspace_into_chip(&long, long.len(), &people), None);
        let bracket_end = long.find(']').unwrap() + 1;
        assert_eq!(backspace_into_chip(&long, bracket_end, &people), None);
    }

    #[test]
    fn a_team_tag_trimmed_to_its_first_word_still_tags_the_team() {
        let mut picked = vec![Mention { name: "Dev Team".into(), mri: "19:t@thread.tacv2".into(), kind: "team".into() }];
        trimmed_mention("@Dev Team", &(0..9), "@Dev", &mut picked);
        assert_eq!((picked[1].name.as_str(), picked[1].kind.as_str()), ("Dev", "team"));
    }
}
