//! Small presentation helpers shared across the UI.

pub mod cards;

use serde::{Deserialize, Serialize};

/// The start of what a service answered, for a log line or an error: at
/// most `max` bytes, ending between two characters.
pub fn excerpt(text: &str, max: usize) -> &str {
    &text[..text.floor_char_boundary(max)]
}

/// What a text-less message carries, drawn as an icon in the sidebar so it
/// lines up with the text (colour emoji sit off the baseline).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PreviewIcon {
    Image,
    File,
    Video,
}

/// The quoted message a reply is answering, lifted out of the body's
/// `<blockquote itemtype="http://schema.skype.com/Reply">`.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReplyContext {
    pub author: String,
    /// The author's org id (from the `8:orgid:<id>` MRI), if given.
    pub author_id: Option<String>,
    /// Plain-text preview of the quoted message.
    pub preview: String,
    /// The quote's block as it stood in the body: what an edit of the
    /// reply sends back before the new words, so it stays a reply.
    #[serde(default)]
    pub quote: String,
}

/// What a reply's quote card shows of a message with no words: the camera
/// the official client quotes a picture with (its own reply to a
/// picture-only message, 2026-12-10), or a file's name. Empty, the
/// official client draws the card as a bare name with no time.
pub const QUOTED_PICTURE: &str = "\u{1F4F7}";

/// The `qtdMsgs` property a reply is sent with, for `html` that begins
/// with a reply's quote: the message quoted, its sender and its time (a
/// message's id is its arrival time), as JSON in a string, which is how
/// the official client sends it. The service checks it against the chat
/// and answers with `validationResult` and `hasValidMsgReferences`;
/// without it the official client marks the quote unverified (an "i" on
/// the card), and with an empty preview besides it shows no time.
pub fn quoted_messages(html: &str) -> Option<String> {
    let open = html.trim_start();
    let id = quoted_message_id(open)?;
    let author = &open[open.find("<strong")?..];
    let mri = attr_values(&author[..author.find('>')? + 1], "itemid").into_iter().next().filter(|mri| !mri.is_empty())?;
    Some(serde_json::json!([{ "messageId": id, "sender": mri, "time": id }]).to_string())
}

/// Only the opening quote names the message. Nested tags can name people.
pub fn quoted_message_id(html: &str) -> Option<u64> {
    let open = html.trim_start();
    if !open.starts_with("<blockquote") {
        return None;
    }
    let tag = &open[..open.find('>')? + 1];
    if !tag.contains("schema.skype.com/Reply") {
        return None;
    }
    attr_values(tag, "itemid").into_iter().next()?.parse().ok()
}

/// `properties` with the `qtdMsgs` of the reply `html` is, where it is
/// one and they name none.
pub fn with_quoted_messages(mut properties: serde_json::Value, html: &str) -> serde_json::Value {
    if let (Some(held), Some(quoted)) = (properties.as_object_mut(), quoted_messages(html)) {
        held.entry("qtdMsgs").or_insert(serde_json::Value::String(quoted));
    }
    properties
}

/// Split a Teams reply body into the quoted message and the reply itself.
/// Messages without a reply quote come back unchanged with `None`.
pub fn split_reply(html: &str) -> (String, Option<ReplyContext>) {
    const OPEN: &str = "<blockquote";
    const CLOSE: &str = "</blockquote>";
    let Some(start) = html.find(OPEN) else { return (html.to_string(), None) };
    let Some(tag_end) = html[start..].find('>') else { return (html.to_string(), None) };
    let tag = &html[start..start + tag_end + 1];
    if !tag.contains("schema.skype.com/Reply") {
        return (html.to_string(), None);
    }
    let inner_start = start + tag_end + 1;
    let Some(close) = html[inner_start..].find(CLOSE) else { return (html.to_string(), None) };
    let inner = &html[inner_start..inner_start + close];
    let author_tag = inner.find("<strong").and_then(|i| {
        let end = inner[i..].find("</strong>")?;
        Some(&inner[i..i + end])
    });
    let author = author_tag.map(html_to_text).unwrap_or_default().trim().to_string();
    let author_id = author_tag
        .and_then(|t| attr_values(t, "itemid").into_iter().next())
        .and_then(|mri| mri.strip_prefix("8:orgid:").map(str::to_string));
    let preview = inner
        .find("itemprop=\"preview\"")
        .and_then(|i| {
            let from = inner[i..].find('>')? + i + 1;
            let to = inner[from..].find("</p>")? + from;
            Some(&inner[from..to])
        })
        .map(html_to_text)
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let end = inner_start + close + CLOSE.len();
    let mut rest = String::with_capacity(html.len());
    rest.push_str(&html[..start]);
    rest.push_str(&html[end..]);
    let rest = rest.trim_start_matches(['\r', '\n']).to_string();
    (rest, Some(ReplyContext { author, author_id, preview, quote: html[start..end].to_string() }))
}

/// One-line sidebar preview of a message body.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Preview {
    pub icon: Option<PreviewIcon>,
    pub text: String,
}

impl Preview {
    /// One-line sidebar preview when the service's `messageType` is known.
    /// System, call, recording, and transcript events get readable labels
    /// (never prefixed with "You: ") and never dump raw or escaped JSON/XML.
    pub fn for_message(message_type: Option<&str>, content: &str, from_me: bool) -> Preview {
        if let Some(kind) = message_type {
            if let Some(preview) = Preview::of_system_type(kind, content) {
                return preview;
            }
        }
        Preview::line(content, from_me)
    }

    /// The message's text, or, when it has none, what it carries instead
    /// ("Image", the emoji of an emoji-only message, "GIF", "File"), the way
    /// the Teams client describes it. `from_me` adds the "You: " prefix; the
    /// line is capped at 80 characters.
    pub fn line(html: &str, from_me: bool) -> Preview {
        if let Some(p) = Preview::system_preview(html) {
            return p;
        }
        let prefix = if from_me { "You: " } else { "" };
        let mut p = Preview::of(html);
        // Nothing to show (a deleted message comes back with empty content):
        // an empty line, not a bare "You:", so the row can be filled from
        // what is left of the chat's history.
        if p.text.is_empty() && p.icon.is_none() {
            return p;
        }
        let mut s = format!("{prefix}{}", p.text);
        if s.chars().count() > 80 {
            s = s.chars().take(80).collect::<String>() + "…";
        }
        p.text = s;
        p
    }

    /// Recognize Teams system, call, recording, and transcript payloads from
    /// their body alone (including double-escaped JSON strings like
    /// `{\"scopeId\":\"...\",\"storageId\":\"...\"}` or truncated cached
    /// copies). Returns `None` for ordinary user messages.
    pub fn system_preview(raw: &str) -> Option<Preview> {
        let text = |t: &str| Preview { icon: None, text: t.to_string() };
        // Recording cards' inner text is "<title>Play"; name them instead.
        if raw.contains("Video.2/CallRecording") {
            let label = if raw.contains("status=\"Initial\"") { "Recording started" } else { "Meeting recording" };
            return Some(Preview { icon: Some(PreviewIcon::Video), text: label.to_string() });
        }
        // Membership and topic change markup carries ids, not words.
        if raw.contains("<addmember>") {
            return Some(text("Someone was added to the chat"));
        }
        if raw.contains("<deletemember>") {
            return Some(text("Someone left the chat"));
        }
        if raw.contains("<topicupdate>") {
            return Some(text("Chat renamed"));
        }
        if raw.contains("<historydisclosedupdate>")
            || raw.contains("<joiningenabledupdate>")
            || raw.contains("<memberjoined>")
        {
            return Some(Preview::default());
        }
        if raw.contains("<partlist")
            || (raw.contains("<callId>")
                && (raw.contains("<conversationUrl>")
                    || raw.contains("<ended/>")
                    || raw.contains("<meetingDetails>")))
        {
            let label = if raw.contains("<ended/>") || raw.contains("callEnded") {
                "Meeting ended"
            } else {
                "Meeting started"
            };
            return Some(text(label));
        }
        system_json_preview(raw)
    }

    fn of_system_type(kind: &str, content: &str) -> Option<Preview> {
        let text = |t: &str| Preview { icon: None, text: t.to_string() };
        match kind {
            "RichText/Html" | "Text" | "RichText/Media_Card" => None,
            "RichText/Media_CallRecording" => {
                let label = if content.contains("status=\"Initial\"") {
                    "Recording started"
                } else {
                    "Meeting recording"
                };
                Some(Preview { icon: Some(PreviewIcon::Video), text: label.to_string() })
            }
            "RichText/Media_CallTranscript" => {
                if let Some((map, _)) = parse_maybe_escaped_json_object(content.trim()) {
                    if map.get("isDeleted").and_then(serde_json::Value::as_bool) == Some(true) {
                        return Some(Preview::default());
                    }
                }
                Some(text("Meeting transcript"))
            }
            "Event/Call" => {
                let label = if content.contains("<ended/>") || content.contains("callEnded") {
                    "Meeting ended"
                } else {
                    "Meeting started"
                };
                Some(text(label))
            }
            "ThreadActivity/AddMember" => Some(text("Someone was added to the chat")),
            "ThreadActivity/DeleteMember" => Some(text("Someone left the chat")),
            "ThreadActivity/TopicUpdate" => Some(text("Chat renamed")),
            other
                if other.starts_with("ThreadActivity/")
                    || other.starts_with("Event/")
                    || other.starts_with("Control/")
                    || other.starts_with("Meeting/")
                    || other.starts_with("RichText/Media_") =>
            {
                if let Some(p) = Preview::system_preview(content) {
                    return Some(p);
                }
                let trimmed = content.trim();
                if trimmed.is_empty() || looks_like_json_blob(trimmed) || trimmed.starts_with('<') {
                    Some(Preview::default())
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn of(html: &str) -> Preview {
        let text = |t: &str| Preview { icon: None, text: t.to_string() };
        // A reply previews as what was said, not what it quotes.
        let (html, _) = split_reply(html);
        let html = html.as_str();
        if html.contains("SWIFT.1") && html.contains("<Swift ") {
            return text(&html_to_text(&cards::message(html)).replace('\n', " "));
        }
        if let Some(p) = Preview::system_preview(html) {
            return p;
        }
        let plain = html_to_text(html).replace('\n', " ");
        let plain = plain.trim();
        if !plain.is_empty() {
            return text(plain);
        }
        let lower = html.to_lowercase();
        // Emoji-only: Teams puts the emoji character in the img's alt.
        if lower.contains("/emoticons/") {
            let alts: Vec<String> = attr_values(html, "alt").into_iter().filter(|a| !a.is_empty()).collect();
            if !alts.is_empty() {
                return text(&alts.join(""));
            }
        }
        if lower.contains("giphy") {
            return text("GIF");
        }
        let images = lower.matches("<img").count();
        if images > 0 {
            let label = if images > 1 { format!("{images} images") } else { "Image".to_string() };
            return Preview { icon: Some(PreviewIcon::Image), text: label };
        }
        if lower.contains("<attachment") || lower.contains("schema.skype.com/file") {
            return Preview { icon: Some(PreviewIcon::File), text: "File".to_string() };
        }
        Preview::default()
    }
}

fn looks_like_json_blob(s: &str) -> bool {
    let t = s.trim();
    t.starts_with("{\\\"")
        || (t.starts_with('{') && t.ends_with('}'))
        || (t.starts_with('[') && t.ends_with(']'))
        || t.starts_with("\"{")
}

/// Parse a raw JSON object (`{"k":"v"}`) or Teams' double-escaped JSON object
/// (`{\"k\":\"v\"}`). Returns `(object_map, was_escaped)`.
fn parse_maybe_escaped_json_object(raw: &str) -> Option<(serde_json::Map<String, serde_json::Value>, bool)> {
    let t = raw.trim();
    if t.starts_with('{') && t.ends_with('}') {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(t) {
            return Some((map, false));
        }
    }
    if t.starts_with("{\\\"") {
        let quoted = format!("\"{t}\"");
        if let Ok(unescaped) = serde_json::from_str::<String>(&quoted) {
            if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&unescaped) {
                return Some((map, true));
            }
        }
    }
    None
}

/// Recognize Teams meeting/recording/transcript system JSON payloads (raw,
/// double-escaped, or truncated double-escaped from an older sidebar cache).
/// Leaves ordinary user-pasted JSON snippets untouched.
fn system_json_preview(raw: &str) -> Option<Preview> {
    let t = raw.trim();
    if !t.starts_with('{') {
        return None;
    }
    if let Some((map, escaped)) = parse_maybe_escaped_json_object(t) {
        if map.contains_key("recordingId")
            || map.contains_key("recordingStatus")
            || map.contains_key("callRecordingId")
            || map.contains_key("amsDocumentId")
        {
            return Some(Preview { icon: Some(PreviewIcon::Video), text: "Meeting recording".to_string() });
        }
        let is_transcript = map.contains_key("transcriptId")
            || map.contains_key("transcriptUrl")
            || map.contains_key("callTranscriptId")
            || (map.contains_key("scopeId")
                && (map.contains_key("storageId")
                    || map.contains_key("callId")
                    || map.contains_key("meetingOrganizerId")
                    || map.contains_key("meetingTenantId")
                    || map.contains_key("isExportedToOdsp")));
        if is_transcript {
            if map.get("isDeleted").and_then(serde_json::Value::as_bool) == Some(true) {
                return Some(Preview::default());
            }
            return Some(Preview { icon: None, text: "Meeting transcript".to_string() });
        }
        if escaped {
            if map.contains_key("callId")
                || map.contains_key("meetingId")
                || map.contains_key("meetingOrganizerId")
                || map.contains_key("iCalUid")
            {
                return Some(Preview { icon: None, text: "Meeting update".to_string() });
            }
            return Some(Preview::default());
        }
        return None;
    }
    // Truncated backslash-escaped JSON (e.g. 80-char cached sidebar preview).
    if t.starts_with("{\\\"") {
        if t.contains("\\\"recordingId\\\"")
            || t.contains("\\\"recordingStatus\\\"")
            || t.contains("\\\"callRecordingId\\\"")
        {
            return Some(Preview { icon: Some(PreviewIcon::Video), text: "Meeting recording".to_string() });
        }
        if t.contains("\\\"scopeId\\\"") || t.contains("\\\"transcriptId\\\"") {
            return Some(Preview { icon: None, text: "Meeting transcript".to_string() });
        }
        if t.contains("\\\"callId\\\"") || t.contains("\\\"meetingId\\\"") {
            return Some(Preview { icon: None, text: "Meeting update".to_string() });
        }
        return Some(Preview::default());
    }
    None
}

/// Values of every `name="…"` attribute in `html`, in order.
pub fn attr_values(html: &str, name: &str) -> Vec<String> {
    let needle = format!("{name}=\"");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(&needle) {
        rest = &rest[i + needle.len()..];
        let Some(end) = rest.find('"') else { break };
        out.push(rest[..end].to_string());
        rest = &rest[end..];
    }
    out
}

/// Whether a `style` declaration forces a colour on the text or behind
/// it, and what colour.
fn forced_color(declaration: &str) -> Option<&str> {
    let (name, value) = declaration.split_once(':')?;
    let value = value.trim();
    let forces = matches!(name.trim().to_ascii_lowercase().as_str(), "color" | "background-color" | "background");
    let names_none = matches!(value.to_ascii_lowercase().as_str(), "" | "inherit" | "initial" | "unset" | "transparent" | "currentcolor" | "none");
    (forces && !names_none).then_some(value)
}

/// The red the official client's font colour writes (Augie's own test
/// message of 2026-12-10, `<span style="color:#B6424C">`): what the box's
/// `==words==` go out as, to set an answer apart from what it answers,
/// and the one colour the transcript draws, in its own red.
pub const RED: &str = "#B6424C";

/// Whether a tag's `style` colours its text [`RED`] and nothing else.
pub fn is_red(style: &str) -> bool {
    let mut colors = style.split(';').filter_map(forced_color_decl);
    matches!((colors.next(), colors.next()), (Some(("color", value)), None) if value.eq_ignore_ascii_case(RED))
}

/// A declaration that forces a colour: its property and its value.
fn forced_color_decl(decl: &str) -> Option<(&'static str, &str)> {
    let (name, _) = decl.split_once(':')?;
    let value = forced_color(decl)?;
    Some((if name.trim().eq_ignore_ascii_case("color") { "color" } else { "background" }, value))
}

/// The colours a message's markup forces on its text or behind it (a
/// `color` or `background-color` in a `style`), each once, as written.
/// The transcript draws none of them, so a message that is near-white on
/// a colleague's light theme reads here like any other: text copied out
/// of a dark app and pasted into the phone's Teams keeps that app's text
/// colour (2026-11-20, four of Augie's own).
pub fn forced_colors(html: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        let Some(close) = rest[open..].find('>').map(|i| open + i) else { break };
        let tag = &rest[open..=close];
        rest = &rest[close + 1..];
        let Some((from, to)) = tag_style(tag) else { continue };
        // (The red is drawn, so it is no colour forced unseen.)
        if is_red(&tag[from..to]) {
            continue;
        }
        for color in tag[from..to].split(';').filter_map(forced_color) {
            if !out.iter().any(|seen| seen == color) {
                out.push(color.to_string());
            }
        }
    }
    out
}

/// Where a tag's `style` value is in it.
fn tag_style(tag: &str) -> Option<(usize, usize)> {
    const STYLE: &str = " style=\"";
    let from = tag.find(STYLE)? + STYLE.len();
    Some((from, from + tag[from..].find('"')?))
}

/// `html` with no colour forced on its text or behind it (see
/// [`forced_colors`]): those declarations out of each tag's `style`, and
/// the `style` out of a tag it leaves none in. Nothing else changes.
pub fn without_forced_colors(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        let Some(close) = rest[open..].find('>').map(|i| open + i) else { break };
        out.push_str(&rest[..open]);
        let tag = &rest[open..=close];
        rest = &rest[close + 1..];
        match tag_style(tag) {
            Some((from, to)) if !is_red(&tag[from..to]) && tag[from..to].split(';').any(|d| forced_color(d).is_some()) => {
                let kept: Vec<&str> = tag[from..to].split(';').filter(|d| !d.trim().is_empty() && forced_color(d).is_none()).collect();
                // (The attribute begins at the blank before `style="`.)
                let attribute = from - " style=\"".len();
                out.push_str(&tag[..attribute]);
                if !kept.is_empty() {
                    out.push_str(&format!(" style=\"{}\"", kept.join(";")));
                }
                out.push_str(&tag[to + 1..]);
            }
            _ => out.push_str(tag),
        }
    }
    out.push_str(rest);
    out
}

/// Escape text for embedding in message HTML.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The composer's markdown-lite, rendered to the HTML Teams speaks:
/// `**bold**`, `*italic*` / `_italic_`, `~~strikethrough~~`, `` `code` ``,
/// and bare `http(s)://` URLs become links. Everything unmatched stays
/// literal, and URLs are never reformatted (underscores in a link are part
/// of the link, not italics).
pub fn compose_html(text: &str) -> String {
    wrap_blocks(&compose_body(text))
}

/// Whether a line of the box's text is a quote's, as the send takes it
/// (`classify`, which reads the line escaped): `> ` after any indent, or a
/// `>` alone, a blank line inside a quote.
fn is_quote_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("> ") || trimmed == ">"
}

