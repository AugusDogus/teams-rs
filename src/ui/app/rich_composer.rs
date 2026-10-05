//! The composer shows its markdown as it will send, the way Discord's box
//! does: the markers stay as typed (`**bold**` keeps its asterisks), and
//! the span they enclose, markers included, takes the look it will have
//! in the message. Nothing is converted or hidden, so the box's text is
//! the message, the draft and what a prefill puts back, and Backspace,
//! the arrows and undo are the box's own. Ctrl+B, Ctrl+I, Ctrl+U and
//! Ctrl+Shift+S wrap the selection in the markers (or drop a pair for
//! the caret). Emoji in the text are drawn as Teams' pictures.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{px, AnyElement, FontStyle, FontWeight, HighlightStyle, Hsla, Pixels, SharedString, Size, StrikethroughStyle, UnderlineStyle};
use gpui_base::input::{Rope, StyleRun, TextStyler};

use super::*;
use crate::util::{markup_spans, MarkupStyle};

/// The colours and face the styler draws with, from the theme.
#[derive(Clone)]
pub(super) struct StylerPalette {
    pub code_text: Hsla,
    pub code_bg: Hsla,
    pub link: Hsla,
    pub mono: SharedString,
}

impl StylerPalette {
    pub fn from_theme(cx: &gpui::App) -> Self {
        let t = Theme::current(cx);
        let mono = gpui_component::ActiveTheme::theme(cx).mono_font_family.clone();
        StylerPalette { code_text: t.code_text, code_bg: t.code_bg, link: t.accent, mono }
    }
}

/// Teams' emoji artwork for the composer, as the web client's box shows an
/// emoji (its Fluent picture, animated) rather than the font's glyph: the
/// catalog's glyphs by their first character (the longest first, a glyph
/// with and without its variation selector), and the animated pictures as
/// they are fetched. One per app, shared by every pane's styler.
#[derive(Default)]
pub(super) struct EmojiArt {
    glyphs: HashMap<char, Vec<(String, String)>>,
    anims: HashMap<String, Arc<gpui::Image>>,
}

impl EmojiArt {
    /// The catalog's glyphs, keyed for matching in text.
    pub(super) fn set_catalog(&mut self, unicode: &HashMap<String, String>) {
        let mut glyphs: HashMap<char, Vec<(String, String)>> = HashMap::new();
        for (key, glyph) in unicode {
            let mut forms = vec![glyph.clone()];
            let bare: String = glyph.chars().filter(|c| *c != '\u{FE0F}').collect();
            if bare != *glyph && !bare.is_empty() {
                forms.push(bare);
            }
            for form in forms {
                if let Some(first) = form.chars().next() {
                    glyphs.entry(first).or_default().push((form, key.clone()));
                }
            }
        }
        for list in glyphs.values_mut() {
            list.sort_by_key(|(glyph, _)| std::cmp::Reverse(glyph.len()));
        }
        self.glyphs = glyphs;
    }

    pub(super) fn set_anim(&mut self, key: &str, image: Arc<gpui::Image>) {
        self.anims.insert(key.to_string(), image);
    }

    /// The catalog emoji at `at` in `text`, as (byte length, key).
    fn emoji_at(&self, text: &str, at: usize) -> Option<(usize, String)> {
        let first = text[at..].chars().next()?;
        self.glyphs.get(&first)?.iter().find(|(glyph, _)| text[at..].starts_with(glyph.as_str())).map(|(glyph, key)| (glyph.len(), key.clone()))
    }

    /// Every catalog emoji in `text` within `range`: its byte range and key.
    pub(super) fn find(&self, text: &str, range: Range<usize>) -> Vec<(Range<usize>, String)> {
        let mut out = Vec::new();
        let mut i = range.start;
        while i < range.end.min(text.len()) {
            if !text.is_char_boundary(i) {
                i += 1;
                continue;
            }
            match self.emoji_at(text, i) {
                Some((len, key)) => {
                    out.push((i..i + len, key));
                    i += len;
                }
                None => i += text[i..].chars().next().map_or(1, char::len_utf8),
            }
        }
        out
    }
}

/// What the box asks at each paint: the style of its bytes by the send
/// rules, and the emoji drawn as pictures. The spans are worked out once
/// per text and kept until it changes.
pub(super) struct ComposerStyler {
    palette: RefCell<StylerPalette>,
    emoji: Rc<RefCell<EmojiArt>>,
    /// Who has been picked into the box: their `@name` is drawn as a chip.
    /// Shared with the pane, which adds to it and clears it.
    pub mentions: Rc<RefCell<Vec<crate::util::Mention>>>,
    spans: RefCell<(String, Spans)>,
}

/// A text's styled stretches.
type Spans = Vec<(Range<usize>, MarkupStyle)>;

