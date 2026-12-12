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

/// What an `<img>` in a message's text is drawn as: an emoticon's
/// picture (its CDN address names its key), a custom emoji's (the art the
/// picker cached, its `alt` its `:name:`), else nothing but its `alt`.
fn emoji_of(attrs: &[(String, String)], alt: &str) -> Option<Mark> {
    let src = attr(attrs, "src")?;
    let art = match src.split_once("/emoticons/") {
        Some((_, after)) => {
            after.split('/').next().filter(|k| !k.is_empty())?;
            EmojiArt::Emoticon(src.to_owned())
        }
        None => {
            let file = src.strip_prefix("file://")?;
            let name = alt.strip_prefix(':')?.strip_suffix(':').filter(|n| !n.is_empty())?;
            EmojiArt::Custom { name: name.to_owned(), file: file.to_owned() }
        }
    };
    let size = attr(attrs, "width").and_then(|w| w.parse::<f32>().ok()).filter(|w| w.is_finite() && *w > 0.0).unwrap_or(20.0);
    Some(Mark::Emoji(art, size))
}

/// The blocks of `html`.
pub fn parse(html: &str) -> Vec<Block> {
    let dom = build(html);
    let mut out = Blocks::default();
    for node in &dom {
        out.node(node, &[]);
    }
    out.finish()
}

/// The art of each emoji picture in `html`, in order, each once: what a
/// message's text draws, found without reading its blocks.
pub fn emoji_in(html: &str) -> Vec<EmojiArt> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<img") {
        let tag = &rest[at + 1..];
        let Some(end) = tag.find('>') else { break };
        let (_, attrs, _) = read_tag(&tag[..end]);
        if let Some(Mark::Emoji(art, _)) = attr(&attrs, "alt").and_then(|alt| emoji_of(&attrs, alt))
            && !out.contains(&art)
        {
            out.push(art);
        }
        rest = &tag[end..];
    }
    out
}

// ---- the tree ----

#[derive(Debug)]
enum Node {
    Text(String),
    Element { name: String, attrs: Vec<(String, String)>, children: Vec<Node> },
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

/// The element tree of `html`.
fn build(html: &str) -> Vec<Node> {
    // The open elements: (name, attrs, children so far); the bottom one is
    // the document.
    let mut stack: Vec<(String, Vec<(String, String)>, Vec<Node>)> = vec![(String::new(), Vec::new(), Vec::new())];
    fn close_top(stack: &mut Vec<(String, Vec<(String, String)>, Vec<Node>)>) {
        if stack.len() > 1
            && let Some((name, attrs, children)) = stack.pop()
            && let Some(parent) = stack.last_mut()
        {
            parent.2.push(Node::Element { name, attrs, children });
        }
    }
    fn open_names(stack: &[(String, Vec<(String, String)>, Vec<Node>)]) -> impl Iterator<Item = &str> {
        stack.iter().skip(1).map(|e| e.0.as_str())
    }
    let mut rest = html;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push_text(&mut stack, rest);
            break;
        };
        if lt > 0 {
            push_text(&mut stack, &rest[..lt]);
        }
        rest = &rest[lt..];
        if let Some(after) = rest.strip_prefix("<!--") {
            rest = after.find("-->").map_or("", |end| &after[end + 3..]);
            continue;
        }
        let Some(gt) = rest.find('>') else {
            // A '<' that opens no tag is text.
            push_text(&mut stack, rest);
            break;
        };
        let tag = &rest[1..gt];
        rest = &rest[gt + 1..];
        if tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            let name = name.trim().to_ascii_lowercase();
            // Close up to the nearest open element of that name; a stray
            // end tag closes nothing.
            if let Some(depth) = open_names(&stack).collect::<Vec<_>>().iter().rposition(|n| *n == name) {
                while stack.len() > depth + 1 {
                    close_top(&mut stack);
                }
            } else if name == "br" {
                // `</br>` is read as `<br>`, as browsers do.
                if let Some(top) = stack.last_mut() {
                    top.2.push(Node::Element { name, attrs: Vec::new(), children: Vec::new() });
                }
            }
            continue;
        }
        let (name, attrs, self_closing) = read_tag(tag);
        if name.is_empty() {
            continue;
        }
        // Implied ends: a block ends an open paragraph; an item, a row or a
        // cell ends the open one of its kind (within its list or table).
        let implied: &[&str] = match name.as_str() {
            "li" => &["li"],
            "tr" => &["tr", "td", "th"],
            "td" | "th" => &["td", "th"],
            "dd" | "dt" => &["dd", "dt"],
            _ => &[],
        };
        let barrier: &[&str] = match name.as_str() {
            "li" => &["ul", "ol"],
            "tr" | "td" | "th" => &["table"],
            _ => &[],
        };
        if !implied.is_empty() {
            let names: Vec<&str> = open_names(&stack).collect();
            let within = names.iter().rposition(|n| barrier.contains(n));
            if let Some(at) = names.iter().rposition(|n| implied.contains(n)).filter(|at| within.is_none_or(|w| *at > w)) {
                while stack.len() > at + 1 {
                    close_top(&mut stack);
                }
            }
        }
        if CLOSES_P.contains(&name.as_str())
            && let Some(at) = open_names(&stack).collect::<Vec<_>>().iter().rposition(|n| *n == "p")
        {
            while stack.len() > at + 1 {
                close_top(&mut stack);
            }
        }
        if VOID.contains(&name.as_str()) || self_closing {
            if let Some(top) = stack.last_mut() {
                top.2.push(Node::Element { name, attrs, children: Vec::new() });
            }
        } else {
            stack.push((name, attrs, Vec::new()));
        }
    }
    while stack.len() > 1 {
        close_top(&mut stack);
    }
    stack.pop().map(|doc| doc.2).unwrap_or_default()
}

