//! Blocks drawn as the GPUI app draws a message body (gpui-component's
//! `TextView` with the app's `body_text_style`): paragraphs with no gap
//! between them, lists with their markers (numbers for `<ol>`), quotes on a
//! surface of their own with a thick left edge (our blockquote patch),
//! headings, rules, tables with a header row and borders, and code blocks
//! with their language and Copy over a sideways-scrolling body. Every text
//! is selectable and keyed, so a copy can tell which message and piece it
//! came from (see `transcript::copy`).

use std::ops::Range;

use rune::{Color, El, Link, Span, TextStyle, col, el, rich, row, text};
use teams_model::theme::Rgba;

use super::emoji::{self, Art};
use super::parse::{Block, Inline, Mark};
use crate::look::Look;
use crate::scrollbar::Surface;
use crate::state::{Pane, Teams};

/// A message's text, its lines spaced as gpui's (1.618 times its size).
pub const TEXT: TextStyle = crate::look::BODY.lh(22.6);
/// A code block's text: the Kit's `mono`.
const CODE: TextStyle = crate::look::MONO;
/// A code block's header, and a table's text.
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
/// The renderer's bold (`FontWeight::BOLD`).
const BOLD: f32 = 700.0;
/// `<mark>` without a colour of its own: the renderer's yellow-200.
const MARK_DEFAULT: u32 = 0xFEF08A;
/// How much of the mention's tone the box behind a mention of the reader
/// is filled with (the GPUI app's `own_ground`).
const OWN_MENTION: f32 = 0.3;
/// The renderer's bullets by depth, and its letters for nested numbers.
const BULLETS: [&str; 5] = ["•", "◦", "▪", "‣", "⁃"];
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";

/// How a piece of a body is drawn: the look, the text's colour, the keys
/// its selectable texts take (`<prefix>.<n>`, in order), and the message
/// whose menu a secondary press on a link opens.
pub struct Ctx<'a> {
    pub look: &'a Look,
    pub color: Color,
    prefix: String,
    next: usize,
    /// Tables drawn so far, for their rows' keys.
    tables: usize,
    menu: Option<LinkMenuOf>,
    /// Where emoji pictures come from; without it emoji are their
    /// characters.
    art: Option<Art<'a>>,
    /// The list the piece is drawn in, whose glide the wheel over a code
    /// block's sideways scroll keeps (`code_block`).
    within: Option<Surface>,
    message: bool,
    /// Our own name: a mention of it is boxed.
    me: String,
}

/// What a secondary press on a link opens.
#[derive(Clone)]
enum LinkMenuOf {
    /// Message `id`'s menu in its pane.
    Message(Pane, String),
    /// The link's own (Open link, Copy link).
    Link,
}

/// What a table row's key starts with (see [`table`]).
pub const TABLE_ROW: &str = "tr:";

impl<'a> Ctx<'a> {
    /// Texts keyed `<prefix>.0`, `<prefix>.1`, ...
    pub fn new(look: &'a Look, color: Color, prefix: impl Into<String>) -> Ctx<'a> {
        Ctx { look, color, prefix: prefix.into(), next: 0, tables: 0, menu: None, art: None, within: None, message: false, me: String::new() }
    }

    pub fn message(mut self) -> Self {
        self.message = true;
        self
    }

    /// A mention of `name` (ours) is drawn in a box, as the GPUI app tells
    /// one of the reader from the rest; none while the name isn't known.
    pub fn me(mut self, name: &str) -> Self {
        self.me = name.trim().to_owned();
        self
    }

    fn font(&self, style: TextStyle) -> TextStyle {
        if self.message { self.look.message_font(style) } else { style }
    }

    pub fn code_block(&mut self, language: Option<&str>, code: &str) -> El {
        let key = self.key();
        styled_code_block(language, code, self.look, key, self.within, self.font(CODE))
    }

    /// The piece is drawn in `surface`'s list: the wheel over its code
    /// blocks glides that list.
    pub fn within(mut self, surface: Surface) -> Ctx<'a> {
        self.within = Some(surface);
        self
    }