/// The quotes in the box's `text` as the send will make them: each run of
/// `> ` lines, from its first line's start to its last line's end, outside
/// fenced code (whose lines are the code's). What the box draws as a quote
/// while it is typed.
pub fn quote_runs(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let (mut base, mut rest) = (0, text);
    loop {
        let block = fenced_block(rest);
        let plain = block.map_or(rest, |(before, ..)| before);
        let (mut at, mut open) = (base, None::<std::ops::Range<usize>>);
        for line in plain.split('\n') {
            let end = at + line.len();
            match (&mut open, is_quote_line(line)) {
                (Some(run), true) => run.end = end,
                (None, true) => open = Some(at..end),
                (_, false) => runs.extend(open.take()),
            }
            at = end + 1;
        }
        runs.extend(open);
        match block {
            Some((.., after)) => {
                base += rest.len() - after.len();
                rest = after;
            }
            None => return runs,
        }
    }
}

/// `lines` as one quote: `> ` before each, a `>` alone for a blank line
/// between two of them (so the quote stays one block), and a line that is
/// a quote's already left as it is. Blank lines before the first words
/// and after the last stay blank.
fn quoted_lines(lines: &[&str]) -> Vec<String> {
    let worded = |line: &&str| !line.trim().is_empty();
    let (first, last) = (lines.iter().position(worded), lines.iter().rposition(worded));
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| match (first, last) {
            _ if is_quote_line(line) => line.to_string(),
            (Some(first), Some(last)) if i >= first && i <= last => {
                if line.trim().is_empty() {
                    ">".to_owned()
                } else {
                    format!("> {line}")
                }
            }
            _ => line.to_string(),
        })
        .collect()
}

/// Whether words copied from a message and pasted into the box are being
/// quoted rather than used: more than one line of them, or a sentence (six
/// words). A name, a link, a number or a command copied out of a message
/// is pasted to be used, and stays as it is.
pub fn reads_as_quote(text: &str) -> bool {
    text.lines().filter(|line| !line.trim().is_empty()).count() > 1 || text.split_whitespace().count() >= 6
}

/// `text` (words copied from a message) as the box's quote of it: every
/// line a `> ` line, the blank lines around it dropped.
pub fn as_quote(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.trim_matches('\n').split('\n').collect();
    quoted_lines(&lines).join("\n")
}

/// The box's `text` with the lines `a..b` touches made a quote, or, where
/// every one of them that has words is a quote's already, made ordinary
/// again; and the selection that takes those lines in whole. A selection
/// that ends at a line's start does not touch that line.
pub fn toggle_quote(text: &str, a: usize, b: usize) -> (String, (usize, usize)) {
    let b = if b > a && text[..b].ends_with('\n') { b - 1 } else { b };
    let start = text[..a].rfind('\n').map_or(0, |i| i + 1);
    let end = text[b..].find('\n').map_or(text.len(), |i| b + i);
    let lines: Vec<&str> = text[start..end].split('\n').collect();
    let mut worded = lines.iter().filter(|line| !line.trim().is_empty()).peekable();
    let quoted = worded.peek().is_some() && worded.all(|line| is_quote_line(line));
    let changed = if quoted {
        lines.iter().map(|line| without_quote_mark(line)).collect()
    } else {
        quoted_lines(&lines)
    }
    .join("\n");
    let selection = (start, start + changed.len());
    (format!("{}{changed}{}", &text[..start], &text[end..]), selection)
}

/// `line` without the `>` that makes it a quote's, its indent kept.
fn without_quote_mark(line: &str) -> String {
    let words = line.trim_start();
    let indent = &line[..line.len() - words.len()];
    match words.strip_prefix("> ").or_else(|| words.strip_prefix('>')) {
        Some(rest) => format!("{indent}{rest}"),
        None => line.to_string(),
    }
}

/// `text` as the box would hold it with no quote in it: each line the box
/// would draw and send as a quote's ([`quote_runs`]) loses its `>`. What
/// a plain paste puts in, so that words copied as a quote go in as words.
pub fn unquoted(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let runs = quote_runs(&text);
    let mut at = 0;
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let start = at;
            at += line.len() + 1;
            if runs.iter().any(|run| run.contains(&start)) { without_quote_mark(line) } else { line.to_owned() }
        })
        .collect();
    lines.join("\n")
}

/// A line of the formatted body: a list item with its nesting level, or
/// ordinary text.
enum Line<'a> {
    Item { level: usize, marker: Marker, text: &'a str },
    /// A `> ` line: part of a quote.
    Quote(&'a str),
    /// A code block: already markup, kept as it is.
    Block(&'a str),
    Text(&'a str),
}

/// What starts a list item: a bullet, or the number typed before it.
#[derive(Clone, Copy)]
enum Marker {
    Bullet,
    Number(u64),
}

fn classify(line: &str) -> Line<'_> {
    let trimmed = line.trim_start();
    let indent = line.len() - trimmed.len();
    let level = indent / 2;
    if let Some(text) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
        return Line::Item { level, marker: Marker::Bullet, text };
    }
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        if let Some(text) = trimmed[digits..].strip_prefix(". ").or_else(|| trimmed[digits..].strip_prefix(") ")) {
            // (A run of digits past any number is no item's.)
            if let Ok(number) = trimmed[..digits].parse() {
                return Line::Item { level, marker: Marker::Number(number), text };
            }
        }
    }
    // The body is escaped by now: a `>` reads `&gt;`.
    if let Some(text) = trimmed.strip_prefix("&gt; ").or_else(|| (trimmed == "&gt;").then_some("")) {
        return Line::Quote(text);
    }
    if line.starts_with(CODE_BLOCK_START) {
        return Line::Block(line);
    }
    Line::Text(line)
}

/// Group the formatted body's lines into blocks, as the official client
/// sends them: a run of `- ` (or `* `) lines is a bulleted list and `1. `
/// lines a numbered one, nested two spaces per level, a run of `> ` lines
/// a quote (the official client's Quote formatting, a `<blockquote>`), and
/// the rest is a paragraph with a line break per newline.
///
/// A list stands off from what is above and below it wherever it is
/// drawn, the official client's message box included (seen 2026-11-30),
/// so one blank line before a list and one after it are that gap as the
/// plain box shows it, not lines of the message: they are not sent. Any
/// more there are empty paragraphs, as the official client sends a blank
/// line (a line break ending a paragraph would not be drawn).
///
/// A numbered list's markup carries no numbers: it counts from 1 wherever
/// it is. So numbered lines are lists only if every list they make shows
/// the numbers typed (see `shown_as_typed`); where one would not (numbered
/// headings with lines between them were each a list of one that read
/// "1."), every numbered line of the message goes as the text typed, so
/// its numbers read one way throughout.
fn wrap_blocks(body: &str) -> String {
    match blocks(body, true) {
        (html, true) => html,
        (_, false) => blocks(body, false).0,
    }
}

/// The body's blocks, numbered lines as lists or (`number_lists` off) as
/// text, and whether every numbered list shows the numbers typed.
fn blocks(body: &str, number_lists: bool) -> (String, bool) {
    let mut out = String::new();
    let mut as_typed = true;
    let mut paragraph: Vec<&str> = Vec::new();
    let mut quote: Vec<&str> = Vec::new();
    let mut items: Vec<(usize, Marker, String)> = Vec::new();
    // A line's indent is kept as typed (markup folds plain blanks away,
    // and a list answered line by line lost its nesting, 2026-12-10).
    let indented = |line: &&str| {
        let words = line.trim_start_matches(' ');
        format!("{}{words}", "&nbsp;".repeat(line.len() - words.len()))
    };
    let flush_paragraph = |out: &mut String, paragraph: &mut Vec<&str>| {
        if !paragraph.is_empty() {
            out.push_str("<p>");
            out.push_str(&paragraph.iter().map(indented).collect::<Vec<_>>().join("<br>"));
            out.push_str("</p>");
            paragraph.clear();
        }
    };
    let flush_quote = |out: &mut String, quote: &mut Vec<&str>| {
        if !quote.is_empty() {
            out.push_str("<blockquote><p>");
            out.push_str(&quote.iter().map(indented).collect::<Vec<_>>().join("<br>"));
            out.push_str("</p></blockquote>");
            quote.clear();
        }
    };
    let mut flush_list = |out: &mut String, items: &mut Vec<(usize, Marker, String)>| {
        if !items.is_empty() {
            let (html, shown) = render_list(items);
            out.push_str(&html);
            as_typed &= shown;
            items.clear();
        }
    };
    const BLANK: &str = "<p>&nbsp;</p>";
    // The blank lines since a list ended, while nothing else has followed it.
    let mut after_list: Option<usize> = None;
    for line in body.split('\n') {
        let line_is = match classify(line) {
            Line::Item { marker: Marker::Number(_), .. } if !number_lists => Line::Text(line),
            line_is => line_is,
        };
        match line_is {
            Line::Item { level, marker, text } => {
                if items.is_empty() {
                    // The blank lines right above the list: one is its gap
                    // (and one more the gap of a list right above them).
                    let above = paragraph.iter().rev().take_while(|line| line.trim().is_empty()).count();
                    paragraph.truncate(paragraph.len() - above);
                    let gaps = if paragraph.is_empty() && after_list.is_some() { 2 } else { 1 };
                    flush_paragraph(&mut out, &mut paragraph);
                    out.push_str(&BLANK.repeat((above + after_list.take().unwrap_or(0)).saturating_sub(gaps)));
                }
                flush_quote(&mut out, &mut quote);
                items.push((level, marker, text.to_owned()));
            }
            Line::Quote(text) => {
                flush_paragraph(&mut out, &mut paragraph);
                flush_list(&mut out, &mut items);
                out.push_str(&BLANK.repeat(after_list.take().unwrap_or(0).saturating_sub(1)));
                quote.push(text);
            }
            Line::Block(html) => {
                flush_paragraph(&mut out, &mut paragraph);
                flush_list(&mut out, &mut items);
                out.push_str(&BLANK.repeat(after_list.take().unwrap_or(0).saturating_sub(1)));
                flush_quote(&mut out, &mut quote);
                out.push_str(html);
            }
            Line::Text(text) => {
                // A line right under an item and indented past its marker
                // is more of that item (an answer under a point of a
                // list): the list goes on, its numbers and nesting whole.
                let words = text.trim_start_matches(' ');
                if let Some((level, _, item)) = items.last_mut() {
                    if !words.trim().is_empty() && text.len() - words.len() > *level * 2 {
                        item.push_str("<br>");
                        item.push_str(words);
                        continue;
                    }
                }
                if !items.is_empty() {
                    flush_list(&mut out, &mut items);
                    after_list = Some(0);
                }
                flush_quote(&mut out, &mut quote);
                match &mut after_list {
                    // Right under a list: its gap, then blank lines of the message.
                    Some(blank) if text.trim().is_empty() => *blank += 1,
                    Some(blank) => {
                        out.push_str(&BLANK.repeat(blank.saturating_sub(1)));
                        after_list = None;
                        paragraph.push(text);
                    }
                    None => paragraph.push(text),
                }
            }
        }
    }
    flush_list(&mut out, &mut items);
    flush_quote(&mut out, &mut quote);
    if out.is_empty() || !paragraph.is_empty() {
        flush_paragraph(&mut out, &mut paragraph);
        if out.is_empty() {
            out.push_str("<p></p>");
        }
    }
    (out, as_typed)
}

/// Whether a numbered list, which counts its items from 1, shows the
/// numbers typed for them: they were typed 1, 2, 3, or every one of them
/// 1 (the numbering left to the list).
fn shown_as_typed(numbers: &[u64]) -> bool {
    numbers.iter().all(|number| *number == 1) || numbers.iter().zip(1..).all(|(number, shown)| *number == shown)
}

/// A list being written: its tag, whether an item of it is open, and the
/// numbers typed for its items (none in a bulleted one).
struct OpenList {
    tag: &'static str,
    /// How deep its items were typed.
    level: usize,
    item_open: bool,
    numbers: Vec<u64>,
}

/// `<ul>`/`<ol>` markup for items in order, nesting by level (an item
/// typed deeper than the one above it is one list deeper, however far it
/// was indented), and whether every
/// numbered list among them shows the numbers typed.
fn render_list(items: &[(usize, Marker, String)]) -> (String, bool) {
    let mut out = String::new();
    let mut as_typed = true;
    // The open lists, outermost first.
    let mut stack: Vec<OpenList> = Vec::new();
    let close_item = |out: &mut String, stack: &mut Vec<OpenList>| {
        if let Some(list) = stack.last_mut() {
            if list.item_open {
                out.push_str("</li>");
                list.item_open = false;
            }
        }
    };
    let mut close_list = |out: &mut String, stack: &mut Vec<OpenList>| {
        close_item(out, stack);
        if let Some(list) = stack.pop() {
            out.push_str(&format!("</{}>", list.tag));
            as_typed &= shown_as_typed(&list.numbers);
        }
    };
    for (level, marker, text) in items {
        let (level, marker) = (*level, *marker);
        let tag = match marker {
            Marker::Bullet => "ul",
            Marker::Number(_) => "ol",
        };
        while stack.len() > 1 && stack[stack.len() - 2].level >= level {
            close_list(&mut out, &mut stack);
        }
        let deeper = stack.last().is_none_or(|list| level > list.level);
        let another = !deeper && stack.last().is_some_and(|list| list.tag != tag);
        if another {
            close_list(&mut out, &mut stack);
        }
        if deeper || another {
            out.push_str(&format!("<{tag}>"));
            stack.push(OpenList { tag, level, item_open: false, numbers: Vec::new() });
        } else {
            close_item(&mut out, &mut stack);
        }
        out.push_str("<li>");
        out.push_str(text);
        if let Some(list) = stack.last_mut() {
            list.level = level;
            list.item_open = true;
            if let Marker::Number(number) = marker {
                list.numbers.push(number);
            }
        }
    }
    while !stack.is_empty() {
        close_list(&mut out, &mut stack);
    }
    (out, as_typed)
}

/// A link's unfurled preview, from the message's `links` property (the
/// official client fills it in when a URL is composed).
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub description: String,
    /// The preview picture's URL when there is one; the service's own
    /// `urlp/v1/url/content?url=<picture>` mostly.
    pub image_url: String,
}

impl LinkPreview {
    /// The site, as the card's caption: the host without a leading "www.".
    pub fn site(&self) -> String {
        url::Url::parse(&self.url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
            .unwrap_or_default()
    }

    /// The picture the preview points at, unwrapped from the service's
    /// `content?url=` proxy when it is wrapped in one.
    pub fn picture_url(&self) -> Option<String> {
        if self.image_url.is_empty() {
            return None;
        }
        let inner = url::Url::parse(&self.image_url)
            .ok()
            .filter(|u| u.path().ends_with("/url/content"))
            .and_then(|u| u.query_pairs().find(|(k, _)| k == "url").map(|(_, v)| v.into_owned()));
        Some(inner.unwrap_or_else(|| self.image_url.clone()))
    }
}

/// The link previews a message carries: `properties.links` is a JSON array
/// (as a string) of `HyperLink`s; ones the sender turned off
/// (`previewenabled` false) or without a title have nothing to show.
pub fn parse_link_previews(properties: Option<&serde_json::Value>) -> Vec<LinkPreview> {
    let Some(raw) = properties.and_then(|p| p.get("links")).and_then(|f| f.as_str()) else { return Vec::new() };
    let Ok(serde_json::Value::Array(links)) = serde_json::from_str::<serde_json::Value>(raw) else { return Vec::new() };
    links
        .iter()
        .filter(|l| l.get("previewenabled").and_then(|v| v.as_bool()) != Some(false))
        .filter_map(|l| {
            let s = |p: &str| l.pointer(p).and_then(|v| v.as_str()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            let url = s("/url")?.replace("&amp;", "&");
            let title = s("/preview/title")?;
            Some(LinkPreview {
                url,
                title,
                description: s("/preview/description").unwrap_or_default(),
                image_url: s("/preview/previewurl").unwrap_or_default(),
            })
        })
        .collect()
}

/// The properties of a fetched message that an edit sends back as they
/// are held (see [`edit_properties`]): its title, importance, cards and
/// files.
pub fn kept_properties(properties: Option<&serde_json::Value>) -> serde_json::Map<String, serde_json::Value> {
    const KEPT: [&str; 5] = ["importance", "subject", "title", "cards", "files"];
    let Some(held) = properties.and_then(|p| p.as_object()) else { return serde_json::Map::new() };
    KEPT.iter().filter_map(|key| held.get(*key).map(|value| (key.to_string(), value.clone()))).collect()
}

/// What an edit sends as the message's properties. The service replaces a
/// message's properties with an edit's (one that sent `mentions` alone
/// took the message's `importance` off, 2026-11-13), so what the message
/// had goes back, as the official client sends it: `kept` (see
/// [`kept_properties`]), of its `links` the previews of the links the
/// edited body still has, and the mentions that body makes.
pub fn edit_properties(kept: &serde_json::Map<String, serde_json::Value>, links: Option<&str>, html: &str, mentions: Option<String>) -> serde_json::Value {
    let hrefs = composed_hrefs(html);
    let links: Vec<serde_json::Value> = links
        .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(raw).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|link| link.get("url").and_then(|u| u.as_str()).is_some_and(|url| hrefs.contains(&url.replace("&amp;", "&"))))
        .collect();
    let mut properties = kept.clone();
    properties.insert("links".into(), serde_json::Value::String(serde_json::Value::Array(links).to_string()));
    properties.insert("mentions".into(), serde_json::Value::String(mentions.unwrap_or_else(|| "[]".into())));
    // (A reply's quote stays vouched for: an edit's properties replace
    // the message's.)
    with_quoted_messages(serde_json::Value::Object(properties), html)
}

/// A `links` entry for a URL we composed, shaped as the official client
/// sends it: what `urlp/v1/url/info` said about the page.
pub fn link_property_entry(itemid: usize, url: &str, title: &str, description: &str, thumbnail: &str) -> serde_json::Value {
    serde_json::json!({
        "@type": "http://schema.skype.com/HyperLink",
        "itemid": itemid.to_string(),
        "url": url,
        "previewenabled": true,
        "preview": {
            "previewurl": if thumbnail.is_empty() {
                String::new()
            } else {
                format!("https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/content?url={}", urlencoding_lower(thumbnail))
            },
            "title": title,
            "description": description,
        }
    })
}

/// Percent-encoding with lower-case hex digits, the way the service writes
/// its own `content?url=` links.
fn urlencoding_lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02x}")),
        }
    }
    out
}

