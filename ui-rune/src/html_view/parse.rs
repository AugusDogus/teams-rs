//! Message HTML read into blocks and marked runs of text, as the GPUI app's
//! renderer reads it (gpui-component's `text/format/html.rs` with our
//! line-break patch): paragraphs closed as a browser closes them, `<br>` a
//! newline in its paragraph, lists, quotes, headings, rules, tables (the
//! first row the header), code blocks, and inline bold, italic, underline,
//! strike, code, links, mentions and `<mark>`. An emoji picture is its
//! Unicode `alt` (a custom emoji's `:name:`) marked with whose art it is
//! and its size, for the view to draw the picture in its place. The markup
//! comes from `teams_model::html::process_message_html`, so it is Teams'
//! own, but nothing here assumes it is well formed: an unclosed or stray
//! tag is closed or dropped.

use std::borrow::Cow;
use std::num::NonZeroUsize;
use std::ops::Range;

/// A block of a message body.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Para(Inline),
    /// `<h1>` to `<h6>`: the level, 1 to 6.
    Heading(u8, Inline),
    /// `start` is the first number of an ordered list, or absent for bullets.
    List { start: Option<usize>, items: Vec<Vec<Block>> },
    Quote(Vec<Block>),
    /// Rows of cells, the first row the header.
    Table(Vec<Vec<Inline>>),
    Rule,
    Code { language: Option<String>, code: String },
}

/// A run of text and the marks over byte ranges of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    /// A link: its address.
    Link(String),
    /// A mention (`mention:<id>` links): the id.
    Mention(String),
    /// `<mark>`: its colour as `0xRRGGBB` when the tag names one.
    Highlight(Option<u32>),
    /// Words in the official client's red (`teams_core::util::RED`): the
    /// one font colour drawn, in the theme's own red.
    Red,
    /// An emoji's picture, over the text it stands for (its character, or
    /// a custom emoji's `:name:`): its art and its side in points (20 in a
    /// line of text, 40 in a message of emoji alone).
    Emoji(EmojiArt, f32),
}

/// Whose art an emoji picture is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EmojiArt {
    /// A Teams emoticon, by the CDN frame its markup names: the 20 px one
    /// in a line of text, the 40 px one in a message of emoji alone, a
    /// tone's own (`…/emoticons/yes/default/20_f_s3.png`).
    Emoticon(String),
    /// A tenant's custom emoji, by its name, and the file the GPUI app's
    /// cache keeps its art in (the markup names it by that, not by its
    /// key).
    Custom { name: String, file: String },
}

fn emoji_art_of(src: &str, alt: &str) -> Option<EmojiArt> {
    match src.split_once("/emoticons/") {
        Some((_, after)) => {
            after.split('/').next().filter(|k| !k.is_empty())?;
            Some(EmojiArt::Emoticon(src.to_owned()))
        }
        None => {
            let file = src.strip_prefix("file://")?;
            let name = alt.strip_prefix(':')?.strip_suffix(':').filter(|n| !n.is_empty())?;
            Some(EmojiArt::Custom { name: name.to_owned(), file: file.to_owned() })
        }
    }
}

/// What an `<img>` in a message's text is drawn as: an emoticon's
/// picture (its CDN address names its key), a custom emoji's (the art the
/// picker cached, its `alt` its `:name:`), else nothing but its `alt`.
fn emoji_of(attrs: &[(Cow<'_, str>, Cow<'_, str>)], alt: &str) -> Option<Mark> {
    let src = attr(attrs, "src")?;
    let art = emoji_art_of(src, alt)?;
    let size = attr(attrs, "width").and_then(|w| w.parse::<f32>().ok()).filter(|w| w.is_finite() && *w > 0.0).unwrap_or(20.0);
    Some(Mark::Emoji(art, size))
}

/// The blocks of `html`.
pub fn parse(html: &str) -> Vec<Block> {
    let dom = build(html);
    let mut out = Blocks::default();
    let mut marks = Vec::new();
    for child in dom.children(0) {
        out.node(&dom, child, &mut marks);
    }
    out.finish()
}

/// Plain `text` (a quoted reply's preview) read into an [`Inline`] with its
/// known emoji marked for picture drawing, matching `parse` on
/// `emoji_to_fluent(&escape_text(text))` without building or parsing HTML.
pub(crate) fn plain_inline(text: &str) -> Inline {
    let mut para = Para::default();
    let mut cursor = 0;
    teams_model::html::scan_text_emoji(text, |range, unicode, key| {
        if range.start > cursor {
            para.push_text(&text[cursor..range.start]);
        }
        if !unicode.is_empty() {
            let start = para.inline.text.len();
            para.inline.text.push_str(unicode);
            let end = para.inline.text.len();
            let (base, _) = teams_model::html::split_tone(key);
            if !base.is_empty() && !base.starts_with('/') {
                let url = teams_model::html::emoticon_asset_url(key, "20_f");
                para.inline.marks.push((start..end, Mark::Emoji(EmojiArt::Emoticon(url), 20.0)));
            }
        }
        cursor = range.end;
    });
    if cursor < text.len() {
        para.push_text(&text[cursor..]);
    }
    para.take().unwrap_or_else(|| Inline { text: text.to_owned(), marks: Vec::new() })
}

