//! The composer shows its markdown as it will send, the way Discord's box
//! does: the markers stay as typed (`**bold**` keeps its asterisks), and
//! the span they enclose, markers included, takes the look it will have
//! in the message. Nothing is converted or hidden, so the box's text is
//! the message, the draft and what a prefill puts back, and Backspace,
//! the arrows and undo are the box's own. Ctrl+B, Ctrl+I, Ctrl+U and
//! Ctrl+Shift+S wrap the selection in the markers (or drop a pair for
//! the caret). Emoji in the text are drawn as Teams' pictures, and a
//! staged picture is drawn in its token's place, on a line of its own as
//! the message will set it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{px, AnyElement, FontStyle, FontWeight, HighlightStyle, Hsla, Pixels, SharedString, Size, StrikethroughStyle, UnderlineStyle, WeakEntity};
use gpui_base::input::{Inlay, Rope, StyleRun, TextStyler};

use super::*;
use crate::util::{markup_spans, MarkupStyle, Mention};

/// The colours and face the styler draws with, from the theme.
#[derive(Clone)]
pub(super) struct StylerPalette {
    pub code_text: Hsla,
    pub code_bg: Hsla,
    pub link: Hsla,
    pub text: Hsla,
    pub accent: Hsla,
    pub border: Hsla,
    /// The line under a misspelled word.
    pub misspelled: Hsla,
    pub mono: SharedString,
}

impl StylerPalette {
    pub fn from_theme(cx: &gpui::App) -> Self {
        let t = Theme::current(cx);
        let mono = gpui_component::ActiveTheme::theme(cx).mono_font_family.clone();
        StylerPalette { code_text: t.code_text, code_bg: t.code_bg, link: t.link(), text: t.text, accent: t.accent, border: t.border_strong, misspelled: t.danger, mono }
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
    /// Each glyph's emoticons in the catalog's order: a glyph alone is
    /// the first, and a mark after it says another (`html::marked_glyph`).
    shared: std::collections::BTreeMap<String, Vec<String>>,
    anims: HashMap<String, Arc<gpui::Image>>,
}

impl EmojiArt {
    /// The catalog's glyphs, keyed for matching in text, `unicode` in the
    /// catalog's order: two emoticons can share one glyph (😅 is both
    /// "sweatgrinning" and "whew", the wiping of a brow), and the first the
    /// catalog lists is the one the glyph means, as the official client
    /// and our own message rendering have it. A map had been walked, so
    /// which of the two drew was a matter of hashing, different per launch.
    pub(super) fn set_catalog(&mut self, unicode: &[(String, String)]) {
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
            // Longest glyph first; among equals the catalog's order holds
            // (the sort is stable).
            list.sort_by_key(|(glyph, _)| std::cmp::Reverse(glyph.len()));
        }
        self.glyphs = glyphs;
        self.shared = super::html::glyph_sharers(unicode.iter().map(|(key, glyph)| (key.as_str(), glyph.as_str())));
    }

    pub(super) fn set_anim(&mut self, key: &str, image: Arc<gpui::Image>) {
        self.anims.insert(key.to_string(), image);
    }

    /// The catalog emoji at `at` in `text`, as (byte length, key): the
    /// glyph and the mark after it, when it has one, and of the glyph's
    /// emoticons the one the mark says, else the first.
    fn emoji_at(&self, text: &str, at: usize) -> Option<(usize, String)> {
        let first = text[at..].chars().next()?;
        let (glyph, key) = self.glyphs.get(&first)?.iter().find(|(glyph, _)| text[at..].starts_with(glyph.as_str()))?;
        let (nth, mark) = super::html::emoticon_mark_at(&text[at + glyph.len()..]);
        let meant = self.shared.get(&super::html::bare_glyph(glyph)).and_then(|keys| keys.get(nth).or(keys.first()));
        Some((glyph.len() + mark, meant.unwrap_or(key).clone()))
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

/// The most room a picture takes in the box (some eight lines tall), and
/// the room over and under it.
const PICTURE_MAX: (f32, f32) = (320., 168.);
const PICTURE_GAP: f32 = 4.;

/// The size a picture of `dims` is drawn at in the box: its own, fitted
/// to the room.
pub(super) fn picture_shown_size(dims: Option<(f32, f32)>) -> (f32, f32) {
    let (w, h) = dims.filter(|(w, h)| *w > 0. && *h > 0.).unwrap_or((240., 135.));
    let scale = (PICTURE_MAX.0 / w).min(PICTURE_MAX.1 / h).min(1.);
    (w * scale, h * scale)
}

/// A picture the box draws in its token's place.
#[derive(Clone)]
pub(super) struct StagedPicture {
    pub image: Arc<gpui::Image>,
    pub dims: Option<(f32, f32)>,
    /// For one staged to send: its place among the staged pictures, the
    /// name it goes out under and whether that is a made-up one. None for
    /// a picture the edited message already had.
    pub staged: Option<(usize, String, bool)>,
}

impl PartialEq for StagedPicture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.image, &other.image) && self.dims == other.dims && self.staged == other.staged
    }
}

