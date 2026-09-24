//! The composer's rich text beside its box, as T3 Code keeps a styled
//! document beside the markdown it stores: the box holds the flat text and
//! shows it styled through a [`TextStyler`], the marks live here, and the
//! message, the draft and the box's contents after a prefill are markdown.
//! Typing a closing marker converts the span as Tiptap's mark input rules
//! do, Ctrl+B/I/E and Ctrl+Shift+S toggle a mark, pasted markdown is
//! parsed, Backspace right after a conversion undoes it, and undo and redo
//! bring a text's marks back with it.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use gpui::{px, AnyElement, FontStyle, FontWeight, HighlightStyle, Hsla, Pixels, SharedString, Size, StrikethroughStyle};
use gpui_base::input::{Inlay, Rope, StyleRun, TextStyler};

use super::*;
use crate::ui::rich_text::{input_rule, single_edit, Mark, Marks, RichText};

/// How far before the caret an input rule looks, as Tiptap does.
const RULE_LOOKBACK: usize = 500;
/// How many states undo can bring the marks back from.
const HISTORY: usize = 100;

/// The colours and face the styler draws with, from the theme.
#[derive(Clone)]
pub(super) struct StylerPalette {
    pub ghost: Hsla,
    pub code_text: Hsla,
    pub code_bg: Hsla,
    pub mono: SharedString,
}