    /// Emoji are drawn as their pictures, from `art`, once those have
    /// come.
    pub fn emoji_art(mut self, art: Art<'a>) -> Ctx<'a> {
        self.art = Some(art);
        self
    }

    /// A secondary press on a link opens message `id`'s menu in `pane`,
    /// that link its Copy link's (the GPUI app's `menu_link`). Without
    /// one, the press is whatever holds the text's.
    pub fn menu_of(mut self, pane: Pane, id: &str) -> Ctx<'a> {
        self.menu = Some(LinkMenuOf::Message(pane, id.to_owned()));
        self
    }

    /// A secondary press on a link opens the link's own menu, for text
    /// with no menu of its own (an event's invitation: the GPUI app's
    /// `open_link_menu`).
    pub fn link_menu(mut self) -> Ctx<'a> {
        self.menu = Some(LinkMenuOf::Link);
        self
    }

    fn key(&mut self) -> String {
        let key = format!("{}.{}", self.prefix, self.next);
        self.next += 1;
        key
    }
}

/// `blocks` one under another, as the renderer stacks them.
pub fn blocks(blocks: &[Block], cx: &mut Ctx) -> El {
    blocks_at(blocks, 0, cx)
}

fn blocks_at(blocks: &[Block], depth: usize, cx: &mut Ctx) -> El {
    let mut c = col();
    for b in blocks {
        c = c.child(block(b, depth, cx));
    }
    c
}

fn block(b: &Block, depth: usize, cx: &mut Ctx) -> El {
    match b {
        Block::Para(inline) => inline_el(inline, TEXT, cx.color, cx),
        Block::Heading(level, inline) => {
            // Sizes as the renderer's, over a 14 px base: 2, 1.5, 1.25,
            // 1.125 and 1 rem.
            let (size, weight) = match level {
                1 => (28.0, 700.0),
                2 => (21.0, 600.0),
                3 => (17.5, 600.0),
                4 => (15.75, 600.0),
                5 => (14.0, 600.0),
                _ => (14.0, 500.0),
            };
            let style = TextStyle::new(size, weight).lh((size * 1.618_f32).round());
            col().pb(4.8).child(inline_el(inline, style, cx.color, cx))
        }
        Block::List { start, items } => {
            let mut list = col();
            let marker_style = cx.font(TEXT);
            let marker_width = match (depth, start) {
                (0, Some(start)) => 8.0 * start.saturating_add(items.len().saturating_sub(1)).to_string().len() as f32 + 8.0,
                (_, Some(_)) => 18.0,
                (_, None) => 14.0,
            } * (marker_style.size / TEXT.size);
            for (ix, item) in items.iter().enumerate() {
                let marker = marker(*start, depth, ix);
                list = list.child(
                    row()
                        .items_start()
                        .child(row().w(marker_width).shrink_by(0.0).child(text(marker).font(marker_style).color(cx.color)))
                        // Keep the item's intrinsic width. A zero flex basis
                        // makes a short list need an explicit bubble width.
                        .child(blocks_at(item, depth + 1, cx).min_w(0.0).shrink()),
                );
            }
            list
        }
        Block::Quote(inner) => quote(inner, depth, cx),
        Block::Table(rows) => table(rows, cx),
        // The renderer's `border`, which the GPUI app sets to the theme's.
        Block::Rule => el().h(2.0).fill(cx.look.border),
        Block::Code { language, code } => cx.code_block(language.as_deref(), code),
    }
}

/// A list item's marker, as the renderer words it: `1.` at the top level,
/// then `A.` and `a.`; bullets by depth.
fn marker(start: Option<usize>, depth: usize, ix: usize) -> String {
    let Some(start) = start else {
        return format!("{} ", BULLETS[depth.min(BULLETS.len() - 1)]);
    };
    let number = start.saturating_add(ix);
    let letters = |set: &str| set.chars().nth(number.saturating_sub(1) % set.len()).unwrap_or('?');
    match depth {
        0 => format!("{number}. "),
        1 => format!("{}. ", letters(UPPER)),
        _ => format!("{}. ", letters(LOWER)),
    }
}

