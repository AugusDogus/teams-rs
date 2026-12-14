//! Emoji pictures in a run of text, as the GPUI app's inline flow draws
//! them (`<img>` in a paragraph): each a square of the size the markup
//! gives (20 pt, or 40 in a message of emoji alone) in the line, centred
//! on it, from the frame the markup names (the CDN's 20 px frame, or the
//! 40 px one for emoji alone); a custom emoji's art plays when it is a GIF.
//! rune's `El::inline_icon` draws the picture before the emoji's
//! character, which stays in the text, unseen and of no width, so a
//! selection over the picture tints its room and copies the character (a
//! custom emoji's `:name:`), as the GPUI app copies a picture's alt. The
//! room is there from the first frame, blank until the art comes and for
//! good when it can't be had (the GPUI app's picture has no stand-in), so
//! nothing moves when it arrives. A picture is a word of its own for line
//! breaking, as in the GPUI app's flow: a line may end before or after it,
//! whatever is beside it.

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
    /// What `art` is drawn from once it has come: its animation's frames
    /// once they are in (a custom emoji that is a GIF), else its still
    /// picture.
    pub fn pixels(&self, art: &EmojiArt) -> Option<Pixels> {
        let pic = pic_of(art, self.custom)?;
        self.media.animation(&pic).or_else(|| self.media.picture(&pic).map(|p| p.pixels().clone()))
    }
}

