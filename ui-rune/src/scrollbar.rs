//! Overlay scrollbars on the long lists, as the GPUI app's
//! (`src/ui/scrollbar.rs`, after Waku's and AppKit's overlay scrollers):
//! a thumb hidden at rest, revealed while the user scrolls, held 900 ms,
//! then faded over 350 ms; under the pointer its track shows it wider (8
//! points, from 5) and it can be dragged, and a press on the bare track
//! centres the thumb there and drags from its middle. Content that grows
//! or re-lays out under a still viewport (a chat opening, a message
//! arriving) moves the thumb without revealing it.
//!
//! Each surface's viewport reports where it is scrolled to
//! (`El::on_scroll_offset`, in the frame that draws it) into its [`Bar`]:
//! the thumb's rect and opacity are rune `Live` values, so scrolling never
//! runs the view; the poll keeps the hold and the fade on its clock, and
//! learns whether the list scrolls at all (the track is there, taking the
//! presses along the right edge, only when it does). A drag scrolls the
//! viewport through `Tx::scroll_to_y`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use rune::{Drag, El, Live, Phase, ScrollPos, Tx, el};

use crate::look::Look;
use crate::state::{Pane, Teams};

/// The track's width, and the thumb's resting and hovered widths in it.
pub const TRACK_W: f32 = 11.0;
const THUMB_W: f32 = 5.0;
const THUMB_W_ACTIVE: f32 = 8.0;
const THUMB_MIN_H: f32 = 28.0;
const TRACK_INSET: f32 = 2.0;
/// How long the thumb stays after the last scroll, then how long it fades.
pub const HOLD: f64 = 0.9;
pub const FADE: f64 = 0.35;

/// A list that has an overlay scrollbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Sidebar,
    Activity,
    Transcript(Pane),
    TextViewer,
    SheetViewer,
    EmojiPicker,
    GifPicker,
    Settings,
    EventBody,
    EventTracking,
    RecordingTranscript,
    /// The calendar's time grid: no scrollbar, its offset watched for
    /// autoscroll.
    CalendarGrid,
}

impl Surface {
    const ALL: [Surface; 14] = [
        Surface::Sidebar,
        Surface::Activity,
        Surface::Transcript(Pane::Main),
        Surface::Transcript(Pane::Thread),
        Surface::Transcript(Pane::Meeting),
        Surface::TextViewer,
        Surface::SheetViewer,
        Surface::EmojiPicker,
        Surface::GifPicker,
        Surface::Settings,
        Surface::EventBody,
        Surface::EventTracking,
        Surface::RecordingTranscript,
        Surface::CalendarGrid,
    ];

    /// Its scroll viewport's key (path), as `Tx::scroll_to_y` takes it.
    pub fn key(self) -> String {
        match self {
            Surface::Sidebar => "sidebar".into(),
            Surface::Activity => "activity".into(),
            Surface::Transcript(pane) => pane.transcript_key(),
            Surface::TextViewer => "text-viewer-lines".into(),
            Surface::SheetViewer => "sheet-rows".into(),
            Surface::EmojiPicker => "emoji-grid".into(),
            Surface::GifPicker => "gif-grid".into(),
            Surface::Settings => "settings-scroll".into(),
            Surface::EventBody => "ev-dlg-body".into(),
            Surface::EventTracking => "ev-dlg-tracking".into(),
            Surface::RecordingTranscript => "rec-scroll".into(),
            Surface::CalendarGrid => crate::calendar::BODY.into(),
        }
    }

    /// The track's key: the viewport's own, with `-bar` after it (the
    /// transcript's by its pane, its viewport's key being the same in each).
    pub fn track_key(self) -> String {
        format!("{}-bar", self.key().replace('/', "-"))
    }
}

/// What the viewport last reported, shared with its `on_scroll_offset`
/// (which can't reach the state) and read by the poll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    pos: Option<ScrollPos>,
    /// The viewport's height as the view last read its layout.
    height: f32,
    /// The thumb's width as the view last drew it.
    width: f32,
    /// The user moved it since the poll last looked: the offset changed
    /// while the range held.
    scrolled: bool,
}