fn push_text(stack: &mut [(String, Vec<(String, String)>, Vec<Node>)], raw: &str) {
    if let Some(top) = stack.last_mut() {
        top.2.push(Node::Text(decode(raw)));
    }
}

/// A start tag's name (lower case), attributes and whether it closes
/// itself (`<br/>`).
fn read_tag(tag: &str) -> (String, Vec<(String, String)>, bool) {
    let self_closing = tag.trim_end().ends_with('/');
    let tag = tag.trim_end().trim_end_matches('/');
    let name_end = tag.find(|c: char| c.is_whitespace()).unwrap_or(tag.len());
    let name = tag[..name_end].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut rest = tag[name_end..].trim_start();
    while !rest.is_empty() {
        let key_end = rest.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(rest.len());
        let key = rest[..key_end].to_ascii_lowercase();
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
            decode(value)
        } else {
            String::new()
        };
        if !key.is_empty() {
            attrs.push((key, value));
        }
    }
    (name, attrs, self_closing)
}

/// `raw` with its character references decoded. `&nbsp;` is the
/// non-breaking space, which stays content where whitespace collapses.
fn decode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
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
    out
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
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
        for c in text.chars() {
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') {
                let t = &self.inline.text;
                if t.is_empty() || t.ends_with(' ') || t.ends_with('\n') {
                    continue;
                }
                self.inline.text.push(' ');
            } else {
                self.inline.text.push(c);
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
    let mut merged: Vec<(Range<usize>, Mark)> = Vec::with_capacity(marks.len());
    for (range, mark) in marks.drain(..) {
        let emoji = matches!(mark, Mark::Emoji(..));
        match merged.iter_mut().rev().find(|(r, m)| !emoji && *m == mark && r.end >= range.start && r.start <= range.end) {
            Some((r, _)) => {
                r.start = r.start.min(range.start);
                r.end = r.end.max(range.end);
            }
            None => merged.push((range, mark)),
        }
    }
    *marks = merged;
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

    /// `node` into the blocks, under the inline `marks` of its ancestors.
    fn node(&mut self, node: &Node, marks: &[Mark]) {
        let (name, attrs, children) = match node {
            Node::Text(text) => {
                let start = self.para.inline.text.len();
                self.para.push_text(text);
                let end = self.para.inline.text.len();
                if end > start {
                    for m in marks {
                        self.para.inline.marks.push((start..end, m.clone()));
                    }
                }
                return;
            }
            Node::Element { name, attrs, children } => (name.as_str(), attrs.as_slice(), children.as_slice()),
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
                let inline = inline_of(children, marks);
                self.blocks.push(Block::Heading(level, inline));
            }
            "hr" => {
                self.flush();
                self.blocks.push(Block::Rule);
            }
            "ul" | "ol" => {
                self.flush();
                let items = children
                    .iter()
                    .filter_map(|c| match c {
                        Node::Element { name, children, .. } if name == "li" => Some(blocks_of(children, marks)),
                        // Stray content in a list is an item of its own.
                        Node::Element { .. } => Some(blocks_of(std::slice::from_ref(c), marks)),
                        Node::Text(t) if !t.trim().is_empty() => Some(blocks_of(std::slice::from_ref(c), marks)),
                        Node::Text(_) => None,
                    })
                    .filter(|item| !item.is_empty())
                    .collect();
                let start = (name == "ol").then(|| attr(attrs, "start").and_then(|value| value.trim().parse().ok()).unwrap_or(1));
                self.blocks.push(Block::List { start, items });
            }
            "blockquote" => {
                self.flush();
                let inner = blocks_of(children, marks);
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
                code_text(children, &mut code);
                self.blocks.push(Block::Code { language, code: code.trim_matches('\n').to_owned() });
            }
            "table" => {
                self.flush();
                let mut rows = Vec::new();
                table_rows(children, marks, &mut rows);
                if !rows.is_empty() {
                    self.blocks.push(Block::Table(rows));
                }
            }
            _ if BLOCKS.contains(&name) => {
                self.flush();
                for c in children {
                    self.node(c, marks);
                }
                self.flush();
            }
            _ => {
                let mark = inline_mark(name, attrs);
                let mut inner = marks.to_vec();
                inner.extend(mark);
                for c in children {
                    self.node(c, &inner);
                }
            }
        }
    }
}