/// The URLs in composed HTML, in order: the `href`s our composer wrote.
pub fn composed_hrefs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<a href=\"") {
        let tail = &rest[i + "<a href=\"".len()..];
        let Some(end) = tail.find('"') else { break };
        let href = tail[..end].replace("&amp;", "&").replace("%22", "\"");
        if !out.contains(&href) {
            out.push(href);
        }
        rest = &tail[end..];
    }
    out
}

/// A file shared into a chat: the official client's file chiclet, from the
/// message's `files` property.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FileCard {
    pub name: String,
    /// The extension, lower case, without the dot.
    pub ext: String,
    /// The sharing link when there is one, else the file's own URL.
    pub url: String,
}

/// The files a message carries, from its `properties.files` (a JSON array
/// as a string).
pub fn parse_file_cards(properties: Option<&serde_json::Value>) -> Vec<FileCard> {
    let Some(raw) = properties.and_then(|p| p.get("files")).and_then(|f| f.as_str()) else { return Vec::new() };
    let Ok(serde_json::Value::Array(files)) = serde_json::from_str::<serde_json::Value>(raw) else { return Vec::new() };
    files
        .iter()
        .filter_map(|f| {
            let s = |p: &str| f.pointer(p).and_then(|v| v.as_str()).filter(|v| !v.is_empty()).map(str::to_string);
            let name = s("/fileName").or_else(|| s("/title"))?;
            let ext = s("/fileType")
                .or_else(|| s("/type"))
                .unwrap_or_else(|| name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default())
                .to_lowercase();
            let url = s("/fileInfo/shareUrl").or_else(|| s("/objectUrl")).or_else(|| s("/fileInfo/fileUrl")).unwrap_or_default();
            Some(FileCard { name, ext, url })
        })
        .collect()
}

/// One entry of a sent message's `files` property, as the official client
/// writes it for a file put in the sender's OneDrive.
pub fn file_property_entry(file: &crate::api::models::UploadedFile, site: &str, share_url: &str, share_id: &str) -> serde_json::Value {
    let site = format!("{}/", site.trim_end_matches('/'));
    let ext = file.name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    serde_json::json!({
        "@type": "http://schema.skype.com/File",
        "version": 2,
        "id": file.unique_id,
        "itemid": file.unique_id,
        "baseUrl": site,
        "type": ext,
        "title": file.name,
        "fileName": file.name,
        "fileType": ext,
        "state": "active",
        "objectUrl": file.web_url,
        "providerData": "",
        "fileInfo": {
            "itemId": null,
            "fileUrl": file.web_url,
            "siteUrl": site,
            "serverRelativeUrl": "",
            "shareUrl": share_url,
            "shareId": share_id,
        },
        "botFileProperties": {},
        "isUploadError": null,
        "progressComplete": null,
        "permissionScope": "anonymous",
        "filePreview": { "previewUrl": "", "previewHeight": 0, "previewWidth": 0 },
        "fileChicletState": { "serviceName": "p2p", "state": "active" },
        "sharepointIds": { "listId": null, "listItemUniqueId": file.unique_id, "siteId": file.site_id, "siteUrl": null, "webId": null },
    })
}

/// A made-up file name for an attachment, keeping only its extension:
/// seven characters from an alphabet without the letters that read as
/// each other (as Vencord's AnonymiseFileNames plugin does), so the name
/// the file had on this machine never leaves it.
pub fn anonymised_file_name(original: &str) -> String {
    const ALPHABET: &[u8] = b"0123456789bdfhjkmnpqrstvwxz";
    // (What follows a dot in a sentence is no extension: `Dr. Hartley`.)
    let ext = original
        .rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && (1..=10).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map_or("", |(stem, _)| &original[stem.strip_suffix(".tar").unwrap_or(stem).len()..]);
    let mut bits = rand::random::<u64>();
    let mut name = String::with_capacity(7 + ext.len());
    for _ in 0..7 {
        name.push(ALPHABET[(bits % ALPHABET.len() as u64) as usize] as char);
        bits /= ALPHABET.len() as u64;
    }
    name.push_str(ext);
    name
}

/// Someone named in a message being composed: `@name` in the text stands
/// for them until it's sent as a mention.
#[derive(Debug, Clone, PartialEq)]
pub struct Mention {
    pub name: String,
    /// `8:orgid:<object id>`.
    pub mri: String,
    /// The service's `mentionType`: `person` for someone picked here; a
    /// message being edited may name a `bot` or a `team` too, and goes
    /// back naming it as it did.
    pub kind: String,
}

impl Mention {
    pub fn person(name: impl Into<String>, mri: impl Into<String>) -> Self {
        Self { name: name.into(), mri: mri.into(), kind: "person".into() }
    }
}

/// One of a fetched message's mentions: which mention span of its body
/// (the span's `itemid`) stands for whom.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SentMention {
    pub itemid: String,
    pub mri: String,
    pub kind: String,
}

/// A message's mentions, from its `properties.mentions` (a JSON array as
/// a string: `[{"itemid":0,"mri":"8:orgid:…","mentionType":"person",…}]`).
pub fn parse_mentions(properties: Option<&serde_json::Value>) -> Vec<SentMention> {
    let Some(raw) = properties.and_then(|p| p.get("mentions")).and_then(|m| m.as_str()) else { return Vec::new() };
    let Ok(serde_json::Value::Array(mentions)) = serde_json::from_str::<serde_json::Value>(raw) else { return Vec::new() };
    mentions
        .iter()
        .filter_map(|m| {
            let itemid = match m.get("itemid")? {
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::String(s) => s.clone(),
                _ => return None,
            };
            let mri = m.get("mri")?.as_str()?.to_string();
            let kind = m.get("mentionType").and_then(|k| k.as_str()).unwrap_or("person").to_string();
            Some(SentMention { itemid, mri, kind })
        })
        .collect()
}

/// Where each `@name` of `mentions` stands in `text`: the range of the
/// `@` and the name, and which mention it is. The longest name wins where
/// one is a prefix of another (`@Julian Ashford` over `@Julian`).
pub fn mention_spans(text: &str, mentions: &[Mention]) -> Vec<(std::ops::Range<usize>, usize)> {
    let mut by_length: Vec<(usize, &Mention)> = mentions.iter().enumerate().collect();
    by_length.sort_by_key(|(_, m)| std::cmp::Reverse(m.name.len()));
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find('@').map(|i| i + from) {
        let after = &text[i + 1..];
        match by_length.iter().find(|(_, m)| !m.name.is_empty() && after.starts_with(m.name.as_str())) {
            Some((ix, m)) => {
                let end = i + 1 + m.name.len();
                out.push((i..end, *ix));
                from = end;
            }
            None => from = i + 1,
        }
    }
    out
}

/// `text` as message HTML with each `@name` of `mentions` as the official
/// client's mention span, and the `mentions` property naming them (None
/// when no one was mentioned after all).
pub fn compose_html_mentions(text: &str, mentions: &[Mention]) -> (String, Option<String>) {
    if mentions.is_empty() {
        return (compose_html(text), None);
    }
    let mut out = String::new();
    let mut used: Vec<serde_json::Value> = Vec::new();
    let mut rest_from = 0;
    for (range, ix) in mention_spans(text, mentions) {
        let m = &mentions[ix];
        out.push_str(&compose_body(&text[rest_from..range.start]));
        let n = used.len();
        out.push_str(&format!(
            "<span itemtype=\"http://schema.skype.com/Mention\" itemscope=\"\" itemid=\"{n}\">{}</span>",
            escape(&m.name)
        ));
        used.push(serde_json::json!({
            "itemid": n,
            "mri": m.mri,
            "mentionType": m.kind,
            "displayName": m.name,
        }));
        rest_from = range.end;
    }
    out.push_str(&compose_body(&text[rest_from..]));
    let html = wrap_blocks(&out);
    let property = (!used.is_empty()).then(|| serde_json::Value::Array(used).to_string());
    (html, property)
}

/// The formatted body of `text`: fenced code blocks, then code spans,
/// links and marks, line breaks still as newlines (a code block is one
/// line of the body, its own breaks as `<br>`).
fn compose_body(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, language, code, after)) = fenced_block(rest) {
        out.push_str(&compose_inline(before));
        out.push_str(&code_block_html(language, code));
        if !after.is_empty() {
            out.push('\n');
        }
        rest = after;
    }
    out.push_str(&compose_inline(rest));
    out
}

/// The first fenced code block of `text`: the text before it, its
/// language (the rest of the opening line, empty when none), its code and
/// the text after it. A fence is three backticks starting a line, closed
/// by three on a line of their own; an unclosed one is ordinary text.
fn fenced_block(text: &str) -> Option<(&str, &str, &str, &str)> {
    let mut from = 0;
    loop {
        let start = from + text[from..].find("```")?;
        if start == 0 || text[..start].ends_with('\n') {
            let line_end = text[start..].find('\n').map(|i| start + i);
            let language = line_end.map(|end| text[start + 3..end].trim()).unwrap_or("");
            if let Some(line_end) = line_end.filter(|_| !language.contains('`') && !language.contains(char::is_whitespace)) {
                // The closing fence: a line of three backticks and
                // nothing else.
                let body = &text[line_end + 1..];
                let mut at = 0;
                loop {
                    let eol = body[at..].find('\n').map_or(body.len(), |i| at + i);
                    if body[at..eol].trim_end() == "```" {
                        let code = body[..at].strip_suffix('\n').unwrap_or("");
                        let after = body.get(eol + 1..).unwrap_or("");
                        return Some((&text[..start], language, code, after));
                    }
                    if eol == body.len() {
                        break;
                    }
                    at = eol + 1;
                }
            }
        }
        from = start + 3;
    }
}

/// A code block as the official client sends one: its editor placeholder
/// paragraph, then `<pre class="language-x">` with the code's spaces as
/// `&nbsp;` and its line breaks as `<br>` (captured 2026-10-12).
fn code_block_html(language: &str, code: &str) -> String {
    let language = if language.is_empty() { "plaintext" } else { language };
    let id = format!("codeBlockEditor-{}", uuid::Uuid::new_v4());
    let code = escape(code).replace(' ', "&nbsp;").replace('\n', "<br>");
    format!(
        "<p itemtype=\"http://schema.skype.com/CodeBlockEditor\" id=\"{id}\">&nbsp;</p>\
         <pre class=\"language-{language} skipProofing\" itemid=\"{id}\" spellcheck=\"false\"><code>{code}</code></pre>"
    )
}

/// Marks the composer put on the start of a line that is a block of its
/// own, not paragraph text.
const CODE_BLOCK_START: &str = "<p itemtype=\"http://schema.skype.com/CodeBlockEditor\"";

/// Code spans, links and marks of a stretch of text with no fenced block.
fn compose_inline(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    // Code spans first: nothing inside them formats.
    while let Some(i) = rest.find('`') {
        if let Some(j) = rest[i + 1..].find('`').filter(|j| *j > 0) {
            out.push_str(&linkify(&rest[..i]));
            out.push_str("<code>");
            out.push_str(&escape(&rest[i + 1..i + 1 + j]));
            out.push_str("</code>");
            rest = &rest[i + j + 2..];
        } else {
            break;
        }
    }
    out.push_str(&linkify(rest));
    out
}

/// A `[label](http…)` link at the start of `s`: its label, its url and
/// its length.
fn markdown_link(s: &str) -> Option<(&str, &str, usize)> {
    let inner = s.strip_prefix('[')?;
    let close = inner.find("](")?;
    let label = &inner[..close];
    if label.is_empty() || label.contains('\n') || label.contains('[') {
        return None;
    }
    let after = &inner[close + 2..];
    let word = &after[..after.find(char::is_whitespace).unwrap_or(after.len())];
    let mut open = 1;
    let balanced = word.bytes().position(|b| {
        open += i32::from(b == b'(') - i32::from(b == b')');
        open == 0
    });
    let end = balanced.or_else(|| after.find(')'))?;
    let url = &after[..end];
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains(char::is_whitespace) {
        return None;
    }
    Some((label, url, 1 + close + 2 + end + 1))
}

/// The URL `tail` starts with, and where the word it is in ends: the
/// punctuation after it is the sentence's, and so is a `)` that nothing in
/// the URL opened.
fn bare_url(tail: &str) -> (&str, usize) {
    let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
    let mut url = &tail[..end];
    loop {
        url = url.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        match url.strip_suffix(')') {
            Some(inner) if url.matches(')').count() > url.matches('(').count() => url = inner,
            _ => return (url, end),
        }
    }
}

/// Split out URLs (left untouched, wrapped in `<a>`) and `[label](url)`
/// links (as a pasted link reads back in markdown), format the rest.
fn linkify(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    loop {
        // A markdown link first, when one comes before any bare URL.
        if let Some(open) = rest.find('[') {
            if let Some((label, url, len)) = markdown_link(&rest[open..]) {
                let bare_before = rest[..open].contains("http://") || rest[..open].contains("https://");
                if !bare_before {
                    out.push_str(&marks(&rest[..open]));
                    let href = escape(url).replace('"', "%22");
                    out.push_str(&format!("<a href=\"{href}\">{}</a>", marks(label)));
                    rest = &rest[open + len..];
                    continue;
                }
            }
        }
        let start = match (rest.find("http://"), rest.find("https://")) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let Some(i) = start else { break };
        out.push_str(&marks(&rest[..i]));
        let tail = &rest[i..];
        let (url, end) = bare_url(tail);
        if url.len() <= "https://".len() {
            // A bare scheme with nothing after it: not a link.
            out.push_str(&marks(&tail[..end]));
            rest = &tail[end..];
            continue;
        }
        let href = escape(url).replace('"', "%22");
        out.push_str(&format!("<a href=\"{href}\">{href}</a>"));
        rest = &tail[url.len()..];
    }
    out.push_str(&marks(rest));
    out
}

fn marks(s: &str) -> String {
    // Discord's ordering: the longest marker wins, so *** is bold italic and
    // __ is underline before _ can read as italics.
    let s = escape(s);
    let s = wrap_pairs(&s, "***", "<strong><em>", "</em></strong>", false);
    let s = wrap_pairs(&s, "**", "<strong>", "</strong>", false);
    let s = wrap_pairs(&s, "~~", "<s>", "</s>", false);
    let s = wrap_pairs(&s, "__", "<u>", "</u>", false);
    // Red, as the official client's font colour writes it. At a word's
    // edge only: `a == b` and `x==1` stay as typed.
    let s = wrap_pairs(&s, "==", &format!("<span style=\"color:{RED}\">"), "</span>", true);
    let s = wrap_pairs(&s, "_", "<em>", "</em>", true);
    wrap_pairs(&s, "*", "<em>", "</em>", false)
}