/// The art of each emoji picture in `html`, in order, each once: what a
/// message's text draws, found without reading its blocks.
pub fn emoji_in(html: &str) -> Vec<EmojiArt> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<img") {
        let tag = &rest[at + 1..];
        let Some(end) = tag.find('>') else { break };
        let trimmed = tag[..end].trim_end().trim_end_matches('/');
        let name_end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
        let mut src_raw: Option<&str> = None;
        let mut alt_raw: Option<&str> = None;
        for_each_attr(trimmed[name_end..].trim_start(), |key, value| {
            if src_raw.is_none() && key.eq_ignore_ascii_case("src") {
                src_raw = Some(value);
            } else if alt_raw.is_none() && key.eq_ignore_ascii_case("alt") {
                alt_raw = Some(value);
            }
        });
        if let (Some(src_raw), Some(alt_raw)) = (src_raw, alt_raw) {
            let src = decode(src_raw);
            let alt = decode(alt_raw);
            let src_str: &str = &src;
            let alt_str: &str = &alt;
            if let Some((_, after)) = src_str.split_once("/emoticons/") {
                if after.split('/').next().is_some_and(|k| !k.is_empty())
                    && !out.iter().any(|art| matches!(art, EmojiArt::Emoticon(u) if u.as_str() == src_str))
                {
                    out.push(EmojiArt::Emoticon(src_str.to_owned()));
                }
            } else if let Some(file) = src_str.strip_prefix("file://")
                && let Some(name) = alt_str.strip_prefix(':').and_then(|s| s.strip_suffix(':')).filter(|n| !n.is_empty())
                && !out.iter().any(|art| matches!(art, EmojiArt::Custom { name: n, file: f } if n.as_str() == name && f.as_str() == file))
            {
                out.push(EmojiArt::Custom { name: name.to_owned(), file: file.to_owned() });
            }
        }
        rest = &tag[end..];
    }
    out
}

// ---- the tree ----

/// Flat arena for the transient element tree built during [`parse`]: one
/// `Vec` for all nodes and one `Vec` for all attributes, borrowing slices
/// directly from the source HTML whenever no lowercasing or entity decoding
/// is needed.
struct Dom<'a> {
    nodes: Vec<DomNode<'a>>,
    attrs: Vec<(Cow<'a, str>, Cow<'a, str>)>,
}

struct DomNode<'a> {
    kind: NodeKind<'a>,
    next_sibling: Option<NonZeroUsize>,
}

enum NodeKind<'a> {
    Text(Cow<'a, str>),
    Element {
        name: Cow<'a, str>,
        attrs: Range<usize>,
        first_child: Option<NonZeroUsize>,
        last_child: Option<NonZeroUsize>,
    },
}

struct Children<'b, 'a> {
    nodes: &'b [DomNode<'a>],
    next: Option<NonZeroUsize>,
}

impl Iterator for Children<'_, '_> {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        let idx = self.next?.get();
        self.next = self.nodes.get(idx)?.next_sibling;
        Some(idx)
    }
}

impl<'a> Dom<'a> {
    fn new() -> Self {
        let root = DomNode {
            kind: NodeKind::Element {
                name: Cow::Borrowed(""),
                attrs: 0..0,
                first_child: None,
                last_child: None,
            },
            next_sibling: None,
        };
        Dom { nodes: vec![root], attrs: Vec::new() }
    }

    fn append(&mut self, parent: usize, kind: NodeKind<'a>) -> usize {
        let id = self.nodes.len();
        self.nodes.push(DomNode { kind, next_sibling: None });
        if let Some(nz) = NonZeroUsize::new(id) {
            let prev = match self.nodes.get_mut(parent) {
                Some(DomNode { kind: NodeKind::Element { first_child, last_child, .. }, .. }) => {
                    let prev = last_child.replace(nz);
                    if prev.is_none() {
                        *first_child = Some(nz);
                    }
                    prev
                }
                _ => None,
            };
            if let Some(prev) = prev
                && let Some(node) = self.nodes.get_mut(prev.get())
            {
                node.next_sibling = Some(nz);
            }
        }
        id
    }

    fn append_elem(&mut self, parent: usize, name: Cow<'a, str>, attrs: Range<usize>) -> usize {
        self.append(parent, NodeKind::Element { name, attrs, first_child: None, last_child: None })
    }

