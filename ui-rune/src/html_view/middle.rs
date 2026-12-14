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
    /// Where the pointer came onto it, and its line then (top and bottom,
    /// window points): its address is shown by that line, and stays put
    /// while the pointer moves along the link.
    entered: (f32, f32),
    line: (f32, f32),
}

/// A hovered link's address (the GPUI app's link tip): its height, its
/// widest, and its gap from the link's line.
const TIP_H: f32 = 22.0;
const TIP_MAX_W: f32 = 560.0;
const TIP_GAP: f32 = 4.0;

/// Where a hovered link's address goes within a transcript laid out at
/// `zone` (window points), as the GPUI app's `link_tip_at` puts it: under
/// the link's `line` at the pointer, over it where the composer (the
/// lowest `floor` of the transcript) is in the way, and within the
/// transcript's sides. From the transcript's corner.
fn tip_at(pointer_x: f32, line: (f32, f32), zone: [f32; 4], floor: f32, width: f32) -> (f32, f32) {
    let [left, top, w, h] = zone;
    let reach = TIP_GAP + TIP_H;
    let y = if line.1 + reach > top + h - floor { line.0 - reach } else { line.1 + TIP_GAP };
    let x = (pointer_x - left).min(w - width - 8.0).max(8.0);
    (x, y - top)
}

/// About how wide an address is drawn there.
fn tip_w(url: &str) -> f32 {
    (url.chars().count() as f32 * 6.4 + 18.0).min(TIP_MAX_W)
}

/// Where a link goes, in full, while the pointer is on it in `pane`'s
/// transcript: an address drawn short is whole here, by the link. A web
/// address only (a mention or a place in the app has none to show). Gone
/// once the list has moved under the pointer. `floor` is the composer's
/// height over the transcript's foot.
pub fn tip(s: &Teams, pane: Pane, floor: f32, t: &crate::look::Look) -> Option<El> {
    let l = s.ui.link_under.as_ref().filter(|l| l.pane == pane && l.href.starts_with("http"))?;
    let offset = s.scroll_pos(Surface::Transcript(pane)).map(|p| p.offset[1]);
    let still = match (l.offset, offset) {
        (Some(a), Some(b)) => (a - b).abs() <= 0.5,
        (a, b) => a.is_none() && b.is_none(),
    };
    let zone = s.ui.transcript.zones[pane.ix()].filter(|_| still)?;
    let (x, y) = tip_at(l.entered.0, l.line, zone, floor, tip_w(&l.href));
    let k = &t.kit;
    let words = rune::text(&l.href).font(k.ty.small).color(t.secondary).truncate().min_w(0.0).shrink();
    let pill = rune::row().key("link-tip").h(TIP_H).px(8.0).max_w(TIP_MAX_W.min(zone[2] - 16.0)).items_center().radius(6.0).border(1.0, k.c.border_muted).child(words);
    // Opaque on its own ground, over the messages; it takes no press.
    Some(crate::chrome::floating(t, pill).pin(Some(x), Some(y), None, None).inert())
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

/// Precomputed character boundaries of a link in the drawn text, so the text
/// string can be moved into `rune::rich` without cloning.
pub struct LinkTarget<'a> {
    index: usize,
    range: Range<usize>,
    first_end: usize,
    last_start: usize,
    href: &'a str,
}

/// Extract the first/last character boundaries of each link in `text`.
pub fn link_targets<'a>(text: &str, links: &[(Range<usize>, &'a str)]) -> Vec<LinkTarget<'a>> {
    links
        .iter()
        .enumerate()
        .filter_map(|(index, (range, href))| {
            let slice = text.get(range.clone())?;
            let first_end = range.start + slice.chars().next()?.len_utf8();
            let last_start = range.end - slice.chars().next_back()?.len_utf8();
            Some(LinkTarget { index, range: range.clone(), first_end, last_start, href })
        })
        .collect()
}