/// Wrap `delim`-delimited spans in `open`/`close` tags: an opener has
/// content right after it, a closer content right before it, and unmatched
/// delimiters stay literal. With `word_bound`, a delimiter inside a word
/// never opens or closes (snake_case survives).
fn wrap_pairs(s: &str, delim: &str, open_tag: &str, close_tag: &str, word_bound: bool) -> String {
    let mut out = String::new();
    let mut open: Option<usize> = None;
    let mut i = 0;
    let mark = delim.chars().next().unwrap();
    while i < s.len() {
        if !s.is_char_boundary(i) || !s[i..].starts_with(delim) {
            let c = s[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
            continue;
        }
        // Delimiter runs pair whole: a lone `_` never splits a `__`, and
        // `**` never eats two thirds of `***` (Discord and CommonMark both
        // treat a run as one marker).
        let run = s[i..].chars().take_while(|c| *c == mark).count();
        if run != delim.len() || s[..i].ends_with(mark) {
            out.push_str(&s[i..i + run]);
            i += run;
            continue;
        }
        let before = s[..i].chars().next_back();
        let after = s[i + delim.len()..].chars().next();
        let can_close = open.is_some_and(|start| out.len() > start)
            && matches!(before, Some(c) if !c.is_whitespace())
            && (!word_bound || !matches!(after, Some(c) if c.is_alphanumeric()));
        let can_open = matches!(after, Some(c) if !c.is_whitespace())
            && (!word_bound || !matches!(before, Some(c) if c.is_alphanumeric()));
        if can_close {
            let inner = out.split_off(open.take().unwrap());
            out.push_str(&format!("{open_tag}{inner}{close_tag}"));
        } else if open.is_none() && can_open {
            open = Some(out.len());
        } else {
            out.push_str(delim);
        }
        i += delim.len();
    }
    if let Some(start) = open {
        out.insert_str(start, delim);
    }
    out
}

/// What a stretch of composer text will look like once sent, as bits.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug, Hash)]
pub struct MarkupStyle(u8);

impl MarkupStyle {
    pub const BOLD: MarkupStyle = MarkupStyle(1);
    pub const ITALIC: MarkupStyle = MarkupStyle(2);
    pub const STRIKE: MarkupStyle = MarkupStyle(4);
    pub const UNDERLINE: MarkupStyle = MarkupStyle(8);
    pub const CODE: MarkupStyle = MarkupStyle(16);
    pub const LINK: MarkupStyle = MarkupStyle(32);
    /// `==words==`: red.
    pub const RED: MarkupStyle = MarkupStyle(64);

    pub fn has(self, other: MarkupStyle) -> bool {
        self.0 & other.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    fn with(self, other: MarkupStyle) -> MarkupStyle {
        MarkupStyle(self.0 | other.0)
    }
}

/// The styled stretches of composer text, markers included, by the rules
/// [`compose_html`] sends it with: code spans first (nothing inside them
/// formats), bare URLs as links (never reformatted), then the marks in
/// their order. What the box shows as it is typed, the markers staying
/// as typed (as Discord's does). Ordered, non-overlapping, covering only
/// styled bytes.
pub fn markup_spans(text: &str) -> Vec<(std::ops::Range<usize>, MarkupStyle)> {
    let mut bits = vec![MarkupStyle::default(); text.len()];
    let mut mark = |range: std::ops::Range<usize>, style: MarkupStyle| {
        for b in &mut bits[range] {
            *b = b.with(style);
        }
    };
    // Code spans, as compose_body takes them: a backtick to the next one.
    let mut plain: Vec<std::ops::Range<usize>> = Vec::new();
    let mut at = 0;
    while let Some(i) = text[at..].find('`') {
        let i = at + i;
        match text[i + 1..].find('`').filter(|j| *j > 0) {
            Some(j) => {
                plain.push(at..i);
                mark(i..i + j + 2, MarkupStyle::CODE);
                at = i + j + 2;
            }
            None => break,
        }
    }
    plain.push(at..text.len());
    // Links, then marks over what is left between them.
    let mut segments: Vec<std::ops::Range<usize>> = Vec::new();
    for seg in plain {
        let mut rest = seg.start;
        loop {
            let s = &text[rest..seg.end];
            let start = match (s.find("http://"), s.find("https://")) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let Some(start) = start else { break };
            let tail = &s[start..];
            let (url, end) = bare_url(tail);
            if url.len() <= "https://".len() {
                segments.push(rest..rest + start + end);
                rest += start + end;
                continue;
            }
            segments.push(rest..rest + start);
            mark(rest + start..rest + start + url.len(), MarkupStyle::LINK);
            rest += start + url.len();
        }
        segments.push(rest..seg.end);
    }
    for seg in segments {
        let mut consumed = vec![false; seg.len()];
        for (delim, style, word_bound) in [
            ("***", MarkupStyle::BOLD.with(MarkupStyle::ITALIC), false),
            ("**", MarkupStyle::BOLD, false),
            ("~~", MarkupStyle::STRIKE, false),
            ("__", MarkupStyle::UNDERLINE, false),
            ("==", MarkupStyle::RED, true),
            ("_", MarkupStyle::ITALIC, true),
            ("*", MarkupStyle::ITALIC, false),
        ] {
            for range in pair_ranges(&text[seg.clone()], &mut consumed, delim, word_bound) {
                mark(seg.start + range.start..seg.start + range.end, style);
            }
        }
    }
    // Runs of equal style, the unstyled left out.
    let mut out: Vec<(std::ops::Range<usize>, MarkupStyle)> = Vec::new();
    for (i, b) in bits.into_iter().enumerate() {
        if b.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some((r, last)) if *last == b && r.end == i => r.end = i + 1,
            _ => out.push((i..i + 1, b)),
        }
    }
    out
}

/// The `delim`-delimited spans of `s` (opener to closer, both included),
/// by [`wrap_pairs`]'s rules, over the bytes not yet `consumed` by an
/// earlier delimiter (those stand as the tags they became, neither space
/// nor letter); the pairs found are consumed.
fn pair_ranges(s: &str, consumed: &mut [bool], delim: &str, word_bound: bool) -> Vec<std::ops::Range<usize>> {
    // The character at a byte for the neighbour checks: a consumed byte
    // reads as a tag's `<`.
    fn char_at(s: &str, consumed: &[bool], i: usize) -> Option<char> {
        if i >= s.len() {
            return None;
        }
        if consumed[i] {
            return Some('<');
        }
        s[i..].chars().next()
    }
    fn char_before(s: &str, consumed: &[bool], i: usize) -> Option<char> {
        if i == 0 {
            return None;
        }
        let mut j = i - 1;
        while !s.is_char_boundary(j) {
            j -= 1;
        }
        if consumed[j] { Some('<') } else { s[j..].chars().next() }
    }
    let mut out = Vec::new();
    let mark = delim.chars().next().unwrap();
    let bytes = s.as_bytes();
    let mut open: Option<usize> = None;
    let mut i = 0;
    while i < s.len() {
        if consumed[i] || !s.is_char_boundary(i) || !s[i..].starts_with(delim) {
            i += 1;
            continue;
        }
        // The run of the marker character here, not yet consumed.
        let mut run = 0;
        while i + run < s.len() && bytes[i + run] == mark as u8 && !consumed[i + run] {
            run += 1;
        }
        if run != delim.len() || (i > 0 && !consumed[i - 1] && bytes[i - 1] == mark as u8) {
            i += run.max(1);
            continue;
        }
        let before = char_before(s, consumed, i);
        let after = char_at(s, consumed, i + delim.len());
        let can_close = open.is_some_and(|start| i > start + delim.len())
            && matches!(before, Some(c) if !c.is_whitespace())
            && (!word_bound || !matches!(after, Some(c) if c.is_alphanumeric()));
        let can_open = matches!(after, Some(c) if !c.is_whitespace())
            && (!word_bound || !matches!(before, Some(c) if c.is_alphanumeric()));
        if can_close {
            let start = open.take().unwrap();
            for b in &mut consumed[start..start + delim.len()] {
                *b = true;
            }
            for b in &mut consumed[i..i + delim.len()] {
                *b = true;
            }
            out.push(start..i + delim.len());
        } else if open.is_none() && can_open {
            open = Some(i);
        }
        i += delim.len();
    }
    out
}

#[cfg(test)]
mod href_tests {
    #[test]
    fn link_previews_come_from_the_links_property() {
        // As captured: a YouTube link with the service's proxied thumbnail,
        // and one whose preview the sender turned off.
        let props = serde_json::json!({
            "links": "[{\"@type\":\"http://schema.skype.com/HyperLink\",\"itemid\":\"0\",\"url\":\"https://www.youtube.com/watch?v=7nWcM8QRCjc&amp;t=20s\",\"previewenabled\":true,\"preview\":{\"previewurl\":\"https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/content?url=https%3a%2f%2fi.ytimg.com%2fvi%2f7nWcM8QRCjc%2fmqdefault.jpg\",\"title\":\"brittany s. pierce confusing …\",\"description\":\"747.3K views\"}},{\"@type\":\"http://schema.skype.com/HyperLink\",\"itemid\":\"1\",\"url\":\"https://x.test/\",\"previewenabled\":false,\"preview\":{\"previewurl\":\"\",\"title\":\"X\"}},{\"@type\":\"http://schema.skype.com/HyperLink\",\"itemid\":\"2\",\"url\":\"https://y.test/\",\"previewenabled\":true,\"preview\":{\"previewurl\":\"\"}}]"
        });
        let links = super::parse_link_previews(Some(&props));
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].url, "https://www.youtube.com/watch?v=7nWcM8QRCjc&t=20s");
        assert_eq!(links[0].title, "brittany s. pierce confusing …");
        assert_eq!(links[0].site(), "youtube.com");
        assert_eq!(links[0].picture_url().as_deref(), Some("https://i.ytimg.com/vi/7nWcM8QRCjc/mqdefault.jpg"));
        assert_eq!(super::parse_link_previews(Some(&serde_json::json!({ "links": "[]" }))), vec![]);
    }

    #[test]
    fn a_composed_link_entry_matches_the_captured_shape() {
        let entry = super::link_property_entry(0, "https://status.cursor.com/", "Cursor Status", "Welcome", "");
        assert_eq!(
            entry,
            serde_json::json!({
                "@type": "http://schema.skype.com/HyperLink", "itemid": "0", "url": "https://status.cursor.com/",
                "previewenabled": true, "preview": { "previewurl": "", "title": "Cursor Status", "description": "Welcome" }
            })
        );
        let with_pic = super::link_property_entry(0, "https://a.test/", "A", "", "https://i.ytimg.com/vi/x/mqdefault.jpg");
        assert_eq!(
            with_pic["preview"]["previewurl"],
            "https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/content?url=https%3a%2f%2fi.ytimg.com%2fvi%2fx%2fmqdefault.jpg"
        );
        assert_eq!(
            super::composed_hrefs(r#"<p>see <a href="https://a.test/?x=1&amp;y=2">https://a.test/?x=1&amp;y=2</a> and <a href="https://b.test">b</a></p>"#),
            vec!["https://a.test/?x=1&y=2".to_string(), "https://b.test".to_string()]
        );
    }

    #[test]
    fn file_cards_come_from_the_files_property() {
        let props = serde_json::json!({
            "files": "[{\"fileName\":\"Plan.docx\",\"fileType\":\"docx\",\"objectUrl\":\"https://x-my.sharepoint.com/personal/a/Documents/Plan.docx\",\"fileInfo\":{\"shareUrl\":\"https://x-my.sharepoint.com/:w:/g/personal/a/IQ1\"}},{\"title\":\"notes.txt\",\"objectUrl\":\"https://x/notes.txt\"}]"
        });
        let cards = super::parse_file_cards(Some(&props));
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0], super::FileCard { name: "Plan.docx".into(), ext: "docx".into(), url: "https://x-my.sharepoint.com/:w:/g/personal/a/IQ1".into() });
        assert_eq!(cards[1], super::FileCard { name: "notes.txt".into(), ext: "txt".into(), url: "https://x/notes.txt".into() });
        assert!(super::parse_file_cards(None).is_empty());
    }

    #[test]
    fn a_sent_file_entry_reads_back_as_a_card() {
        let up = crate::api::models::UploadedFile {
            id: "01ABC".into(),
            name: "Plan.docx".into(),
            size: 12,
            web_url: "https://x-my.sharepoint.com/personal/a/Documents/Microsoft%20Teams%20Chat%20Files/Plan.docx".into(),
            unique_id: "guid-1".into(),
            site_id: "site-1".into(),
            mime: None,
        };
        let entry = super::file_property_entry(&up, "https://x-my.sharepoint.com/personal/a", "https://x-my.sharepoint.com/:w:/g/personal/a/IQ1", "share-1");
        assert_eq!(entry["baseUrl"], "https://x-my.sharepoint.com/personal/a/");
        assert_eq!(entry["fileType"], "docx");
        let props = serde_json::json!({ "files": serde_json::Value::Array(vec![entry]).to_string() });
        let cards = super::parse_file_cards(Some(&props));
        assert_eq!(cards, vec![super::FileCard { name: "Plan.docx".into(), ext: "docx".into(), url: "https://x-my.sharepoint.com/:w:/g/personal/a/IQ1".into() }]);
    }

    #[test]
    fn anonymised_names_keep_only_the_extension() {
        let name = super::anonymised_file_name("Screenshot from 2026-09-03.png");
        assert_eq!(name.len(), 7 + ".png".len());
        assert!(name.ends_with(".png"));
        assert!(name[..7].bytes().all(|b| b"0123456789bdfhjkmnpqrstvwxz".contains(&b)));
        assert!(super::anonymised_file_name("backup.tar.gz").ends_with(".tar.gz"));
        assert_eq!(super::anonymised_file_name("README").len(), 7);
        assert_ne!(super::anonymised_file_name("a.jpg"), super::anonymised_file_name("a.jpg"));
    }

    #[test]
    fn composed_mentions_become_spans_with_their_property() {
        let people = vec![super::Mention::person("Julian", "8:orgid:k"), super::Mention::person("Julian Ashford", "8:orgid:ko")];
        let (html, property) = super::compose_html_mentions("hey @Julian Ashford, see *this* @nobody\n@Julian", &people);
        assert_eq!(
            html,
            "<p>hey <span itemtype=\"http://schema.skype.com/Mention\" itemscope=\"\" itemid=\"0\">Julian Ashford</span>, see <em>this</em> @nobody<br><span itemtype=\"http://schema.skype.com/Mention\" itemscope=\"\" itemid=\"1\">Julian</span></p>"
        );
        let property: serde_json::Value = serde_json::from_str(&property.expect("mentioned")).unwrap();
        assert_eq!(
            property,
            serde_json::json!([
                {"itemid": 0, "mri": "8:orgid:ko", "mentionType": "person", "displayName": "Julian Ashford"},
                {"itemid": 1, "mri": "8:orgid:k", "mentionType": "person", "displayName": "Julian"},
            ])
        );
        assert_eq!(super::compose_html_mentions("no one", &people), ("<p>no one</p>".to_string(), None));
    }

    #[test]
    fn an_edit_sends_back_what_the_message_had() {
        let held = serde_json::json!({
            "importance": "high",
            "subject": "Release",
            "files": "[{\"fileName\":\"a.txt\"}]",
            "emotions": [{"key": "like"}],
            "mentions": "[{\"itemid\":0,\"mri\":\"8:orgid:k\"}]",
            "links": "[]",
        });
        let kept = super::kept_properties(Some(&held));
        // (In whatever order the map keeps them: by name here, as given where
        // another crate in the build turns serde_json's `preserve_order` on.)
        let mut keys: Vec<&str> = kept.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, vec!["files", "importance", "subject"]);
        let links = "[{\"itemid\":\"0\",\"url\":\"https://x.io/a?b=1&amp;c=2\"},{\"itemid\":\"1\",\"url\":\"https://gone.io\"}]";
        let sent = super::edit_properties(&kept, Some(links), "<p>see <a href=\"https://x.io/a?b=1&amp;c=2\">x</a></p>", None);
        assert_eq!(
            sent,
            serde_json::json!({
                "importance": "high",
                "subject": "Release",
                "files": "[{\"fileName\":\"a.txt\"}]",
                "links": "[{\"itemid\":\"0\",\"url\":\"https://x.io/a?b=1&amp;c=2\"}]",
                "mentions": "[]",
            })
        );
        let sent = super::edit_properties(&serde_json::Map::new(), None, "<p>hi</p>", Some("[{\"itemid\":0}]".into()));
        assert_eq!(sent, serde_json::json!({ "links": "[]", "mentions": "[{\"itemid\":0}]" }));
    }

    #[test]
    fn a_messages_mentions_are_read_from_its_property() {
        let properties = serde_json::json!({ "mentions": "[{\"@type\":\"http://schema.skype.com/Mention\",\"itemid\":0,\"mri\":\"8:orgid:k\",\"mentionType\":\"person\",\"displayName\":\"Julian\"},{\"itemid\":\"1\",\"mri\":\"19:t@thread.tacv2\",\"mentionType\":\"team\"}]" });
        assert_eq!(
            super::parse_mentions(Some(&properties)),
            vec![
                super::SentMention { itemid: "0".into(), mri: "8:orgid:k".into(), kind: "person".into() },
                super::SentMention { itemid: "1".into(), mri: "19:t@thread.tacv2".into(), kind: "team".into() },
            ]
        );
        assert!(super::parse_mentions(Some(&serde_json::json!({ "mentions": "[]" }))).is_empty());
        assert!(super::parse_mentions(None).is_empty());
    }

    #[test]
    fn mention_spans_cover_the_at_and_the_longest_name() {
        let people = vec![super::Mention::person("Julian", "8:orgid:k"), super::Mention::person("Julian Ashford", "8:orgid:ko")];
        let t = "hey @Julian Ashford, @nobody and @Julian, mail a@b";
        let found: Vec<(&str, usize)> = super::mention_spans(t, &people).into_iter().map(|(r, ix)| (&t[r], ix)).collect();
        assert_eq!(found, vec![("@Julian Ashford", 1), ("@Julian", 0)]);
        assert!(super::mention_spans("no one", &people).is_empty());
    }

    #[test]
    fn term_spans_find_each_word_case_aside_and_do_not_overlap() {
        let t = "Theo's video: THEORETICALLY the theo & Ben one";
        let found: Vec<&str> = super::term_spans(t, "theo the").into_iter().map(|r| &t[r]).collect();
        assert_eq!(found, vec!["Theo", "THEO", "the", "theo"]);
        // A capital sharp s is a byte shorter lowered; what follows still maps.
        let t = "STRAẞE Theo";
        let found: Vec<&str> = super::term_spans(t, "straße theo").into_iter().map(|r| &t[r]).collect();
        assert_eq!(found, vec!["STRAẞE", "Theo"]);
        assert!(super::term_spans("nothing", "").is_empty());
    }
}

/// Where each word of a search `query` occurs in `text`, letter case aside,
/// as byte ranges of `text` in order, without overlaps: the parts of a
/// search result's passage to mark as the hits.
pub fn term_spans(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    // Lowercasing can change a character's byte length, so the lowered
    // copy carries, for each of its bytes, the original offset it came from.
    let mut lower = String::new();
    let mut back: Vec<usize> = Vec::new();
    for (at, c) in text.char_indices() {
        for l in c.to_lowercase() {
            let from = lower.len();
            lower.push(l);
            back.extend(std::iter::repeat(at).take(lower.len() - from));
        }
    }
    back.push(text.len());
    let mut spans: Vec<std::ops::Range<usize>> = Vec::new();
    for term in query.split_whitespace() {
        let term = term.to_lowercase();
        for (at, _) in lower.match_indices(term.as_str()) {
            spans.push(back[at]..back[at + term.len()]);
        }
    }
    spans.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<std::ops::Range<usize>> = Vec::new();
    for r in spans {
        match merged.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// Convert a Teams HTML message body into readable plain text. This is a
/// deliberately small pass: strip tags (an emoji picture becomes its
/// character, as the official previews have it), decode the handful of
/// entities Teams emits, and collapse whitespace.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
    // The open lists: (ordered, the last item's number), outermost first.
    let mut lists: Vec<(bool, usize)> = Vec::new();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                // Turn block/break tags into newlines so multi-paragraph
                // messages don't run together.
                let mut tag = String::new();
                for t in chars.by_ref() {
                    if t == '>' {
                        break;
                    }
                    tag.push(t);
                }
                let closing = tag.starts_with('/');
                let name = tag.trim_start_matches('/').trim();
                let name = name.split_whitespace().next().unwrap_or("").to_lowercase();
                if name == "img" && (tag.contains("schema.skype.com/Emoji") || tag.contains("/emoticons/")) {
                    if let Some(alt) = attr_values(&format!("<{tag}>"), "alt").into_iter().find(|a| !a.is_empty()) {
                        out.push_str(&alt);
                    }
                }
                if matches!(name.as_str(), "br" | "p" | "div" | "li")
                    && !out.ends_with('\n')
                    && !out.is_empty()
                {
                    out.push('\n');
                }
                // List items keep their markers (what the composer turns
                // back into a list), indented two spaces per level.
                match (name.as_str(), closing) {
                    ("ul", false) => lists.push((false, 0)),
                    // (`<ol start="3">` counts from 3.)
                    ("ol", false) => {
                        let start = attr_values(&format!("<{tag}>"), "start").first().and_then(|start| start.trim().parse::<usize>().ok()).unwrap_or(1);
                        lists.push((true, start.saturating_sub(1)));
                    }
                    ("ul" | "ol", true) => {
                        lists.pop();
                    }
                    ("li", false) => {
                        let depth = lists.len();
                        if let Some((ordered, n)) = lists.last_mut() {
                            *n += 1;
                            out.push_str(&"  ".repeat(depth - 1));
                            if *ordered {
                                out.push_str(&format!("{n}. "));
                            } else {
                                out.push_str("- ");
                            }
                        }
                    }
                    _ => {}
                }
            }
            // (Between words, a line's end in the markup is a space.)
            '&' => out.extend(entity(&mut chars).map(|c| if matches!(c, '\n' | '\t') { ' ' } else { c })),
            _ => out.push(c),
        }
    }
    // Collapse runs of blank lines and trim each line, except that a list
    // item keeps the indentation that says how deep it is.
    let mut lines: Vec<&str> = out
        .lines()
        .map(|l| if matches!(classify(l), Line::Item { .. }) { l.trim_end() } else { l.trim() })
        .collect();
    lines.retain(|l| !l.is_empty());
    lines.join("\n")
}