impl StagedPicture {
    /// The size it is drawn at in the box.
    fn shown_size(&self) -> (f32, f32) {
        picture_shown_size(self.dims)
    }
}

/// A staged picture with no token in the box (its token typed over, or
/// staged with no box to put one in): it goes after the words, and the
/// box draws it there.
pub(in crate::ui) struct StrayPicture {
    /// Its place among the staged pictures.
    pub ix: usize,
    pub image: Arc<gpui::Image>,
    /// The size it is drawn at.
    pub size: (f32, f32),
    /// The name it goes out under, and whether that is a made-up one.
    pub name: String,
    pub anonymised: bool,
}

/// A staged picture as the box draws it: at `size` in a hairline frame.
pub(in crate::ui) fn picture_frame(id: String, image: Arc<gpui::Image>, (w, h): (f32, f32), outline: Hsla) -> gpui::Stateful<gpui::Div> {
    gpui::div()
        .id(SharedString::from(id))
        .w(px(w))
        .h(px(h))
        .rounded(px(8.))
        .overflow_hidden()
        .border_1()
        .border_color(outline)
        .child(gpui::img(image).size_full().rounded(px(8.)).object_fit(gpui::ObjectFit::Cover))
}

/// The row a staged picture's buttons stand in, at its top right corner.
pub(in crate::ui) fn picture_buttons() -> gpui::Div {
    gpui::div().absolute().top(px(4.)).right(px(4.)).flex().gap(px(3.))
}

/// A small round button over a staged picture, filled with `lit` when
/// what it switches is on.
pub(in crate::ui) fn picture_button(id: String, glyph: &'static str, lit: Option<Hsla>) -> gpui::Stateful<gpui::Div> {
    gpui::div()
        .id(SharedString::from(id))
        .size(px(20.))
        .rounded_full()
        .bg(lit.unwrap_or(gpui::black().opacity(0.6)))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .active(|d| d.opacity(0.7))
        .child(super::super::icons::icon(glyph, 12., gpui::white()))
}

/// What the name button of a staged picture says of the name it goes out
/// under.
pub(in crate::ui) fn picture_name_tip(name: &str, anonymised: bool) -> String {
    if anonymised { format!("Sent as {name}, a made-up name; click to send its real name") } else { format!("Sent as {name}; click to make a name up") }
}