/// A quote, shaped as the official client draws one (our blockquote
/// patch): a 1 px border, 4 px down the left, 4 px corners, 7 by 15 px of
/// padding, 7 px above and below, at least 36 px tall, on its own surface.
/// Its colours are ours since 2026-12-09 (`Look::quote_edge` and its
/// kin): the edge in the accent over a wash of it, the words stepped
/// back, so a message that answers another point by point reads as the
/// points and the answers at a glance. Until then it was the official
/// client's grey on grey with the body's own text colour, and Augie could
/// not tell his answers from what they answered. The box draws a quote
/// being typed the same (`composer::view`).
///
/// A column, its thick edge pinned down its left: a row's grown column
/// (flex basis 0) gives a bubble sized by its content nothing but its
/// padding, so a quote alone in our bubble drew it a few points wide.
fn quote(inner: &[Block], depth: usize, cx: &mut Ctx) -> El {
    let (edge, ground) = (cx.look.quote_edge(), cx.look.quote_ground());
    let bubble_color = std::mem::replace(&mut cx.color, cx.look.quote_ink());
    let content = blocks_at(inner, depth, cx);
    cx.color = bubble_color;
    col()
        .my(7.0)
        .min_h(36.0)
        .radius(4.0)
        .clip_rounded(4.0)
        .border(1.0, edge.alpha(0.25))
        .fill(ground)
        .pl(EDGE + 15.0)
        .pr(15.0)
        .py(7.0)
        .child(el().w(EDGE).pin(Some(0.0), Some(0.0), None, Some(0.0)).fill(edge))
        .child(content)
}

/// The quote's edge inside its 1 px border, 4 px in all.
const EDGE: f32 = 3.0;

/// A table: columns shared out by their longest text (5 to 150
/// characters), at least 64 px each, the first row the header, bordered
/// and ruled between rows and columns, in gpui-component's table colours.
/// Each row is keyed `tr:<prefix>.<table>.<row>`, so a copy puts a row's
/// cells on one line, as the renderer's plain copy does.
fn table(rows: &[Vec<Inline>], cx: &mut Ctx) -> El {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut weights = vec![5usize; columns];
    for r in rows {
        for (i, cell) in r.iter().enumerate() {
            weights[i] = weights[i].max(cell.text.chars().count()).min(150);
        }
    }
    let (border, rule, head) = (cx.look.border, cx.look.table_rule, cx.look.table_head);
    let ordinal = cx.tables;
    cx.tables += 1;
    let mut t = col().w_full().radius(6.0).clip_rounded(6.0).border(1.0, border).fill(cx.look.table);
    for (ri, r) in rows.iter().enumerate() {
        let mut line = row().key(format!("{TABLE_ROW}{}.{ordinal}.{ri}", cx.prefix)).w_full();
        let color = if ri == 0 { cx.look.table_head_text } else { cx.color };
        if ri == 0 {
            line = line.fill(head);
        }
        for (ci, cell) in r.iter().enumerate() {
            let content = inline_el(cell, TEXT, color, cx);
            line = line.child(col().grow(weights[ci] as f32).min_w(64.0).px(8.0).py(4.0).child(content));
            if ci + 1 < r.len() {
                line = line.child(el().w(1.0).self_stretch().fill(rule));
            }
        }
        t = t.child(line);
        if ri + 1 < rows.len() {
            t = t.child(el().w_full().h(1.0).fill(rule));
        }
    }
    col().pb(16.0).child(t)
}

/// A code block like the official client's: its language and Copy over
/// the code, monospaced and coloured, keeping its whitespace, its long
/// lines scrolling sideways. `key` names the code's text. Drawn in
/// `within`'s list, the wheel up and down over it glides that list (rune
/// gives the wheel to the nearest scroll view, the code's sideways one).
pub fn code_block(language: Option<&str>, code: &str, look: &Look, key: String, within: Option<Surface>) -> El {
    styled_code_block(language, code, look, key, within, CODE)
}