/// The picture `art` is drawn from, when there is one to ask for: an
/// emoticon's frame, by the address its markup names; a custom emoji's art
/// by the key its name has in the tenant's `custom` emoji, else (one
/// deleted since, or the list not read yet) the file the GPUI app's cache
/// keeps it in, as the GPUI app draws it from there.
pub fn pic_of(art: &EmojiArt, custom: &[Emoticon]) -> Option<Pic> {
    match art {
        EmojiArt::Emoticon(url) => Some(Pic::EmojiFrame(url.clone())),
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
/// Kept after an emoji's character, unseen and not copied: the word after
/// an inline icon is what the icon is centred on, and the emoji's
/// character alone, at no width, has no height. In the text's own size,
/// or after a picture taller than the text's line in the size whose line
/// is the picture's ([`lift`]), so that line alone grows to it.
const CENTRE: &str = "\u{2060}";
/// After an emoji with no whitespace after it: a hair space, which ends
/// the word an inline icon keeps to (rune draws nothing for a second icon
/// in one word), then a zero-width space, after which a line may always
/// end. Both at no width and not copied.
const AFTER: &str = "\u{200A}\u{200B}";
/// Before an emoji with no whitespace before it, at no width and not
/// copied: a line may end there.
const BEFORE: &str = "\u{200B}";

/// Whether a line may already end after `c`, or an icon's word ends there.
fn spacing(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\t')
}

/// The size [`CENTRE`] takes after a picture `side` points tall in text
/// drawn in `base`, when the picture is taller than the text's line: an
/// inline icon takes no height in its line, and rune gives a span of its
/// own size a line that size times the text's line over its size (rune
/// 07c369b `text.rs` 747), so this one's line is the picture's height.
/// The GPUI app's flow grows each line to its own pictures, no other.
fn lift(side: f32, base: TextStyle) -> Option<f32> {
    (side > base.line_px() && base.line_px() > 0.0).then(|| side * base.size / base.line_px())
}

/// A run's text as drawn with its emoji pictures: the text (its helpers
/// added), where each byte boundary of the run's own text went, the spans
/// that hide the characters, the pictures and the bytes not to copy.
pub struct Drawn {
    pub text: String,
    /// Original byte length of the run's text.
    src_len: usize,
    /// Cumulative helper bytes inserted at each source byte boundary
    /// `(src_pos, total_added)`, strictly increasing in `src_pos`; empty when
    /// nothing moved.
    shifts: Vec<(usize, usize)>,
    pub spans: Vec<Span>,
    /// Each picture: the byte it is drawn before, its pixels (none yet
    /// while its art is on its way), its side.
    icons: Vec<(usize, Option<Pixels>, f32)>,
    uncopied: Vec<Range<usize>>,
}

impl Drawn {
    /// `range` of the run's text, where it is drawn.
    pub fn range(&self, range: Range<usize>) -> Range<usize> {
        if self.shifts.is_empty() {
            return range;
        }
        self.map_start(range.start)..self.map_end(range.end)
    }

    fn map_start(&self, i: usize) -> usize {
        if i > self.src_len {
            return self.text.len();
        }
        let idx = self.shifts.partition_point(|&(pos, _)| pos <= i);
        let delta = idx.checked_sub(1).map_or(0, |j| self.shifts[j].1);
        i + delta
    }

    fn map_end(&self, i: usize) -> usize {
        if i > self.src_len {
            return self.text.len();
        }
        let idx = self.shifts.partition_point(|&(pos, _)| pos < i);
        let delta = idx.checked_sub(1).map_or(0, |j| self.shifts[j].1);
        i + delta
    }

    /// `e`, the drawn text's element, with its pictures (a blank room for
    /// one whose art hasn't come) and the bytes it doesn't copy.
    pub fn apply(&self, e: El) -> El {
        apply_parts(e, self.icons.iter().cloned(), self.uncopied.iter().cloned())
    }

    pub(crate) fn into_parts(self) -> (String, Vec<Span>, Vec<(usize, Option<Pixels>, f32)>, Vec<Range<usize>>) {
        (self.text, self.spans, self.icons, self.uncopied)
    }
}

pub(crate) fn apply_parts(
    mut e: El,
    icons: impl IntoIterator<Item = (usize, Option<Pixels>, f32)>,
    uncopied: impl IntoIterator<Item = Range<usize>>,
) -> El {
    for (at, pixels, size) in icons {
        e = e.inline_icon(at, InlineIcon::image(pixels.unwrap_or_default()).size(size).gap(0.0));
    }
    for r in uncopied {
        e = e.uncopied(r);
    }
    e
}

/// `text`, drawn in `base`, with the pictures of `emoji` (ranges of it,
/// in order, apart), each from `pixels` once its art has come: each
/// character at no width and unseen, the picture before it, [`CENTRE`]
/// after it (which grows a picture's line to it, [`lift`]), and the
/// helpers that let a line end on either side of it ([`BEFORE`],
/// [`AFTER`]).
pub fn draw(text: &str, emoji: &[(Range<usize>, &EmojiArt, f32)], base: TextStyle, pixels: impl Fn(&EmojiArt) -> Option<Pixels>) -> Drawn {
    /// `helper` pushed unseen, at no width, not copied.
    fn hidden(helper: &str, size: Option<f32>, out: &mut String, spans: &mut Vec<Span>, uncopied: &mut Vec<Range<usize>>) {
        let at = out.len();
        out.push_str(helper);
        let span = Span::new(at, out.len()).color(Color::TRANSPARENT);
        spans.push(match size {
            Some(size) => span.size(size),
            None => span,
        });
        match uncopied.last_mut() {
            Some(last) if last.end == at => last.end = out.len(),
            _ => uncopied.push(at..out.len()),
        }
    }
    fn record_shift(shifts: &mut Vec<(usize, usize)>, pos: usize, total_added: usize) {
        match shifts.last_mut() {
            Some((last_pos, last_total)) if *last_pos == pos => *last_total = total_added,
            _ => shifts.push((pos, total_added)),
        }
    }
    let is_valid = |r: &Range<usize>| r.start < r.end && r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end);
    let shown_count = emoji.iter().filter(|(r, _, _)| is_valid(r)).count();
    if shown_count == 0 {
        return Drawn {
            text: text.to_owned(),
            src_len: text.len(),
            shifts: Vec::new(),
            spans: Vec::new(),
            icons: Vec::new(),
            uncopied: Vec::new(),
        };
    }
    let mut out = String::with_capacity(text.len() + shown_count * 12);
    let mut shifts = Vec::with_capacity(shown_count * 2);
    let (mut spans, mut icons, mut uncopied) = (Vec::with_capacity(shown_count * 3), Vec::with_capacity(shown_count), Vec::<Range<usize>>::new());
    let mut at = 0;
    // Where the last picture's helpers after it ended, in the run's text.
    let mut parted = None;
    for (r, art, size) in emoji.iter().filter(|(r, _, _)| is_valid(r)) {
        if r.start < at {
            continue;
        }
        out.push_str(&text[at..r.start]);
        if parted != Some(r.start) && text[..r.start].chars().next_back().is_some_and(|c| !spacing(c)) {
            hidden(BEFORE, Some(NO_WIDTH), &mut out, &mut spans, &mut uncopied);
            // A range starting with the emoji starts after it; one ending
            // before the emoji ends before it.
            record_shift(&mut shifts, r.start, out.len() - r.start);
        }
        let icon_at = out.len();
        out.push_str(&text[r.start..r.end]);
        spans.push(Span::new(icon_at, out.len()).size(NO_WIDTH).color(Color::TRANSPARENT));
        hidden(CENTRE, lift(*size, base), &mut out, &mut spans, &mut uncopied);
        if text[r.end..].chars().next().is_some_and(|c| !spacing(c)) {
            hidden(AFTER, Some(NO_WIDTH), &mut out, &mut spans, &mut uncopied);
            parted = Some(r.end);
        }
        // A range ending with the emoji ends before its helpers; one
        // starting after it, after them.
        record_shift(&mut shifts, r.end, out.len() - r.end);
        icons.push((icon_at, pixels(art), *size));
        at = r.end;
    }
    out.push_str(&text[at..]);
    Drawn { text: out, src_len: text.len(), shifts, spans, icons, uncopied }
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

    /// A message's text: 14 on 22.6.
    const BASE: TextStyle = TextStyle::new(14.0, 400.0).lh(22.6);

    /// An emoticon's 20 px frame, by its key.
    fn emoticon(key: &str) -> EmojiArt {
        EmojiArt::Emoticon(teams_model::html::emoticon_asset_url(key, "20_f"))
    }

    fn smile() -> EmojiArt {
        emoticon("smile")
    }

    /// Pixels for every emoji but `missing`'s.
    fn art_but(missing: &'static str) -> impl Fn(&EmojiArt) -> Option<Pixels> {
        let missing = emoticon(missing);
        move |a| (*a != missing).then(Pixels::new)
    }

    /// Each picture's place and side.
    fn rooms(d: &Drawn) -> Vec<(usize, f32)> {
        d.icons.iter().map(|(at, _, size)| (*at, *size)).collect()
    }

    #[test]
    fn a_picture_goes_before_its_character_which_is_kept_and_copied() {
        let (art, text) = (smile(), "hi 🙂 ok");
        let d = draw(text, &[(3..7, &art, 20.0)], BASE, art_but(""));
        assert_eq!(d.text, "hi 🙂\u{2060} ok");
        assert_eq!(rooms(&d), [(3, 20.0)]);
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
        let d = draw(text, &[(0..4, &art, 20.0), (4..8, &art, 20.0)], BASE, art_but(""));
        assert_eq!(d.text, "🙂\u{2060}\u{200A}\u{200B}🙂\u{2060}");
        assert_eq!(rooms(&d), [(0, 20.0), (13, 20.0)]);
        assert_eq!(d.uncopied, [4..13, 17..20]);
        assert_eq!(d.range(4..8), 13..17);
        assert_eq!(kept(&d), [0, 13]);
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
        let (smile, like, sparkles) = (smile(), emoticon("like"), emoticon("sparkles"));
        // A letter between them: each picture keeps to its own character,
        // the letter apart from both by no width that isn't copied.
        let d = draw("🙂a🙂", &[(0..4, &smile, 20.0), (5..9, &smile, 20.0)], BASE, art_but(""));
        assert_eq!(d.text, "🙂\u{2060}\u{200A}\u{200B}a\u{200B}🙂\u{2060}");
        assert_eq!(kept(&d), [0, 17]);
        assert!(d.spans.iter().any(|s| (s.start, s.end) == (14, 17) && s.size == Some(NO_WIDTH)), "{:?}", d.spans);
        assert_eq!(copied(&d), "🙂a🙂");
        // "a" between the helpers; a range ending with it ends before the
        // second's.
        assert_eq!((d.range(4..5), d.range(0..5), d.range(5..9)), (13..14, 0..14, 17..21));
        // A skin tone left as its character after each.
        let d = draw("👍🏼👍🏼", &[(0..4, &like, 20.0), (8..12, &like, 20.0)], BASE, art_but(""));
        assert_eq!(kept(&d).len(), 2, "{:?}", d.text);
        assert_eq!(copied(&d), "👍🏼👍🏼");
        // In a row, the middle one without its art: a blank room of its
        // own between them.
        let d = draw("🙂✨🙂", &[(0..4, &smile, 20.0), (4..7, &sparkles, 20.0), (7..11, &smile, 20.0)], BASE, art_but("sparkles"));
        assert_eq!(kept(&d).len(), 3, "{:?}", d.text);
        assert_eq!(d.icons.iter().map(|(_, p, _)| p.is_some()).collect::<Vec<_>>(), [true, false, true]);
        assert_eq!(copied(&d), "🙂✨🙂");
    }

    #[test]
    fn a_line_may_end_on_either_side_of_a_picture_whatever_is_beside_it() {
        let party = emoticon("party");
        // "🎉Congrats🎉!": a break may come before "Congrats", before the
        // second picture, and before the "!" (a picture is a word of its
        // own in the GPUI app's flow).
        let d = draw("🎉Congrats🎉!", &[(0..4, &party, 20.0), (12..16, &party, 20.0)], BASE, art_but(""));
        assert_eq!(d.text, "🎉\u{2060}\u{200A}\u{200B}Congrats\u{200B}🎉\u{2060}\u{200A}\u{200B}!");
        assert_eq!(copied(&d), "🎉Congrats🎉!");
        // Beside spaces and at the ends nothing is added: a line may end
        // there already.
        let d = draw("a 🎉 b", &[(2..6, &party, 20.0)], BASE, art_but(""));
        assert_eq!(d.text, "a 🎉\u{2060} b");
        let d = draw("🎉", &[(0..4, &party, 20.0)], BASE, art_but(""));
        assert_eq!(d.text, "🎉\u{2060}");
    }

    #[test]
    fn a_picture_has_its_room_before_its_art_comes_and_keeps_it_when_it_cant_be_had() {
        let (smile, sparkles) = (smile(), emoticon("sparkles"));
        let text = "a 🙂 ✨ b";
        let marks = [(2..6, &smile, 20.0), (7..10, &sparkles, 20.0)];
        let waiting = draw(text, &marks, BASE, |_| None);
        let come = draw(text, &marks, BASE, art_but("sparkles"));
        // The same text, rooms, spans and helpers either way: the art only
        // fills a room, so nothing moves when it comes.
        assert_eq!((waiting.text.as_str(), rooms(&waiting), &waiting.spans, &waiting.uncopied), (come.text.as_str(), rooms(&come), &come.spans, &come.uncopied));
        assert_eq!(rooms(&come), [(2, 20.0), (10, 20.0)]);
        assert!(waiting.icons.iter().all(|(_, p, _)| p.is_none()));
        // The sparkle, whose art never comes, keeps its blank room.
        assert_eq!(come.icons.iter().map(|(_, p, _)| p.is_some()).collect::<Vec<_>>(), [true, false]);
    }

    /// The line each picture's [`CENTRE`] gives its own line in text of
    /// `base` (rune's: a span's size times the text's line over its
    /// size), or `None` where it leaves the text's line as it is.
    fn lines_of(d: &Drawn, base: TextStyle) -> Vec<Option<f32>> {
        d.spans.iter().filter(|s| d.text.get(s.start as usize..s.end as usize) == Some(CENTRE)).map(|s| s.size.map(|size| size * base.line_px() / base.size)).collect()
    }

    #[test]
    fn a_line_is_as_tall_as_its_tallest_picture() {
        let art = smile();
        // Emoji alone (40 pt pictures): the lines they are on 40 pt, the
        // text's own size, and no other line: the text's style is the
        // paragraph's, its line 22.6.
        let alone = draw("🙂🙂\n\n🙂", &[(0..4, &art, 40.0), (4..8, &art, 40.0), (10..14, &art, 40.0)], BASE, art_but(""));
        let lines = lines_of(&alone, BASE);
        assert_eq!(lines.len(), 3, "{:?}", alone.spans);
        assert!(lines.iter().all(|l| l.is_some_and(|l| (l - 40.0).abs() < 1e-3)), "{lines:?}");
        // Only the helpers are sized: the blank line between has nothing
        // but the text's own size.
        assert!(alone.spans.iter().filter(|s| s.size.is_some_and(|z| z > NO_WIDTH)).all(|s| alone.text.get(s.start as usize..s.end as usize) == Some(CENTRE)));
        // A 20 pt picture in a line of text leaves it as it is.
        let inline = draw("hi 🙂 ok", &[(3..7, &art, 20.0)], BASE, art_but(""));
        assert_eq!(lines_of(&inline, BASE), [None]);
        // In a quote's 12 on 18 text it grows its own line to 20 pt.
        let quote = TextStyle::new(12.0, 400.0).lh(18.0);
        let lines = lines_of(&draw("hi 🙂 ok", &[(3..7, &art, 20.0)], quote, art_but("")), quote);
        assert!(matches!(lines.as_slice(), [Some(l)] if (l - 20.0).abs() < 1e-3), "{lines:?}");
    }

    #[test]
    fn shift_mapping_matches_boundaries_across_long_runs_and_bounds() {
        let art = smile();
        let prefix = "a".repeat(256);
        let text = format!("{prefix}🙂mid🙂tail");
        let e1 = prefix.len()..prefix.len() + 4;
        let e2 = e1.end + 3..e1.end + 7;
        let d = draw(&text, &[(e1.clone(), &art, 20.0), (e2.clone(), &art, 20.0)], BASE, art_but(""));
        // Prefix before first emoji keeps 0..256 (ends before BEFORE helper).
        assert_eq!(d.range(0..e1.start), 0..e1.start);
        // First emoji starts after BEFORE (+3).
        assert_eq!(d.range(e1.clone()), e1.start + 3..e1.end + 3);
        // "mid" starts after first emoji's CENTRE+AFTER (+3+9 = +12) and ends before second's BEFORE.
        assert_eq!(d.range(e1.end..e2.start), e1.end + 12..e2.start + 12);
        // Second emoji starts after BEFORE (+15).
        assert_eq!(d.range(e2.clone()), e2.start + 15..e2.end + 15);
        // "tail" starts after second's CENTRE+AFTER (+24) to drawn end.
        assert_eq!(d.range(e2.end..text.len()), e2.end + 24..d.text.len());
        // Out-of-bounds end clamps to drawn text length.
        assert_eq!(d.range(0..text.len() + 10), 0..d.text.len());
    }
}