/// One surface's scrollbar.
pub struct Bar {
    seen: Rc<Cell<Seen>>,
    /// The thumb's rect in the track, and its opacity.
    pub thumb: Live<[f32; 4]>,
    pub opacity: Live<f32>,
    /// When the user last scrolled it, on the poll clock.
    last_scroll: Option<f64>,
    /// The pointer is over the track.
    pub hovered: bool,
    /// While the thumb is dragged: where in it the pointer holds it.
    pub grab: Option<f32>,
    /// The list scrolls: the track is there.
    pub scrollable: bool,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar { seen: Rc::default(), thumb: Live::new([0.0; 4]), opacity: Live::new(0.0), last_scroll: None, hovered: false, grab: None, scrollable: false }
    }
}

impl Bar {
    fn active(&self) -> bool {
        self.hovered || self.grab.is_some()
    }

    /// Where its viewport is scrolled to, as last drawn.
    pub fn pos(&self) -> Option<ScrollPos> {
        self.seen.get().pos
    }

    /// The thumb for what was last seen.
    fn geometry(&self) -> Option<Thumb> {
        let seen = self.seen.get();
        let pos = seen.pos?;
        geometry(seen.height, pos.max[1], pos.offset[1])
    }
}

/// Every surface's scrollbar.
pub struct Scrollbars {
    bars: HashMap<Surface, Bar>,
}

impl Default for Scrollbars {
    fn default() -> Scrollbars {
        Scrollbars { bars: Surface::ALL.into_iter().map(|s| (s, Bar::default())).collect() }
    }
}

impl Scrollbars {
    pub fn get(&self, surface: Surface) -> Option<&Bar> {
        self.bars.get(&surface)
    }

    fn get_mut(&mut self, surface: Surface) -> Option<&mut Bar> {
        self.bars.get_mut(&surface)
    }
}

/// The thumb in a track as tall as its viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Thumb {
    top: f32,
    height: f32,
    /// How far the thumb's top travels.
    travel: f32,
    max: f32,
}

/// The thumb for a viewport `height` points tall scrolled `offset` of
/// `max`; none when it doesn't scroll. Whole points, so a thumb creeping
/// at a fraction of a point a frame (a slow autoscroll) doesn't shimmer.
fn geometry(height: f32, max: f32, offset: f32) -> Option<Thumb> {
    if height <= 0.0 || max <= 0.5 {
        return None;
    }
    let thumb = (height * height / (height + max)).max(THUMB_MIN_H).min(height);
    let travel = (height - thumb).max(0.0);
    let progress = (offset / max).clamp(0.0, 1.0);
    Some(Thumb { top: (travel * progress).round(), height: thumb.round(), travel, max })
}

/// How far down the content a thumb whose top is at `top` puts it.
fn offset_for_top(top: f32, thumb: &Thumb) -> f32 {
    if thumb.travel <= 0.0 {
        return 0.0;
    }
    thumb.max * (top / thumb.travel).clamp(0.0, 1.0)
}

/// The thumb's opacity: solid while hovered or dragged, else held after a
/// scroll `since` seconds ago, then faded.
fn opacity(since: Option<f64>, active: bool) -> f32 {
    if active {
        return 1.0;
    }
    let Some(elapsed) = since else { return 0.0 };
    if elapsed < HOLD {
        return 1.0;
    }
    (1.0 - (elapsed - HOLD) / FADE).clamp(0.0, 1.0) as f32
}

/// The thumb's rect in its track.
fn rect(thumb: &Thumb, width: f32) -> [f32; 4] {
    [TRACK_W - width - TRACK_INSET, thumb.top, width, thumb.height]
}