/// The mark an inline element puts on its text.
fn inline_mark(name: &str, attrs: &[(String, String)]) -> Option<Mark> {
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
fn mark_color(attrs: &[(String, String)]) -> Option<u32> {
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

/// The blocks of `children` (an item's or a quote's content).
fn blocks_of(children: &[Node], marks: &[Mark]) -> Vec<Block> {
    let mut b = Blocks::default();
    for c in children {
        b.node(c, marks);
    }
    b.finish()
}

/// The text of `children` as one run, block elements and all (a heading's
/// or a table cell's): blocks inside it run on, a `<br>` breaks its line.
fn inline_of(children: &[Node], marks: &[Mark]) -> Inline {
    fn walk(node: &Node, marks: &[Mark], para: &mut Para) {
        match node {
            Node::Text(text) => {
                let start = para.inline.text.len();
                para.push_text(text);
                let end = para.inline.text.len();
                if end > start {
                    for m in marks {
                        para.inline.marks.push((start..end, m.clone()));
                    }
                }
            }
            Node::Element { name, attrs, children } => match name.as_str() {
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
                    let mut inner = marks.to_vec();
                    inner.extend(inline_mark(name, attrs));
                    if BLOCKS.contains(&name.as_str()) && !para.inline.text.is_empty() && !para.inline.text.ends_with([' ', '\n']) {
                        para.inline.text.push(' ');
                    }
                    for c in children {
                        walk(c, &inner, para);
                    }
                }
            },
        }
    }
    let mut para = Para::default();
    for c in children {
        walk(c, marks, &mut para);
    }
    para.take().unwrap_or_default()
}

/// The rows of a table's `children` (and of its head, body and foot).
fn table_rows(children: &[Node], marks: &[Mark], rows: &mut Vec<Vec<Inline>>) {
    for c in children {
        let Node::Element { name, children, .. } = c else { continue };
        match name.as_str() {
            "thead" | "tbody" | "tfoot" => table_rows(children, marks, rows),
            "tr" => {
                let cells: Vec<Inline> = children
                    .iter()
                    .filter_map(|cell| match cell {
                        // An empty cell is left out, as the GPUI renderer
                        // does.
                        Node::Element { name, children, .. } if (name == "td" || name == "th") && !children.is_empty() => {
                            Some(inline_of(children, marks))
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
fn code_text(children: &[Node], out: &mut String) {
    for c in children {
        match c {
            Node::Text(t) => out.push_str(&t.replace('\r', "").replace('\u{a0}', " ")),
            Node::Element { name, children, .. } => {
                if name == "br" {
                    out.push('\n');
                }
                code_text(children, out);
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
}