fn styled_code_block(language: Option<&str>, code: &str, look: &Look, key: String, within: Option<Surface>, style: TextStyle) -> El {
    let lang = language.map(str::to_ascii_lowercase).filter(|l| !matches!(l.as_str(), "plaintext" | "plain" | "text" | "txt"));
    let label = match &lang {
        None => "Plain Text".to_owned(),
        Some(l) => {
            let mut chars = l.chars();
            chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
        }
    };
    let highlights = rune_kit::syntax::Highlighter::builtin().highlight(lang.as_deref(), code);
    // The theme's own colours for the code (rune-kit's `from_kit`).
    let spans = rune_kit::syntax::SyntaxTheme::from_kit(&look.kit).spans(&highlights, 0);
    let copy = rune_kit::CopyButton::new(code)
        .show_label(true)
        .variant(rune_kit::ButtonVariant::GhostMuted)
        .control_size(rune_kit::ControlSize::Small)
        .on_copy(|s: &mut Teams, _| s.notify("Code copied."))
        .build(&look.kit);
    let copy = crate::chrome::keeps_focus(copy);
    let header = row()
        .px(10.0)
        .py(4.0)
        .items_center()
        .justify_between()
        .child(text(label).font(SMALL).color(look.tertiary))
        .child(copy);
    let body = rich(if code.is_empty() { " ".to_owned() } else { code.to_owned() }, spans)
        .key(key)
        .font(style)
        .color(look.code_text)
        .selectable(true)
        .selection_color(look.selection);
    col()
        .w_full()
        .radius(8.0)
        .clip_rounded(8.0)
        .border(1.0, look.border)
        .fill(look.code_bg)
        .child(header)
        .child(el().w_full().h(1.0).fill(look.border))
        .child(crate::scrollbar::glides(within, col().w_full().scroll_x().child(col().px(12.0).py(10.0).child(body))))
}

/// A run of text with its marks: bold, italic, underline and strike;
/// inline code on the code surface; links underlined in the accent and
/// pressable; mentions in the accent; `<mark>` behind its text; emoji as
/// their pictures (`emoji`). In streamer mode a run with a mention is
/// drawn word by word instead ([`inline_words`]).
fn inline_el(inline: &Inline, style: TextStyle, color: Color, cx: &mut Ctx) -> El {
    let style = cx.font(style);
    if cx.look.streamer && inline.marks.iter().any(|(_, m)| matches!(m, Mark::Mention(_))) {
        return inline_words(inline, style, color, cx);
    }
    let key = cx.key();
    marked(inline, 0..inline.text.len(), style, color, cx, &key)
}