/// `viewport`, `surface`'s scroll viewport, reporting where it is
/// scrolled to into its scrollbar.
pub fn watch(s: &Teams, surface: Surface, viewport: El) -> El {
    let Some(bar) = s.ui.scrollbars.get(surface) else { return viewport };
    let width = if bar.active() { THUMB_W_ACTIVE } else { THUMB_W };
    let height = rune::memo::layout(&surface.key()).map_or(0.0, |r| r[3]);
    let (seen, thumb, opacity) = (bar.seen.clone(), bar.thumb.clone(), bar.opacity.clone());
    // The view runs again for a resize or a hover: the thumb is put where
    // it belongs now, as the next scroll would.
    let mut now = seen.get();
    (now.height, now.width) = (height, width);
    seen.set(now);
    if let Some(g) = bar.geometry() {
        thumb.set(rect(&g, width));
    }
    viewport.on_scroll_offset(move |at: ScrollPos| {
        let before = seen.get();
        let scrolled = before.pos.is_some_and(|p| (at.offset[1] - p.offset[1]).abs() > 0.5 && (at.max[1] - p.max[1]).abs() <= 0.5);
        seen.set(Seen { pos: Some(at), scrolled: before.scrolled || scrolled, ..before });
        if let Some(g) = geometry(before.height, at.max[1], at.offset[1]) {
            thumb.set(rect(&g, before.width));
        }
        if scrolled {
            opacity.set(1.0);
        }
    })
}

/// `surface`'s track over the right edge of the frame its viewport fills,
/// while the list scrolls: the thumb on it, the pointer over it showing
/// it, a drag of it scrolling.
pub fn track(s: &Teams, surface: Surface) -> Option<El> {
    let bar = s.ui.scrollbars.get(surface).filter(|b| b.scrollable)?;
    let t = Look::current();
    let active = bar.active();
    let width = if active { THUMB_W_ACTIVE } else { THUMB_W };
    // On the Kit's tokens (rune-kit has no scrollbar: gap G12): the thumb
    // its strong edge, under the pointer its faint ink over a track lit as
    // a hovered row is.
    let k = &t.kit;
    let color = if active { k.c.text_faint } else { k.c.border_strong };
    let key = surface.track_key();
    let thumb = el().key(format!("{key}-thumb")).radius(width / 2.0).fill(color).live_rect(&bar.thumb).live_opacity(&bar.opacity).inert();
    let track = el().key(key).pin(None, Some(0.0), Some(0.0), Some(0.0)).w(TRACK_W);
    let track = if active { track.fill(k.c.hover) } else { track };
    Some(
        track
            .child(thumb)
            .on_hover_change(move |s: &mut Teams, inside, _| s.scrollbar_hovered(surface, inside))
            .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.scrollbar_drag(surface, d, tx)),
    )
}

/// `viewport` in a frame (`frame`, sized as the viewport was in its
/// parent; the viewport fills it) with its scrollbar over its right edge.
pub fn framed(s: &Teams, surface: Surface, frame: El, viewport: El) -> El {
    frame.child(watch(s, surface, viewport)).children(track(s, surface))
}

impl Teams {
    fn scrollbar_hovered(&mut self, surface: Surface, inside: bool) {
        if let Some(bar) = self.ui.scrollbars.get_mut(surface) {
            bar.hovered = inside;
            if inside {
                bar.opacity.set(1.0);
            }
        }
    }

    /// A press on the track: on the thumb it is picked up where it was
    /// pressed; on the bare track the thumb is centred there and picked up
    /// by its middle. It follows the pointer until let go.
    fn scrollbar_drag(&mut self, surface: Surface, d: &mut Drag, tx: &mut Tx) {
        let Some(bar) = self.ui.scrollbars.get_mut(surface) else { return };
        let Some(thumb) = bar.geometry() else {
            bar.grab = None;
            return;
        };
        let y = d.start_y + d.dy;
        match d.phase {
            Phase::Down => {
                let on_thumb = y >= thumb.top && y <= thumb.top + thumb.height;
                let grab = if on_thumb { y - thumb.top } else { thumb.height / 2.0 };
                bar.grab = Some(grab);
                bar.opacity.set(1.0);
                if !on_thumb {
                    tx.scroll_to_y(surface.key(), offset_for_top(y - grab, &thumb));
                }
            }
            Phase::Move => {
                if let Some(grab) = bar.grab {
                    tx.scroll_to_y(surface.key(), offset_for_top(y - grab, &thumb));
                }
            }
            Phase::Up => bar.grab = None,
        }
    }

