//! Emoji pictures in a run of text, as the GPUI app's inline flow draws
//! them (`<img>` in a paragraph): each a square of the size the markup
//! gives (20 pt, or 40 in a message of emoji alone) in the line, centred
//! on it, the still frame the store has (the GPUI app's inline pictures
//! are the CDN's still frame too). rune's `El::inline_icon` draws the
//! picture before the emoji's character, which stays in the text, unseen
//! and of no width, so a selection over the picture tints its room and
//! copies the character (a custom emoji's `:name:`), as the GPUI app
//! copies a picture's alt. Until its art has come, or when it couldn't be
//! had, an emoji is its character in the emoji font.

use std::ops::Range;

use rune::{Color, El, InlineIcon, Pixels, Span, TextStyle};
use teams_core::api::models::Emoticon;

use super::parse::{EmojiArt, Mark};
use crate::media::{Media, Pic};

/// Where emoji pictures come from: the media store, and the tenant's
/// custom emoji (by name, for their keys).
#[derive(Clone, Copy)]
pub struct Art<'a> {
    pub media: &'a Media,
    pub custom: &'a [Emoticon],
}

impl Art<'_> {
    /// `art`'s still picture, once it has come.
    pub fn pixels(&self, art: &EmojiArt) -> Option<Pixels> {
        let pic = pic_of(art, self.custom)?;
        self.media.picture(&pic).map(|p| p.pixels().clone())
    }
}

/// The picture `art` is drawn from, when there is one to ask for: an
/// emoticon's still frame; a custom emoji's art by the key its name has in
/// the tenant's `custom` emoji, else (one deleted since, or the list not
/// read yet) the file the GPUI app's cache keeps it in, as the GPUI app
/// draws it from there.
pub fn pic_of(art: &EmojiArt, custom: &[Emoticon]) -> Option<Pic> {
    match art {
        EmojiArt::Emoticon(key) => Some(Pic::Emoji(key.clone())),
        EmojiArt::Custom { name, file } => match custom.iter().find(|e| e.id.split(';').next() == Some(name.as_str())) {
            Some(e) => Some(Pic::CustomEmoji(e.id.clone())),
            // Only a reaction's art there (`process_message_html` names
            // no other file).
            None => file.rsplit('/').next().filter(|f| f.starts_with("reaction-")).map(|_| Pic::Local(file.clone())),
        },
    }
}

/// The emoji's character drawn at no width, so the picture takes its
/// place: a size above zero, which every layout takes.
const NO_WIDTH: f32 = 0.01;
/// Kept after an emoji's character in the text's own size, unseen and not
/// copied: the word after an inline icon is what the icon is centred on,
/// and the emoji's character alone, at no width, has no height.
const CENTRE: char = '\u{2060}';
/// Before an emoji with no whitespace since the last one drawn (touching
/// it, or a word or an emoji without its art between), at no width and not
/// copied: an inline icon keeps to the word after it, up to the next
/// whitespace, and rune draws nothing for a second icon in that word.
const APART: char = '\u{200A}';

/// A run's text as drawn with its emoji pictures: the text (its helpers
/// added), where each byte boundary of the run's own text went, the spans
/// that hide the characters, the pictures and the bytes not to copy.
pub struct Drawn {
    pub text: String,
    /// For each byte boundary of the run's text, where a range starting
    /// there starts and where one ending there ends; empty when nothing
    /// moved.
    starts: Vec<usize>,
    ends: Vec<usize>,
    pub spans: Vec<Span>,
    /// Each picture: the byte it is drawn before, its pixels, its side.
    icons: Vec<(usize, Pixels, f32)>,
    uncopied: Vec<Range<usize>>,
}

impl Drawn {
    /// `range` of the run's text, where it is drawn.
    pub fn range(&self, range: Range<usize>) -> Range<usize> {
        if self.starts.is_empty() {
            return range;
        }
        let at = |v: &[usize], i: usize| v.get(i).copied().unwrap_or(self.text.len());
        at(&self.starts, range.start)..at(&self.ends, range.end)
    }

