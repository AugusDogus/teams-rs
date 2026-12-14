//! The box's emoji drawn as Teams' pictures, as the GPUI app's composer
//! draws them (`src/ui/app/rich_composer.rs`: `EmojiArt`, its styler's
//! `styles`, `overlays` and `overlay`, over the vendored text-styler inlays
//! patch): with formatting shown, each emoji of the catalog (with or without
//! its variation selector, the key picked for it in the emoji grid first)
//! keeps its character, laid out and edited as text, drawn clear, and over
//! it its picture, animated once its strip is had (still until then): a
//! square as wide as the character's advance and at most the line's height,
//! centred in the character's box of the line. An emoji whose art hasn't
//! come is a clear gap until it does, as the GPUI app's picture draws
//! nothing while it loads (an `img` with no loading or fallback element).
//!
//! rune draws nothing over a field's text but the field's own selection,
//! glyphs and caret, in one node (`runtime/paint/content.rs`), and takes no
//! inline picture into one (`El::inline_icon` returns a field untouched,
//! `el/pills.rs`; a `Mark::Pill`'s chip is an icon and moves the text,
//! `text/pill_chips.rs`). So the pictures are a layer of their own beside
//! the field in its viewport's content, where it scrolls and wraps with
//! the text; each picture is placed at its character's box, which a keyed,
//! clear `TextHighlight` gives the view to read (`Cx::layout` of a
//! highlight: the commit that moves it lays the view out again, so a
//! picture lands in the frame its character does). The layer paints after
//! the field, over its selection as the GPUI app's overlays do, so the
//! caret, which the GPUI app paints over them, is drawn again over a
//! picture it stands before.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use rune::{Color, El, ScrollSpec, TextHighlight, TextStyle, col, el};

use super::chips::BoxChip;
use crate::media::Pic;
use crate::state::{Pane, Teams};

thread_local! {
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

/// The window's scale, as the view being built has it (`Cx::env`): the
/// field's caret is snapped to its pixels, and so is its copy here.
pub fn note_scale(scale: f32) {
    if scale.is_finite() && scale > 0.0 {
        SCALE.with(|s| s.set(scale));
    }
}

/// The scale last noted.
pub(super) fn scale() -> f32 {
    SCALE.with(Cell::get)
}

/// One emoji the box draws as its picture: its bytes in the text the field
/// lays out (any IME composition spliced in) and the key its art is filed
/// under.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxEmoji {
    pub range: Range<usize>,
    pub key: String,
}

impl BoxEmoji {
    /// Its still, until its animation is had: the CDN's frame the GPUI app
    /// draws for it, a reaction's (`emoticon_art_url`: "like" is drawn
    /// with "yes"'s).
    pub fn still(&self) -> Pic {
        Pic::Emoji(teams_model::emoji::reaction_art_key(&self.key))
    }

    /// Its animation: its own strip.
    pub fn animation(&self) -> Pic {
        Pic::Emoji(self.key.clone())
    }
}

/// The key of the layer `pane`'s pictures are placed in, whose place the
/// view reads.
fn layer_key(pane: Pane) -> String {
    format!("{}-composer-art", pane.key())
}

/// The key of the clear highlight over `pane`'s `n`th emoji.
fn glyph_key(pane: Pane, n: usize) -> String {
    format!("{}-composer-emoji-{n}", pane.key())
}

/// `field` (`pane`'s box) in its viewport, as `rune::auto_grow` makes one:
/// `lines.0` lines tall at least, growing with its text to `lines.1`, then
/// scrolling with the caret kept in view; each of its emoji drawn clear,
/// its picture over it once its art is had, and its chips over their
/// clear pills (`chips.rs`). `style` is the field's
/// text, `caret` its caret's colour.
pub(super) fn grow(s: &Teams, pane: Pane, field: El, style: TextStyle, caret: Color, lines: (usize, usize), chips: &[BoxChip], exact: bool) -> El {
    let line = style.line_px();
    let found = s.box_emoji_cached(pane);
    let mut field = super::chips::keyed(pane, chips, field);
    for (n, e) in found.iter().enumerate() {
        field = field.text_highlight(TextHighlight::new(e.range.clone(), Color::TRANSPARENT).color(Color::TRANSPARENT).pad(0.0).key(glyph_key(pane, n)));
    }
    let layer = layer_key(pane);
    let origin = rune::memo::layout(&layer);
    let mut over = match origin {
        Some(o) if !chips.is_empty() => super::chips::layer(s, pane, chips, exact, o, style, line),
        _ => Vec::new(),
    };
    if let Some(o) = origin
        && !found.is_empty()
    {
        let caret_at = caret_index(s, pane);
        let media = &s.m.read().media;
        for (n, e) in found.iter().enumerate() {
            // No art yet: the clear character's slot stays empty.
            let Some(pixels) = media.animation(&e.animation()).or_else(|| media.picture(&e.still()).map(|p| p.pixels().clone())) else { continue };
            let Some(r) = rune::memo::layout(&glyph_key(pane, n)) else { continue };
            // The character's box: its advance across, its line down.
            let row = ((r[1] + r[3] / 2.0 - o[1]) / line).floor().max(0.0);
            let (x, top) = (r[0] - o[0], row * line);
            let side = r[2].min(line);
            over.push(el().key(format!("emoji-{n}")).pin(Some(x + (r[2] - side) / 2.0), Some(top + (line - side) / 2.0), None, None).size(side, side).pixels(&pixels).inert());
            if caret_at == Some(e.range.start) {
                // rune's caret, as `input_caret` draws it: snapped to the
                // pixel, 1.5 pt wide rounded to whole pixels, the middle 80%
                // of the line.
                let k = SCALE.with(Cell::get);
                let (cx, w) = ((r[0] * k).round() / k - o[0], (1.5 * k).round().max(1.0) / k);
                let (caret_top, caret_height) = (r[1] - o[1], r[3]);
                over.push(el().key("emoji-caret").pin(Some(cx), Some(caret_top + caret_height * 0.1), None, None).size(w, caret_height * 0.8).fill(caret).inert());
            }
        }
    }
    let (min, max) = (lines.0.max(1), lines.1.max(lines.0.max(1)));
    let content = col().key(layer).w_full().instant_changes().child(field.animate_edit_layout()).children(over);
    col().key("scroll").w_full().shrink().min_h(min as f32 * line).max_h(max as f32 * line).scroll(ScrollSpec { stick_bottom: false }).child(content)
}