    fn name(&self, id: usize) -> &str {
        match self.nodes.get(id) {
            Some(DomNode { kind: NodeKind::Element { name, .. }, .. }) => name,
            _ => "",
        }
    }

    fn attrs_of(&self, range: &Range<usize>) -> &[(Cow<'a, str>, Cow<'a, str>)] {
        self.attrs.get(range.clone()).unwrap_or(&[])
    }

    fn children(&self, id: usize) -> Children<'_, 'a> {
        let next = match self.nodes.get(id) {
            Some(DomNode { kind: NodeKind::Element { first_child, .. }, .. }) => *first_child,
            _ => None,
        };
        Children { nodes: &self.nodes, next }
    }
}

/// Elements that never hold children.
const VOID: &[&str] = &["br", "img", "hr", "meta", "link", "input", "col", "wbr", "area", "base", "source"];

/// Elements that end an open `<p>` when they start, as in a browser.
const CLOSES_P: &[&str] = &[
    "p", "div", "ul", "ol", "table", "blockquote", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "hr", "section", "article",
    "header", "footer", "figure", "dl", "address", "aside", "nav", "main", "details", "fieldset", "form",
];

/// Elements whose content is block content: an inline run inside one
/// ends at their edges.
const BLOCKS: &[&str] = &[
    "html", "body", "head", "address", "article", "aside", "blockquote", "details", "summary", "dialog", "div", "dl", "dd",
    "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "li",
    "main", "nav", "ol", "p", "pre", "section", "table", "ul",
];

/// How many elements may be open at once. What is nested deeper is kept, as
/// the deepest one's own: parsing and drawing recurse once a level, and a
/// message is somebody else's to write.
const DEEPEST: usize = 64;

/// The element tree of `html`.
fn build(html: &str) -> Dom<'_> {
    // Open element indices in `dom`; index 0 is the document root.
    let mut dom = Dom::new();
    let mut stack: Vec<usize> = vec![0];
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push_text(&mut dom, &stack, rest);
            break;
        };
        if lt > 0 {
            push_text(&mut dom, &stack, &rest[..lt]);
        }
        rest = &rest[lt..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        let Some(gt) = rest.find('>') else {
            // A '<' that opens no tag is text.
            push_text(&mut dom, &stack, rest);
            break;
        };
        let tag = &rest[1..gt];
        rest = &rest[gt + 1..];
        if tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim();
            // Close up to the nearest open element of that name; a stray
            // end tag closes nothing.
            if let Some(depth) = stack[1..].iter().rposition(|&id| dom.name(id).eq_ignore_ascii_case(name)) {
                stack.truncate(depth + 1);
            } else if name.eq_ignore_ascii_case("br") {
                // `</br>` is read as `<br>`, as browsers do.
                if let Some(&parent) = stack.last() {
                    dom.append_elem(parent, Cow::Borrowed("br"), 0..0);
                }
            }
            continue;
        }
        let (name, attrs, self_closing) = read_tag_into(tag, &mut dom.attrs);
        if name.is_empty() {
            continue;
        }
        // Implied ends: a block ends an open paragraph; an item, a row or a
        // cell ends the open one of its kind (within its list or table).
        let tag_name: &str = &name;
        let implied: &[&str] = match tag_name {
            "li" => &["li"],
            "tr" => &["tr", "td", "th"],
            "td" | "th" => &["td", "th"],
            "dd" | "dt" => &["dd", "dt"],
            _ => &[],
        };
        let barrier: &[&str] = match tag_name {
            "li" => &["ul", "ol"],
            "tr" | "td" | "th" => &["table"],
            _ => &[],
        };
        if !implied.is_empty() {
            let within = stack[1..].iter().rposition(|&id| barrier.contains(&dom.name(id)));
            if let Some(at) = stack[1..]
                .iter()
                .rposition(|&id| implied.contains(&dom.name(id)))
                .filter(|at| within.is_none_or(|w| *at > w))
            {
                stack.truncate(at + 1);
            }
        }
        if CLOSES_P.contains(&tag_name)
            && let Some(at) = stack[1..].iter().rposition(|&id| dom.name(id) == "p")
        {
            stack.truncate(at + 1);
        }
        let is_void = VOID.contains(&tag_name) || self_closing;
        // (A table's words are its cells': without room for one it stays shut,
        // and they are its parent's.)
        let deepest = if tag_name == "table" { DEEPEST - 4 } else { DEEPEST };
        if let Some(&parent) = stack.last() {
            let id = dom.append_elem(parent, name, attrs);
            if !is_void && stack.len() < deepest {
                stack.push(id);
            }
        }
    }
    dom
}

fn push_text<'a>(dom: &mut Dom<'a>, stack: &[usize], raw: &'a str) {
    if let Some(&parent) = stack.last() {
        dom.append(parent, NodeKind::Text(decode(raw)));
    }
}