/// Format an ISO-8601 timestamp as a short local time string. Falls back to the
/// raw input if it can't be parsed.
pub fn short_time(iso: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(iso) {
        Ok(dt) => {
            let local = dt.with_timezone(&chrono::Local);
            local.format("%b %-d, %-I:%M %p").to_string()
        }
        Err(_) => iso.to_string(),
    }
}

#[cfg(test)]
mod preview_tests {
    use super::{Preview, PreviewIcon};

    fn p(html: &str) -> (Option<PreviewIcon>, String) {
        let p = Preview::line(html, false);
        (p.icon, p.text)
    }

    #[test]
    fn previews_describe_media_when_there_is_no_text() {
        assert_eq!(p("<p>hello <b>there</b></p>"), (None, "hello there".into()));
        assert_eq!(
            p(r#"<p><img src="https://x/objects/0-abc/views/imgo" itemtype="http://schema.skype.com/AMSImage"></p>"#),
            (Some(PreviewIcon::Image), "Image".into())
        );
        assert_eq!(p(r#"<img src="a"><img src="b">"#), (Some(PreviewIcon::Image), "2 images".into()));
        assert_eq!(
            p(r#"<p><img itemtype="http://schema.skype.com/Emoji" src="https://cdn/emoticons/laugh/default/20_f.png" alt="😆"></p>"#),
            (None, "😆".into())
        );
        assert_eq!(p(r#"<img itemtype="http://schema.skype.com/Giphy" src="https://giphy.com/x.gif">"#), (None, "GIF".into()));
        assert_eq!(p(""), (None, String::new()));
        assert_eq!(Preview::line("<img src='a'>", true).text, "You: Image");
        assert_eq!(Preview::line("", true).text, "");
        assert_eq!(Preview::line("<div></div>", true).text, "");
    }

    #[test]
    fn meeting_transcript_and_system_json_never_dump_raw_json() {
        let escaped_transcript = r#"{\"scopeId\":\"11111111-2222-3333-4444-555555555555\",\"storageId\":\"66666666-7777-8888-9999-aaaaaaaaaaaa@bbbbbbbb-cccc-dddd-eeee-ffffffffffff\",\"callId\":\"12345678-1234-1234-1234-1234567890ab\",\"iCalUid\":\"040000008200E000\",\"exchangeId\":\"\",\"meetingTenantId\":\"bbbbbbbb-cccc-dddd-eeee-ffffffffffff\",\"modernGroupId\":null,\"meetingOrganizerId\":\"8:orgid:11111111-2222-3333-4444-555555555555\",\"isDeleted\":false,\"originatorParticipantId\":\"11111111-2222-3333-4444-555555555555\",\"isExportedToOdsp\":true}"#;
        let raw_transcript = escaped_transcript.replace("\\\"", "\"");
        let truncated_cached = r#"{\"scopeId\":\"11111111-2222-3333-4444-555555555555\",\"storageId\":\"66666666-7…"#;

        assert_eq!(
            Preview::for_message(Some("RichText/Media_CallTranscript"), escaped_transcript, false),
            Preview { icon: None, text: "Meeting transcript".into() }
        );
        assert_eq!(
            Preview::for_message(Some("RichText/Media_CallTranscript"), escaped_transcript, true),
            Preview { icon: None, text: "Meeting transcript".into() }
        );
        assert_eq!(Preview::line(escaped_transcript, false), Preview { icon: None, text: "Meeting transcript".into() });
        assert_eq!(Preview::line(&raw_transcript, false), Preview { icon: None, text: "Meeting transcript".into() });
        assert_eq!(
            Preview::system_preview(truncated_cached),
            Some(Preview { icon: None, text: "Meeting transcript".into() })
        );

        let deleted_transcript = raw_transcript.replace("\"isDeleted\":false", "\"isDeleted\":true");
        assert_eq!(
            Preview::for_message(Some("RichText/Media_CallTranscript"), &deleted_transcript, false),
            Preview::default()
        );

        // Interim vs finished call recording.
        let initial_rec = r#"<URIObject type="Video.2/CallRecording.1"><RecordingStatus status="Initial" code="0" /></URIObject>"#;
        assert_eq!(
            Preview::for_message(Some("RichText/Media_CallRecording"), initial_rec, false),
            Preview { icon: Some(PreviewIcon::Video), text: "Recording started".into() }
        );
        assert_eq!(
            Preview::for_message(Some("RichText/Media_CallRecording"), r#"{\"recordingId\":\"r-1\"}"#, false),
            Preview { icon: Some(PreviewIcon::Video), text: "Meeting recording".into() }
        );

        // Call start/end XML and topic update XML never leak UUIDs or orgids.
        let call_start = r#"<partlist alt=""></partlist><callId>12345678-1234-1234-1234-1234567890ab</callId><conversationUrl>https://calls.larkspur.example/1</conversationUrl>"#;
        let call_end = r#"<ended/><partlist alt="" count="2"><part identity="8:orgid:abc"><duration>900</duration></part></partlist><callId>12345678-1234-1234-1234-1234567890ab</callId>"#;
        assert_eq!(
            Preview::for_message(Some("Event/Call"), call_start, false),
            Preview { icon: None, text: "Meeting started".into() }
        );
        assert_eq!(
            Preview::for_message(Some("Event/Call"), call_end, false),
            Preview { icon: None, text: "Meeting ended".into() }
        );
        assert_eq!(Preview::line(call_end, false), Preview { icon: None, text: "Meeting ended".into() });
        assert_eq!(
            Preview::for_message(Some("ThreadActivity/TopicUpdate"), "<topicupdate><eventtime>1</eventtime><value>Standup</value></topicupdate>", false),
            Preview { icon: None, text: "Chat renamed".into() }
        );

        // Generic JSON fallback for unknown system message types and escaped JSON blobs.
        assert_eq!(
            Preview::for_message(Some("Event/CustomMeetingState"), r#"{"state":"active","id":"1"}"#, false),
            Preview::default()
        );
        assert_eq!(
            Preview::line(r#"{\"callId\":\"1234\",\"state\":\"active\"}"#, false),
            Preview { icon: None, text: "Meeting update".into() }
        );
        assert_eq!(Preview::line(r#"{\"opaque\":true}"#, false), Preview::default());

        // Ordinary user chat messages containing JSON snippets still preview as text.
        assert_eq!(
            Preview::for_message(Some("Text"), r#"{ "enabled": true, "count": 2 }"#, false),
            Preview { icon: None, text: r#"{ "enabled": true, "count": 2 }"#.into() }
        );
    }
}

#[cfg(test)]
mod reply_tests {
    use super::{split_reply, Preview};

    const REPLY: &str = "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"1770831062762\">\r\n<strong itemprop=\"mri\" itemid=\"8:orgid:67b5363f-dc60-458b-83ab-f7a8063b8a7e\">Julian Ashford (External)</strong><span itemprop=\"time\" itemid=\"1770831062762\"></span>\r\n<p itemprop=\"preview\">Mary Restivo when I close out a bug\r\ncan I delete it?</p>\r\n</blockquote>\r\n<p>Yes that works&nbsp;</p>";

    #[test]
    fn reply_quote_is_split_from_the_body() {
        let (body, reply) = split_reply(REPLY);
        let reply = reply.expect("reply");
        assert_eq!(reply.author, "Julian Ashford (External)");
        assert_eq!(reply.author_id.as_deref(), Some("67b5363f-dc60-458b-83ab-f7a8063b8a7e"));
        assert_eq!(reply.preview, "Mary Restivo when I close out a bug can I delete it?");
        assert_eq!(body, "<p>Yes that works&nbsp;</p>");
        // The quote and the words after it are the message again.
        assert_eq!(format!("{}\r\n{body}", reply.quote), REPLY);
        assert_eq!(Preview::line(REPLY, false).text, "Yes that works");
        let (same, none) = split_reply("<p>plain</p>");
        assert_eq!(same, "<p>plain</p>");
        assert!(none.is_none());
    }
}

#[cfg(test)]
mod compose_tests {
    use super::compose_html;

    #[test]
    fn a_forced_colour_is_found_and_taken_out_with_nothing_else() {
        // As Teams' phone app sent text copied out of a dark app.
        let pasted = "<p><span style=\"color:#f9f8fb\">IMO the blocker</span></p>";
        assert_eq!(super::forced_colors(pasted), ["#f9f8fb"]);
        assert_eq!(super::without_forced_colors(pasted), "<p><span>IMO the blocker</span></p>");
        // Each colour once, the highlight behind text among them; what
        // else a style says stays, and so does a picture's size.
        let mixed = "<p><span style=\"font-size:inherit; color: rgb(249, 248, 251);background-color:#000\">a</span> <span style=\"color:#f9f8fb\">b</span><img alt=\"x\" style=\"width:20px;height:20px;\"> style=\"color:red\"</p>";
        assert_eq!(super::forced_colors(mixed), ["rgb(249, 248, 251)", "#000", "#f9f8fb"]);
        assert_eq!(
            super::without_forced_colors(mixed),
            "<p><span style=\"font-size:inherit\">a</span> <span>b</span><img alt=\"x\" style=\"width:20px;height:20px;\"> style=\"color:red\"</p>"
        );
        // Nothing forced: nothing found, nothing changed.
        let plain = "<p><span style=\"font-size:inherit\">&nbsp;</span><span style=\"color:inherit\">ok</span></p>";
        assert!(super::forced_colors(plain).is_empty());
        assert_eq!(super::without_forced_colors(plain), plain);
    }

    #[test]
    fn markup_spans_follow_the_send_rules() {
        use super::{markup_spans, MarkupStyle};
        let spans = markup_spans("*Hello* **World** and `a **b**` https://x.test/p, snake_case __u__ ~~s~~");
        let get = |i: usize| spans.iter().find(|(r, _)| r.contains(&i)).map(|(_, s)| *s);
        assert_eq!(get(0), Some(MarkupStyle::ITALIC), "the opener is styled too");
        assert_eq!(get(6), Some(MarkupStyle::ITALIC), "and the closer");
        assert_eq!(get(9), Some(MarkupStyle::BOLD));
        assert_eq!(get(7), None, "the space between");
        assert_eq!(get(24), Some(MarkupStyle::CODE), "nothing formats inside code");
        assert_eq!(get(32), Some(MarkupStyle::LINK));
        assert_eq!(get(48), None, "the comma after the link");
        assert!(spans.iter().all(|(r, s)| !(r.contains(&55) && s.has(MarkupStyle::ITALIC))), "snake_case stays plain");
        assert_eq!(get(61), Some(MarkupStyle::UNDERLINE));
        assert_eq!(get(67), Some(MarkupStyle::STRIKE));
        assert_eq!(markup_spans("unmatched ** and * here"), vec![]);
        let both = markup_spans("***x***");
        assert_eq!(both, vec![(0..7, MarkupStyle::BOLD.with(MarkupStyle::ITALIC))]);
    }

    #[test]
    fn markdown_links_become_anchors() {
        assert_eq!(
            compose_html("see [the **docs**](https://x.test/a?b=1) and https://y.test now"),
            "<p>see <a href=\"https://x.test/a?b=1\">the <strong>docs</strong></a> and <a href=\"https://y.test\">https://y.test</a> now</p>"
        );
        assert_eq!(compose_html("[not a link](nope) [x]"), "<p>[not a link](nope) [x]</p>");
    }

    #[test]
    fn blockquotes_read_back_as_quote_lines() {
        assert_eq!(
            super::html_to_markdown("<p>see:</p><blockquote><p>a <strong>quoted</strong> line<br>and another</p></blockquote><p>after</p>"),
            "see:\n> a **quoted** line\n> and another\nafter"
        );
    }

    #[test]
    fn edit_markdown_keeps_every_blank_line() {
        // The official client's reply under a quote: a blank line inside the
        // paragraph (`<br>` then a non-breaking space) and an empty
        // paragraph after it, then the next quote; a `<br>` closing a
        // paragraph is no line.
        let html = "<blockquote>\n<p>one</p>\n</blockquote>\n<p>reply<br>\n&nbsp;</p>\n<p>&nbsp;</p>\n<blockquote>\n<p>two</p>\n</blockquote>\n<p><br>\nafter<br>\n</p>";
        assert_eq!(super::message_markdown(html), "> one\nreply\n\n\n> two\n\nafter");
        assert_eq!(super::html_to_markdown(html), "> one\nreply\n\n> two\n\nafter");
    }

    #[test]
    fn unquoted_takes_the_mark_off_every_quotes_line_and_leaves_code_alone() {
        assert_eq!(super::unquoted("> one\r\n>\r\n> two\nafter"), "one\n\ntwo\nafter");
        assert_eq!(super::unquoted("a > b\n  > indented"), "a > b\n  indented");
        assert_eq!(super::unquoted("```sh\n> prompt\n```\n> said"), "```sh\n> prompt\n```\nsaid");
        assert_eq!(super::unquoted("plain"), "plain");
    }

    #[test]
    fn quote_lines_become_a_blockquote() {
        assert_eq!(
            compose_html("see:\n> a **quoted** line\n> and another\nafter"),
            "<p>see:</p><blockquote><p>a <strong>quoted</strong> line<br>and another</p></blockquote><p>after</p>"
        );
        assert_eq!(compose_html("> only"), "<blockquote><p>only</p></blockquote>");
        assert_eq!(compose_html("a > b"), "<p>a &gt; b</p>");
    }

    #[test]
    fn marks_render_and_unmatched_stay_literal() {
        assert_eq!(compose_html("**bold** and *it* and _it_ and ~~gone~~"),
            "<p><strong>bold</strong> and <em>it</em> and <em>it</em> and <s>gone</s></p>");
        assert_eq!(compose_html("2 ** 3 and a_b_c and *dangling"),
            "<p>2 ** 3 and a_b_c and *dangling</p>");
        assert_eq!(compose_html("a * b * c"), "<p>a * b * c</p>");
    }

    #[test]
    fn discords_longer_markers_win() {
        assert_eq!(compose_html("***both***"), "<p><strong><em>both</em></strong></p>");
        assert_eq!(compose_html("__under__"), "<p><u>under</u></p>");
        assert_eq!(compose_html("__*both*__"), "<p><u><em>both</em></u></p>");
        assert_eq!(compose_html("__dangling and _it_"), "<p>__dangling and <em>it</em></p>");
    }

    #[test]
    fn list_lines_become_lists_between_paragraphs() {
        assert_eq!(compose_html("- a\n- b"), "<ul><li>a</li><li>b</li></ul>");
        assert_eq!(compose_html("* a\n* b"), "<ul><li>a</li><li>b</li></ul>");
        assert_eq!(compose_html("1. x\n2. y"), "<ol><li>x</li><li>y</li></ol>");
        assert_eq!(
            compose_html("intro\n- a\n- **b**\nafter\nmore"),
            "<p>intro</p><ul><li>a</li><li><strong>b</strong></li></ul><p>after<br>more</p>"
        );
        assert_eq!(compose_html("a - b\n2 things"), "<p>a - b<br>2 things</p>");
        assert_eq!(compose_html("-nope\n1.nope"), "<p>-nope<br>1.nope</p>");
        assert_eq!(compose_html(""), "<p></p>");
    }

    #[test]
    fn lists_nest_two_spaces_per_level() {
        assert_eq!(
            compose_html("- a\n  - b\n  - c\n- d"),
            "<ul><li>a<ul><li>b</li><li>c</li></ul></li><li>d</li></ul>"
        );
        assert_eq!(
            compose_html("1. a\n  - b\n2. c"),
            "<ol><li>a<ul><li>b</li></ul></li><li>c</li></ol>"
        );
        // A level can only go one deeper than what it follows.
        assert_eq!(compose_html("    - deep\n- top"), "<ul><li>deep</li><li>top</li></ul>");
        // Switching kind at one level starts a new list.
        assert_eq!(compose_html("- a\n1. b"), "<ul><li>a</li></ul><ol><li>b</li></ol>");
    }

    #[test]
    fn a_numbered_list_is_one_only_where_it_shows_the_numbers_typed() {
        // Numbered headings with lines between them were each a list of
        // one, and every one read "1." (2026-11-23, a post of Augie's to a
        // group). All of them go as the text typed, the first too.
        assert_eq!(
            compose_html("intro\n\n1. first\nnotes\n\n2. second\nnotes"),
            "<p>intro<br><br>1. first<br>notes<br><br>2. second<br>notes</p>"
        );
        // A list that starts past 1, or skips, would count from 1.
        assert_eq!(compose_html("3. third\n4. fourth"), "<p>3. third<br>4. fourth</p>");
        assert_eq!(compose_html("1. a\n3. c"), "<p>1. a<br>3. c</p>");
        assert_eq!(compose_html("2026. A year"), "<p>2026. A year</p>");
        // One list that cannot be shown takes every numbered line with it,
        // so a message's numbers all read one way; bullets are untouched.
        assert_eq!(compose_html("1. a\n2. b\ntext\n3. c\n- d"), "<p>1. a<br>2. b<br>text<br>3. c</p><ul><li>d</li></ul>");
        // Numbers typed as the list counts are a list, as are ones all
        // typed 1 (the numbering left to the list), nested ones too.
        assert_eq!(compose_html("1. a\n2. b\n3. c"), "<ol><li>a</li><li>b</li><li>c</li></ol>");
        assert_eq!(compose_html("1. a\n1. b\n1. c"), "<ol><li>a</li><li>b</li><li>c</li></ol>");
        assert_eq!(compose_html("1. a\n  1. b\n  2. c\n2. d"), "<ol><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ol>");
        // (The blank line above the second list is the list's own gap.)
        assert_eq!(compose_html("1. a\ntext\n\n1. b\n2. c"), "<ol><li>a</li></ol><p>text</p><ol><li>b</li><li>c</li></ol>");
    }

    #[test]
    fn list_markup_reads_back_as_markers() {
        use super::html_to_text;
        assert_eq!(html_to_text("<p>intro</p>\r\n<ul>\r\n<li>a</li><li>b</li></ul>"), "intro\n- a\n- b");
        assert_eq!(html_to_text("<ol>\r\n<li>x\r\n<ul>\r\n<li>y</li></ul></li><li>z</li></ol>"), "1. x\n  - y\n2. z");
        assert_eq!(compose_html(&html_to_text("<ul><li>a</li><li>b</li></ul>")), "<ul><li>a</li><li>b</li></ul>");
        // A list that starts past 1 reads with its own numbers.
        assert_eq!(html_to_text("<ol start=\"3\">\n<li>three</li><li>four</li></ol>"), "3. three\n4. four");
    }

    #[test]
    fn code_spans_do_not_format_inside() {
        assert_eq!(compose_html("run `cargo **test**` now"),
            "<p>run <code>cargo **test**</code> now</p>");
        assert_eq!(compose_html("`<b>`"), "<p><code>&lt;b&gt;</code></p>");
        assert_eq!(compose_html("a ` b"), "<p>a ` b</p>");
    }

    #[test]
    fn fenced_code_becomes_a_teams_code_block() {
        use super::html_to_markdown;
        let html = compose_html("send:\n```json\n{\n  \"a\": **1**\n}\n```\nthen *go*");
        let (before, rest) = html.split_once("<p itemtype=\"http://schema.skype.com/CodeBlockEditor\" id=\"codeBlockEditor-").unwrap();
        assert_eq!(before, "<p>send:</p>");
        let (id, rest) = rest.split_once('"').unwrap();
        assert_eq!(id.len(), 36);
        assert_eq!(
            rest,
            format!(">&nbsp;</p><pre class=\"language-json skipProofing\" itemid=\"codeBlockEditor-{id}\" spellcheck=\"false\"><code>{{<br>&nbsp;&nbsp;\"a\":&nbsp;**1**<br>}}</code></pre><p>then <em>go</em></p>")
        );
        // No language: plaintext, as the official client names it. The
        // block reads back as the fence it was typed as.
        let html = compose_html("```\nx <y>\n```");
        assert!(html.contains("<pre class=\"language-plaintext skipProofing\"") && html.contains("<code>x&nbsp;&lt;y&gt;</code>"), "{html}");
        assert_eq!(html_to_markdown(&html), "```\nx <y>\n```");
        assert_eq!(compose_html(&html_to_markdown(&compose_html("```rs\nlet a = 1;\n```"))).contains("language-rs"), true);
    }

    #[test]
    fn an_unclosed_or_inline_fence_stays_literal() {
        assert_eq!(compose_html("```json\n{}"), "<p>```json<br>{}</p>");
        assert_eq!(compose_html("a ```b``` c"), "<p>a ```b``` c</p>");
        assert_eq!(compose_html("```not a language\nx\n```"), "<p>```not a language<br>x<br>```</p>");
    }

    #[test]
    fn urls_link_and_never_reformat() {
        assert_eq!(compose_html("see https://x.dev/a_b?q=1&r=2."),
            "<p>see <a href=\"https://x.dev/a_b?q=1&amp;r=2\">https://x.dev/a_b?q=1&amp;r=2</a>.</p>");
        assert_eq!(compose_html("(https://a.io)"),
            "<p>(<a href=\"https://a.io\">https://a.io</a>)</p>");
        assert_eq!(compose_html("http:// is not a link"),
            "<p>http:// is not a link</p>");
    }

    #[test]
    fn html_is_escaped_and_bold_survives_next_to_links() {
        assert_eq!(compose_html("<b>hi</b>"), "<p>&lt;b&gt;hi&lt;/b&gt;</p>");
        assert_eq!(compose_html("**a** https://x.io **b**"),
            "<p><strong>a</strong> <a href=\"https://x.io\">https://x.io</a> <strong>b</strong></p>");
    }
}

/// A message body split at Teams' code blocks
/// (`<pre class="language-x"><code>…</code></pre>`), which the HTML
/// renderer would otherwise flatten into a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub enum BodySegment {
    Html(String),
    Code { language: Option<String>, code: String },
}

pub fn split_code_blocks(html: &str) -> Vec<BodySegment> {
    fn push_html(out: &mut Vec<BodySegment>, html: &str) {
        let html = strip_code_block_placeholders(html);
        // Nothing but empty paragraphs around a code block: no segment.
        if html_to_text(&html).trim().is_empty() && !html.contains("<img") {
            return;
        }
        out.push(BodySegment::Html(html));
    }
    let mut out = Vec::new();
    let mut rest = html;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(start) = lower.find("<pre") else { break };
        let Some(open_end) = rest[start..].find('>') else { break };
        let tag = &rest[start..start + open_end + 1];
        let after = &rest[start + open_end + 1..];
        let Some(close) = after.to_ascii_lowercase().find("</pre>") else { break };
        push_html(&mut out, &rest[..start]);
        let language = attr_values(tag, "class")
            .iter()
            .flat_map(|c| c.split_whitespace())
            .find_map(|c| c.strip_prefix("language-"))
            .filter(|l| !l.is_empty())
            .map(str::to_string);
        out.push(BodySegment::Code { language, code: code_text(&after[..close]) });
        rest = &after[close + "</pre>".len()..];
    }
    push_html(&mut out, rest);
    out
}

/// Drop the empty paragraph Teams' editor leaves before a code block
/// (`<p itemtype="http://schema.skype.com/CodeBlockEditor" …>&nbsp;</p>`).
fn strip_code_block_placeholders(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<p ") {
        let Some(tag_end) = rest[start..].find('>') else { break };
        let tag = &rest[start..start + tag_end + 1];
        if tag.contains("schema.skype.com/CodeBlockEditor") {
            if let Some(close) = rest[start..].find("</p>") {
                out.push_str(&rest[..start]);
                rest = &rest[start + close + "</p>".len()..];
                continue;
            }
        }
        out.push_str(&rest[..start + tag_end + 1]);
        rest = &rest[start + tag_end + 1..];
    }
    out.push_str(rest);
    out
}

/// The character an entity stands for, its `&` just taken from `chars`:
/// named or numbered, a no-break space as the space it is typed as, and
/// none for one that shows nothing (a carriage return, a zero-width
/// space). What is no entity known here (`R&D`) is left in `chars`, the
/// `&` itself.
fn entity(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<char> {
    let mut ahead = chars.clone();
    let mut name = String::new();
    let mut terminated = false;
    for c in ahead.by_ref().take(11) {
        if c == ';' {
            terminated = true;
            break;
        }
        name.push(c);
    }
    if !terminated {
        return Some('&');
    }
    let number = |digits: &str, radix| u32::from_str_radix(digits, radix).ok().and_then(char::from_u32).filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'));
    let found = match name.as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "zwnj" => Some('\u{200c}'),
        "lsquo" => Some('\u{2018}'),
        "rsquo" => Some('\u{2019}'),
        "ldquo" => Some('\u{201c}'),
        "rdquo" => Some('\u{201d}'),
        "ndash" => Some('\u{2013}'),
        "mdash" => Some('\u{2014}'),
        "hellip" => Some('\u{2026}'),
        name => match name.strip_prefix('#') {
            Some(hex) if hex.starts_with(['x', 'X']) => number(&hex[1..], 16),
            Some(decimal) => number(decimal, 10),
            None => None,
        },
    };
    match found {
        Some(c) => {
            *chars = ahead;
            match c {
                '\u{a0}' => Some(' '),
                '\r' | '\u{200b}' | '\u{200c}' | '\u{feff}' => None,
                c => Some(c),
            }
        }
        None => Some('&'),
    }
}

/// The text of a code block's inner HTML: `<br>` is a newline, other tags
/// are dropped, entities are decoded (`&nbsp;` is the space it stands for).
fn code_text(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                let mut tag = String::new();
                for t in chars.by_ref() {
                    if t == '>' {
                        break;
                    }
                    tag.push(t);
                }
                let name = tag.trim_start_matches('/').trim_end_matches('/').trim();
                if name.split_whitespace().next().is_some_and(|n| n.eq_ignore_ascii_case("br")) {
                    out.push('\n');
                }
            }
            '&' => out.extend(entity(&mut chars)),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out.trim_matches('\n').to_string()
}

#[cfg(test)]
mod code_block_tests {
    use super::*;

    #[test]
    fn an_excerpt_ends_between_two_characters() {
        // Byte 300 is inside an accent, as in a localized error page.
        let page = format!("a{}", "é".repeat(200));
        assert_eq!(excerpt(&page, 300).len(), 299);
        assert_eq!(excerpt("short", 300), "short");
    }

    const MESSAGE: &str = "<p>Adding <code>await</code> for tests.&nbsp;</p>\r\n<p>&nbsp;</p>\r\n<p></p>\r\n<p itemtype=\"http://schema.skype.com/CodeBlockEditor\" id=\"x_codeBlockEditor-1\">\r\n&nbsp;</p>\r\n<pre class=\"language-plaintext\" itemid=\"codeBlockEditor-1\"><code>reviews:<br>  path_instructions:<br> &nbsp;&nbsp; - path: &quot;**/*.test.{ts,tsx}&quot;<br><br> &nbsp;&nbsp;&nbsp;&nbsp; run on `bun:test`</code></pre>\r\n<p></p>\r\n<p>&nbsp;</p>\r\n<p>It does not block me</p>";

    #[test]
    fn a_teams_code_block_is_split_out_with_its_whitespace_intact() {
        let segments = split_code_blocks(MESSAGE);
        assert_eq!(segments.len(), 3, "{segments:?}");
        assert!(matches!(&segments[0], BodySegment::Html(h) if h.contains("<code>await</code>") && !h.contains("CodeBlockEditor")));
        assert_eq!(
            segments[1],
            BodySegment::Code {
                language: Some("plaintext".into()),
                code: "reviews:\n  path_instructions:\n    - path: \"**/*.test.{ts,tsx}\"\n\n      run on `bun:test`".into(),
            }
        );
        assert!(matches!(&segments[2], BodySegment::Html(h) if h.contains("It does not block me")));
    }

    #[test]
    fn a_message_without_code_is_one_segment() {
        assert_eq!(split_code_blocks("<p>hi</p>"), vec![BodySegment::Html("<p>hi</p>".into())]);
    }
}

/// A meeting or call recording message (`RichText/Media_CallRecording`):
/// what its `URIObject` carries for the tile the official client draws.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingCard {
    pub title: String,
    /// The SharePoint/OneDrive playback link.
    pub href: String,
    /// AMS object id of the thumbnail (fetched authed, like message images).
    pub thumbnail_id: Option<String>,
    /// RecordingContent timestamp in UTC milliseconds, independent of delivery time.
    #[serde(default)]
    pub recorded_at: Option<i64>,
    /// "36:11" style.
    pub duration: Option<String>,
    /// The file's name in OneDrive (`OriginalName`), for downloads.
    #[serde(default)]
    pub file_name: Option<String>,
}

/// `None` for interim chunk messages (no playback link yet): the finished
/// recording arrives as its own message.
pub fn parse_recording_card(content: &str) -> Option<RecordingCard> {
    if !content.contains("Video.2/CallRecording") {
        return None;
    }
    let between = |open: &str, close: &str| -> Option<&str> {
        let start = content.find(open)? + open.len();
        let end = content[start..].find(close)? + start;
        Some(&content[start..end])
    };
    let href = between("<a href=\"", "\"").filter(|h| !h.is_empty())?.to_string();
    let file_name = between("<OriginalName v=\"", "\"").filter(|n| !n.is_empty()).map(|n| n.replace("&amp;", "&"));
    let title = between("<Title>", "</Title>")
        .map(html_to_text)
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "Meeting recording".to_string());
    let thumbnail_id = attr_values(content, "url_thumbnail")
        .into_iter()
        .find(|u| !u.is_empty())
        .and_then(|u| Some(u.split("/objects/").nth(1)?.split('/').next()?.to_string()));
    let duration = attr_values(content, "duration").into_iter().find_map(|d| pretty_duration(&d));
    let recorded_at = content.split_once("<RecordingContent ")
        .and_then(|(_, attrs)| attrs.split_once('>'))
        .and_then(|(attrs, _)| attr_values(attrs, "timestamp").into_iter().next())
        .and_then(|stamp| chrono::DateTime::parse_from_rfc3339(&stamp).ok())
        .map(|stamp| stamp.timestamp_millis());
    Some(RecordingCard { title, href, thumbnail_id, duration, file_name, recorded_at })
}

/// "0:36:11.96" -> "36:11", "1:02:03" stays hours-first.
fn pretty_duration(raw: &str) -> Option<String> {
    let whole = raw.split('.').next()?;
    let parts: Vec<&str> = whole.split(':').collect();
    let [hours, minutes, seconds] = parts.as_slice() else {
        return Some(whole.to_string());
    };
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    Some(if hours > 0 { format!("{hours}:{minutes:02}:{seconds}") } else { format!("{minutes}:{seconds}") })
}

#[cfg(test)]
mod recording_tests {
    use super::*;

    const CARD: &str = "<URIObject format_version=\"1.1\" type=\"Video.2/CallRecording.1\" url_thumbnail=\"https://us-prod.asyncgw.teams.microsoft.com/v1/objects/0-cus-d11-d5f49c5d6b8859eb6a52e462c9270530/views/thumbnail_small\" uri=\"\" version=\"1.0\"><RecordingStatus status=\"Success\" code=\"200\" /><Title>ChatGPT Ads</Title><a href=\"https://example-my.sharepoint.com/:v:/g/personal/k/IQBSe2aw\">Play</a><RecordingContent contentTypes=\"Recording+Transcript\" timestamp=\"2026-08-28T19:07:27Z\" duration=\"0:36:11.96\" canVideoExpire=\"True\"></RecordingContent></URIObject>";

    #[test]
    fn a_finished_recording_parses_into_a_card() {
        assert_eq!(
            parse_recording_card(CARD),
            Some(RecordingCard {
                title: "ChatGPT Ads".into(),
                href: "https://example-my.sharepoint.com/:v:/g/personal/k/IQBSe2aw".into(),
                thumbnail_id: Some("0-cus-d11-d5f49c5d6b8859eb6a52e462c9270530".into()),
                duration: Some("36:11".into()),
                recorded_at: Some(chrono::DateTime::parse_from_rfc3339("2026-08-28T19:07:27Z").unwrap().timestamp_millis()),
                file_name: None,
            })
        );
    }

    #[test]
    fn an_interim_chunk_with_no_link_is_not_a_card() {
        let interim = CARD.replace("https://example-my.sharepoint.com/:v:/g/personal/k/IQBSe2aw", "");
        assert_eq!(parse_recording_card(&interim), None);
    }

    #[test]
    fn recordings_preview_as_such() {
        assert_eq!(Preview::line(CARD, false), Preview { icon: Some(PreviewIcon::Video), text: "Meeting recording".into() });
    }
}

/// A message body as markdown, for copying transcripts out of the app.
/// Code blocks become fences; inline markup becomes the usual markers;
/// links become `[text](href)`; emoji images their Unicode; other images a
/// placeholder.
pub fn html_to_markdown(html: &str) -> String {
    // At most one blank line in a row, and none at the edges.
    let mut lines = markdown_lines_with(html, false);
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n")
}

/// Pasted clipboard HTML as markdown for the composer: preserves CSS
/// `white-space` (`pre`, `pre-wrap`, `break-spaces`) spaces and tabs while
/// collapsing normal HTML whitespace as usual.
pub fn paste_html_to_markdown(html: &str) -> String {
    let mut lines = markdown_lines_with(html, true);
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines.join("\n")
}

/// The markdown of a message body for editing it: every blank line the
/// sender left stays (a `<br>` before a non-breaking space, an empty
/// paragraph), so the box shows what the message shows; only the edges are
/// trimmed.
pub fn message_markdown(html: &str) -> String {
    markdown_lines_with(html, false).join("\n")
}

/// The markdown lines of `html`, trailing blank lines and leading ones
/// dropped.
fn markdown_lines_with(html: &str, preserve_css_ws: bool) -> Vec<String> {
    let mut out = String::new();
    for segment in split_code_blocks(html) {
        match segment {
            BodySegment::Code { language, code } => {
                out.push('\n');
                out.push_str("```");
                // Teams names a block with no language plaintext.
                out.push_str(language.as_deref().filter(|l| *l != "plaintext").unwrap_or(""));
                out.push('\n');
                out.push_str(&code);
                out.push_str("\n```\n");
            }
            BodySegment::Html(h) => out.push_str(&markdown_with_quotes(&collapse_html_whitespace(&h, preserve_css_ws), preserve_css_ws)),
        }
    }
    let mut lines: Vec<String> = out.lines().map(|l| l.trim_end().to_string()).collect();
    while lines.first().is_some_and(|l| l.is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// Value of a tag's `style` attribute, supporting single or double quotes
/// and ASCII case-insensitive attribute names.
fn tag_style_attr(tag: &str) -> Option<&str> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'"' | b'\'') {
            let quote = bytes[i];
            i += 1;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            continue;
        }
        if bytes[i].is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if bytes.get(i..i + 5).is_some_and(|s| s.eq_ignore_ascii_case(b"style")) {
                let mut j = i + 5;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'=') {
                    j += 1;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if let Some(&quote @ (b'"' | b'\'')) = bytes.get(j) {
                        let start = j + 1;
                        let end = bytes[start..].iter().position(|&b| b == quote)? + start;
                        return tag.get(start..end);
                    }
                }
            }
            continue;
        }
        i += 1;
    }
    None
}

/// Whether a tag's inline CSS `white-space` (or `white-space-collapse`)
/// declaration preserves spaces and tabs (`pre`, `pre-wrap`, `break-spaces`),
/// explicitly resets to collapsing, or inherits (`None`).
fn css_preserves_whitespace(tag: &str) -> Option<bool> {
    let style = tag_style_attr(tag)?;
    let mut result = None;
    for decl in style.split(';') {
        let Some((name, raw)) = decl.split_once(':') else { continue };
        let prop = name.trim();
        let val = raw.trim();
        let val = val
            .rsplit_once('!')
            .filter(|(_, tail)| tail.trim().eq_ignore_ascii_case("important"))
            .map_or(val, |(head, _)| head.trim());
        if prop.eq_ignore_ascii_case("white-space") {
            let lower = val.to_ascii_lowercase();
            match lower.as_str() {
                "pre" | "pre-wrap" | "break-spaces" => result = Some(true),
                "normal" | "nowrap" | "pre-line" | "initial" | "unset" | "revert" => result = Some(false),
                _ => {}
            }
        } else if prop.eq_ignore_ascii_case("white-space-collapse") {
            let lower = val.to_ascii_lowercase();
            match lower.as_str() {
                "preserve" | "break-spaces" => result = Some(true),
                "collapse" | "preserve-breaks" | "initial" | "unset" | "revert" => result = Some(false),
                _ => {}
            }
        }
    }
    result
}

/// Track inherited CSS whitespace preservation across opening and closing tags.
fn update_ws_stack(stack: &mut Vec<(String, bool)>, tag: &str) {
    const VOIDS: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
    let inner = tag.trim_start_matches('<').trim_end_matches('>').trim();
    if inner.is_empty() || inner.starts_with(['!', '?']) || inner.ends_with('/') {
        return;
    }
    let closing = inner.starts_with('/');
    let name = inner
        .trim_start_matches('/')
        .split(|c: char| c == '/' || c.is_whitespace())
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.is_empty() || VOIDS.contains(&name.as_str()) {
        return;
    }
    if closing {
        if let Some(pos) = stack.iter().rposition(|(n, _)| *n == name) {
            stack.truncate(pos);
        }
    } else {
        let inherited = stack.last().is_some_and(|(_, p)| *p);
        let preserves = css_preserves_whitespace(tag).unwrap_or(inherited || name == "pre");
        stack.push((name, preserves));
    }
}

/// `html` with its whitespace as a browser reads it: line breaks and tabs
/// are spaces, a run of them one space, and whitespace touching a block
/// tag (the newlines the official client puts between `<p>`s) is nothing.
/// `&nbsp;` is an entity, not whitespace, and stays. When `preserve_css_ws`
/// is set, text inside elements inheriting CSS `white-space: pre`,
/// `pre-wrap`, or `break-spaces` keeps its spaces, tabs, and line breaks.
fn collapse_html_whitespace(html: &str, preserve_css_ws: bool) -> String {
    const BLOCKS: [&str; 14] = ["html", "body", "p", "div", "blockquote", "br", "ul", "ol", "li", "pre", "h1", "h2", "h3", "h4"];
    let tag_name = |tag: &str| {
        tag.trim_start_matches('<')
            .trim_start_matches('/')
            .split(|c: char| c == '>' || c == '/' || c.is_whitespace())
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    let mut after_block = true;
    let mut ws_stack: Vec<(String, bool)> = Vec::new();
    while !rest.is_empty() {
        let (text, tag, after) = match rest.find('<') {
            Some(i) => match rest[i..].find('>') {
                Some(j) => (&rest[..i], &rest[i..i + j + 1], &rest[i + j + 1..]),
                None => (rest, "", ""),
            },
            None => (rest, "", ""),
        };
        let is_comment = tag.starts_with("<!--");
        let before_block = !tag.is_empty() && BLOCKS.contains(&tag_name(tag).as_str());
        if preserve_css_ws && ws_stack.last().is_some_and(|(_, p)| *p) {
            out.push_str(text);
        } else {
            // Whitespace right after a block tag goes; the rest is one space,
            // unless it runs into a block tag.
            let mut space = false;
            let mut seen = false;
            for c in text.chars() {
                if c.is_ascii_whitespace() {
                    space = true;
                } else {
                    if space && (seen || !after_block) {
                        out.push(' ');
                    }
                    space = false;
                    seen = true;
                    out.push(c);
                }
            }
            if space && (seen || !after_block) && !before_block {
                out.push(' ');
            }
        }
        out.push_str(tag);
        if !tag.is_empty() {
            if !is_comment {
                after_block = before_block;
            }
            if preserve_css_ws {
                update_ws_stack(&mut ws_stack, tag);
            }
        }
        rest = after;
    }
    out
}

/// Inline markdown for `html`, its `<blockquote>`s as `> ` lines.
fn markdown_with_quotes(html: &str, preserve_css_ws: bool) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(start) = rest.find("<blockquote") {
        let Some(open_end) = rest[start..].find('>') else { break };
        let inner_start = start + open_end + 1;
        let Some(close) = rest[inner_start..].find("</blockquote>") else { break };
        out.push_str(&inline_markdown(&rest[..start], preserve_css_ws));
        let quoted = inline_markdown(&rest[inner_start..inner_start + close], preserve_css_ws);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        for line in quoted.trim_matches('\n').lines() {
            out.push_str("> ");
            out.push_str(line);
            out.push('\n');
        }
        rest = &rest[inner_start + close + "</blockquote>".len()..];
    }
    out.push_str(&inline_markdown(rest, preserve_css_ws));
    out
}

fn inline_markdown(html: &str, preserve_css_ws: bool) -> String {
    // A mark stands against its words (`wrap_pairs`): blanks at either end
    // of what it was on go outside it, and around nothing there is none.
    // `marks` is where each one open began.
    fn mark(out: &mut String, marks: &mut Vec<usize>, delim: &str, closing: bool) {
        if !closing {
            marks.push(out.len());
            return out.push_str(delim);
        }
        let marked = marks.pop().map(|start| out.split_off(start)).unwrap_or_default();
        let Some(inner) = marked.strip_prefix(delim) else {
            // (Closed out of turn: kept as it came.)
            out.push_str(&marked);
            return out.push_str(delim);
        };
        let blank = [' ', '\t', '\n'];
        let words = inner.trim_matches(blank);
        if words.is_empty() {
            return out.push_str(inner);
        }
        let (before, rest) = inner.split_at(inner.len() - inner.trim_start_matches(blank).len());
        let after = &rest[words.len()..];
        for part in [before, delim, words, delim, after] {
            out.push_str(part);
        }
    }
    let mut marks = Vec::new();
    let mut out = String::new();
    let mut link_hrefs: Vec<Option<String>> = Vec::new();
    // The spans open: whether each is the red one (`==`).
    let mut spans: Vec<bool> = Vec::new();
    // The lists open, outermost first: whether each is numbered, and the
    // number of its last item.
    let mut lists: Vec<(bool, usize)> = Vec::new();
    let mut ws_stack: Vec<(String, bool)> = Vec::new();
    let mut chars = html.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '<' => {
                let mut tag = String::new();
                for t in chars.by_ref() {
                    if t == '>' {
                        break;
                    }
                    tag.push(t);
                }
                if preserve_css_ws {
                    update_ws_stack(&mut ws_stack, &format!("<{tag}>"));
                }
                let closing = tag.starts_with('/');
                let name = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("").to_lowercase();
                match name.as_str() {
                    // (Inside an item, a line of it: indented past its
                    // marker, so the box makes it the item's again.)
                    "br" => {
                        out.push('\n');
                        out.push_str(&"  ".repeat(lists.len()));
                    }
                    // A block's end is a line's end; a `<br>` right before
                    // it, or an empty block, adds no line (as a browser
                    // draws them).
                    "p" | "div" | "h1" | "h2" | "h3" | "h4" if closing => {
                        if !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                    "li" if !closing => {
                        if !out.is_empty() && !out.ends_with('\n') {
                            out.push('\n');
                        }
                        // The marker the box turns back into the list,
                        // indented two spaces per level.
                        out.push_str(&"  ".repeat(lists.len().saturating_sub(1)));
                        match lists.last_mut() {
                            Some((true, number)) => {
                                *number += 1;
                                out.push_str(&format!("{number}. "));
                            }
                            _ => out.push_str("- "),
                        }
                    }
                    // A list stands off from what is around it, as it is
                    // drawn: a blank line above the outermost and one
                    // below (which the send takes for that gap again,
                    // see `wrap_blocks`).
                    "ul" | "ol" if !closing => {
                        if lists.is_empty() && !out.is_empty() {
                            while !out.ends_with("\n\n") {
                                out.push('\n');
                            }
                        }
                        // (`<ol start="3">` counts from 3.)
                        let start = attr_values(&format!("<{tag}>"), "start").first().and_then(|start| start.trim().parse::<usize>().ok()).unwrap_or(1);
                        lists.push((name == "ol", start.saturating_sub(1)));
                    }
                    "ul" | "ol" => {
                        lists.pop();
                        if !out.ends_with('\n') {
                            out.push('\n');
                        }
                        if lists.is_empty() {
                            out.push('\n');
                        }
                    }
                    "span" => {
                        let red = if closing { spans.pop().unwrap_or(false) } else {
                            let red = tag_style(&format!("<{tag}>")).is_some_and(|(from, to)| is_red(&format!("<{tag}>")[from..to]));
                            spans.push(red);
                            red
                        };
                        if red {
                            mark(&mut out, &mut marks, "==", closing);
                        }
                    }
                    "b" | "strong" => mark(&mut out, &mut marks, "**", closing),
                    "i" | "em" => mark(&mut out, &mut marks, "*", closing),
                    "u" | "ins" => mark(&mut out, &mut marks, "__", closing),
                    "s" | "del" | "strike" => mark(&mut out, &mut marks, "~~", closing),
                    "code" => out.push('`'),
                    "a" if !closing => {
                        // A mention is drawn as a link but isn't one.
                        let href = attr_values(&format!("<{tag}>"), "href")
                            .into_iter()
                            .next()
                            .filter(|h| !h.is_empty() && !h.starts_with("mention:"))
                            .map(|h| h.replace("&amp;", "&"));
                        if href.is_some() {
                            out.push('[');
                        }
                        link_hrefs.push(href);
                    }
                    "a" => {
                        if let Some(Some(href)) = link_hrefs.pop() {
                            out.push_str(&format!("]({href})"));
                        }
                    }
                    "img" => {
                        let tag = format!("<{tag}>");
                        match attr_values(&tag, "alt").into_iter().next().filter(|a| !a.is_empty()) {
                            Some(alt) => out.push_str(&alt),
                            None => out.push_str("[Image]"),
                        }
                    }
                    _ => {}
                }
            }
            // (Between words, a line's end in the markup is a space unless
            // CSS white-space preserves tabs and line breaks on paste.)
            '&' => {
                let preserved = preserve_css_ws && ws_stack.last().is_some_and(|(_, p)| *p);
                out.extend(entity(&mut chars).map(|c| if !preserved && matches!(c, '\n' | '\t') { ' ' } else { c }));
            }
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod markdown_copy_tests {
    use super::*;

    #[test]
    fn inline_markup_becomes_markdown() {
        let html = "<p>see <strong>this</strong> and <a href=\"https://x.dev/a\">the docs</a>, <code>let x</code> <em>soon</em></p>";
        assert_eq!(html_to_markdown(html), "see **this** and [the docs](https://x.dev/a), `let x` *soon*");
    }

    #[test]
    fn paragraphs_lists_and_images_keep_their_shape() {
        let html = "<p>plan:</p><ul><li>one</li><li>two</li></ul><p><img src=\"x\" alt=\"🙂\"> and <img src=\"y\"></p>";
        assert_eq!(html_to_markdown(html), "plan:\n\n- one\n- two\n\n🙂 and [Image]");
    }

    /// Text copied from a rendered page (2026-11-30, a list between
    /// paragraphs): the box had a blank line above each list and none
    /// below.
    #[test]
    fn a_list_stands_off_from_what_follows_it_as_from_what_it_follows() {
        let html = "<p>These five:</p>\n<ul>\n<li><a href=\"https://x.dev/1\">6103</a> Costs</li>\n<li><a href=\"https://x.dev/2\">6099</a> Floors</li>\n</ul>\n<p>These two:</p>\n<ul>\n<li>6122 Builds</li>\n</ul>";
        let markdown = "These five:\n\n- [6103](https://x.dev/1) Costs\n- [6099](https://x.dev/2) Floors\n\nThese two:\n\n- 6122 Builds";
        assert_eq!(html_to_markdown(html), markdown);
        assert_eq!(message_markdown(html), markdown);
    }

    /// A numbered list read into the box (a message being edited, one
    /// copied or pasted with its markup) keeps its numbers: it had come
    /// out as bullets, so an edit sent it back as a bulleted list.
    #[test]
    fn a_numbered_list_keeps_its_numbers_as_markdown() {
        let html = "<ol>\r\n<li>hello</li><li>world</li></ol>\r\n<p>after</p>";
        assert_eq!(message_markdown(html), "1. hello\n2. world\n\nafter");
        assert_eq!(html_to_markdown(html), "1. hello\n2. world\n\nafter");
        assert_eq!(message_markdown("<ol start=\"3\"><li>three</li><li>four</li></ol>"), "3. three\n4. four");
        // One list inside another is indented, as the box reads it.
        for html in ["<ol><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ol>", "<ol><li>a<ul><li>b</li></ul></li><li>c</li></ol>", "<ul><li>a<ol><li>b</li></ol></li><li>c</li></ul>"] {
            assert_eq!(compose_html(&message_markdown(html)), html, "{}", message_markdown(html));
        }
    }

    #[test]
    fn a_list_inside_a_list_makes_no_blank_line() {
        let html = "<ul><li>one<ul><li>sub</li></ul></li><li>two</li></ul><p>after</p>";
        assert_eq!(message_markdown(html), "- one\n  - sub\n- two\n\nafter");
    }

    /// The blank lines the box shows around a list are the list's own gap:
    /// a message read into the box and sent from it again is the message.
    #[test]
    fn the_gap_around_a_list_is_not_sent() {
        for html in [
            "<p>intro</p><ul><li>a</li><li>b</li></ul><p>after</p><ul><li>c</li></ul>",
            "<ul><li>a</li></ul><ul><li>b</li></ul>",
            "<p>intro</p><p>&nbsp;</p><ul><li>a</li></ul><p>&nbsp;</p><p>after</p>",
            "<ul><li>a</li></ul><p>&nbsp;</p><ul><li>b</li></ul>",
        ] {
            assert_eq!(compose_html(&message_markdown(html)), html, "{}", message_markdown(html));
        }
        // Typed by hand with no blank lines, it is the same message.
        assert_eq!(compose_html("intro\n- a\n- b\nafter"), "<p>intro</p><ul><li>a</li><li>b</li></ul><p>after</p>");
    }

    #[test]
    fn code_blocks_become_fences() {
        let html = "<p>run</p><pre class=\"language-bash\"><code>echo hi<br>ls&nbsp;-la</code></pre>";
        assert_eq!(html_to_markdown(html), "run\n\n```bash\necho hi\nls -la\n```");
    }

    #[test]
    fn paste_html_preserves_css_pre_whitespace_while_normal_html_collapses() {
        let pre_wrap = "<div style=\"white-space: pre-wrap\"><strong>Design  review\tchecklist</strong></div>";
        assert_eq!(paste_html_to_markdown(pre_wrap), "**Design  review\tchecklist**");
        // Received messages retain normal HTML whitespace collapsing.
        assert_eq!(html_to_markdown(pre_wrap), "**Design review checklist**");
        assert_eq!(message_markdown(pre_wrap), "**Design review checklist**");

        // Other CSS pre values, single quotes, !important, entities, and Chrome clipboard wrappers.
        let pre = "<div style='color: #333; white-space: pre !important'><em>A  B\tC</em></div>";
        assert_eq!(paste_html_to_markdown(pre), "*A  B\tC*");
        let break_spaces = "<span style=\"white-space: break-spaces\"><strong>One  two&#9;three</strong></span>";
        assert_eq!(paste_html_to_markdown(break_spaces), "**One  two\tthree**");
        let chrome_wrap = "<html>\r\n<body>\r\n<!--StartFragment--><div style=\"white-space: pre-wrap\"><strong>Design  review\tchecklist</strong></div><!--EndFragment-->\r\n</body>\r\n</html>";
        assert_eq!(paste_html_to_markdown(chrome_wrap), "**Design  review\tchecklist**");

        // Nested white-space: normal restores collapsing inside a pre-wrap parent.
        let overridden = "<div style=\"white-space: pre-wrap\"><strong>a  b</strong> <span style=\"white-space: normal\">c  \td</span>  e</div>";
        assert_eq!(paste_html_to_markdown(overridden), "**a  b** c d  e");

        // Normal HTML without white-space: pre/pre-wrap/break-spaces still collapses.
        let normal = "<div><strong>Design  review\tchecklist</strong></div>";
        assert_eq!(paste_html_to_markdown(normal), "**Design review checklist**");
        let fake_attr = "<div data-style=\"white-space: pre-wrap\" title=\"style='white-space: pre'\"><strong>Design  review\tchecklist</strong></div>";
        assert_eq!(paste_html_to_markdown(fake_attr), "**Design review checklist**");
    }
}


/// One line of a meeting transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VttCue {
    /// "h:mm:ss" from the start of the recording.
    pub start: String,
    pub speaker: Option<String>,
    pub text: String,
}

/// Read Teams' WebVTT transcript: cue ids, `hh:mm:ss.mmm --> hh:mm:ss.mmm`
/// timing lines, and `<v Speaker>text</v>` payloads that may run over
/// several lines. Consecutive cues by the same speaker are joined, so the
/// result reads as turns.
pub fn parse_vtt(vtt: &str) -> Vec<VttCue> {
    let mut cues: Vec<VttCue> = Vec::new();
    let mut start: Option<String> = None;
    let mut payload = String::new();
    let flush = |cues: &mut Vec<VttCue>, start: &Option<String>, payload: &mut String| {
        let raw = payload.trim().to_string();
        payload.clear();
        if raw.is_empty() {
            return;
        }
        let (speaker, text) = match raw.strip_prefix("<v ") {
            Some(rest) => match rest.split_once('>') {
                Some((name, body)) => (Some(name.trim().to_string()), body.trim_end_matches("</v>").to_string()),
                None => (None, raw.clone()),
            },
            None => (None, raw.clone()),
        };
        let text = html_to_text(&text).trim().to_string();
        if text.is_empty() {
            return;
        }
        match cues.last_mut() {
            Some(last) if last.speaker == speaker && speaker.is_some() => {
                last.text.push(' ');
                last.text.push_str(&text);
            }
            _ => cues.push(VttCue { start: start.clone().unwrap_or_default(), speaker, text }),
        }
    };
    for line in vtt.lines() {
        let line = line.trim();
        if line.is_empty() {
            flush(&mut cues, &start, &mut payload);
            start = None;
            continue;
        }
        if let Some((from, _)) = line.split_once("-->") {
            flush(&mut cues, &start, &mut payload);
            start = Some(short_stamp(from.trim()));
            continue;
        }
        if line == "WEBVTT" || start.is_none() {
            continue; // header, or a cue id
        }
        if !payload.is_empty() {
            payload.push(' ');
        }
        payload.push_str(line);
    }
    flush(&mut cues, &start, &mut payload);
    cues
}

/// "00:00:03.457" -> "0:00:03"; "01:02:03.000" -> "1:02:03".
fn short_stamp(stamp: &str) -> String {
    let whole = stamp.split('.').next().unwrap_or(stamp);
    let parts: Vec<&str> = whole.split(':').collect();
    match parts.as_slice() {
        [h, m, s] => format!("{}:{m}:{s}", h.trim_start_matches('0').to_string().max("0".to_string())),
        [m, s] => format!("0:{m}:{s}"),
        _ => whole.to_string(),
    }
}

#[cfg(test)]
mod vtt_tests {
    use super::{parse_vtt, VttCue};

    #[test]
    fn cues_by_the_same_speaker_join_into_turns() {
        let vtt = "WEBVTT\n\nabc/6-0\n00:00:03.457 --> 00:00:05.916\n<v Nora Ellison>and really answers,\nit's more like</v>\n\nabc/6-1\n00:00:05.916 --> 00:00:08.376\n<v Nora Ellison>just I want</v>\n\nabc/5-0\n00:01:07.337 --> 00:01:07.897\n<v Augie Luebbers>Oh, sure.</v>\n";
        assert_eq!(
            parse_vtt(vtt),
            vec![
                VttCue { start: "0:00:03".into(), speaker: Some("Nora Ellison".into()), text: "and really answers, it's more like just I want".into() },
                VttCue { start: "0:01:07".into(), speaker: Some("Augie Luebbers".into()), text: "Oh, sure.".into() },
            ]
        );
    }

    #[test]
    fn emoji_pictures_read_as_their_characters() {
        let html = r#"<p>emoji test <img itemscope="" itemtype="http://schema.skype.com/Emoji" itemid="praying" src="https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/praying/default/20_f.png" title="Praying" alt="🙏" style="width:20px; height:20px"> and <img src="https://x/objects/0-abc/views/imgo" alt="a picture"></p>"#;
        assert_eq!(super::html_to_text(html), "emoji test 🙏 and");
        assert_eq!(super::Preview::line(html, true).text, "You: emoji test 🙏 and");
    }
}

/// `s` percent-encoded for one path segment or query value of a URL:
/// everything but the unreserved characters.
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `%XX` escapes in a URL's text decoded.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).filter(|_| bytes[i] == b'%').and_then(|hex| std::str::from_utf8(hex).ok());
        if let Some(v) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The composer's stand-in for a staged picture: `[image N]`, N counting
/// the staged pictures from 1. Where it sits in the text is where the
/// picture goes in the message.
pub fn image_token(n: usize) -> String {
    format!("[image {n}]")
}

/// Every image token in `text`: its byte range and its number, in order.
pub fn image_tokens(text: &str) -> Vec<(std::ops::Range<usize>, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("[image ").map(|i| i + from) {
        let digits_at = i + "[image ".len();
        let digits = text[digits_at..].bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 && text[digits_at + digits..].starts_with(']') {
            let end = digits_at + digits + 1;
            if let Ok(n) = text[digits_at..digits_at + digits].parse::<usize>() {
                out.push((i..end, n));
            }
            from = end;
        } else {
            from = digits_at;
        }
    }
    out
}

/// `text` without the token of picture `removed` (and one space beside it,
/// so the words around it don't run together; a token alone on its line
/// takes the line with it), the later pictures' tokens counting one lower.
pub fn renumber_image_tokens(text: &str, removed: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (range, n) in image_tokens(text) {
        let before = &text[from..range.start];
        if n == removed {
            let opens_line = range.start == 0 || text[..range.start].ends_with('\n');
            let after = &text[range.end..];
            if opens_line && (after.is_empty() || after.starts_with('\n')) {
                out.push_str(before);
                if after.starts_with('\n') {
                    from = range.end + 1;
                } else {
                    // (The last line: the break before it goes.)
                    if out.ends_with('\n') {
                        out.pop();
                    }
                    from = range.end;
                }
                continue;
            }
            // A space on one side goes with the token.
            let after_space = text[range.end..].starts_with(' ');
            if before.ends_with(' ') && !after_space {
                out.push_str(&before[..before.len() - 1]);
            } else {
                out.push_str(before);
            }
            from = if after_space { range.end + 1 } else { range.end };
            continue;
        }
        out.push_str(before);
        out.push_str(&image_token(if n > removed { n - 1 } else { n }));
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

#[cfg(test)]
mod image_token_tests {
    use super::*;

    #[test]
    fn tokens_are_found_with_their_numbers() {
        let t = "see [image 1] and [image 12], not [image] or [image x]";
        let found: Vec<(usize, &str)> = image_tokens(t).into_iter().map(|(r, n)| (n, &t[r])).collect();
        assert_eq!(found, vec![(1, "[image 1]"), (12, "[image 12]")]);
    }

    #[test]
    fn removing_a_picture_drops_its_token_and_renumbers_the_rest() {
        assert_eq!(renumber_image_tokens("a [image 1] b\n[image 2]\n[image 3] c", 2), "a [image 1] b\n[image 2] c");
        assert_eq!(renumber_image_tokens("words\n[image 1]", 1), "words");
        assert_eq!(renumber_image_tokens("[image 1]\n[image 2]\nwords", 1), "[image 1]\nwords");
        assert_eq!(renumber_image_tokens("[image 1]", 1), "");
        assert_eq!(renumber_image_tokens("[image 1] after", 1), "after");
        assert_eq!(renumber_image_tokens("before [image 1]", 1), "before");
    }
}

#[cfg(test)]
mod quote_tests {
    use super::{as_quote, compose_html, quote_runs, toggle_quote};

    #[test]
    fn the_boxs_quotes_are_the_runs_of_lines_the_send_makes_blockquotes() {
        let text = "hi\n> one\n> two\nmine\n  > three\n>\n> four\n>no\n- > item";
        let runs: Vec<&str> = quote_runs(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(runs, ["> one\n> two", "  > three\n>\n> four"]);
        // As many quotes as the send makes of it.
        assert_eq!(compose_html(text).matches("<blockquote>").count(), runs.len());
        // A fenced block's lines are its code.
        let fenced = "> a\n```\n> code\n```\n> b";
        let runs: Vec<&str> = quote_runs(fenced).into_iter().map(|r| &fenced[r]).collect();
        assert_eq!(runs, ["> a", "> b"]);
        assert_eq!(compose_html(fenced).matches("<blockquote>").count(), 2);
        assert!(quote_runs("no quote here\n").is_empty());
    }

    #[test]
    fn copied_words_become_one_quote_and_go_out_as_one_block() {
        // A checklist copied whole: its numbers stay the words typed, a
        // blank line between its parts stays inside the quote.
        let quote = as_quote("1. Ship the fix\r\n2. Tell Felix\n\nThanks\n");
        assert_eq!(quote, "> 1. Ship the fix\n> 2. Tell Felix\n>\n> Thanks");
        assert_eq!(compose_html(&quote), "<blockquote><p>1. Ship the fix<br>2. Tell Felix<br><br>Thanks</p></blockquote>");
        // An answer typed under each point parts the quote there.
        let answered = "> 1. Ship the fix\nDone.\n> 2. Tell Felix\nWill do.";
        assert_eq!(
            compose_html(answered),
            "<blockquote><p>1. Ship the fix</p></blockquote><p>Done.</p><blockquote><p>2. Tell Felix</p></blockquote><p>Will do.</p>"
        );
    }

    #[test]
    fn the_toggle_quotes_the_lines_touched_and_unquotes_them_again() {
        let text = "before\none\n\ntwo\nafter";
        // From inside "one" to inside "two".
        let (quoted, (a, b)) = toggle_quote(text, 8, 13);
        assert_eq!(quoted, "before\n> one\n>\n> two\nafter");
        assert_eq!(&quoted[a..b], "> one\n>\n> two");
        let (back, (a, b)) = toggle_quote(&quoted, a, b);
        assert_eq!(back, text);
        assert_eq!(&back[a..b], "one\n\ntwo");
        // The caret alone: its line.
        assert_eq!(toggle_quote("a\nb", 3, 3).0, "a\n> b");
        assert_eq!(toggle_quote("a\n> b", 2, 2).0, "a\nb");
        // A selection of whole lines ends at the next line's start, which
        // it does not touch.
        assert_eq!(toggle_quote("a\nb\nc", 0, 2).0, "> a\nb\nc");
        // Some quoted and some not: all become the quote.
        assert_eq!(toggle_quote("> a\nb", 0, 5).0, "> a\n> b");
        // An empty box: nothing to quote.
        assert_eq!(toggle_quote("", 0, 0).0, "");
    }
}

#[cfg(test)]
mod red_tests {
    use super::{compose_html, forced_colors, html_to_markdown, markup_spans, without_forced_colors, MarkupStyle};

    #[test]
    fn red_words_go_out_as_the_official_clients_font_colour_and_read_back() {
        let html = compose_html("Ship it?\n==Done.==");
        assert_eq!(html, "<p>Ship it?<br><span style=\"color:#B6424C\">Done.</span></p>");
        assert_eq!(html_to_markdown(&html), "Ship it?\n==Done.==");
        // The official client's own, as it wrote it.
        assert_eq!(html_to_markdown("<p>Test1 <span style=\"color:#B6424C\">Test2</span></p>"), "Test1 ==Test2==");
        // A comparison is not a marker.
        for typed in ["a == b and c == d", "x==1 and y==2", "=== rule ===", "==alone"] {
            assert!(!compose_html(typed).contains("<span"), "{typed}");
        }
        assert_eq!(markup_spans("say ==this== now"), vec![(4..12, MarkupStyle::RED)]);
        // Drawn, so not a colour forced unseen, and Remove leaves it.
        assert!(forced_colors(&html).is_empty());
        let both = "<p><span style=\"color:#B6424C\">red</span> <span style=\"color:#f9f8fb\">pale</span></p>";
        assert_eq!(forced_colors(both), ["#f9f8fb"]);
        assert_eq!(without_forced_colors(both), "<p><span style=\"color:#B6424C\">red</span> <span>pale</span></p>");
    }

    #[test]
    fn a_line_under_an_item_and_indented_past_it_is_more_of_the_item() {
        let typed = "1. Top\n  1. Under\n    ==Yes.==\n  2. Next\n    ==No.==\n2. Last\n  ==Fine.==\nafter";
        let html = compose_html(typed);
        let red = |words: &str| format!("<br><span style=\"color:#B6424C\">{words}</span>");
        assert_eq!(
            html,
            format!("<ol><li>Top<ol><li>Under{}</li><li>Next{}</li></ol></li><li>Last{}</li></ol><p>after</p>", red("Yes."), red("No."), red("Fine."))
        );
        // And reads back as it was typed (the list's gap after it), to
        // go out the same again.
        assert_eq!(html_to_markdown(&html), typed.replace("\nafter", "\n\nafter"));
        assert_eq!(compose_html(&html_to_markdown(&html)), html);
        // A line at the item's own indent ends the list, as before.
        assert_eq!(compose_html("1. a\nb"), "<ol><li>a</li></ol><p>b</p>");
    }

    #[test]
    fn a_lines_indent_is_kept_as_typed() {
        // A list answered line by line goes as the text typed (its lists
        // would not show the numbers typed): its nesting stays.
        let html = compose_html("1. Top\n  1. Under\n  ==Yes.==\n  3. Next\n  ==No.==");
        assert_eq!(
            html,
            "<p>1. Top<br>&nbsp;&nbsp;1. Under<br>&nbsp;&nbsp;<span style=\"color:#B6424C\">Yes.</span><br>&nbsp;&nbsp;3. Next<br>&nbsp;&nbsp;<span style=\"color:#B6424C\">No.</span></p>"
        );
        assert_eq!(compose_html("> 1. Top\n>   1. Under"), "<blockquote><p>1. Top<br>&nbsp;&nbsp;1. Under</p></blockquote>");
        // A list that shows its numbers is still a list.
        assert_eq!(compose_html("1. a\n  1. b").matches("<ol>").count(), 2);
    }
}

#[cfg(test)]
mod quoted_tests {
    use super::{edit_properties, quoted_messages, with_quoted_messages};

    #[test]
    fn a_reply_names_the_message_it_quotes_as_the_official_client_does() {
        // Ours, and the official client's own (no blank attribute, no line ends).
        let ours = "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"1796926016555\">\r\n<strong itemprop=\"mri\" itemid=\"8:orgid:c1744c25\">coderabbit</strong><span itemprop=\"time\" itemid=\"1796926016555\"></span>\r\n<p itemprop=\"preview\">\u{1F4F7}</p>\r\n</blockquote>\r\n<p>yes</p>";
        let theirs = "<blockquote itemscope itemtype=\"http://schema.skype.com/Reply\" itemid=\"1796926016555\"><strong itemprop=\"mri\" itemid=\"8:orgid:c1744c25\">coderabbit</strong><span itemprop=\"time\" itemid=\"1796926016555\"></span><p itemprop=\"preview\">\u{1F4F7}</p></blockquote>\n<p>yes</p>";
        let want = "[{\"messageId\":1796926016555,\"sender\":\"8:orgid:c1744c25\",\"time\":1796926016555}]";
        assert_eq!(quoted_messages(ours).as_deref(), Some(want));
        assert_eq!(quoted_messages(theirs).as_deref(), Some(want));
        // Not a reply: a plain quote, a forward, words.
        for html in ["<blockquote><p>a quote</p></blockquote><p>mine</p>", "<blockquote itemtype=\"http://schema.skype.com/Forward\"><p>x</p></blockquote>", "<p>words</p>"] {
            assert_eq!(quoted_messages(html), None, "{html}");
        }
        // Sent with the message, beside what it has; never over one named.
        let sent = with_quoted_messages(serde_json::json!({"mentions": "[]"}), ours);
        assert_eq!(sent["qtdMsgs"], want);
        assert_eq!(sent["mentions"], "[]");
        assert_eq!(with_quoted_messages(serde_json::json!({"qtdMsgs": "kept"}), ours)["qtdMsgs"], "kept");
        assert_eq!(with_quoted_messages(serde_json::json!({}), "<p>words</p>"), serde_json::json!({}));
        // An edit of a reply keeps it.
        assert_eq!(edit_properties(&Default::default(), None, ours, None)["qtdMsgs"], want);
    }
}

#[cfg(test)]
mod round_trip_tests {
    use super::*;

    /// What an edit puts in the box, sent again with nothing changed.
    fn sent_again(html: &str) -> String {
        compose_html(&message_markdown(html))
    }

    #[test]
    fn marks_within_marks_and_at_blanks_go_back_as_they_were() {
        assert_eq!(message_markdown("<p><em><strong>x</strong></em></p>"), "***x***");
        assert!(!sent_again("<p><em><strong>x</strong></em></p>").contains('*'));
        assert_eq!(message_markdown("<p><em>a <strong>b</strong></em></p>"), "*a **b***");
        assert_eq!(message_markdown("<p>a<strong> b </strong>c</p>"), "a **b** c");
        assert_eq!(message_markdown("<p>a<strong></strong>b</p>"), "ab");
        assert_eq!(message_markdown("<ul><li><strong>Title<br></strong>answer</li></ul>").trim_end(), "- **Title**\n  answer");
    }

    #[test]
    fn numbered_blanks_are_blanks_and_not_words() {
        assert_eq!(code_text("a&#10;b&#9;c&#13;"), "a\nb\tc");
        assert_eq!(html_to_text("<p>a&#13;&#10;b&zwnj;&#8203;</p>").trim(), "a b");
        assert_eq!(message_markdown("<p>R&D &#8217;</p>"), "R&D \u{2019}");
    }

    #[test]
    fn an_edited_links_ampersands_go_back_as_they_were() {
        let html = "<p>see <a href=\"https://x.test/?a=1&amp;b=2\">docs</a></p>";
        assert_eq!(message_markdown(html), "see [docs](https://x.test/?a=1&b=2)");
        assert_eq!(sent_again(html), html);
    }

    #[test]
    fn marks_survive_an_edit() {
        assert_eq!(sent_again("<p><u>due</u> Friday</p>"), "<p><u>due</u> Friday</p>");
        assert_eq!(sent_again("<p><strong>Note: </strong>ship it</p>"), "<p><strong>Note:</strong> ship it</p>");
        assert_eq!(message_markdown("<p>a<strong> </strong>b</p>"), "a b");
        assert_eq!(html_to_markdown("<h2>Plan</h2>\n<p>text</p>"), "Plan\ntext");
    }

    #[test]
    fn balanced_parentheses_stay_in_a_link() {
        let url = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        let link = |label: &str| format!("<a href=\"{url}\">{label}</a>");
        assert_eq!(compose_html(url), format!("<p>{}</p>", link(url)));
        assert_eq!(compose_html(&format!("[Rust]({url})")), format!("<p>{}</p>", link("Rust")));
        assert_eq!(compose_html(&format!("(see {url}).")), format!("<p>(see {}).</p>", link(url)));
        assert_eq!(markup_spans(url), [(0..url.len(), MarkupStyle::LINK)]);
    }

    #[test]
    fn four_space_siblings_stay_siblings() {
        assert_eq!(compose_html("- a\n    - b\n    - c\n- d"), "<ul><li>a<ul><li>b</li><li>c</li></ul></li><li>d</li></ul>");
        assert_eq!(compose_html("- a\n    - b\n  - c"), "<ul><li>a<ul><li>b</li><li>c</li></ul></li></ul>");
        assert_eq!(compose_html("1. a\n    - b\n    - c\n2. d"), "<ol><li>a<ul><li>b</li><li>c</li></ul></li><li>d</li></ol>");
    }

    #[test]
    fn entities_are_decoded_or_left_never_dropped() {
        assert_eq!(html_to_text("<p>Don&#8217;t&#160;ship &#x2014; &rsquo;til</p>"), "Don\u{2019}t ship \u{2014} \u{2019}til");
        assert_eq!(html_to_text("R&D budget is set; go"), "R&D budget is set; go");
        assert_eq!(html_to_markdown("<p>&amp;lt; &bogus; AT&T</p>"), "&lt; &bogus; AT&T");
        assert_eq!(html_to_text("&#000000039;"), "'");
    }

    #[test]
    fn an_anonymous_name_keeps_no_words_of_the_real_one() {
        assert_eq!(anonymised_file_name("Dr. Hartley review").len(), 7);
        assert!(anonymised_file_name("Theo Hartley.pdf").ends_with(".pdf"));
        assert!(anonymised_file_name("logs.tar.gz").ends_with(".tar.gz"));
    }

    #[test]
    fn a_percent_sign_before_an_accent_is_text() {
        assert_eq!(percent_decode("%aé"), "%aé");
        assert_eq!(percent_decode("19%3Ameeting%40x%2"), "19:meeting@x%2");
    }
}