/// The text of `inline` within `window` (a byte range of it), its marks
/// cut to it, selectable, keyed `key`; in a message, a middle click on a
/// link opens it (`middle.rs`).
fn marked(inline: &Inline, window: Range<usize>, style: TextStyle, color: Color, cx: &Ctx, key: &str) -> El {
    let look = cx.look;
    let accent = look.accent_text;
    let src = &inline.text[window.clone()];
    // Without a place to have their art from, emoji are their characters.
    let drawn = if cx.art.is_some() && inline.marks.iter().any(|(_, m)| matches!(m, Mark::Emoji(..))) {
        let in_window = emoji::in_window(&inline.marks, &window);
        if in_window.is_empty() {
            None
        } else {
            Some(emoji::draw(src, &in_window, style, |art| cx.art.and_then(|a| a.pixels(art))))
        }
    } else {
        None
    };
    let mut spans = Vec::with_capacity(inline.marks.len() + drawn.as_ref().map_or(0, |d| d.spans.len()));
    let mut strikes = Vec::new();
    let mut links = Vec::new();
    // Each link's drawn bytes and target, for a middle click.
    let mut targets: Vec<(Range<usize>, &str)> = Vec::new();
    let mut mention_tone: Option<Color> = None;
    for (range, mark) in &inline.marks {
        // Drawn by `emoji::draw`, whose spans go last.
        if matches!(mark, Mark::Emoji(..)) {
            continue;
        }
        let (start, end) = (range.start.max(window.start), range.end.min(window.end));
        if start >= end {
            continue;
        }
        let rel = start - window.start..end - window.start;
        let drawn_at = match &drawn {
            Some(d) => d.range(rel),
            None => rel,
        };
        let (start, end) = (drawn_at.start, drawn_at.end);
        let span = Span::new(start, end);
        let span = match mark {
            Mark::Bold => span.weight(BOLD),
            Mark::Italic => span.italic(),
            Mark::Underline => span.underline(color),
            Mark::Strike => {
                strikes.push((start, end, None));
                continue;
            }
            // In the body's own font, as the GPUI app's inline code (a
            // highlight: its colour and ground, no family of its own).
            Mark::Code => span.color(look.code_text).bg(look.code_bg, 2.0),
            Mark::Link(href) => {
                links.push(Link::new(start..end, href.clone()));
                targets.push((start..end, href.as_str()));
                span.color(accent).underline(accent)
            }
            // One of the reader keeps the text's own colour, on a box in
            // the mention's tone (the GPUI app's "#me" chip); the rest are
            // the name in that tone, with no box.
            Mark::Mention(_) => {
                let tone = *mention_tone.get_or_insert_with(|| look.chip_ink(teams_model::theme::chip::Kind::Mention, color));
                let ours = inline.text.get(range.clone()).is_some_and(|name| is_own_mention(name, &cx.me));
                if ours { span.weight(500.0).color(color).bg(tone.alpha(OWN_MENTION), 2.0) } else { span.weight(500.0).color(tone) }
            }
            Mark::Highlight(rgb) => span.bg(crate::look::color(Rgba::hex(rgb.unwrap_or(MARK_DEFAULT))), 0.0),
            Mark::Red => span.color(look.danger),
            Mark::Emoji(..) => continue,
        };
        spans.push(span);
    }
    let has_links = !links.is_empty();
    let (drawn_text, drawn_spans, icons, uncopied) = match drawn {
        Some(d) => d.into_parts(),
        None => (src.to_owned(), Vec::new(), Vec::new(), Vec::new()),
    };
    spans.extend(drawn_spans);
    let middle_links = if let Some(LinkMenuOf::Message(..)) = &cx.menu
        && has_links
    {
        Some(super::middle::link_targets(&drawn_text, &targets))
    } else {
        None
    };
    let text_len = drawn_text.len();
    let mut e = emoji::apply_parts(rich(drawn_text, spans).font(style).color(color).strikes(strikes), icons, uncopied).key(key.to_owned());
    if let (Some(LinkMenuOf::Message(pane, id)), Some(middle_links)) = (&cx.menu, middle_links) {
        e = super::middle::opens_on_middle_click(e, *pane, &format!("{}:{id}:{key}", pane.key()), text_len, &middle_links);
    }
    for link in links {
        e = e.link(link);
    }
    if has_links {
        e = e.on_link(|s: &mut Teams, href: &str, tx| s.open_link(href, tx));
        // A secondary press on a link: the message's menu, as anywhere on
        // it, the link its Copy link's.
        match cx.menu.clone() {
            Some(LinkMenuOf::Message(pane, id)) => e = e.on_link_secondary(move |s: &mut Teams, href: &str, p, tx| s.press_msg_menu(pane, &id, p, Some(href), tx)),
            Some(LinkMenuOf::Link) => e = e.on_link_secondary(|s: &mut Teams, href: &str, p: rune::PointerPress, _: &mut rune::Tx| s.open_link_menu(href, (p.x, p.y))),
            None => {}
        }
    }
    // After the links, so the text shows the I-beam.
    e.selectable(true).selection_color(look.selection)
}

/// Whether a mention reading `name` is of `me` (our name; none while it
/// isn't known), as the GPUI app's `mention_chips` tells it: by the name.
fn is_own_mention(name: &str, me: &str) -> bool {
    !me.is_empty() && name.trim().trim_start_matches('@') == me
}

/// The mentions in `html` that are of `me`, which a message's text draws
/// boxed, in order.
pub fn own_mentions(html: &str, me: &str) -> Vec<String> {
    fn inline(i: &Inline, me: &str, out: &mut Vec<String>) {
        for (range, mark) in &i.marks {
            if let (Mark::Mention(_), Some(name)) = (mark, i.text.get(range.clone()))
                && is_own_mention(name, me)
            {
                out.push(name.to_owned());
            }
        }
    }
    fn walk(blocks: &[Block], me: &str, out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Para(i) | Block::Heading(_, i) => inline(i, me, out),
                Block::List { items, .. } => items.iter().for_each(|item| walk(item, me, out)),
                Block::Quote(inner) => walk(inner, me, out),
                Block::Table(rows) => rows.iter().flatten().for_each(|cell| inline(cell, me, out)),
                Block::Rule | Block::Code { .. } => {}
            }
        }
    }
    let me = me.trim();
    if me.is_empty() || (!html.contains("mention:") && !html.contains("schema.skype.com/Mention")) {
        return Vec::new();
    }
    let mut out = Vec::new();
    walk(&super::parse(html), me, &mut out);
    out
}