fn ascii_lower(s: &str) -> Cow<'_, str> {
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

fn for_each_attr<'a>(mut rest: &'a str, mut f: impl FnMut(&'a str, &'a str)) {
    while !rest.is_empty() {
        let key_end = rest.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(rest.len());
        let key = &rest[..key_end];
        rest = rest[key_end..].trim_start();
        let value = if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            let (value, left) = match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let body = &after[1..];
                    let end = body.find(q).unwrap_or(body.len());
                    (&body[..end], body.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = after.find(char::is_whitespace).unwrap_or(after.len());
                    (&after[..end], &after[end..])
                }
            };
            rest = left.trim_start();
            value
        } else {
            ""
        };
        if !key.is_empty() {
            f(key, value);
        }
    }
}

/// A start tag's name (lower case), attributes pushed into `attrs`, and
/// whether it closes itself (`<br/>`).
fn read_tag_into<'a>(tag: &'a str, attrs: &mut Vec<(Cow<'a, str>, Cow<'a, str>)>) -> (Cow<'a, str>, Range<usize>, bool) {
    let self_closing = tag.trim_end().ends_with('/');
    let tag = tag.trim_end().trim_end_matches('/');
    let name_end = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
    let name = ascii_lower(&tag[..name_end]);
    let start = attrs.len();
    if !name.is_empty() {
        let rest = tag[name_end..].trim_start();
        if !rest.is_empty() {
            for_each_attr(rest, |key, value| {
                attrs.push((ascii_lower(key), decode(value)));
            });
        }
    }
    (name, start..attrs.len(), self_closing)
}

/// `raw` with its character references decoded. `&nbsp;` is the
/// non-breaking space, which stays content where whitespace collapses.
fn decode(raw: &str) -> Cow<'_, str> {
    let Some(first_amp) = raw.find('&') else {
        return Cow::Borrowed(raw);
    };
    let mut out = String::with_capacity(raw.len());
    out.push_str(&raw[..first_amp]);
    let mut rest = &raw[first_amp..];
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace() || c == '<').map(|e| e + 1);
        let decoded = end.filter(|e| rest[*e..].starts_with(';')).and_then(|e| {
            let name = &rest[1..e];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                _ => match name.strip_prefix('#') {
                    Some(hex) if hex.starts_with(['x', 'X']) => u32::from_str_radix(&hex[1..], 16).ok().and_then(char::from_u32),
                    Some(dec) => dec.parse::<u32>().ok().and_then(char::from_u32),
                    None => None,
                },
            };
            ch.map(|c| (c, e + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn attr<'a>(attrs: &'a [(Cow<'_, str>, Cow<'_, str>)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| &**k == name).map(|(_, v)| &**v)
}

// ---- blocks ----

/// A paragraph being gathered: its text, the marks closed so far, and
/// whether a `<br>` went into it.
#[derive(Default)]
struct Para {
    inline: Inline,
    had_break: bool,
}

impl Para {
    /// Text as a browser lays it out: runs of whitespace are one space,
    /// and none at a line's start.
    fn push_text(&mut self, text: &str) {
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0c) {
                let t = &self.inline.text;
                if !t.is_empty() && !t.ends_with(' ') && !t.ends_with('\n') {
                    self.inline.text.push(' ');
                }
                i += 1;
                while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0c) {
                    i += 1;
                }
            } else {
                let start = i;
                i += 1;
                while i < bytes.len() && !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0c) {
                    i += 1;
                }
                self.inline.text.push_str(&text[start..i]);
            }
        }
    }

    fn push_break(&mut self) {
        // A space before the break would end the line.
        if self.inline.text.ends_with(' ') {
            self.inline.text.pop();
        }
        self.inline.text.push('\n');
        self.had_break = true;
    }

    /// The paragraph closed as a browser closes a block: whitespace and a
    /// `<br>` at its end add nothing; one of nothing but breaks is still a
    /// line; one with no content is nothing.
    fn take(&mut self) -> Option<Inline> {
        let Para { mut inline, had_break } = std::mem::take(self);
        let kept = inline.text.trim_end_matches([' ', '\t', '\r', '\n']).len();
        inline.text.truncate(kept);
        inline.marks.retain_mut(|(range, _)| {
            range.end = range.end.min(kept);
            range.start < range.end
        });
        if inline.text.is_empty() {
            if !had_break {
                return None;
            }
            inline.text.push(' ');
        }
        merge_marks(&mut inline.marks);
        Some(inline)
    }
}