impl StylerPalette {
    pub fn from_theme(cx: &gpui::App) -> Self {
        let t = Theme::current(cx);
        let mono = gpui_component::ActiveTheme::theme(cx).mono_font_family.clone();
        StylerPalette { ghost: t.text_ghost, code_text: t.code_text, code_bg: t.code_bg, mono }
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

/// What the box asks at each paint: the style of its bytes, the markers to
/// show for where the caret is, and the emoji drawn as pictures.
pub(super) struct ComposerStyler {
    rich: RefCell<RichText>,
    palette: RefCell<StylerPalette>,
    emoji: Rc<RefCell<EmojiArt>>,
}

impl ComposerStyler {
    fn style_of(marks: Marks, palette: &StylerPalette) -> (HighlightStyle, Option<SharedString>) {
        let mut style = HighlightStyle::default();
        if marks.has(Mark::Bold) {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if marks.has(Mark::Italic) {
            style.font_style = Some(FontStyle::Italic);
        }
        if marks.has(Mark::Strike) {
            style.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
        }
        let mut family = None;
        if marks.has(Mark::Code) {
            style.color = Some(palette.code_text);
            style.background_color = Some(palette.code_bg);
            family = Some(palette.mono.clone());
        }
        (style, family)
    }
}

impl TextStyler for ComposerStyler {
    fn styles(&self, text: &Rope, range: &Range<usize>) -> Vec<StyleRun> {
        let rich = self.rich.borrow();
        // The model follows the box by an event: a frame apart, style nothing.
        if rich.text.len() != text.len() {
            return Vec::new();
        }
        let palette = self.palette.borrow();
        let range = range.start.min(rich.text.len())..range.end.min(rich.text.len());
        // An emoji's own glyph is drawn invisible, its picture over it.
        let emoji = self.emoji.borrow().find(&rich.text, range.clone());
        let mut out = Vec::new();
        for (run, marks) in rich.runs(range) {
            let (style, font_family) = Self::style_of(marks, &palette);
            let mut pos = run.start;
            for (e, _) in emoji.iter().filter(|(e, _)| e.start >= run.start && e.end <= run.end) {
                if e.start > pos && !marks.is_empty() {
                    out.push(StyleRun { range: pos..e.start, style, font_family: font_family.clone() });
                }
                out.push(StyleRun { range: e.clone(), style: HighlightStyle { color: Some(gpui::transparent_black()), ..style }, font_family: font_family.clone() });
                pos = e.end;
            }
            if run.end > pos && !marks.is_empty() {
                out.push(StyleRun { range: pos..run.end, style, font_family });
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

    fn inlays(&self, text: &Rope, selection: &Range<usize>) -> Vec<Inlay> {
        let rich = self.rich.borrow();
        if rich.text.len() != text.len() {
            return Vec::new();
        }
        let ghost = self.palette.borrow().ghost;
        rich.markers_for(selection)
            .into_iter()
            .map(|m| Inlay { at: m.at, text: m.text.into(), style: HighlightStyle { color: Some(ghost), ..Default::default() } })
            .collect()
    }
}

/// A conversion an input rule made, kept so Backspace can take it back.
struct RuleUndo {
    before: RichText,
    /// The converted content in the text now.
    range: Range<usize>,
    /// What stood there before: the markers and content as typed.
    original: String,
}

pub(super) struct RichComposer {
    pub text: RichText,
    pub styler: Rc<ComposerStyler>,
    /// Marks for the next character typed at this offset (a toggle with
    /// nothing selected, or what a conversion left), as ProseMirror's
    /// stored marks.
    pending_marks: Option<(usize, Marks)>,
    /// Recent states, so undo and redo bring a text's marks back with it.
    history: VecDeque<(String, Vec<Marks>)>,
    last_rule: Option<RuleUndo>,
    /// Undo or redo was pressed: the next change is looked up in `history`.
    pub undo_pending: bool,
}

impl RichComposer {
    pub fn new(emoji: Rc<RefCell<EmojiArt>>, cx: &gpui::App) -> Self {
        let styler = Rc::new(ComposerStyler { rich: RefCell::new(RichText::default()), palette: RefCell::new(StylerPalette::from_theme(cx)), emoji });
        RichComposer { text: RichText::default(), styler, pending_marks: None, history: VecDeque::new(), last_rule: None, undo_pending: false }
    }

    fn sync(&mut self) {
        *self.styler.rich.borrow_mut() = self.text.clone();
    }

    fn remember(&mut self) {
        if self.history.back().is_some_and(|(t, m)| *t == self.text.text && *m == self.text.marks()) {
            return;
        }
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back((self.text.text.clone(), self.text.marks().to_vec()));
    }

    /// The box was set by hand (a prefill, a clear): start over from `text`.
    pub fn reset(&mut self, text: RichText) {
        self.text = text;
        self.pending_marks = None;
        self.last_rule = None;
        self.undo_pending = false;
        self.history.clear();
        self.remember();
        self.sync();
    }
}

/// The marks a shown marker stands for, from its text: "**" bold, "*"
/// italic, "~~" strikethrough, "`" code, and a run of them ("***") each.
fn marks_in_delimiters(text: &str) -> Vec<Mark> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (mark, len) = if rest.starts_with("**") {
            (Mark::Bold, 2)
        } else if rest.starts_with("~~") {
            (Mark::Strike, 2)
        } else if rest.starts_with('*') {
            (Mark::Italic, 1)
        } else if rest.starts_with('`') {
            (Mark::Code, 1)
        } else {
            break;
        };
        out.push(mark);
        rest = &rest[len..];
    }
    out
}

impl AppRoot {
    pub(super) fn composer_rich_enabled(&self) -> bool {
        self.prefs.composer_rich_text
    }

    /// The pane's box styles its text through its styler while rich text
    /// is on, and shows it plain otherwise.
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

    /// The current pane's message as markdown: what goes out, and what the
    /// draft keeps.
    pub(super) fn composer_markdown(&self, cx: &Context<Self>) -> String {
        if self.composer_rich_enabled() {
            chat!(self).rich.text.to_markdown()
        } else {
            chat!(self).input.read(cx).value().to_string()
        }
    }

    /// The rich text for `markdown` going into the current pane's box by
    /// hand: the box takes the flat text, the model the marks.
    pub(super) fn prefill_rich(&mut self, markdown: &str) -> String {
        let rich = if self.composer_rich_enabled() { RichText::from_markdown(markdown) } else { RichText::plain(markdown) };
        let flat = rich.text.clone();
        chat!(self).rich.reset(rich);
        flat
    }

    /// The box's text changed: the model follows, and a closing marker
    /// just typed converts its span.
    pub(super) fn on_composer_text_changed(&mut self, cx: &mut Context<Self>) {
        let text = chat!(self).input.read(cx).value().to_string();
        // The emoji in the box get their animated pictures fetched.
        let keys: Vec<String> = self.emoji_art.borrow().find(&text, 0..text.len()).into_iter().map(|(_, k)| k).collect();
        for key in keys {
            self.fetch_emoji_anim(key, cx);
        }
        let enabled = self.composer_rich_enabled();
        let chat = &mut chat!(self);
        let rc = &mut chat.rich;
        if !enabled {
            if rc.text.text != text {
                rc.text = RichText::plain(&text);
                rc.sync();
            }
            return;
        }
        if rc.text.text == text {
            return;
        }
        if std::mem::take(&mut rc.undo_pending) {
            if let Some((_, marks)) = rc.history.iter().rev().find(|(t, _)| *t == text) {
                rc.text = RichText::with_marks(text, marks.clone());
                rc.last_rule = None;
                rc.pending_marks = None;
                rc.remember();
                rc.sync();
                return;
            }
        }
        let (range, inserted) = single_edit(&rc.text.text, &text);
        let typed = range.is_empty() && inserted.chars().count() == 1;
        let inherited = rc.text.marks_for_insert(range.start);
        // The stored marks, when the typing is where they were set.
        let stored = rc.pending_marks.take().filter(|(at, _)| *at == range.start && typed).map(|(_, marks)| marks);
        let mut replace: Option<(Range<usize>, String)> = None;
        let mut new_text = inserted.clone();
        let marks: Vec<Marks> = match stored {
            Some(marks) => inserted.bytes().map(|b| if b == b'\n' { Marks::NONE } else { marks }).collect(),
            _ if inserted.len() > 1 && inserted.contains(['*', '_', '~', '`']) => {
                // Pasted markdown is parsed, as T3 Code's paste rules parse it.
                let parsed = RichText::from_markdown(&inserted);
                if parsed.text != inserted {
                    replace = Some((range.start..range.start + inserted.len(), parsed.text.clone()));
                    new_text = parsed.text.clone();
                }
                parsed.marks().to_vec()
            }
            _ => inserted.bytes().map(|b| if b == b'\n' { Marks::NONE } else { inherited }).collect(),
        };
        rc.text.replace_with(range.clone(), &new_text, marks);
        rc.last_rule = None;
        // A line break keeps the marks for what is typed after it (the
        // stored ones first), as the web editor's `splitBlockKeepMarks`.
        if inserted == "\n" {
            rc.pending_marks = Some((range.start + 1, stored.unwrap_or(inherited)));
        }
        if typed && replace.is_none() {
            let cursor = range.start + inserted.len();
            let line_start = text[..cursor].rfind('\n').map(|i| i + 1).unwrap_or(0);
            let mut from = line_start.max(cursor.saturating_sub(RULE_LOOKBACK));
            while !text.is_char_boundary(from) {
                from += 1;
            }
            if let Some(m) = input_rule(&text[from..cursor]) {
                let (op, ce) = (from + m.opener.start, from + m.closer.end);
                let content = from + m.content.start..from + m.content.end;
                let original = text[op..ce].to_string();
                let content_text = text[content.clone()].to_string();
                let before = rc.text.clone();
                let marks: Vec<Marks> = rc.text.marks()[content.clone()].iter().map(|x| x.with(m.mark)).collect();
                rc.text.replace_with(op..ce, &content_text, marks);
                let after = op + content_text.len();
                // The mark is not carried on (Tiptap's `removeStoredMark`).
                rc.pending_marks = Some((after, rc.text.marks_for_insert(after).without(m.mark)));
                rc.last_rule = Some(RuleUndo { before, range: op..after, original });
                replace = Some((op..ce, content_text));
            }
        }
        rc.remember();
        rc.sync();
        if let Some(replacement) = replace {
            chat.composer_replace_pending = Some(replacement);
            cx.notify();
        }
    }

    /// Backspace right after a conversion: the markers come back as typed
    /// (Tiptap's `undoInputRule`). False when there is nothing to take back.
    pub(in crate::ui) fn composer_undo_rule(&mut self, cx: &mut Context<Self>) -> bool {
        let chat = &mut chat!(self);
        let rc = &mut chat.rich;
        let Some(undo) = rc.last_rule.take() else { return false };
        rc.text = undo.before;
        rc.pending_marks = None;
        rc.remember();
        rc.sync();
        chat.composer_replace_pending = Some((undo.range, undo.original));
        cx.notify();
        true
    }

    /// Backspace with the caret right after a shown marker (a span's
    /// closing marker, or its opening one at the span's start): the marker
    /// is what's under the caret, so it is what goes, taking its mark off
    /// the span rather than a character out of it. False when no marker
    /// ends at the caret.
    pub(in crate::ui) fn composer_unmark_at_backspace(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.composer_rich_enabled() {
            return false;
        }
        let (selection, cursor, len) = {
            let state = chat!(self).input.read(cx);
            (state.selected_range(), state.cursor(), state.value().len())
        };
        if !selection.is_empty() {
            return false;
        }
        let chat = &mut chat!(self);
        let rc = &mut chat.rich;
        if rc.text.text.len() != len {
            return false;
        }
        let markers = rc.text.markers_for(&(cursor..cursor));
        // A closer ending at the caret first, else an opener drawn there.
        let Some(marker) = markers.iter().find(|m| m.at == cursor && m.closing).or_else(|| markers.iter().find(|m| m.at == cursor)) else {
            return false;
        };
        let marks = marks_in_delimiters(&marker.text);
        if marks.is_empty() {
            return false;
        }
        for mark in marks {
            // The span the marker belongs to: the run of the mark ending at
            // the caret (a closer), or beginning there (an opener).
            let (mut start, mut end) = (cursor, cursor);
            if marker.closing {
                while start > 0 && rc.text.marks_at(start - 1).has(mark) {
                    start -= 1;
                }
            } else {
                while end < len && rc.text.marks_at(end).has(mark) {
                    end += 1;
                }
            }
            if start < end {
                rc.text.remove_mark(start..end, mark);
            }
        }
        rc.last_rule = None;
        rc.pending_marks = Some((cursor, rc.text.marks_for_insert(cursor)));
        rc.remember();
        rc.sync();
        chat.input.update(cx, |_, cx| cx.notify());
        // The marks are the draft's markdown: kept, as a typed change is.
        self.note_draft(cx);
        cx.notify();
        true
    }

    /// Undo or redo is about to run in the box: its text is looked up in
    /// the model's history for the marks it had.
    pub(in crate::ui) fn note_composer_undo(&mut self) {
        chat!(self).rich.undo_pending = true;
    }

    /// Right arrow at the end of a line inside a code span: the span is
    /// left (Tiptap's `exitable` code mark): a space goes in after it,
    /// unmarked, and what's typed next is plain. False when the arrow is
    /// just an arrow.
    pub(in crate::ui) fn exit_composer_code(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.composer_rich_enabled() {
            return false;
        }
        let (selection, cursor, text) = {
            let state = chat!(self).input.read(cx);
            (state.selected_range(), state.cursor(), state.value().to_string())
        };
        let at_line_end = cursor >= text.len() || text.as_bytes()[cursor] == b'\n';
        if !selection.is_empty() || !at_line_end {
            return false;
        }
        let chat = &mut chat!(self);
        let rc = &mut chat.rich;
        if rc.text.text != text {
            return false;
        }
        // The text's own marks at the caret, as ProseMirror's `$from.marks()`
        // (stored marks aside: a conversion just made leaves none of its
        // mark stored, and the arrow still steps out of the span).
        let marks = rc.text.marks_for_insert(cursor);
        if !marks.has(Mark::Code) {
            return false;
        }
        rc.pending_marks = Some((cursor, marks.without(Mark::Code)));
        chat.composer_insert_pending = Some(" ".into());
        cx.notify();
        true
    }

    /// Ctrl+B and the like: the selection loses the mark when any of it has
    /// it and takes it otherwise; with nothing selected, the next character
    /// typed does (ProseMirror's `toggleMark`).
    pub(in crate::ui) fn toggle_composer_mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        if !self.composer_rich_enabled() {
            return;
        }
        let (selection, cursor, len) = {
            let state = chat!(self).input.read(cx);
            (state.selected_range(), state.cursor(), state.value().len())
        };
        let rc = &mut chat!(self).rich;
        if rc.text.text.len() != len {
            return;
        }
        if selection.is_empty() {
            let base = match rc.pending_marks {
                Some((at, marks)) if at == cursor => marks,
                _ => rc.text.marks_for_insert(cursor),
            };
            rc.pending_marks = Some((cursor, if base.has(mark) { base.without(mark) } else { base.with(mark) }));
            return;
        }
        if rc.text.range_has(selection.clone(), mark) {
            rc.text.remove_mark(selection, mark);
        } else {
            rc.text.add_mark(selection, mark);
        }
        rc.last_rule = None;
        rc.remember();
        rc.sync();
        chat!(self).input.update(cx, |_, cx| cx.notify());
        self.note_draft(cx);
    }

    pub(in crate::ui) fn toggle_composer_rich_text_pref(&mut self, cx: &mut Context<Self>) {
        // Each box re-reads its message in the new mode, as T3 Code remounts
        // its editor from the markdown it stores.
        let was = self.pane;
        let mut markdown = Vec::new();
        for pane in [Pane::Main, Pane::Meeting, Pane::Thread] {
            self.enter(pane);
            markdown.push((pane, self.composer_markdown(cx)));
        }
        self.prefs.composer_rich_text = !self.prefs.composer_rich_text;
        self.prefs.save();
        for (pane, text) in markdown {
            self.panes[pane as usize].pending_prefill = Some(text);
        }
        self.enter(was);
        self.refresh_composer_stylers(cx);
        cx.notify();
    }
}
