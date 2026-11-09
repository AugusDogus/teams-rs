//! What a selection lights of a message's pieces that aren't text: a
//! picture, a message of one emoji, a recording's card. Each copies as a
//! stand-in, an unseen text in it (a picture's label `i<k>`, the emoji's
//! own character `e`, the card's title `r`), and the GPUI app's
//! `CopyStandIn` (main `src/ui/copy_stand_in.rs`) paints the selection's
//! colour over the whole piece while a selection reaches it. rune tints
//! only a selected text's glyphs, a band in the picture's middle, so the
//! transcript hears its selection change (`El::on_selection_change`, rune
//! 07c369b `el/text.rs` 443-462: the whole selection, its texts by path
//! and key), keeps which stand-ins it reaches, and each lit piece draws
//! the selection's colour over itself, its own text's band put out.

use std::collections::BTreeSet;

use rune::{Color, El, TextSelection, el};

use super::copy::message_of;
use crate::look::Look;
use crate::state::{Pane, Teams};

/// The stand-ins a selection reaches, by message id and key.
pub type Lit = BTreeSet<(String, String)>;

/// Whether `key` is a stand-in's text: a picture's label, a lone emoji,
/// a recording card's title (its words `r~<n>` in streamer mode).
fn stand_in(key: &str) -> Option<&str> {
    match key {
        "e" | "r" => Some(key),
        _ if key.starts_with("r~") => Some("r"),
        _ => key.strip_prefix('i').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(|_| key),
    }
}

/// The stand-ins `selection` reaches: every stand-in text it selects some
/// of, in the row it is in.
pub fn reached(selection: &TextSelection) -> Lit {
    selection
        .texts()
        .iter()
        .filter(|t| t.is_selected())
        .filter_map(|t| Some((message_of(t.path())?.to_owned(), stand_in(t.key()?)?.to_owned())))
        .collect()
}

/// `piece` lit as the GPUI app lights a stand-in, while `on`: the
/// selection's colour over the whole of its box (a quad of square
/// corners, as `CopyStandIn::paint` fills its bounds), letting the
/// pointer through.
pub fn lit(piece: El, on: bool, look: &Look) -> El {
    if !on {
        return piece;
    }
    piece.child(el().key("stand-in-lit").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(look.selection).inert())
}

/// A stand-in text's selection colour: none while its whole piece is lit,
/// so its glyphs' band isn't tinted twice.
pub fn band(on: bool, look: &Look) -> Color {
    if on { Color::TRANSPARENT } else { look.selection }
}

impl Teams {
    /// The stand-ins a selection in `pane` reaches now: whether that
    /// changed (else nothing drawn did).
    pub fn light_stand_ins(&mut self, pane: Pane, lit: Lit) -> bool {
        let was = &mut self.ui.transcript.stand_ins[pane.ix()];
        if *was == lit {
            return false;
        }
        *was = lit;
        true
    }

    /// The stand-ins of message `msg` in `pane` a selection reaches.
    pub fn lit_stand_ins(&self, pane: Pane, msg: &str) -> Vec<String> {
        self.ui.transcript.stand_ins[pane.ix()].iter().filter(|(m, _)| m == msg).map(|(_, k)| k.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::stand_in;

    #[test]
    fn a_stand_in_is_known_by_its_texts_key() {
        assert_eq!(stand_in("i0"), Some("i0"));
        assert_eq!(stand_in("i12"), Some("i12"));
        assert_eq!(stand_in("e"), Some("e"));
        assert_eq!(stand_in("r"), Some("r"));
        assert_eq!(stand_in("r~3"), Some("r"), "a title's word in streamer mode");
        for not in ["i", "ix", "b0.0", "hdr", "q", "emoji-art"] {
            assert_eq!(stand_in(not), None, "{not}");
        }
    }
}