/// `marks` with each run of one mark over touching ranges (text nodes in
/// a row under one `<b>`) made one range; emoji in a row stay a picture
/// each.
fn merge_marks(marks: &mut Vec<(Range<usize>, Mark)>) {
    if marks.len() <= 1 {
        return;
    }
    // Indices into `marks[..write]` of non-emoji marks that still reach the
    // current `range.start`. Because `Para` collects marks in non-decreasing
    // `range.start` order, entries whose `end < range.start` can never touch
    // any subsequent mark.
    let mut active: Vec<usize> = Vec::new();
    let mut write = 0;
    let len = marks.len();
    for read in 0..len {
        let range = marks[read].0.clone();
        if matches!(marks[read].1, Mark::Emoji(..)) {
            if write != read {
                marks.swap(write, read);
            }
            write += 1;
            continue;
        }
        active.retain(|&idx| marks[idx].0.end >= range.start);
        let found = active
            .iter()
            .rev()
            .copied()
            .find(|&idx| marks[idx].1 == marks[read].1 && marks[idx].0.start <= range.end);
        if let Some(idx) = found {
            marks[idx].0.start = marks[idx].0.start.min(range.start);
            marks[idx].0.end = marks[idx].0.end.max(range.end);
        } else {
            if write != read {
                marks.swap(write, read);
            }
            active.push(write);
            write += 1;
        }
    }
    marks.truncate(write);
}

#[derive(Default)]
struct Blocks {
    blocks: Vec<Block>,
    para: Para,
}

impl Blocks {
    fn flush(&mut self) {
        if let Some(inline) = self.para.take() {
            self.blocks.push(Block::Para(inline));
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.flush();
        self.blocks
    }

    /// `id` into the blocks, under the inline `marks` of its ancestors.
    fn node(&mut self, dom: &Dom<'_>, id: usize, marks: &mut Vec<Mark>) {
        let Some(node) = dom.nodes.get(id) else { return };
        let (name, attrs) = match &node.kind {
            NodeKind::Text(text) => {
                let start = self.para.inline.text.len();
                self.para.push_text(text);
                let end = self.para.inline.text.len();
                if end > start {
                    for m in marks.iter() {
                        self.para.inline.marks.push((start..end, m.clone()));
                    }
                }
                return;
            }
            NodeKind::Element { name, attrs, .. } => (&**name, dom.attrs_of(attrs)),
        };
        match name {
            "br" => self.para.push_break(),
            "img" => {
                // An emoji picture reads as its character, a custom emoji's
                // as its `:name:`, each marked with its art; another picture
                // as its alt text.
                if let Some(alt) = attr(attrs, "alt").filter(|a| !a.is_empty()) {
                    let start = self.para.inline.text.len();
                    self.para.inline.text.push_str(alt);
                    let end = self.para.inline.text.len();
                    for m in marks.iter().cloned().chain(emoji_of(attrs, alt)) {
                        self.para.inline.marks.push((start..end, m));
                    }
                }
            }
            "style" | "script" | "head" | "title" => {}
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                let level = name[1..].parse().unwrap_or(6);
                let inline = inline_of(dom, id, marks);
                self.blocks.push(Block::Heading(level, inline));
            }
            "hr" => {
                self.flush();
                self.blocks.push(Block::Rule);
            }
            "ul" | "ol" => {
                self.flush();
                let mut items = Vec::new();
                for child in dom.children(id) {
                    let Some(child_node) = dom.nodes.get(child) else { continue };
                    let item = match &child_node.kind {
                        NodeKind::Element { name, .. } if &**name == "li" => blocks_of_children(dom, child, marks),
                        // Stray content in a list is an item of its own.
                        NodeKind::Element { .. } => blocks_of_node(dom, child, marks),
                        NodeKind::Text(t) if !t.trim().is_empty() => blocks_of_node(dom, child, marks),
                        NodeKind::Text(_) => continue,
                    };
                    if !item.is_empty() {
                        items.push(item);
                    }
                }
                let start = (name == "ol").then(|| attr(attrs, "start").and_then(|value| value.trim().parse().ok()).unwrap_or(1));
                self.blocks.push(Block::List { start, items });
            }
            "blockquote" => {
                self.flush();
                let inner = blocks_of_children(dom, id, marks);
                self.blocks.push(Block::Quote(inner));
            }
            "pre" => {
                self.flush();
                let language = attr(attrs, "class")
                    .into_iter()
                    .flat_map(str::split_whitespace)
                    .find_map(|c| c.strip_prefix("language-"))
                    .filter(|l| !l.is_empty())
                    .map(str::to_owned);
                let mut code = String::new();
                code_text(dom, id, &mut code);
                let code = if code.starts_with('\n') || code.ends_with('\n') {
                    code.trim_matches('\n').to_owned()
                } else {
                    code
                };
                self.blocks.push(Block::Code { language, code });
            }
            "table" => {
                self.flush();
                let mut rows = Vec::new();
                table_rows(dom, id, marks, &mut rows);
                if !rows.is_empty() {
                    self.blocks.push(Block::Table(rows));
                }
            }
            _ if BLOCKS.contains(&name) => {
                self.flush();
                for child in dom.children(id) {
                    self.node(dom, child, marks);
                }
                self.flush();
            }
            _ => {
                let mark = inline_mark(name, attrs);
                let pushed = mark.is_some();
                if let Some(mark) = mark {
                    marks.push(mark);
                }
                for child in dom.children(id) {
                    self.node(dom, child, marks);
                }
                if pushed {
                    marks.pop();
                }
            }
        }
    }
}