/// The text `e` (`len` bytes, its links `links` by their drawn ranges and
/// targets), a message's in `pane`, saying which link the pointer is over
/// for a middle click to open; `tag` names it uniquely in the window for
/// its highlights' keys.
pub fn opens_on_middle_click(e: El, pane: Pane, tag: &str, len: usize, links: &[LinkTarget<'_>]) -> El {
    let whole = format!("ml:{tag}");
    let origin = rune::memo::layout(&whole);
    let mut e = e.text_highlight(clear(0..len).key(whole.clone()));
    let mut boxes = Vec::new();
    for target in links {
        let i = target.index;
        let k_all = format!("{whole}:{i}");
        let k_first = format!("{whole}:{i}:a");
        let k_last = format!("{whole}:{i}:z");
        let (all, first, last) = (rune::memo::layout(&k_all), rune::memo::layout(&k_first), rune::memo::layout(&k_last));
        e = e
            .text_highlight(clear(target.range.clone()).key(k_all))
            .text_highlight(clear(target.range.start..target.first_end).key(k_first))
            .text_highlight(clear(target.last_start..target.range.end).key(k_last));
        if let (Some(o), Some(all), Some(first), Some(last)) = (origin, all, first, last) {
            let local = |r: [f32; 4]| [r[0] - o[0], r[1] - o[1], r[0] + r[2] - o[0], r[1] + r[3] - o[1]];
            boxes.push((LinkBox { all: local(all), first: local(first), last: local(last) }, target.href.to_owned()));
        }
    }
    // The text's height says whether it is one line: a link's address is
    // shown under that line, or by the pointer in a longer text.
    let height = origin.map_or(0.0, |o| o[3]);
    // Over this text the pointer is over no other's links, so a move here
    // off its links says the pointer is over none.
    e.on_pointer_move_local(move |s: &mut Teams, p: PointerEvent, tx: &mut Tx| {
        let offset = s.scroll_pos(Surface::Transcript(pane)).map(|p| p.offset[1]);
        let was = s.ui.link_under.take();
        let now = link_at(&boxes, p.x, p.y);
        // The same link, with the list where it was: its address stays
        // where it shows.
        let kept = was.as_ref().filter(|w| w.pane == pane && Some(w.href.as_str()) == now && w.offset == offset).map(|w| (w.entered, w.line));
        let line = if height > 0.0 && height < 30.0 { (p.window_y - p.y, p.window_y - p.y + height) } else { (p.window_y - 12.0, p.window_y + 12.0) };
        let (entered, line) = kept.unwrap_or(((p.window_x, p.window_y), line));
        s.ui.link_under = now.map(|href| LinkUnder { pane, href: href.to_owned(), at: (p.window_x, p.window_y), offset, entered, line });
        // Only another link under the pointer (or none) changes what is
        // drawn: its address by it.
        let shown = |l: &Option<LinkUnder>| l.as_ref().map(|l| (l.pane, l.href.clone(), l.entered));
        if shown(&was) == shown(&s.ui.link_under) {
            tx.live_only();
        }
    })
    // The pointer off the text is on none of its links.
    .on_hover_change(move |s: &mut Teams, inside, tx: &mut Tx| {
        if inside || s.ui.link_under.as_ref().is_none_or(|l| l.pane != pane) {
            return tx.live_only();
        }
        s.ui.link_under = None;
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
    fn a_links_address_goes_under_its_line_or_over_it_by_the_composer() {
        let zone = [300.0, 50.0, 700.0, 600.0];
        // Under the line, at the pointer, from the transcript's corner.
        assert_eq!(super::tip_at(420.0, (200.0, 222.0), zone, 80.0, 200.0), (120.0, 176.0));
        // Too near the composer: over the line.
        assert_eq!(super::tip_at(420.0, (540.0, 562.0), zone, 80.0, 200.0), (120.0, 464.0));
        // Kept within the transcript's sides.
        assert_eq!(super::tip_at(980.0, (200.0, 222.0), zone, 80.0, 200.0).0, 492.0);
        assert_eq!(super::tip_at(302.0, (200.0, 222.0), zone, 80.0, 200.0).0, 8.0);
    }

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

    #[test]
    fn link_targets_preserve_indices_and_utf8_char_boundaries() {
        let text = "see café and ok";
        let targets = super::link_targets(text, &[(4..9, "https://larkspur.example/a"), (9..9, "https://larkspur.example/empty"), (14..16, "https://larkspur.example/b")]);
        assert_eq!(targets.len(), 2);
        assert_eq!((targets[0].index, targets[0].first_end, targets[0].last_start, targets[0].href), (0, 5, 7, "https://larkspur.example/a"));
        assert_eq!((targets[1].index, targets[1].first_end, targets[1].last_start, targets[1].href), (2, 15, 15, "https://larkspur.example/b"));
    }
}
