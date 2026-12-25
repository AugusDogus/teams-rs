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
//!
//! The GPUI app's piece is reached as soon as the selection's end is
//! anywhere inside it (`copy_stand_in.rs` `reaches`), where rune's ends a
//! drag between text bands at the band above (or below, dragging up):
//! the stand-in's own text is then not selected. So while a selection is
//! dragged in the transcript, the piece under the pointer is found
//! (`Tx::element_at_in`, as each pointer move comes) and reached too, and
//! the copy takes its placeholder ([`reached_by`]), so the highlight and
//! the copy still agree.

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};

use rune::{Color, El, SelectionChange, SelectedText, TextSelection, Tx, el};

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

/// Whether `text`, a text of a selection, is a stand-in's that `lit` holds.
pub fn reached_by(lit: &Lit, text: &SelectedText) -> bool {
    let key = text.key().map(|k| crate::streamer::unworded(k).0);
    match (message_of(text.path()), key.and_then(stand_in)) {
        (Some(m), Some(k)) => lit.iter().any(|(lm, lk)| lm == m && lk == k),
        _ => false,
    }
}

/// The stand-in piece an element drawn at `path` is part of: a message's
/// picture (`pic<k>`, copied as `i<k>`), its lone emoji's slot, its
/// recording card.
fn piece_at(path: &str) -> Option<(String, String)> {
    let message = message_of(path)?.to_owned();
    let segments: Vec<&str> = path.split('/').collect();
    let at = segments.iter().position(|seg| seg.starts_with("m-"))?;
    segments[at + 1..].iter().find_map(|seg| {
        let seg = seg.split('#').next().unwrap_or(seg);
        let key = match seg {
            "emoji-art" | "emoji-slot" | "e" => "e".to_owned(),
            _ if seg.starts_with("rec-card-") => "r".to_owned(),
            _ => format!("i{}", seg.strip_prefix("pic").filter(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))?),
        };
        Some((message.clone(), key))
    })
}

/// How a pane's selection reaches its stand-ins.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    /// Those whose text it selects some of.
    texts: Lit,
    /// The one its end was in as it was dragged, while it is.
    end: Option<(String, String)>,
    /// A press is making it.
    dragging: bool,
    /// Where the pointer is over the transcript, in the window.
    pointer: Option<(f32, f32)>,
}

impl Reach {
    fn lit(&self) -> Lit {
        self.texts.iter().cloned().chain(self.end.clone()).collect()
    }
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
    /// `pane`'s transcript heard its selection change: the stand-ins whose
    /// text it selects, and while it is dragged, the one under the pointer.
    pub(crate) fn transcript_selection_changed(&mut self, pane: Pane, change: &SelectionChange, tx: &mut Tx) {
        let reach = &mut self.ui.transcript.reach[pane.ix()];
        match change.selection() {
            None => {
                reach.texts.clear();
                reach.end = None;
            }
            Some(selection) => {
                reach.texts = reached(selection);
                if change.started() {
                    reach.end = None;
                }
            }
        }
        reach.dragging = change.dragging() && change.selection().is_some();
        if reach.dragging {
            self.find_stand_in_under(pane, tx);
        }
        let lit = self.ui.transcript.reach[pane.ix()].lit();
        if !self.light_stand_ins(pane, lit) {
            tx.live_only();
        }
    }

    /// The pointer moved over `pane`'s transcript, to `at` in the window:
    /// while a selection is dragged, the stand-in under it is found again
    /// (the selection itself may not change with it).
    pub(crate) fn transcript_pointer_moved(&mut self, pane: Pane, at: (f32, f32), tx: &mut Tx) {
        let reach = &mut self.ui.transcript.reach[pane.ix()];
        reach.pointer = Some(at);
        if reach.dragging {
            self.find_stand_in_under(pane, tx);
        }
        tx.live_only();
    }

    /// Ask which stand-in the pointer is over, as of the frame drawn; the
    /// answer lights it as reached.
    fn find_stand_in_under(&self, pane: Pane, tx: &mut Tx) {
        let Some((x, y)) = self.ui.transcript.reach[pane.ix()].pointer else { return };
        tx.element_at_in(pane.transcript_key(), x, y, move |s: &mut Teams, picked, tx: &mut Tx| {
            let reach = &mut s.ui.transcript.reach[pane.ix()];
            if !reach.dragging {
                return tx.live_only();
            }
            reach.end = picked.and_then(|p| piece_at(p.path()));
            let lit = reach.lit();
            if !s.light_stand_ins(pane, lit) {
                tx.live_only();
            }
        });
    }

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
        let set = &self.ui.transcript.stand_ins[pane.ix()];
        if set.is_empty() {
            return Vec::new();
        }
        set.iter().filter(|(m, _)| m == msg).map(|(_, k)| k.clone()).collect()
    }

    /// Hash of [`Self::lit_stand_ins`] for `msg` without allocating a `Vec`.
    pub(super) fn lit_stand_ins_hash(&self, pane: Pane, msg: &str) -> u64 {
        lit_hash(&self.ui.transcript.stand_ins[pane.ix()], msg)
    }
}

fn lit_hash(set: &Lit, msg: &str) -> u64 {
    if set.is_empty() {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let mut count = 0usize;
    for (m, k) in set {
        if m == msg {
            count += 1;
            k.hash(&mut h);
        }
    }
    if count == 0 {
        return 0;
    }
    count.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::{Lit, lit_hash, piece_at, stand_in};

    #[test]
    fn a_piece_is_known_by_the_path_of_what_is_drawn_in_it() {
        let viewport = super::Pane::Main.transcript_key();
        let row = format!("{viewport}/messages/m-17");
        assert_eq!(piece_at(&format!("{row}/#0/pic1/stand-in-lit")), Some(("17".into(), "i1".into())));
        assert_eq!(piece_at(&format!("{row}/#0/pic0")), Some(("17".into(), "i0".into())));
        assert_eq!(piece_at(&format!("{row}/#1/emoji-art/e")), Some(("17".into(), "e".into())));
        assert_eq!(piece_at(&format!("{row}/#0/rec-card-17/#1/#0")), Some(("17".into(), "r".into())));
        assert_eq!(piece_at(&format!("{row}/#0/b0.0")), None, "the message's text is no stand-in");
        assert_eq!(piece_at(&format!("{viewport}/pic0")), None, "no message");
    }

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

    #[test]
    fn lit_hash_distinguishes_messages_and_keys() {
        let mut set = Lit::new();
        assert_eq!(lit_hash(&set, "17"), 0);
        set.insert(("17".into(), "i0".into()));
        assert_eq!(lit_hash(&set, "18"), 0);
        let one = lit_hash(&set, "17");
        assert_ne!(one, 0);
        set.insert(("17".into(), "i1".into()));
        assert_ne!(lit_hash(&set, "17"), one);
    }
}