/// The mark an inline element puts on its text.
fn inline_mark(name: &str, attrs: &[(Cow<'_, str>, Cow<'_, str>)]) -> Option<Mark> {
    Some(match name {
        // A mention as the service sends it, where it wasn't made a
        // `mention:` link (messages cached before that was done).
        "span" if attr(attrs, "itemtype").is_some_and(|t| t.contains("schema.skype.com/Mention")) => {
            Mark::Mention(attr(attrs, "itemid").unwrap_or_default().to_owned())
        }
        "b" | "strong" => Mark::Bold,
        "i" | "em" => Mark::Italic,
        "u" | "ins" => Mark::Underline,
        "s" | "del" | "strike" => Mark::Strike,
        "code" | "kbd" | "samp" => Mark::Code,
        "a" => {
            let href = attr(attrs, "href").unwrap_or_default();
            match href.strip_prefix("mention:") {
                Some(id) => Mark::Mention(id.to_owned()),
                None => Mark::Link(href.to_owned()),
            }
        }
        "mark" => Mark::Highlight(mark_color(attrs)),
        "span" | "font" if attr(attrs, "style").is_some_and(teams_core::util::is_red) => Mark::Red,
        _ => return None,
    })
}

/// A `<mark>`'s colour: its `color` attribute, else its style's
/// `background-color`, in hex.
fn mark_color(attrs: &[(Cow<'_, str>, Cow<'_, str>)]) -> Option<u32> {
    let from_style = || {
        attr(attrs, "style")?.split(';').find_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            (k.trim().eq_ignore_ascii_case("background-color")).then(|| v.trim())
        })
    };
    attr(attrs, "color").and_then(hex_color).or_else(|| from_style().and_then(hex_color))
}

/// `#rgb` or `#rrggbb` as `0xRRGGBB`.
fn hex_color(value: &str) -> Option<u32> {
    let hex = value.trim().strip_prefix('#')?;
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            let (r, g, b) = ((v >> 8) & 0xf, (v >> 4) & 0xf, v & 0xf);
            Some((r * 17) << 16 | (g * 17) << 8 | (b * 17))
        }
        _ => None,
    }
}

/// The blocks of `parent`'s children (an item's or a quote's content).
fn blocks_of_children(dom: &Dom<'_>, parent: usize, marks: &mut Vec<Mark>) -> Vec<Block> {
    let mut b = Blocks::default();
    for child in dom.children(parent) {
        b.node(dom, child, marks);
    }
    b.finish()
}

/// The blocks of a single node `id` (stray content inside a list).
fn blocks_of_node(dom: &Dom<'_>, id: usize, marks: &mut Vec<Mark>) -> Vec<Block> {
    let mut b = Blocks::default();
    b.node(dom, id, marks);
    b.finish()
}

/// The text of `parent`'s children as one run, block elements and all (a
/// heading's or a table cell's): blocks inside it run on, a `<br>` breaks its
/// line.
fn inline_of(dom: &Dom<'_>, parent: usize, marks: &mut Vec<Mark>) -> Inline {
    fn walk(dom: &Dom<'_>, id: usize, marks: &mut Vec<Mark>, para: &mut Para) {
        let Some(node) = dom.nodes.get(id) else { return };
        match &node.kind {
            NodeKind::Text(text) => {
                let start = para.inline.text.len();
                para.push_text(text);
                let end = para.inline.text.len();
                if end > start {
                    for m in marks.iter() {
                        para.inline.marks.push((start..end, m.clone()));
                    }
                }
            }
            NodeKind::Element { name, attrs, .. } => {
                let name: &str = name;
                let attrs = dom.attrs_of(attrs);
                match name {
                    "br" => para.push_break(),
                    "img" => {
                        if let Some(alt) = attr(attrs, "alt").filter(|a| !a.is_empty()) {
                            let start = para.inline.text.len();
                            para.push_text(alt);
                            let end = para.inline.text.len();
                            if let Some(emoji) = emoji_of(attrs, alt).filter(|_| end > start) {
                                para.inline.marks.push((start..end, emoji));
                            }
                        }
                    }
                    _ => {
                        let mark = inline_mark(name, attrs);
                        let pushed = mark.is_some();
                        if let Some(mark) = mark {
                            marks.push(mark);
                        }
                        if BLOCKS.contains(&name) && !para.inline.text.is_empty() && !para.inline.text.ends_with([' ', '\n']) {
                            para.inline.text.push(' ');
                        }
                        for child in dom.children(id) {
                            walk(dom, child, marks, para);
                        }
                        if pushed {
                            marks.pop();
                        }
                    }
                }
            }
        }
    }
    let mut para = Para::default();
    for child in dom.children(parent) {
        walk(dom, child, marks, &mut para);
    }
    para.take().unwrap_or_default()
}