/// Where `pane`'s field draws its caret, in the text it lays out, while
/// rune draws one there (`runtime/paint/build.rs`: a focused field it lets
/// take focus, `runtime/input/focus.rs` `can_focus`): it has the keyboard,
/// takes typing (not while a send goes) and no modal is open over it. A
/// layer that isn't one (a person's card, the emoji grid) leaves rune's
/// caret drawn, so its copy too.
fn caret_index(s: &Teams, pane: Pane) -> Option<usize> {
    let c = s.composer(pane);
    let e = &c.edit;
    if !e.focused || c.sending.is_some() || s.modal_open() {
        return None;
    }
    let (start, _) = e.range();
    Some(match e.preedit() {
        Some((p, Some((_, at)))) => start + at.min(p.len()),
        Some((p, None)) => start + p.len(),
        None => e.focus.min(e.text.len()),
    })
}

impl Teams {
    /// Cached catalog emoji for `pane`'s box, shared across `want_box_art`,
    /// `show_box_animations`, and `view`.
    pub(super) fn box_emoji_cached(&self, pane: Pane) -> Rc<[BoxEmoji]> {
        if !self.composer_rich() {
            return Rc::from(Vec::new());
        }
        let c = self.composer(pane);
        let shown = super::cache::display_text(&c.edit);
        let model = self.m.read();
        c.cache.emoji(&shown, &model.emoji.glyphs)
    }

    /// The emoji `pane`'s box draws as pictures, with formatting shown;
    /// none in a plain box, as the GPUI app's has no styler then.
    pub fn box_emoji(&self, pane: Pane) -> Vec<BoxEmoji> {
        self.box_emoji_cached(pane).to_vec()
    }

    /// The stills and animations `pane`'s box draws, each once: its
    /// emoji's, and its chips' faces.
    fn box_pictures(&self, pane: Pane) -> (Vec<Pic>, Vec<Pic>) {
        let (mut stills, mut animations): (Vec<Pic>, Vec<Pic>) = (Vec::new(), Vec::new());
        for face in super::chips::faces(&self.box_chips_cached(pane)) {
            if !stills.contains(&face) {
                stills.push(face);
            }
        }
        for e in self.box_emoji_cached(pane).iter() {
            for (pic, list) in [(e.still(), &mut stills), (e.animation(), &mut animations)] {
                if !list.contains(&pic) {
                    list.push(pic);
                }
            }
        }
        (stills, animations)
    }

    fn box_animations(&self, pane: Pane) -> Vec<Pic> {
        let mut animations = Vec::new();
        for e in self.box_emoji_cached(pane).iter() {
            let pic = e.animation();
            if !animations.contains(&pic) {
                animations.push(pic);
            }
        }
        animations
    }

    /// The box's text changed: its emoji's art is wanted (the still from
    /// the GPUI app's cache or the CDN, and the animated strip, as the GPUI
    /// app's `on_composer_text_changed` fetches it), and plays while the
    /// pane is drawn.
    pub(crate) fn want_box_art(&mut self, pane: Pane) {
        let (stills, animations) = self.box_pictures(pane);
        if stills.is_empty() && animations.is_empty() && self.m.read().media.region_empty(crate::media::Region::Composer(pane)) {
            return;
        }
        for pic in &stills {
            self.want_picture(pic);
        }
        for pic in &animations {
            self.want_strip(pic);
        }
        self.m.write().media.show(crate::media::Region::Composer(pane), stills);
        let playing = if animations.is_empty() || !self.transcript_drawn(pane) { Vec::new() } else { animations };
        self.set_box_animations(pane, playing);
    }

    /// The animations `pane`'s box plays: its emoji's while the pane is
    /// drawn, none while it isn't.
    pub(crate) fn show_box_animations(&mut self, pane: Pane) {
        let playing = if self.transcript_drawn(pane) { self.box_animations(pane) } else { Vec::new() };
        self.set_box_animations(pane, playing);
    }

    fn set_box_animations(&mut self, pane: Pane, playing: Vec<Pic>) {
        self.m.write().media.show_animations(crate::media::Region::Composer(pane), playing);
    }
}


#[cfg(test)]
mod tests {
    use crate::{host::Win, media::{Pic, Region}, state::Pane};

    #[test]
    fn empty_composer_clears_shared_art_once() {
        let mut s = crate::testing::fixtures();
        let pane = Pane::Meeting;
        let region = Region::Composer(pane);
        let pic = Pic::Avatar("fx-mira".to_owned());
        s.m.write().media.show(region, vec![pic.clone()]);
        s.m.write().media.show_animations(region, vec![pic]);
        assert!(!s.m.read().media.region_empty(region));
        s.want_box_art(pane);
        assert!(s.m.read().media.region_empty(region));
        let writes = s.m.writes_by(Win::Main);
        s.want_box_art(pane);
        assert_eq!(s.m.writes_by(Win::Main), writes);
    }
}
