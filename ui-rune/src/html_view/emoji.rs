//! Emoji pictures in a run of text, as the GPUI app's inline flow draws
//! them (`<img>` in a paragraph): each a square of the size the markup
//! gives (20 pt, or 40 in a message of emoji alone) in the line, centred
//! on it, from the frame the markup names (the CDN's 20 px frame, or the
//! 40 px one for emoji alone); a custom emoji's art plays when it is a GIF.
//! Rune replaces the original byte range with an inline image. The text
//! remains available for copying, selection, search and accessibility.

use std::ops::Range;

use rune::Pixels;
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

    #[test]
    fn adjacent_emoji_keep_their_original_byte_ranges_inside_a_text_window() {
        let mark = Mark::Emoji(EmojiArt::Emoticon("smile".into()), 20.0);
        let marks = [(9..13, mark.clone()), (0..4, mark.clone()), (5..9, mark.clone()), (14..18, mark)];
        let ranges: Vec<_> = in_window(&marks, &(4..16)).into_iter().map(|(r, _, _)| r).collect();
        assert_eq!(ranges, [1..5, 5..9]);
    }
}