/// How wide `text` is set at `size` in the window's face.
fn measure(text: &str, size: Pixels, weight: FontWeight, window: &mut Window) -> Pixels {
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = gpui::TextRun { len: text.len(), font, color: gpui::black(), background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(SharedString::from(text.to_string()), size, &[run], None).width
}

/// What the box asks at each paint: the style of its bytes by the send
/// rules, and the emoji drawn as pictures. The spans are worked out once
/// per text and kept until it changes.
pub(super) struct ComposerStyler {
    palette: RefCell<StylerPalette>,
    emoji: Rc<RefCell<EmojiArt>>,
    /// Who has been picked into the box: their `@name` is drawn as a chip.
    /// Shared with the pane, which adds to it and clears it.
    pub mentions: Rc<RefCell<Vec<Mention>>>,
    /// The pictures drawn in their tokens' places, by token number (none
    /// for a token with no picture behind it, which stays a chip). Kept
    /// by the pane (`sync_composer_pictures`).
    pub pictures: Rc<RefCell<Vec<Option<StagedPicture>>>>,
    /// The pictures the selection holds, by token number, as of the last
    /// paint: they are drawn selected.
    selected: RefCell<Vec<usize>>,
    /// The app, for how people are drawn (a mention chip's avatar), and
    /// the pane this box composes into, for a picture's buttons.
    app: WeakEntity<AppRoot>,
    pane: Pane,
    /// The pad each chip's text was measured to need, by that text:
    /// settled at its first paint (see [`Self::chip_el`]).
    pads: RefCell<HashMap<String, usize>>,
    /// The pad each mark's text was last laid out with. A mark settles
    /// against this, not against `pads`: two chips of one person share
    /// their text, and the second, measured in the same frame the first
    /// had just changed the pad in, took its box for one laid out with
    /// the new pad and settled short (a name cut to `sen…`, 2026-12-01).
    laid: RefCell<HashMap<String, usize>>,
    spans: RefCell<(String, Spans)>,
    /// Misspelled words are underlined (a pref; see `spelling.rs`).
    pub spellcheck: Cell<bool>,
    /// The text's misspelled words, worked out afresh when the text
    /// changed or a word was added to the dictionary (the speller's
    /// generation).
    misspelled: RefCell<(String, usize, Vec<Range<usize>>)>,
    /// The text as last painted, and where the caret was when it last
    /// changed, until the caret goes elsewhere: the word there is being
    /// typed, and is not marked until it is left.
    typing: RefCell<(String, Option<usize>)>,
}

/// A text's styled stretches.
type Spans = Vec<(Range<usize>, MarkupStyle)>;

/// What is drawn over a stretch of the box's text.
enum Mark {
    Chip(Chip),
    /// A staged picture in its token's place: the token's number, and the
    /// picture.
    Picture(usize, StagedPicture),
}

impl Mark {
    /// A first guess at the pad after the mark's text, before it has
    /// been measured (see [`ComposerStyler::settle`]).
    fn pad_guess(&self) -> usize {
        match self {
            Mark::Chip(chip) => chip.pad_guess(),
            Mark::Picture(_, picture) => ((picture.shown_size().0 / 4.5) as usize).max(5),
        }
    }
}

/// The room between the chips of two rows: a chip as tall as its row
/// touched the one under it.
const CHIP_ROW_GAP: Pixels = px(4.);

/// The room either side of a chip in its place in the text, so that two
/// with a space between them stand apart as two.
const CHIP_SIDE_GAP: Pixels = px(1.5);

/// What a chip in the box stands for.
enum Chip {
    /// A staged picture's token, `[image N]`.
    Image(usize),
    /// A picked person's `@name`.
    Mention(Mention),
}

impl Chip {
    /// The chip's label.
    fn label(&self) -> String {
        match self {
            Chip::Image(n) => format!("image {n}"),
            Chip::Mention(m) => m.name.clone(),
        }
    }

    /// A first guess at the room the chip takes past its text, in
    /// non-breaking spaces, before it has been measured: its picture, gap
    /// and padding come to about 2.5em, of which the text's own `@` or
    /// brackets give some and the label, set smaller than the text, gives
    /// more the longer it is.
    fn pad_guess(&self) -> usize {
        (9 - (self.label().chars().count() / 6).min(4)).max(5)
    }
}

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

    /// The marks in `text`, in order: pictures' tokens (a picture where
    /// the box has one for the token, a chip otherwise) and picked
    /// people's `@name`s.
    fn marks(&self, text: &str) -> Vec<(Range<usize>, Mark)> {
        let mentions = self.mentions.borrow();
        let pictures = self.pictures.borrow();
        let mut out: Vec<(Range<usize>, Mark)> = crate::util::image_tokens(text)
            .into_iter()
            .map(|(range, n)| match n.checked_sub(1).and_then(|ix| pictures.get(ix)).cloned().flatten() {
                Some(picture) => (range, Mark::Picture(n, picture)),
                None => (range, Mark::Chip(Chip::Image(n))),
            })
            .collect();
        out.extend(crate::util::mention_spans(text, &mentions).into_iter().map(|(r, ix)| (r, Mark::Chip(Chip::Mention(mentions[ix].clone())))));
        out.sort_by_key(|(r, _)| r.start);
        out
    }

    /// The mark `text` (a whole overlay range) stands for, if any.
    fn mark_of(&self, text: &str) -> Option<Mark> {
        match self.marks(text).pop() {
            Some((range, mark)) if range.start == 0 && range.end == text.len() => Some(mark),
            _ => None,
        }
    }

    /// A chip the way T3 Code drew one until 2026-10-27 (its chips have
    /// had no box since; Augie prefers the box): a bordered, tinted,
    /// rounded box with a leading picture and a smaller medium-weight
    /// label, filling the box its text and pad take, and a little shorter
    /// than its row, so that chips on neighbouring rows do not touch. A
    /// piece of a chip wrapped across rows carries its part of the label,
    /// the first piece the picture.
    /// The pad `mark` (whose text is `text`) is drawn with, in non-breaking
    /// spaces: as measured, or guessed until then.
    fn pad_count(&self, mark: &Mark, text: &str) -> usize {
        self.pads.borrow().get(text).copied().unwrap_or_else(|| mark.pad_guess())
    }

    /// The pad `mark`'s box on screen was laid out with.
    fn laid_pad(&self, mark: &Mark, text: &str) -> usize {
        self.laid.borrow().get(text).copied().unwrap_or_else(|| self.pad_count(mark, text))
    }

    /// The pad that brings the box of `text` (`width` wide with `pad`
    /// spaces in it now) to `needed`. When that differs from the pad
    /// drawn, it is remembered and the window redrawn, so the mark settles
    /// at its next frame.
    fn settle(&self, text: &str, width: Pixels, pad: usize, needed: Pixels, font_size: Pixels, window: &mut Window) {
        let space = measure("\u{a0}", font_size, window.text_style().font_weight, window);
        if space <= px(0.) {
            return;
        }
        let text_width = width - space * pad as f32;
        let wanted = (f32::from((needed - text_width) / space)).ceil().max(1.) as usize;
        if wanted != pad {
            self.pads.borrow_mut().insert(text.to_string(), wanted);
            window.refresh();
        }
    }

    /// The width `chip`'s box needs to hold its picture, gap, padding and
    /// label exactly, measured with the box's text system.
    fn chip_width(chip: &Chip, font_size: Pixels, window: &mut Window) -> Pixels {
        let em = |k: f32| px(f32::from(font_size) * k);
        let label = measure(&chip.label(), em(0.86), FontWeight::MEDIUM, window);
        // The room either side, border, padding, picture, gap, label.
        CHIP_SIDE_GAP * 2. + px(2.) + em(1.) + em(1.17) + em(0.33) + label
    }

    /// A staged picture in its token's place: at the token's box's corner,
    /// as tall as its line was given room for (see `line_heights`), with
    /// the buttons that take it out and pick the name it goes out under.
    /// A press on it selects its token.
    fn picture_el(&self, n: usize, picture: &StagedPicture, text: &str, piece: Range<usize>, size: Size<Pixels>, window: &mut Window) -> Option<AnyElement> {
        // Drawn once, from the token's first piece: one wrapped to a later
        // row is under the picture.
        if piece.start != 0 {
            return None;
        }
        let (w, h) = picture.shown_size();
        if piece.end >= text.len() {
            let font_size = window.text_style().font_size.to_pixels(window.rem_size());
            let pad = self.laid_pad(&Mark::Picture(n, picture.clone()), text);
            self.settle(text, size.width, pad, px(w), font_size, window);
        }
        let (accent, border) = {
            let palette = self.palette.borrow();
            (palette.accent, palette.border)
        };
        let selected = self.selected.borrow().contains(&n);
        let pane = self.pane;
        let mut buttons = picture_buttons();
        if let Some((ix, name, anonymised)) = picture.staged.clone() {
            let app = self.app.clone();
            let tip = picture_name_tip(&name, anonymised);
            buttons = buttons.child(
                picture_button(format!("composer-picture-{n}-name"), "venetian-mask", anonymised.then_some(accent))
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = app.update(cx, |this, cx| {
                            this.enter(pane);
                            this.toggle_staged_picture_name(ix, cx);
                        });
                    }),
            );
        }
        let app = self.app.clone();
        buttons = buttons.child(picture_button(format!("composer-picture-{n}-remove"), "x", None).on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            let _ = app.update(cx, |this, cx| {
                this.enter(pane);
                this.remove_composer_picture(n, window, cx);
            });
        }));
        let app = self.app.clone();
        Some(
            gpui::div()
                .relative()
                .w(size.width)
                .h(size.height)
                .child(
                    picture_frame(format!("composer-picture-{n}"), picture.image.clone(), (w, h), if selected { accent } else { border })
                        .absolute()
                        .left(px(0.))
                        .top(px(PICTURE_GAP))
                        .cursor_default()
                        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = app.update(cx, |this, cx| {
                                this.enter(pane);
                                this.select_composer_picture(n, window, cx);
                            });
                        })
                        .when(selected, |d| d.child(gpui::div().absolute().inset_0().bg(Hsla { a: 0.25, ..accent })))
                        .child(buttons),
                )
                .into_any_element(),
        )
    }

    fn chip_el(&self, chip: &Chip, text: &str, piece: Range<usize>, size: Size<Pixels>, window: &mut Window, cx: &gpui::App) -> AnyElement {
        let palette = self.palette.borrow();
        // The box's own text size is the chip's em.
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        let em = |k: f32| px(f32::from(font_size) * k);
        let whole = piece.start == 0 && piece.end >= text.len();
        if whole {
            let pad = self.laid.borrow().get(text).or(self.pads.borrow().get(text)).copied().unwrap_or_else(|| chip.pad_guess());
            self.settle(text, size.width, pad, Self::chip_width(chip, font_size, window), font_size, window);
        }
        let look = self.app.upgrade().map(|app| app.read(cx).look());
        let (leading, label): (Option<AnyElement>, AnyElement) = match chip {
            Chip::Image(n) => {
                let leading = (piece.start == 0).then(|| super::super::icons::icon("image", f32::from(em(1.17)), palette.text).into_any_element());
                let label = if whole { format!("image {n}") } else { text[piece].trim_matches(['[', ']']).to_string() };
                (leading, label.into_any_element())
            }
            Chip::Mention(m) => {
                let id = m.mri.strip_prefix("8:orgid:").unwrap_or(&m.mri);
                let leading = (piece.start == 0).then(|| match &look {
                    Some(look) => look.avatar_el(&look.shown_name(&m.name), id, Some(id), f32::from(em(1.17))),
                    None => super::super::icons::icon("users", f32::from(em(1.17)), palette.text).into_any_element(),
                });
                let shown = if whole { m.name.as_str() } else { text[piece].trim_start_matches('@') };
                let label = match &look {
                    Some(look) => look.name_el(shown),
                    None => shown.to_string().into_any_element(),
                };
                (leading, label)
            }
        };
        gpui::div()
            .w(size.width)
            .h(size.height)
            .flex()
            .items_center()
            .px(CHIP_SIDE_GAP)
            .child(
                gpui::div()
                    .w_full()
                    .h(em(1.41).min(size.height - CHIP_ROW_GAP))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(em(0.33))
                    .px(em(0.5))
                    .rounded(em(0.5))
                    .border_1()
                    .border_color(Hsla { a: 0.45, ..palette.link })
                    .bg(Hsla { a: 0.11, ..palette.link })
                    .text_color(palette.text)
                    .text_size(em(0.86))
                    .font_weight(FontWeight::MEDIUM)
                    .line_height(em(1.))
                    .children(leading)
                    .child(gpui::div().truncate().child(label)),
            )
            .into_any_element()
    }

    /// The misspelled words of `text`: prose only, so nothing in code, a
    /// link, a chip or a picture's token. None while the pref is off or
    /// the dictionary is still being read.
    pub fn misspelled(&self, text: &str) -> Vec<Range<usize>> {
        let Some(speller) = crate::spell::speller().filter(|_| self.spellcheck.get()) else { return Vec::new() };
        let generation = speller.generation();
        let mut cache = self.misspelled.borrow_mut();
        if cache.0 != text || cache.1 != generation {
            let mut skip: Vec<Range<usize>> = self
                .spans_of(text)
                .into_iter()
                .filter(|(_, marks)| marks.has(MarkupStyle::CODE) || marks.has(MarkupStyle::LINK))
                .map(|(range, _)| range)
                .collect();
            skip.extend(self.marks(text).into_iter().map(|(range, _)| range));
            *cache = (text.to_string(), generation, speller.misspelled(text, &skip));
        }
        cache.2.clone()
    }

    /// The misspelled word of `text` the caret at `offset` is in or
    /// beside.
    pub fn misspelled_at(&self, text: &str, offset: usize) -> Option<Range<usize>> {
        self.misspelled(text).into_iter().find(|word| word.start <= offset && offset <= word.end)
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
        // A picture's token and a picked person's `@name` are drawn over
        // (the picture, a chip), their own text invisible.
        for (token, _) in self.marks(&text) {
            let clipped = token.start.max(range.start)..token.end.min(range.end);
            if clipped.start < clipped.end {
                carve(&mut out, clipped, |style| HighlightStyle { color: Some(gpui::transparent_black()), ..style });
            }
        }
        // A misspelled word is underlined with a wave, but the one being
        // typed.
        let typing_at = self.typing.borrow().1;
        let wave = UnderlineStyle { thickness: px(1.), color: Some(palette.misspelled), wavy: true };
        for word in self.misspelled(&text) {
            let clipped = word.start.max(range.start)..word.end.min(range.end);
            let being_typed = typing_at.is_some_and(|at| word.start <= at && at <= word.end);
            if clipped.start < clipped.end && !being_typed {
                carve(&mut out, clipped, |style| HighlightStyle { underline: Some(wave), ..style });
            }
        }
        out
    }

    fn inlays(&self, text: &Rope, selection: &Range<usize>) -> Vec<Inlay> {
        let text = text.to_string();
        {
            // (Asked with the selection at every paint, before the styles:
            // where the caret was when the text last changed is the word
            // being typed.)
            let mut typing = self.typing.borrow_mut();
            if typing.0 != text {
                *typing = (text.clone(), Some(selection.end));
            } else if typing.1 != Some(selection.end) || selection.start != selection.end {
                typing.1 = None;
            }
        }
        let marks = self.marks(&text);
        // (Asked with the selection at every paint: the pictures in it
        // are remembered for their overlays to draw selected.)
        let held = selection.start.min(selection.end)..selection.start.max(selection.end);
        *self.selected.borrow_mut() = marks
            .iter()
            .filter_map(|(range, mark)| match mark {
                Mark::Picture(n, _) if held.start <= range.start && range.end <= held.end => Some(*n),
                _ => None,
            })
            .collect();
        let mut laid = self.laid.borrow_mut();
        laid.clear();
        marks
            .into_iter()
            .map(|(range, mark)| {
                let pad = self.pad_count(&mark, &text[range.clone()]);
                laid.insert(text[range.clone()].to_string(), pad);
                Inlay { at: range.end, text: SharedString::from("\u{a0}".repeat(pad)), style: HighlightStyle::default() }
            })
            .collect()
    }

    fn line_heights(&self, text: &Rope) -> Vec<(usize, Pixels)> {
        let text = text.to_string();
        let mut out: Vec<(usize, Pixels)> = Vec::new();
        for (range, mark) in self.marks(&text) {
            let Mark::Picture(_, picture) = mark else { continue };
            let row = text[..range.start].matches('\n').count();
            let height = px(picture.shown_size().1 + 2. * PICTURE_GAP);
            match out.last_mut() {
                Some((last, tallest)) if *last == row => *tallest = (*tallest).max(height),
                _ => out.push((row, height)),
            }
        }
        out
    }

    /// A picked person's chip and a picture are each one thing: the caret
    /// steps over them, and a selection holds all of one or none of it.
    /// So is an emoji with the mark that says which emoticon it is: the
    /// mark is never left behind its glyph, or parted from it.
    fn atoms(&self, text: &Rope) -> Vec<Range<usize>> {
        let text = text.to_string();
        let mut out: Vec<Range<usize>> = self.marks(&text).into_iter().map(|(range, _)| range).collect();
        if text.chars().any(super::html::is_emoticon_mark) {
            out.extend(self.emoji.borrow().find(&text, 0..text.len()).into_iter().map(|(range, _)| range).filter(|range| text[range.clone()].ends_with(super::html::is_emoticon_mark)));
            out.sort_by_key(|range| range.start);
        }
        out
    }

    fn overlays(&self, text: &Rope, range: &Range<usize>) -> Vec<Range<usize>> {
        let text = text.to_string();
        let range = range.start.min(text.len())..range.end.min(text.len());
        let mut out: Vec<Range<usize>> = self.emoji.borrow().find(&text, range.clone()).into_iter().map(|(r, _)| r).collect();
        out.extend(self.marks(&text).into_iter().map(|(r, _)| r).filter(|r| r.start < range.end && r.end > range.start));
        out.sort_by_key(|r| r.start);
        out
    }

    fn overlay(&self, text: &str, piece: Range<usize>, size: Size<Pixels>, window: &mut Window, cx: &mut gpui::App) -> Option<AnyElement> {
        match self.mark_of(text) {
            Some(Mark::Chip(chip)) => return Some(self.chip_el(&chip, text, piece, size, window, cx)),
            Some(Mark::Picture(n, picture)) => return self.picture_el(n, &picture, text, piece, size, window),
            None => {}
        }
        let art = self.emoji.borrow();
        let (_, key) = art.emoji_at(text, 0)?;
        // Teams' picture in the glyph's box: square, as tall as the box
        // allows, centred.
        let side = size.width.min(size.height);
        let picture: AnyElement = match art.anims.get(&key) {
            Some(anim) => gpui::img(anim.clone()).id(SharedString::from(format!("composer-emoji-{key}"))).size(side).into_any_element(),
            // The emoticon's own picture: `like` in a message is the face
            // giving a thumbs up, not the thumb a reaction is drawn as.
            None => gpui::img(gpui::SharedUri::from(super::html::emoticon_asset_url(&key, "40_f"))).size(side).into_any_element(),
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
    pub fn new(emoji: Rc<RefCell<EmojiArt>>, app: WeakEntity<AppRoot>, pane: Pane, cx: &gpui::App) -> Self {
        let styler = Rc::new(ComposerStyler {
            palette: RefCell::new(StylerPalette::from_theme(cx)),
            emoji,
            mentions: Rc::new(RefCell::new(Vec::new())),
            pictures: Rc::new(RefCell::new(Vec::new())),
            selected: RefCell::new(Vec::new()),
            app,
            pane,
            pads: RefCell::new(HashMap::new()),
            laid: RefCell::new(HashMap::new()),
            spans: RefCell::new((String::new(), Vec::new())),
            spellcheck: Cell::new(true),
            misspelled: RefCell::new((String::new(), 0, Vec::new())),
            typing: RefCell::new((String::new(), None)),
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
        chat.rich.styler.spellcheck.set(self.prefs.spellcheck);
        let styler: Option<Rc<dyn TextStyler>> = self.composer_rich_enabled().then(|| chat.rich.styler.clone() as Rc<dyn TextStyler>);
        chat.input.update(cx, |state, cx| state.set_text_styler(styler, cx));
    }

    /// The theme changed: every box draws with its colours.
    pub(super) fn refresh_composer_stylers(&self, cx: &mut Context<Self>) {
        let palette = StylerPalette::from_theme(cx);
        for pane in Pane::ALL {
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

    /// A URL pasted over a selection makes the selection a link to it,
    /// as the official client's box does: `[selection](url)` goes in for
    /// the selection, the caret after it. Returns whether the paste was
    /// taken that way.
    pub(in crate::ui) fn link_composer_selection(&mut self, pasted: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (selection, text) = {
            let state = chat!(self).input.read(cx);
            (state.selected_range(), state.value().to_string())
        };
        let (start, end) = (selection.start.min(selection.end), selection.start.max(selection.end));
        let Some(link) = link_over_selection(text.get(start..end).unwrap_or(""), pasted) else { return false };
        chat!(self).input.update(cx, |state, cx| {
            state.set_selected_range(start..end, cx);
            state.replace(link.clone(), window, cx);
            state.set_selected_range(start + link.len()..start + link.len(), cx);
        });
        cx.notify();
        true
    }

    pub(in crate::ui) fn toggle_composer_rich_text_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.composer_rich_text = !self.prefs.composer_rich_text;
        self.prefs.save();
        self.refresh_composer_stylers(cx);
        cx.notify();
    }
}

/// The markdown link `pasted` makes of `selection`, when `pasted` is one
/// URL and `selection` is text that can be a label: on one line, with no
/// brackets of its own (the link's parser takes none in a label).
fn link_over_selection(selection: &str, pasted: &str) -> Option<String> {
    let url = pasted.trim();
    let is_url = (url.starts_with("http://") || url.starts_with("https://"))
        && url.len() > "https://".len()
        && !url.contains(char::is_whitespace)
        && !url.contains(')');
    let label = selection.trim();
    let is_label = !label.is_empty() && !label.contains(['\n', '[', ']']);
    (is_url && is_label).then(|| format!("[{label}]({url})"))
}

#[cfg(test)]
mod link_paste_tests {
    use super::link_over_selection;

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
    fn a_glyph_two_emoticons_share_is_the_first_the_catalog_lists() {
        use super::EmojiArt;
        let mut art = EmojiArt::default();
        let catalog = vec![("sweatgrinning".to_string(), "😅".to_string()), ("whew".to_string(), "😅".to_string()), ("grinningface".to_string(), "😁".to_string())];
        art.set_catalog(&catalog);
        assert_eq!(art.find("ok 😅 😁", 0..12).into_iter().map(|(_, k)| k).collect::<Vec<_>>(), vec!["sweatgrinning", "grinningface"]);
        // The other order picks the other emoticon: the catalog decides.
        let mut art = EmojiArt::default();
        art.set_catalog(&[("whew".to_string(), "😅".to_string()), ("sweatgrinning".to_string(), "😅".to_string())]);
        assert_eq!(art.find("😅", 0..4)[0].1, "whew");
    }

    #[test]
    fn a_marked_glyph_is_the_emoticon_its_mark_says() {
        use super::EmojiArt;
        let mut art = EmojiArt::default();
        art.set_catalog(&[("fingerscrossed".to_string(), "🤞".to_string()), ("crossedfingers".to_string(), "🤞".to_string()), ("heart".to_string(), "❤️".to_string())]);
        // Each glyph for itself: one text holds both emoticons of a glyph,
        // and the mark is part of the marked one's range.
        let text = format!("{}🤞 ❤️ ❤", super::html::marked_glyph("🤞", 1));
        let found = art.find(&text, 0..text.len());
        assert_eq!(found.iter().map(|(_, k)| k.as_str()).collect::<Vec<_>>(), vec!["crossedfingers", "fingerscrossed", "heart", "heart"]);
        assert_eq!(found[0].0, 0..8);
        // A mark past the glyph's emoticons means the first.
        assert_eq!(art.find(&super::html::marked_glyph("🤞", 5), 0..8)[0], (0..8, "fingerscrossed".to_string()));
    }

    #[test]
    fn a_misspelled_word_is_underlined_once_it_is_left() {
        use super::*;
        crate::spell::start();
        let began = std::time::Instant::now();
        while crate::spell::speller().is_none() {
            assert!(began.elapsed() < std::time::Duration::from_secs(30), "the dictionary was not read");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let plain = Hsla::default();
        let styler = ComposerStyler {
            palette: RefCell::new(StylerPalette { code_text: plain, code_bg: plain, link: plain, text: plain, accent: plain, border: plain, misspelled: gpui::red(), mono: "mono".into() }),
            emoji: Rc::new(RefCell::new(EmojiArt::default())),
            mentions: Rc::new(RefCell::new(vec![Mention::person("Julian Ashford", "8:orgid:ko")])),
            pictures: Rc::new(RefCell::new(Vec::new())),
            selected: RefCell::new(Vec::new()),
            app: WeakEntity::new_invalid(),
            pane: Pane::Main,
            pads: RefCell::new(HashMap::new()),
            laid: RefCell::new(HashMap::new()),
            spans: RefCell::new((String::new(), Vec::new())),
            spellcheck: Cell::new(true),
            misspelled: RefCell::new((String::new(), 0, Vec::new())),
            typing: RefCell::new((String::new(), None)),
        };
        let text = "I recieve teh `cod` https://exmple.com @Julian Ashford wrold";
        let rope = Rope::from(text);
        // What a paint asks, in its order, and the words it underlines
        // with a wave.
        let waved = |caret: usize| -> Vec<&str> {
            styler.inlays(&rope, &(caret..caret));
            styler.styles(&rope, &(0..text.len())).into_iter().filter(|run| run.style.underline.is_some_and(|u| u.wavy)).map(|run| &text[run.range]).collect()
        };
        // Just typed, the caret after it: the last word is still being
        // typed. Code, a link and a picked person are not prose.
        assert_eq!(waved(text.len()), ["recieve", "teh"]);
        // The caret goes elsewhere: the word was left.
        assert_eq!(waved(3), ["recieve", "teh", "wrold"]);
        // And comes back, with nothing typed: still marked.
        assert_eq!(waved(text.len()), ["recieve", "teh", "wrold"]);
        // A right-click on a word finds it by the caret in or beside it.
        assert_eq!(styler.misspelled_at(text, 4).map(|r| &text[r]), Some("recieve"));
        assert_eq!(styler.misspelled_at(text, 0), None);
        // Switched off, nothing is marked.
        styler.spellcheck.set(false);
        assert_eq!(waved(3), Vec::<&str>::new());
    }
}
