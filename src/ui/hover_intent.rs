//! Hover intent for a floating panel that an anchor opens by being hovered:
//! the reactor bar over a message bubble, the "Seen by" list over a
//! receipt. The panel stays while the pointer is on the anchor or on the
//! panel, survives a short grace after leaving either (so the pointer can
//! travel across a gap onto the panel), and can be pinned open by an overlay
//! it spawned (a menu whose scrim takes the pointer). Painted bounds of the
//! anchor and panel let a motionless pointer be accounted for, since hover
//! events fire only on transitions.
//!
//! Callers keep the panel inside its scroll container's clip (not deferred)
//! and pass that container's bounds as the clip here, so a panel that would
//! be drawn under a header can't be hovered through it either.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{AnyElement, Bounds, IntoElement, Pixels, Point, Styled};

/// Painted bounds of an element, recorded each frame by [`zone_recorder`].
pub type Zone = Rc<Cell<Option<Bounds<Pixels>>>>;

/// An invisible child that records its parent's painted bounds into `zone`.
pub fn zone_recorder(zone: &Zone) -> AnyElement {
    let zone = zone.clone();
    gpui::canvas(|_, _, _| (), move |bounds, _, _, _| zone.set(Some(bounds)))
        .absolute()
        .inset_0()
        .into_any_element()
}

/// What a per-frame [`HoverIntent::tick`] asks of the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    /// Nothing to do.
    Idle,
    /// A grace window is running: draw again next frame to check it.
    Waiting,
    /// The grace ran out: the panel closes now.
    Closed,
}

pub struct HoverIntent {
    /// How long the pointer may be off both before the panel closes.
    grace: Duration,
    /// The pointer is over the anchor, as last reported.
    anchor: bool,
    /// The pointer is over the panel itself.
    panel: bool,
    /// When the pointer left both (the grace window's start).
    gone_at: Option<Instant>,
    /// Last tick's pinned state, to notice an overlay closing.
    pinned_last: bool,
    pub anchor_zone: Zone,
    pub panel_zone: Zone,
}

impl Default for HoverIntent {
    fn default() -> Self {
        Self {
            grace: Self::GRACE,
            anchor: false,
            panel: false,
            gone_at: None,
            pinned_last: false,
            anchor_zone: Zone::default(),
            panel_zone: Zone::default(),
        }
    }
}

impl HoverIntent {
    /// The default grace: long enough for the pointer to cross a gap onto a
    /// panel that sticks out past its anchor.
    pub const GRACE: Duration = Duration::from_millis(250);

    /// A shorter (or longer) grace: a panel that touches its anchor needs
    /// almost none.
    pub fn with_grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    /// The panel should be showing: the pointer is on the anchor or the
    /// panel, or has only just left.
    pub fn is_open(&self) -> bool {
        self.anchor || self.panel || self.gone_at.is_some()
    }

    pub fn on_panel(&self) -> bool {
        self.panel
    }

    /// A grace window is running.
    pub fn leaving(&self) -> bool {
        self.gone_at.is_some()
    }

    /// Forget the pointer (the anchor changed under it); zones are kept,
    /// they are re-recorded every frame.
    pub fn reset(&mut self) {
        self.anchor = false;
        self.panel = false;
        self.gone_at = None;
    }

    /// The pointer entered or left the anchor. Also call with `true` on
    /// every move over it: hover events fire only on transitions, so a
    /// return from the panel to the anchor (which never un-hovered) needs
    /// the moves to re-arm. Returns whether a redraw is due.
    pub fn note_anchor(&mut self, hovered: bool, pinned: bool) -> bool {
        if hovered {
            let changed = !self.anchor || self.gone_at.is_some();
            self.anchor = true;
            self.gone_at = None;
            changed
        } else {
            self.anchor = false;
            if !self.panel && self.gone_at.is_none() && !pinned {
                self.gone_at = Some(Instant::now());
                true
            } else {
                false
            }
        }
    }

    /// The pointer entered or left the panel. While on it, the panel stays
    /// regardless of the anchor. Returns whether a redraw is due.
    pub fn note_panel(&mut self, hovered: bool, pinned: bool) -> bool {
        let before = (self.panel, self.gone_at.is_some());
        self.panel = hovered;
        if hovered {
            self.gone_at = None;
        } else if self.gone_at.is_none() && !pinned {
            // Grace; cancelled by the next move over the anchor or the panel.
            self.gone_at = Some(Instant::now());
        }
        before != (self.panel, self.gone_at.is_some())
    }

