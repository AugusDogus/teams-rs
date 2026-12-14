//! Rune hit-tests inline links and reports the hovered line in window points.

use rune::El;

use crate::state::{Pane, Teams};

#[derive(Clone, Debug, PartialEq)]
pub struct LinkUnder {
    pane: Pane,
    href: String,
    rect: [f32; 4],
}

pub(super) fn preview(text: El, pane: Pane) -> El {
    text.on_link_hover(move |s: &mut Teams, href, rect, _| {
        s.ui.link_under = href.zip(rect).map(|(href, rect)| LinkUnder { pane, href: href.to_owned(), rect });
    })
}

/// A hovered link's address (the GPUI app's link tip): its height, its
/// widest, and its gap from the link's line.
const TIP_H: f32 = 22.0;
const TIP_MAX_W: f32 = 560.0;
const TIP_GAP: f32 = 4.0;

/// Where a hovered link's address goes within a transcript laid out at
/// `zone` (window points), as the GPUI app's `link_tip_at` puts it: under
/// the hovered line's left edge, over it where the composer (the
/// lowest `floor` of the transcript) is in the way, and within the
/// transcript's sides. From the transcript's corner.
fn tip_at(link_left: f32, line: (f32, f32), zone: [f32; 4], floor: f32, width: f32) -> (f32, f32) {
    let [left, top, w, h] = zone;
    let reach = TIP_GAP + TIP_H;
    let y = if line.1 + reach > top + h - floor { line.0 - reach } else { line.1 + TIP_GAP };
    let x = (link_left - left).min(w - width - 8.0).max(8.0);
    (x, y - top)
}

/// About how wide an address is drawn there.
fn tip_w(url: &str) -> f32 {
    (url.chars().count() as f32 * 6.4 + 18.0).min(TIP_MAX_W)
}

/// Keep the address clear of the hovered line and the composer.
pub fn tip(s: &Teams, pane: Pane, floor: f32, t: &crate::look::Look) -> Option<El> {
    if t.streamer {
        return None;
    }
    let l = s.ui.link_under.as_ref().filter(|l| l.pane == pane && l.href.starts_with("http"))?;
    let zone = rune::memo::window_layout(pane.key())?;
    let [left, top, _, height] = l.rect;
    let (x, y) = tip_at(left, (top, top + height), zone, floor, tip_w(&l.href));
    let k = &t.kit;
    let words = rune::text(&l.href).font(k.ty.small).color(t.secondary).truncate().min_w(0.0).shrink();
    let pill = rune::row().key("link-tip").h(TIP_H).px(8.0).max_w(TIP_MAX_W.min(zone[2] - 16.0)).items_center().radius(6.0).border(1.0, k.c.border_muted).child(words);
    // Opaque on its own ground, over the messages; it takes no press.
    Some(crate::chrome::floating(t, pill).pin(Some(x), Some(y), None, None).inert())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_links_address_goes_under_its_line_or_over_it_by_the_composer() {
        let zone = [300.0, 50.0, 700.0, 600.0];
        // Under the line, at its left edge, from the transcript's corner.
        assert_eq!(super::tip_at(420.0, (200.0, 222.0), zone, 80.0, 200.0), (120.0, 176.0));
        // Too near the composer: over the line.
        assert_eq!(super::tip_at(420.0, (540.0, 562.0), zone, 80.0, 200.0), (120.0, 464.0));
        // Kept within the transcript's sides.
        assert_eq!(super::tip_at(980.0, (200.0, 222.0), zone, 80.0, 200.0).0, 492.0);
        assert_eq!(super::tip_at(302.0, (200.0, 222.0), zone, 80.0, 200.0).0, 8.0);
    }
}
