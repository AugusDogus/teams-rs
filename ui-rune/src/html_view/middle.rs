//! A middle click on a message's link opens it, as a browser does and the
//! GPUI app's `on_link` does (`messages.rs`: left and middle open).
//!
//! rune routes a link's press to `on_link` for the primary button alone
//! (`runtime/input/pointer.rs` `link_down`), gives other buttons only to
//! an element taking them (`El::pointer_buttons`) with no link lookup
//! (`runtime/input/gesture.rs` `button_down`), and a `Link` has no
//! geometry an app can read (`text/span.rs`). The middle press is the
//! transcript's, as the GPUI app's list takes it for autoscroll
//! (`autoscroll::on_middle`; a text taking it, `on_press` or `on_drag`,
//! would keep it from the list, and `on_drag` would end drag selection).
//! The text tells which link the pointer is over from where its glyphs
//! are: a clear `TextHighlight` keyed over the whole text, over each link
//! and over each link's first and last characters, whose boxes the view
//! reads unscrolled (`memo::layout`; scrolling moves none of them), and
//! the pointer's place in the text from its moves over it
//! (`on_pointer_move_local`, no view run), kept as the window's
//! [`LinkUnder`]. A middle click there, released in autoscroll's dead
//! zone on the same link, opens it. A link on one line is its box; one
//! wrapped over lines runs from its first character to the line's end,
//! over the lines between, and from the line's start to its last
//! character.

use std::ops::Range;

use rune::{Color, El, PointerEvent, TextHighlight, Tx};

use crate::scrollbar::Surface;
use crate::state::{Pane, Teams};

/// The link of a message's text the pointer was last seen over.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkUnder {
    pane: Pane,
    href: String,
    /// Where the pointer was, in window points, and the transcript's
    /// offset then: a press anywhere else, or after the list has moved
    /// under a still pointer, is not on it.
    at: (f32, f32),
    offset: Option<f32>,
}

impl Teams {
    /// The link of a message in `pane` under a press at `at` (window
    /// points): the one the pointer was last seen over, if it is still
    /// there with the list where it was.
    pub(crate) fn link_under(&self, pane: Pane, at: (f32, f32)) -> Option<String> {
        let l = self.ui.link_under.as_ref()?;
        let near = |a: f32, b: f32| (a - b).abs() <= 0.5;
        let offset = self.scroll_pos(Surface::Transcript(pane)).map(|p| p.offset[1]);
        let still = match (l.offset, offset) {
            (Some(a), Some(b)) => near(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        (l.pane == pane && near(l.at.0, at.0) && near(l.at.1, at.1) && still).then(|| l.href.clone())
    }
}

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
/// targets), a message's in `pane`, saying which link the pointer is over
/// for a middle click to open; `tag` names it uniquely in the window for
/// its highlights' keys.
pub fn opens_on_middle_click(e: El, pane: Pane, tag: &str, len: usize, text: &str, links: &[(Range<usize>, String)]) -> El {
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
    // Over this text the pointer is over no other's links, so a move here
    // off its links says the pointer is over none.
    e.on_pointer_move_local(move |s: &mut Teams, p: PointerEvent, tx: &mut Tx| {
        let offset = s.scroll_pos(Surface::Transcript(pane)).map(|p| p.offset[1]);
        s.ui.link_under = link_at(&boxes, p.x, p.y).map(|href| LinkUnder { pane, href: href.to_owned(), at: (p.window_x, p.window_y), offset });
        tx.live_only();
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