    /// Whether the pointer sits over the anchor or the panel by their last
    /// painted bounds, within `clip` (the scroll container) when given.
    pub fn pointer_in_zone(&self, pointer: Point<Pixels>, clip: Option<Bounds<Pixels>>) -> bool {
        if clip.is_some_and(|c| !c.contains(&pointer)) {
            return false;
        }
        self.anchor_zone.get().is_some_and(|b| b.contains(&pointer))
            || self.panel_zone.get().is_some_and(|b| b.contains(&pointer))
    }

    /// Once per frame. `pinned`: an overlay the panel opened is up, which
    /// holds the panel; when that closes, a pointer resting on the anchor or
    /// panel keeps it (no move, so no hover event will say so) and one
    /// elsewhere starts the grace. A running grace ends early if the pointer
    /// is back in the zone, and closes the panel once it runs out.
    pub fn tick(&mut self, pinned: bool, pointer: Point<Pixels>, clip: Option<Bounds<Pixels>>) -> Tick {
        let in_zone = self.pointer_in_zone(pointer, clip);
        if self.pinned_last && !pinned && self.gone_at.is_none() {
            if in_zone {
                self.panel = self.panel_zone.get().is_some_and(|b| b.contains(&pointer));
            } else {
                self.gone_at = Some(Instant::now());
            }
        }
        self.pinned_last = pinned;
        let Some(gone) = self.gone_at else {
            return Tick::Idle;
        };
        if pinned || in_zone {
            self.gone_at = None;
            Tick::Idle
        } else if gone.elapsed() > self.grace {
            self.reset();
            Tick::Closed
        } else {
            Tick::Waiting
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn far() -> Point<Pixels> {
        point(px(-1.), px(-1.))
    }

    #[test]
    fn leaving_the_anchor_starts_a_grace_that_the_panel_cancels() {
        let mut h = HoverIntent::default();
        assert!(h.note_anchor(true, false));
        assert!(h.is_open());
        assert!(h.note_anchor(false, false));
        assert!(h.leaving() && h.is_open());
        assert_eq!(h.tick(false, far(), None), Tick::Waiting);
        assert!(h.note_panel(true, false));
        assert!(!h.leaving() && h.is_open());
        assert!(h.note_panel(false, false));
        assert!(h.leaving());
    }

    #[test]
    fn the_grace_closes_the_panel_once_it_runs_out() {
        let mut h = HoverIntent::default();
        h.note_anchor(true, false);
        h.note_anchor(false, false);
        h.gone_at = Some(Instant::now() - HoverIntent::GRACE - Duration::from_millis(1));
        assert_eq!(h.tick(false, far(), None), Tick::Closed);
        assert!(!h.is_open());
    }

    #[test]
    fn a_resting_pointer_in_the_zone_keeps_the_panel_when_an_overlay_closes() {
        let mut h = HoverIntent::default();
        h.note_anchor(true, false);
        h.anchor_zone.set(Some(Bounds::new(point(px(0.), px(0.)), size(px(100.), px(50.)))));
        h.panel_zone.set(Some(Bounds::new(point(px(0.), px(-30.)), size(px(100.), px(30.)))));
        // The overlay opens; the pointer leaves for its scrim: no grace.
        assert_eq!(h.tick(true, point(px(200.), px(200.)), None), Tick::Idle);
        assert!(!h.note_anchor(false, true));
        assert!(!h.leaving());
        // It closes with the pointer on the panel: the panel stays, hovered.
        assert_eq!(h.tick(false, point(px(10.), px(-10.)), None), Tick::Idle);
        assert!(h.on_panel() && h.is_open());
        // Closing with the pointer elsewhere starts the grace instead.
        h.tick(true, far(), None);
        assert_eq!(h.tick(false, far(), None), Tick::Waiting);
    }

    #[test]
    fn the_zone_stops_at_the_clip() {
        let mut h = HoverIntent::default();
        h.anchor_zone.set(Some(Bounds::new(point(px(0.), px(-40.)), size(px(100.), px(80.)))));
        let clip = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(100.)));
        assert!(h.pointer_in_zone(point(px(10.), px(-10.)), None));
        assert!(!h.pointer_in_zone(point(px(10.), px(-10.)), Some(clip)));
        assert!(h.pointer_in_zone(point(px(10.), px(10.)), Some(clip)));
        h.reset();
    }
}