impl ComposerStyler {
    fn style_of(marks: MarkupStyle, palette: &StylerPalette) -> (HighlightStyle, Option<SharedString>) {
        let mut style = HighlightStyle::default();
        if marks.has(MarkupStyle::BOLD) {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if marks.has(MarkupStyle::ITALIC) {
            style.font_style = Some(FontStyle::Italic);
        }
        if marks.has(MarkupStyle::STRIKE) {
            style.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
        }
        if marks.has(MarkupStyle::UNDERLINE) {
            style.underline = Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false });
        }
        if marks.has(MarkupStyle::LINK) {
            style.color = Some(palette.link);
            style.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(palette.link), wavy: false });
        }
        let mut family = None;
        if marks.has(MarkupStyle::CODE) {
            style.color = Some(palette.code_text);
            style.background_color = Some(palette.code_bg);
            family = Some(palette.mono.clone());
        }
        (style, family)
    }

    /// The text's spans, worked out afresh when the text changed.
    fn spans_of(&self, text: &str) -> Spans {
        let mut cache = self.spans.borrow_mut();
        if cache.0 != text {
            *cache = (text.to_string(), markup_spans(text));
        }
        cache.1.clone()
    }
}

impl TextStyler for ComposerStyler {
    fn styles(&self, text: &Rope, range: &Range<usize>) -> Vec<StyleRun> {
        let text = text.to_string();
        let palette = self.palette.borrow();
        let emoji: Vec<Range<usize>> = self.emoji.borrow().find(&text, range.clone()).into_iter().map(|(r, _)| r).collect();
        let mut out: Vec<StyleRun> = Vec::new();
        // The markup's runs, clipped to the range asked for.
        for (span, marks) in self.spans_of(&text) {
            let start = span.start.max(range.start);
            let end = span.end.min(range.end);
            if start >= end {
                continue;
            }
            let (style, font_family) = Self::style_of(marks, &palette);
            out.push(StyleRun { range: start..end, style, font_family });
        }
        // An emoji's own glyph is drawn invisible, its picture over it.
        for e in emoji {
            carve(&mut out, e, |style| HighlightStyle { color: Some(gpui::transparent_black()), ..style });
        }
        // A staged picture's stand-in and a picked person's `@name` read as
        // chips, not as typed text.
        let chip_fg = palette.link;
        let chip_bg = Hsla { a: 0.18, ..palette.link };
        let mentions = self.mentions.borrow();
        let chips = crate::util::image_tokens(&text).into_iter().chain(crate::util::mention_spans(&text, &mentions));
        for (token, _) in chips {
            let clipped = token.start.max(range.start)..token.end.min(range.end);
            if clipped.start < clipped.end {
                carve(&mut out, clipped, |style| HighlightStyle { color: Some(chip_fg), background_color: Some(chip_bg), font_weight: Some(FontWeight::MEDIUM), ..style });
            }
        }
        out
    }

    fn overlays(&self, text: &Rope, range: &Range<usize>) -> Vec<Range<usize>> {
        let text = text.to_string();
        let range = range.start.min(text.len())..range.end.min(text.len());
        self.emoji.borrow().find(&text, range).into_iter().map(|(r, _)| r).collect()
    }

    fn overlay(&self, text: &str, size: Size<Pixels>, _window: &mut Window, _cx: &mut gpui::App) -> Option<AnyElement> {
        let art = self.emoji.borrow();
        let (_, key) = art.emoji_at(text, 0)?;
        // Teams' picture in the glyph's box: square, as tall as the box
        // allows, centred.
        let side = size.width.min(size.height);
        let picture: AnyElement = match art.anims.get(&key) {
            Some(anim) => gpui::img(anim.clone()).id(SharedString::from(format!("composer-emoji-{key}"))).size(side).into_any_element(),
            None => gpui::img(gpui::SharedUri::from(super::reactions::emoticon_art_url(&key))).size(side).into_any_element(),
        };
        Some(
            gpui::div()
                .w(size.width)
                .h(size.height)
                .flex()
                .items_center()
                .justify_center()
                .child(picture)
                .into_any_element(),
        )
    }
}