    /// The scrollbars' part of the poll at `t`: a scroll the viewports saw
    /// starts the hold; the thumbs' opacity follows the hold and the fade,
    /// the poll asked back for the fade's frames; a list that starts or
    /// stops scrolling gets or loses its track (whether the view changed).
    pub fn scrollbars_poll(&mut self, t: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        for bar in self.ui.scrollbars.bars.values_mut() {
            let mut seen = bar.seen.get();
            if seen.scrolled {
                seen.scrolled = false;
                bar.seen.set(seen);
                bar.last_scroll = Some(t);
            }
            let scrollable = seen.height > 0.0 && seen.pos.is_some_and(|p| p.max[1] > 0.5);
            if scrollable != bar.scrollable {
                bar.scrollable = scrollable;
                if !scrollable {
                    (bar.hovered, bar.grab) = (false, None);
                }
                changed = true;
            }
            let since = bar.last_scroll.map(|at| t - at);
            bar.opacity.set(opacity(since, bar.active()));
            if bar.active() {
                continue;
            }
            match since {
                // The hold needs no frames, only a wake as the fade begins.
                Some(elapsed) if elapsed < HOLD => tx.wake_after(Duration::from_secs_f64(HOLD - elapsed)),
                Some(elapsed) if elapsed < HOLD + FADE => tx.wake_after(Duration::ZERO),
                _ => {}
            }
        }
        changed
    }

    /// Where `surface`'s viewport is scrolled to, as last drawn.
    pub fn scroll_pos(&self, surface: Surface) -> Option<ScrollPos> {
        self.ui.scrollbars.get(surface).and_then(Bar::pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_rests_hidden_and_shows_held_then_fades_after_a_scroll() {
        assert_eq!(opacity(None, false), 0.0);
        assert_eq!(opacity(Some(0.0), false), 1.0);
        assert_eq!(opacity(Some(HOLD - 0.001), false), 1.0);
        let midway = opacity(Some(HOLD + FADE / 2.0), false);
        assert!((0.4..0.6).contains(&midway), "{midway}");
        assert_eq!(opacity(Some(HOLD + FADE), false), 0.0);
        assert_eq!(opacity(Some(HOLD + FADE * 10.0), true), 1.0, "hovered or dragged: solid");
        assert_eq!(opacity(None, true), 1.0);
    }

    #[test]
    fn the_thumb_maps_offsets_both_ways() {
        assert!(geometry(400.0, 0.0, 0.0).is_none(), "nothing to scroll");
        let g = geometry(400.0, 1200.0, 0.0).unwrap_or_else(|| panic!("scrolls"));
        assert_eq!((g.height, g.travel), (100.0, 300.0));
        let g = geometry(400.0, 1200.0, 600.0).unwrap_or_else(|| panic!("scrolls"));
        assert_eq!(g.top, 150.0);
        assert_eq!(offset_for_top(g.top, &g), 600.0);
        assert_eq!(offset_for_top(-9_999.0, &g), 0.0);
        assert_eq!(offset_for_top(9_999.0, &g), 1200.0);
        let g = geometry(400.0, 100_000.0, 0.0).unwrap_or_else(|| panic!("scrolls"));
        assert_eq!(g.height, THUMB_MIN_H);
        assert_eq!(rect(&g, THUMB_W), [TRACK_W - THUMB_W - TRACK_INSET, 0.0, THUMB_W, THUMB_MIN_H]);
    }
}