/// The rows of a table's `parent` (and of its head, body and foot).
fn table_rows(dom: &Dom<'_>, parent: usize, marks: &mut Vec<Mark>, rows: &mut Vec<Vec<Inline>>) {
    for child in dom.children(parent) {
        let Some(DomNode { kind: NodeKind::Element { name, .. }, .. }) = dom.nodes.get(child) else { continue };
        match &**name {
            "thead" | "tbody" | "tfoot" => table_rows(dom, child, marks, rows),
            "tr" => {
                let cells: Vec<Inline> = dom
                    .children(child)
                    .filter_map(|cell| match dom.nodes.get(cell) {
                        // An empty cell is left out, as the GPUI renderer
                        // does.
                        Some(DomNode { kind: NodeKind::Element { name, first_child, .. }, .. })
                            if matches!(&**name, "td" | "th") && first_child.is_some() =>
                        {
                            Some(inline_of(dom, cell, marks))
                        }
                        _ => None,
                    })
                    .collect();
                if !cells.is_empty() {
                    rows.push(cells);
                }
            }
            _ => {}
        }
    }
}

/// A code block's text: `<br>` a newline, other tags dropped, whitespace
/// kept as written.
fn code_text(dom: &Dom<'_>, parent: usize, out: &mut String) {
    for child in dom.children(parent) {
        let Some(node) = dom.nodes.get(child) else { continue };
        match &node.kind {
            NodeKind::Text(t) => {
                if !t.contains('\r') && !t.contains('\u{a0}') {
                    out.push_str(t);
                } else {
                    for c in t.chars() {
                        if c == '\r' {
                            continue;
                        } else if c == '\u{a0}' {
                            out.push(' ');
                        } else {
                            out.push(c);
                        }
                    }
                }
            }
            NodeKind::Element { name, .. } => {
                if &**name == "br" {
                    out.push('\n');
                }
                code_text(dom, child, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn para(text: &str) -> Block {
        Block::Para(Inline { text: text.into(), marks: Vec::new() })
    }

    #[test]
    fn paragraphs_close_as_a_browser_closes_them() {
        assert_eq!(parse("<p>one</p>\r\n<p>two<br></p>"), vec![para("one"), para("two")]);
        // A paragraph of nothing but a break is a line; an empty one is
        // nothing; a non-breaking space is content.
        assert_eq!(parse("<p><br></p><p></p><p>&nbsp;</p>"), vec![para(" "), para("\u{a0}")]);
        assert_eq!(parse("<p>a<br>b</p>"), vec![para("a\nb")]);
        assert_eq!(parse("  lone   text  "), vec![para("lone text")]);
    }

    #[test]
    fn an_unclosed_paragraph_ends_where_a_block_starts() {
        assert_eq!(
            parse("<p>intro<ul><li>one<li>two</ul>after"),
            vec![para("intro"), Block::List { start: None, items: vec![vec![para("one")], vec![para("two")]] }, para("after")]
        );
    }

    #[test]
    fn entities_decode_and_unknown_ones_stay() {
        assert_eq!(parse("<p>a &amp; b &lt;c&gt; &#128512; &#x1F600; &bogus; &</p>"), vec![para("a & b <c> 😀 😀 &bogus; &")]);
    }

    #[test]
    fn marks_cover_their_text_and_nest() {
        let blocks = parse(r#"<p>x <b>bold <i>both</i></b> <a href="mention:7">Lila</a></p>"#);
        let Some(Block::Para(inline)) = blocks.first() else { panic!("{blocks:?}") };
        assert_eq!(inline.text, "x bold both Lila");
        assert!(inline.marks.contains(&(2..11, Mark::Bold)));
        assert!(inline.marks.contains(&(7..11, Mark::Italic)));
        assert!(inline.marks.contains(&(12..16, Mark::Mention("7".into()))));
    }

    #[test]
    fn emoji_pictures_are_their_characters_marked_with_their_art() {
        let cdn = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons";
        let html = format!(
            r#"<p><b>go</b> <span><img src="{cdn}/yes/default/20_f_s3.png" width="20" height="20" alt="👍🏼"></span><span><img src="{cdn}/yes/default/20_f_s3.png" width="20" height="20" alt="👍🏼"></span> <span><img src="file:///cache/img/reaction-fx_parrot_0_x" width="20" height="20" alt=":fx_parrot:"></span> <img src="https://x/a.png" alt="a picture"></p><h3>big <span><img src="{cdn}/laugh/default/40_f.png" width="40" height="40" alt="😆"></span></h3>"#
        );
        let blocks = parse(&html);
        let Some(Block::Para(inline)) = blocks.first() else { panic!("{blocks:?}") };
        assert_eq!(inline.text, "go 👍🏼👍🏼 :fx_parrot: a picture");
        let thumbs = Mark::Emoji(EmojiArt::Emoticon(format!("{cdn}/yes/default/20_f_s3.png")), 20.0);
        // Two alike in a row stay two pictures.
        assert!(inline.marks.contains(&(3..11, thumbs.clone())) && inline.marks.contains(&(11..19, thumbs)), "{:?}", inline.marks);
        let parrot = EmojiArt::Custom { name: "fx_parrot".into(), file: "/cache/img/reaction-fx_parrot_0_x".into() };
        assert!(inline.marks.contains(&(20..31, Mark::Emoji(parrot.clone(), 20.0))));
        assert_eq!(inline.marks.iter().filter(|(_, m)| matches!(m, Mark::Emoji(..))).count(), 3, "another picture is its alt alone");
        let Some(Block::Heading(3, heading)) = blocks.get(1) else { panic!("{blocks:?}") };
        let laugh = EmojiArt::Emoticon(format!("{cdn}/laugh/default/40_f.png"));
        assert_eq!(heading.marks, vec![(4..8, Mark::Emoji(laugh.clone(), 40.0))]);
        assert_eq!(emoji_in(&html), vec![EmojiArt::Emoticon(format!("{cdn}/yes/default/20_f_s3.png")), parrot, laugh]);
    }

    #[test]
    fn a_mention_span_as_the_service_sends_it_is_a_mention() {
        let blocks = parse(r#"<p><span itemtype="http://schema.skype.com/Mention" itemscope="" itemid="2">Lila</span> hi</p>"#);
        let Some(Block::Para(inline)) = blocks.first() else { panic!("{blocks:?}") };
        assert_eq!(inline.marks, vec![(0..4, Mark::Mention("2".into()))]);
    }

    #[test]
    fn nested_marks_merge_across_children_and_keep_distinct_links_and_emoji_apart() {
        let cdn = "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons";
        let html = format!(
            r#"<P><b>hi <i>there</i> <span>again</span></b> <a href="https://larkspur.example/1">one</a> <a href="https://larkspur.example/2">two</a> <span><img SRC="{cdn}/yes/default/20_f.png" ALT="👍"></span><span><img src="{cdn}/yes/default/20_f.png" alt="👍"></span></P>"#
        );
        let blocks = parse(&html);
        let Some(Block::Para(inline)) = blocks.first() else { panic!("{blocks:?}") };
        assert_eq!(inline.text, "hi there again one two 👍👍");
        let thumbs = Mark::Emoji(EmojiArt::Emoticon(format!("{cdn}/yes/default/20_f.png")), 20.0);
        assert_eq!(
            inline.marks,
            vec![
                (0..14, Mark::Bold),
                (3..8, Mark::Italic),
                (15..18, Mark::Link("https://larkspur.example/1".into())),
                (19..22, Mark::Link("https://larkspur.example/2".into())),
                (23..27, thumbs.clone()),
                (27..31, thumbs),
            ]
        );
        assert_eq!(emoji_in(&html), vec![EmojiArt::Emoticon(format!("{cdn}/yes/default/20_f.png"))]);
    }

    #[test]
    fn plain_inline_collapses_whitespace_and_keeps_entities_literal() {
        assert_eq!(plain_inline("  a\n  &amp; <b>c</b>  "), Inline { text: "a &amp; <b>c</b>".into(), marks: Vec::new() });
        assert_eq!(plain_inline("   "), Inline { text: "   ".into(), marks: Vec::new() });
        assert_eq!(plain_inline(""), Inline { text: String::new(), marks: Vec::new() });
    }

    #[test]
    fn implied_table_and_list_closes_match_browser_nesting() {
        let blocks = parse("<table><tr><td>a<td>b</tr><tr><td>c<td>d</tr></table><pre>line1\r\n\u{a0}line2</pre>");
        assert_eq!(
            blocks,
            vec![
                Block::Table(vec![
                    vec![Inline { text: "a".into(), marks: Vec::new() }, Inline { text: "b".into(), marks: Vec::new() }],
                    vec![Inline { text: "c".into(), marks: Vec::new() }, Inline { text: "d".into(), marks: Vec::new() }],
                ]),
                Block::Code { language: None, code: "line1\n line2".into() },
            ]
        );
    }
}