/// Give the characters of `range` a restyled run, splitting the runs it
/// falls across (and adding a run where none covered it).
fn carve(out: &mut Vec<StyleRun>, range: Range<usize>, restyle: impl Fn(HighlightStyle) -> HighlightStyle) {
    let mut next: Vec<StyleRun> = Vec::with_capacity(out.len() + 2);
    let mut covered = false;
    for run in out.drain(..) {
        if run.range.end <= range.start || run.range.start >= range.end {
            next.push(run);
            continue;
        }
        covered = true;
        if run.range.start < range.start {
            next.push(StyleRun { range: run.range.start..range.start, style: run.style, font_family: run.font_family.clone() });
        }
        let inner = run.range.start.max(range.start)..run.range.end.min(range.end);
        next.push(StyleRun { range: inner, style: restyle(run.style), font_family: run.font_family.clone() });
        if run.range.end > range.end {
            next.push(StyleRun { range: range.end..run.range.end, style: run.style, font_family: run.font_family });
        }
    }
    if !covered {
        next.push(StyleRun { range, style: restyle(HighlightStyle::default()), font_family: None });
    }
    next.sort_by_key(|r| r.range.start);
    *out = next;
}

/// A pane's composer styling: its styler, installed on the box while
/// formatting is shown.
pub(super) struct RichComposer {
    pub styler: Rc<ComposerStyler>,
}

impl RichComposer {
    pub fn new(emoji: Rc<RefCell<EmojiArt>>, cx: &gpui::App) -> Self {
        let styler = Rc::new(ComposerStyler {
            palette: RefCell::new(StylerPalette::from_theme(cx)),
            emoji,
            mentions: Rc::new(RefCell::new(Vec::new())),
            spans: RefCell::new((String::new(), Vec::new())),
        });
        RichComposer { styler }
    }
}

/// The markers Ctrl+B and the like wrap a selection in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::ui) enum Wrap {
    Bold,
    Italic,
    Underline,
    Strike,
}

impl Wrap {
    fn delimiter(self) -> &'static str {
        match self {
            Wrap::Bold => "**",
            Wrap::Italic => "*",
            Wrap::Underline => "__",
            Wrap::Strike => "~~",
        }
    }
}

impl AppRoot {
    pub(super) fn composer_rich_enabled(&self) -> bool {
        self.prefs.composer_rich_text
    }

    /// The pane's box styles its text through its styler while formatting
    /// is shown, and shows it plain otherwise.
    pub(super) fn install_composer_styler(&self, pane: Pane, cx: &mut Context<Self>) {
        let chat = self.chat_at(pane);
        let styler: Option<Rc<dyn TextStyler>> = self.composer_rich_enabled().then(|| chat.rich.styler.clone() as Rc<dyn TextStyler>);
        chat.input.update(cx, |state, cx| state.set_text_styler(styler, cx));
    }

    /// The theme changed: every box draws with its colours.
    pub(super) fn refresh_composer_stylers(&self, cx: &mut Context<Self>) {
        let palette = StylerPalette::from_theme(cx);
        for pane in [Pane::Main, Pane::Meeting, Pane::Thread] {
            *self.chat_at(pane).rich.styler.palette.borrow_mut() = palette.clone();
            self.install_composer_styler(pane, cx);
        }
    }

    /// The current pane's message as markdown: the box's text as it is.
    pub(super) fn composer_markdown(&self, cx: &Context<Self>) -> String {
        chat!(self).input.read(cx).value().to_string()
    }

    /// The text for `markdown` going into the current pane's box by hand:
    /// the markdown itself, markers and all.
    pub(super) fn prefill_rich(&mut self, markdown: &str) -> String {
        markdown.to_string()
    }

    /// The box's text changed: the emoji in it get their animated pictures
    /// fetched.
    pub(super) fn on_composer_text_changed(&mut self, cx: &mut Context<Self>) {
        let text = chat!(self).input.read(cx).value().to_string();
        let keys: Vec<String> = self.emoji_art.borrow().find(&text, 0..text.len()).into_iter().map(|(_, k)| k).collect();
        for key in keys {
            self.fetch_emoji_anim(key, cx);
        }
    }

    /// Ctrl+B and the like, as Discord's box takes them: the selection is
    /// wrapped in the markers and stays selected; with nothing selected a
    /// pair goes in with the caret between them.
    pub(in crate::ui) fn wrap_composer_selection(&mut self, wrap: Wrap, window: &mut Window, cx: &mut Context<Self>) {
        let delim = wrap.delimiter();
        let (selection, text) = {
            let state = chat!(self).input.read(cx);
            (state.selected_range(), state.value().to_string())
        };
        let (start, end) = (selection.start.min(selection.end), selection.start.max(selection.end));
        let inner = text.get(start..end).unwrap_or("").to_string();
        chat!(self).input.update(cx, |state, cx| {
            state.set_selected_range(start..end, cx);
            state.replace(format!("{delim}{inner}{delim}"), window, cx);
            state.set_selected_range(start + delim.len()..start + delim.len() + inner.len(), cx);
        });
        cx.notify();
    }

    pub(in crate::ui) fn toggle_composer_rich_text_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.composer_rich_text = !self.prefs.composer_rich_text;
        self.prefs.save();
        self.refresh_composer_stylers(cx);
        cx.notify();
    }
}
