//! A middle click on a message's link opens it, as a browser does and the
//! GPUI app's `on_link` does (`messages.rs`: left and middle open).
//!
//! rune routes a link's press to `on_link` for the primary button alone
//! (`runtime/input/pointer.rs` `link_down`), gives other buttons only to
//! an element taking them (`El::pointer_buttons`) with no link lookup
//! (`runtime/input/gesture.rs` `button_down`), and a `Link` has no
//! geometry an app can read (`text/span.rs`). So the text takes the middle
//! button itself (`on_press`, which leaves drag selection alone where
//! `on_drag` would end it) and tells which link was pressed from where
//! its glyphs are: a clear `TextHighlight` keyed over the whole text, over
//! each link and over each link's first and last characters, whose boxes
//! the view reads unscrolled (`memo::layout`; scrolling moves none of
//! them); the pointer's place in the text comes from its moves over it
//! (`on_pointer_move_any`, no view run). A link on one line is its box;
//! one wrapped over lines runs from its first character to the line's
//! end, over the lines between, and from the line's start to its last
//! character.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use rune::{Color, El, PointerButton, TextHighlight};

use crate::state::Teams;

/// Where a link's glyphs are, in its text's own points.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LinkBox {
    /// The union of its line boxes, `[x0, y0, x1, y1]`.
    all: [f32; 4],
    /// Its first and last characters' boxes.
    first: [f32; 4],
    last: [f32; 4],
}

impl LinkBox {
    fn contains(&self, x: f32, y: f32) -> bool {
        let [x0, y0, x1, y1] = self.all;
        if !(x0..=x1).contains(&x) || !(y0..=y1).contains(&y) {
            return false;
        }
        let on = |b: [f32; 4]| (b[1]..=b[3]).contains(&y);
        match (on(self.first), on(self.last)) {
            (true, true) => (self.first[0]..=self.last[2]).contains(&x),
            (true, false) => x >= self.first[0],
            (false, true) => x <= self.last[2],
            (false, false) => true,
        }
    }
}

/// The link of `links` at (x, y), the text's own points.
fn link_at(boxes: &[(LinkBox, String)], x: f32, y: f32) -> Option<&str> {
    boxes.iter().find(|(b, _)| b.contains(x, y)).map(|(_, href)| href.as_str())
}

/// The text `e` (`len` bytes, its links `links` by their drawn ranges and
/// targets) opening a link on a middle click, `tag` naming it uniquely in
/// the window for its highlights' keys.
pub fn opens_on_middle_click(e: El, tag: &str, len: usize, text: &str, links: &[(Range<usize>, String)]) -> El {
    let whole = format!("ml:{tag}");
    let mut e = e.text_highlight(clear(0..len).key(whole.clone()));
    let mut boxes = Vec::new();
    let origin = rune::memo::layout(&whole);
    for (i, (range, href)) in links.iter().enumerate() {
        let Some(first_end) = text.get(range.clone()).and_then(|t| t.chars().next()).map(|c| range.start + c.len_utf8()) else { continue };
        let Some(last_start) = text.get(range.clone()).and_then(|t| t.chars().next_back()).map(|c| range.end - c.len_utf8()) else { continue };
        let keys = [format!("{whole}:{i}"), format!("{whole}:{i}:a"), format!("{whole}:{i}:z")];
        e = e
            .text_highlight(clear(range.clone()).key(keys[0].clone()))
            .text_highlight(clear(range.start..first_end).key(keys[1].clone()))
            .text_highlight(clear(last_start..range.end).key(keys[2].clone()));
        let rects: Vec<Option<[f32; 4]>> = keys.iter().map(|k| rune::memo::layout(k)).collect();
        if let (Some(o), Some(all), Some(first), Some(last)) = (origin, rects[0], rects[1], rects[2]) {
            let local = |r: [f32; 4]| [r[0] - o[0], r[1] - o[1], r[0] + r[2] - o[0], r[1] + r[3] - o[1]];
            boxes.push((LinkBox { all: local(all), first: local(first), last: local(last) }, href.clone()));
        }
    }
    let at = Rc::new(Cell::new(None::<(f32, f32)>));
    let seen = at.clone();
    e.on_pointer_move_any(move |p, tx| {
        seen.set(Some((p.x, p.y)));
        tx.live_only();
    })
    .pointer_buttons([PointerButton::Middle])
    .on_press_tx(move |s: &mut Teams, tx| {
        if tx.button() != PointerButton::Middle {
            return;
        }
        if let Some(href) = at.get().and_then(|(x, y)| link_at(&boxes, x, y)) {
            let href = href.to_owned();
            s.open_link(&href, tx);
        }
    })
}

/// A highlight that draws nothing, for its box.
fn clear(range: Range<usize>) -> TextHighlight {
    TextHighlight::new(range, Color::TRANSPARENT).pad(0.0)
}

#[cfg(test)]
mod tests {
    use super::LinkBox;

    #[test]
    fn a_wrapped_link_runs_from_its_first_character_to_its_last() {
        // From x 50 on the first line (0-20), all of the second (20-40),
        // to x 30 on the third (40-60).
        let b = LinkBox { all: [0.0, 0.0, 100.0, 60.0], first: [50.0, 0.0, 58.0, 20.0], last: [22.0, 40.0, 30.0, 60.0] };
        assert!(!b.contains(40.0, 10.0) && b.contains(60.0, 10.0), "the first line from its first character");
        assert!(b.contains(5.0, 30.0) && b.contains(95.0, 30.0), "the lines between");
        assert!(b.contains(10.0, 50.0) && !b.contains(31.0, 50.0), "the last line to its last character");
        let one = LinkBox { all: [10.0, 0.0, 40.0, 20.0], first: [10.0, 0.0, 16.0, 20.0], last: [34.0, 0.0, 40.0, 20.0] };
        assert!(one.contains(20.0, 10.0) && !one.contains(41.0, 10.0) && !one.contains(9.0, 10.0));
    }
}