    /// `e`, the drawn text's element, with its pictures and the bytes it
    /// doesn't copy.
    pub fn apply(&self, mut e: El) -> El {
        for (at, pixels, size) in &self.icons {
            e = e.inline_icon(*at, InlineIcon::image(pixels.clone()).size(*size).gap(0.0));
        }
        for r in &self.uncopied {
            e = e.uncopied(r.clone());
        }
        e
    }
}

/// `text` with the pictures of `emoji` (ranges of it, in order, apart)
/// whose art `pixels` has: each character at no width and unseen, the
/// picture before it, [`CENTRE`] after it, and [`APART`] before it when
/// no whitespace parts it from the picture before.
pub fn draw(text: &str, emoji: &[(Range<usize>, &EmojiArt, f32)], pixels: impl Fn(&EmojiArt) -> Option<Pixels>) -> Drawn {
    /// `text[from..to]` drawn as it is: where each boundary after `from`
    /// went (`from`'s own is set).
    fn plain(text: &str, out: &mut String, starts: &mut [usize], ends: &mut [usize], from: usize, to: usize) {
        let base = out.len();
        out.push_str(&text[from..to]);
        for i in from + 1..=to {
            starts[i] = base + (i - from);
            ends[i] = starts[i];
        }
    }
    let shown: Vec<(Range<usize>, Pixels, f32)> = emoji
        .iter()
        .filter(|(r, _, _)| r.start < r.end && r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
        .filter_map(|(r, art, size)| Some((r.clone(), pixels(art)?, *size)))
        .collect();
    if shown.is_empty() {
        return Drawn { text: text.to_owned(), starts: Vec::new(), ends: Vec::new(), spans: Vec::new(), icons: Vec::new(), uncopied: Vec::new() };
    }
    let mut out = String::with_capacity(text.len() + shown.len() * 6);
    let (mut starts, mut ends) = (vec![0; text.len() + 1], vec![0; text.len() + 1]);
    let (mut spans, mut icons, mut uncopied) = (Vec::new(), Vec::new(), Vec::<Range<usize>>::new());
    let mut at = 0;
    for (r, pixels, size) in &shown {
        if r.start < at {
            continue;
        }
        plain(text, &mut out, &mut starts, &mut ends, at, r.start);
        // `at` is the last picture's end once there is one.
        if !icons.is_empty() && !text[at..r.start].contains(char::is_whitespace) {
            let apart = out.len();
            out.push(APART);
            spans.push(Span::new(apart, out.len()).size(NO_WIDTH).color(Color::TRANSPARENT));
            match uncopied.last_mut() {
                Some(last) if last.end == apart => last.end = out.len(),
                _ => uncopied.push(apart..out.len()),
            }
            // A range starting with the emoji starts after the space; one
            // ending before the emoji ends before the space.
            starts[r.start] = out.len();
        }
        let icon_at = out.len();
        plain(text, &mut out, &mut starts, &mut ends, r.start, r.end);
        spans.push(Span::new(icon_at, out.len()).size(NO_WIDTH).color(Color::TRANSPARENT));
        let helpers = out.len();
        out.push(CENTRE);
        spans.push(Span::new(helpers, out.len()).color(Color::TRANSPARENT));
        uncopied.push(helpers..out.len());
        // A range ending with the emoji ends before its helper; one
        // starting after it, after it.
        starts[r.end] = out.len();
        icons.push((icon_at, pixels.clone(), *size));
        at = r.end;
    }
    plain(text, &mut out, &mut starts, &mut ends, at, text.len());
    Drawn { text: out, starts, ends, spans, icons, uncopied }
}

/// What a message of emoji alone draws its characters at until their art
/// comes: the lone emoji's size, so the art takes their place.
const ALONE: f32 = 32.0;

/// The style `text` is drawn in with its `emoji`: `base`, its lines as
/// tall as its tallest picture (the GPUI app's flow grows a line to its
/// pictures); and for emoji alone (pictures taller than a line, nothing
/// but space between) the large emoji's size, with the size its spaces
/// keep.
pub fn style(text: &str, emoji: &[(Range<usize>, &EmojiArt, f32)], base: TextStyle) -> (TextStyle, Option<f32>) {
    let Some(tallest) = emoji.iter().map(|e| e.2).reduce(f32::max) else { return (base, None) };
    let line = base.line_px();
    if tallest <= line {
        return (base, None);
    }
    let mut at = 0;
    let mut alone = true;
    for (r, _, size) in emoji {
        alone &= *size > line && text.get(at..r.start).is_some_and(|gap| gap.chars().all(char::is_whitespace));
        at = r.end.max(at);
    }
    alone &= text.get(at..).is_some_and(|tail| tail.chars().all(char::is_whitespace));
    if alone {
        (TextStyle { size: ALONE, ..base }.lh(tallest), Some(base.size))
    } else {
        (base.lh(tallest), None)
    }
}

/// The emoji marks of `marks` within `window`, made ranges of the window.
pub fn in_window<'a>(marks: &'a [(Range<usize>, Mark)], window: &Range<usize>) -> Vec<(Range<usize>, &'a EmojiArt, f32)> {
    let mut out: Vec<(Range<usize>, &'a EmojiArt, f32)> = marks
        .iter()
        .filter_map(|(r, m)| match m {
            Mark::Emoji(art, size) if r.start >= window.start && r.end <= window.end => Some((r.start - window.start..r.end - window.start, art, *size)),
            _ => None,
        })
        .collect();
    out.sort_by_key(|(r, _, _)| r.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smile() -> EmojiArt {
        EmojiArt::Emoticon("smile".into())
    }

    /// Pixels for every emoji but `missing`.
    fn art_but(missing: &'static str) -> impl Fn(&EmojiArt) -> Option<Pixels> {
        move |a| match a {
            EmojiArt::Emoticon(k) if k == missing => None,
            _ => Some(Pixels::new()),
        }
    }

    #[test]
    fn a_picture_goes_before_its_character_which_is_kept_and_copied() {
        let (art, text) = (smile(), "hi 🙂 ok");
        let d = draw(text, &[(3..7, &art, 20.0)], art_but(""));
        assert_eq!(d.text, "hi 🙂\u{2060} ok");
        assert_eq!(d.icons.iter().map(|(at, _, size)| (*at, *size)).collect::<Vec<_>>(), [(3, 20.0)]);
        // The character at no width and unseen; the helper unseen and not
        // copied, so a copy gives the text as it came.
        assert!(d.spans.iter().any(|s| (s.start, s.end) == (3, 7) && s.size == Some(NO_WIDTH) && s.color == Some(Color::TRANSPARENT)));
        assert_eq!(d.uncopied, [7..10]);
        // Ranges move past the helper: "ok" starts after it; one ending
        // with the emoji ends before it.
        assert_eq!(d.range(8..10), 11..13);
        assert_eq!(d.range(0..7), 0..7);
        assert_eq!(d.range(3..10), 3..13);
    }

    #[test]
    fn emoji_in_a_row_are_kept_apart_each_its_own_picture() {
        let art = smile();
        let text = "🙂🙂";
        let d = draw(text, &[(0..4, &art, 20.0), (4..8, &art, 20.0)], art_but(""));
        assert_eq!(d.text, "🙂\u{2060}\u{200A}🙂\u{2060}");
        assert_eq!(d.icons.iter().map(|(at, ..)| *at).collect::<Vec<_>>(), [0, 10]);
        assert_eq!(d.uncopied, [4..10, 14..17]);
        assert_eq!(d.range(4..8), 10..14);
        assert_eq!(kept(&d), [0, 10]);
    }

    /// The pictures rune keeps of `d`, by where each is: `El::inline_icon`
    /// keeps a picture to the word after it (up to the next whitespace) and
    /// refuses one in an earlier one's word.
    fn kept(d: &Drawn) -> Vec<usize> {
        let mut words: Vec<Range<usize>> = Vec::new();
        for (at, ..) in &d.icons {
            let word = *at..d.text[*at..].find(char::is_whitespace).map_or(d.text.len(), |n| at + n);
            if !word.is_empty() && !words.iter().any(|w| w.start < word.end && word.start < w.end) {
                words.push(word);
            }
        }
        words.into_iter().map(|w| w.start).collect()
    }

    /// What a selection over all of `d` copies.
    fn copied(d: &Drawn) -> String {
        d.text.char_indices().filter(|(i, _)| !d.uncopied.iter().any(|r| r.contains(i))).map(|(_, c)| c).collect()
    }

    #[test]
    fn emoji_in_one_word_are_each_their_own_picture() {
        let (smile, like, sparkles) = (smile(), EmojiArt::Emoticon("like".into()), EmojiArt::Emoticon("sparkles".into()));
        // A letter between them: the first picture keeps to it, the second
        // to its own character, kept apart by no width that isn't copied.
        let d = draw("🙂a🙂", &[(0..4, &smile, 20.0), (5..9, &smile, 20.0)], art_but(""));
        assert_eq!(d.text, "🙂\u{2060}a\u{200A}🙂\u{2060}");
        assert_eq!(kept(&d), [0, 11]);
        assert!(d.spans.iter().any(|s| (s.start, s.end) == (8, 11) && s.size == Some(NO_WIDTH)), "{:?}", d.spans);
        assert_eq!(copied(&d), "🙂a🙂");
        // "a" after the first's helper; a range ending with it ends before
        // the second's.
        assert_eq!((d.range(4..5), d.range(0..5), d.range(5..9)), (7..8, 0..8, 11..15));
        // A skin tone left as its character after each.
        let d = draw("👍🏼👍🏼", &[(0..4, &like, 20.0), (8..12, &like, 20.0)], art_but(""));
        assert_eq!(kept(&d).len(), 2, "{:?}", d.text);
        assert_eq!(copied(&d), "👍🏼👍🏼");
        // In a row, the middle one without its art: its character between.
        let d = draw("🙂✨🙂", &[(0..4, &smile, 20.0), (4..7, &sparkles, 20.0), (7..11, &smile, 20.0)], art_but("sparkles"));
        assert_eq!(kept(&d).len(), 2, "{:?}", d.text);
        assert_eq!(copied(&d), "🙂✨🙂");
    }

    #[test]
    fn an_emoji_without_its_art_stays_its_character() {
        let (smile, sparkles) = (smile(), EmojiArt::Emoticon("sparkles".into()));
        let text = "a 🙂 ✨ b";
        let d = draw(text, &[(2..6, &smile, 20.0), (7..10, &sparkles, 20.0)], art_but("sparkles"));
        assert_eq!(d.text, "a 🙂\u{2060} ✨ b");
        assert_eq!(d.icons.len(), 1);
        // Nothing drawn: the text as it came, nothing moved.
        let none = draw(text, &[(7..10, &sparkles, 20.0)], art_but("sparkles"));
        assert_eq!((none.text.as_str(), none.range(7..10)), (text, 7..10));
        assert!(none.icons.is_empty() && none.spans.is_empty() && none.uncopied.is_empty());
    }

    #[test]
    fn emoji_alone_take_the_large_size_and_a_line_their_pictures_height() {
        let art = smile();
        let base = TextStyle::new(14.0, 400.0).lh(22.6);
        // Two 40 pt pictures with a space between: the large emoji's size,
        // spaces at the text's.
        let (style, spaces) = style("🙂 🙂", &[(0..4, &art, 40.0), (5..9, &art, 40.0)], base);
        assert_eq!((style.size, style.line_px(), spaces), (ALONE, 40.0, Some(14.0)));
        // A 20 pt picture in a line of text leaves it as it is.
        assert_eq!(style_of("hi 🙂", &[(3..7, &art, 20.0)], base), (14.0, 22.6, None));
        // A picture taller than the line beside words: the line grows.
        assert_eq!(style_of("hi 🙂", &[(3..7, &art, 40.0)], base), (14.0, 40.0, None));
    }

    fn style_of(text: &str, emoji: &[(Range<usize>, &EmojiArt, f32)], base: TextStyle) -> (f32, f32, Option<f32>) {
        let (s, spaces) = style(text, emoji, base);
        (s.size, s.line_px(), spaces)
    }
}