/// Plain `text` (a quoted reply's preview) as the GPUI app's
/// `quoted_text_el` draws it: the emoji its emoji table knows as their
/// pictures (`emoji_to_fluent`), the rest its words, in `style` and
/// `color`, keyed `key`, selectable.
pub fn plain(text: &str, style: TextStyle, color: Color, key: &str, look: &Look, art: Art) -> El {
    let inline = super::parse::plain_inline(text);
    let cx = Ctx::new(look, color, key).emoji_art(art);
    marked(&inline, 0..inline.text.len(), style, color, &cx, key)
}

/// The emoji pictures [`plain`] draws `text` with, for the row to want.
pub fn plain_emoji(text: &str) -> Vec<super::EmojiArt> {
    let mut out = Vec::new();
    teams_model::html::scan_text_emoji(text, |_, _, key| {
        let (base, _) = teams_model::html::split_tone(key);
        if base.is_empty() || base.starts_with('/') {
            return;
        }
        let art = super::EmojiArt::Emoticon(teams_model::html::emoticon_asset_url(key, "20_f"));
        if !out.contains(&art) {
            out.push(art);
        }
    });
    out
}

/// A run with mentions in streamer mode, as the GPUI app's
/// `redact_mentions` draws it: each mention its scrambled name, blurred,
/// in the run's flow, which wraps word by word around it. The words keep
/// their marks; each is keyed after the run (`streamer::word_key`), so a
/// copy runs them together.
fn inline_words(inline: &Inline, style: TextStyle, color: Color, cx: &mut Ctx) -> El {
    let key = cx.key();
    let mut mentions: Vec<Range<usize>> = inline.marks.iter().filter(|(_, m)| matches!(m, Mark::Mention(_))).map(|(r, _)| r.clone()).collect();
    mentions.sort_by_key(|r| r.start);
    let mut pieces: Vec<(Range<usize>, bool)> = Vec::new();
    let mut at = 0;
    for m in mentions {
        if m.start < at || m.end > inline.text.len() {
            continue;
        }
        words(&inline.text, at..m.start, &mut pieces);
        pieces.push((m.clone(), true));
        at = m.end;
    }
    words(&inline.text, at..inline.text.len(), &mut pieces);
    let mut line = row().flex_wrap().min_w(0.0).shrink();
    for (n, (range, mention)) in pieces.into_iter().enumerate() {
        let word = crate::streamer::word_key(&key, n);
        let piece = if mention {
            cx.look.name(&inline.text[range]).font(style).color(cx.look.accent_text).selectable(true).selection_color(cx.look.selection).key(word)
        } else {
            marked(inline, range, style, color, cx, &word)
        };
        line = line.child(piece);
    }
    line
}

/// The words of `text` within `range`, each with the whitespace after it.
fn words(text: &str, range: Range<usize>, out: &mut Vec<(Range<usize>, bool)>) {
    let mut start = range.start;
    for (i, c) in text[range.clone()].char_indices() {
        let end = range.start + i + c.len_utf8();
        if c.is_whitespace() {
            out.push((start..end, false));
            start = end;
        }
    }
    if start < range.end {
        out.push((start..range.end, false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_markers_number_then_letter_by_depth() {
        assert_eq!(marker(Some(1), 0, 1), "2. ");
        assert_eq!(marker(Some(9), 0, 1), "10. ");
        assert_eq!(marker(Some(1), 1, 2), "C. ");
        assert_eq!(marker(Some(1), 2, 0), "a. ");
        assert_eq!(marker(None, 0, 9), "• ");
        assert_eq!(marker(None, 7, 0), "⁃ ");
    }

    #[test]
    fn words_keep_their_spaces() {
        let mut out = Vec::new();
        words("ask  them", 0..9, &mut out);
        assert_eq!(out, vec![(0..4, false), (4..5, false), (5..9, false)]);
    }

    #[test]
    fn own_mentions_skips_plain_html_and_finds_matching_mentions() {
        assert!(own_mentions("<p>plain text without mentions</p>", "Theo Hartley").is_empty());
        assert_eq!(
            own_mentions(r#"<p><a href="mention:0">Theo Hartley</a> and <a href="mention:1">Clara Whitmore</a></p>"#, "Theo Hartley"),
            vec!["Theo Hartley".to_owned()]
        );
        assert_eq!(
            own_mentions(r#"<p><span itemtype="http://schema.skype.com/Mention" itemid="0">Theo Hartley</span></p>"#, "Theo Hartley"),
            vec!["Theo Hartley".to_owned()]
        );
    }
}
