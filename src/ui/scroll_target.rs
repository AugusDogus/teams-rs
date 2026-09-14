//! What the scrolling helpers (wheel easing, middle-click autoscroll, the
//! overlay scrollbar) drive: either a plain scrolled `div`'s [`ScrollHandle`]
//! or a virtualized [`gpui::list`]'s [`ListState`]. Both expose a gpui-style
//! offset (a non-positive `y`, more negative the further down), but a list
//! only knows the height of items it has measured, so its pixel offset can
//! shift under a caller when something above the view gets measured; the
//! helpers therefore detect "someone else moved it" through
//! [`ScrollTarget::position`], a logical position that heights don't affect.

use gpui::{point, px, FollowMode, ListState, Pixels, Point, ScrollHandle};

#[derive(Clone)]
pub enum ScrollTarget {
    Handle(ScrollHandle),
    List(ListState),
}

impl From<&ScrollHandle> for ScrollTarget {
    fn from(h: &ScrollHandle) -> Self {
        ScrollTarget::Handle(h.clone())
    }
}

impl From<&ListState> for ScrollTarget {
    fn from(l: &ListState) -> Self {
        ScrollTarget::List(l.clone())
    }
}

/// Where the target is scrolled to, in terms that don't change when
/// content elsewhere changes size: `(item index, x, y within the item)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Position(usize, Pixels, Pixels);

impl Position {
    /// Whether two positions are the same place, allowing for the way a
    /// list re-expresses a position after layout: a fraction of a pixel of
    /// rounding, or "the end of item n" becoming "the start of item n+1".
    pub fn same_place(&self, other: &Position) -> bool {
        let dx = f32::from(self.1 - other.1).abs();
        let dy = f32::from(self.2 - other.2).abs();
        if self.0 == other.0 {
            return dx < 1.5 && dy < 1.5;
        }
        let (lo, hi) = if self.0 < other.0 { (self, other) } else { (other, self) };
        hi.0 == lo.0 + 1 && hi.2 == px(0.)
    }
}

impl ScrollTarget {
    /// Current offset, gpui style: `y <= 0`.
    pub fn offset(&self) -> Point<Pixels> {
        match self {
            ScrollTarget::Handle(h) => h.offset(),
            ScrollTarget::List(l) => l.scroll_px_offset_for_scrollbar(),
        }
    }

    /// How far the content can scroll (positive). For a list this is from
    /// measured heights plus the size hints of unmeasured items (a whole
    /// chat is loaded with a uniform hint), so it's an estimate that firms
    /// up as items get measured; the list clamps itself at its real ends.
    pub fn max_offset(&self) -> Point<Pixels> {
        match self {
            ScrollTarget::Handle(h) => h.max_offset(),
            ScrollTarget::List(l) => l.max_offset_for_scrollbar(),
        }
    }

    /// Clamp an offset to the scrollable range. Only a `div`'s: a list
    /// clamps itself at its real ends, and its pixel range covers just what
    /// it has measured (items above the view get measured as the scroll
    /// reaches them), so clamping to it would stop an animation at the edge
    /// of the measured part rather than at the content's top.
    pub fn clamp(&self, offset: Point<Pixels>) -> Point<Pixels> {
        match self {
            ScrollTarget::Handle(h) => {
                let max = h.max_offset();
                point(
                    offset.x.clamp(-max.x.max(px(0.)), px(0.)),
                    offset.y.clamp(-max.y.max(px(0.)), px(0.)),
                )
            }
            ScrollTarget::List(_) => offset,
        }
    }

    /// Scrolled to the very top of the content.
    pub fn at_top(&self) -> bool {
        match self {
            ScrollTarget::Handle(h) => h.offset().y >= px(0.),
            ScrollTarget::List(l) => {
                let top = l.logical_scroll_top();
                top.item_ix == 0 && top.offset_in_item <= px(0.)
            }
        }
    }

    /// Scrolled to the very end of the content.
    pub fn at_end(&self) -> bool {
        match self {
            ScrollTarget::Handle(h) => -h.offset().y >= h.max_offset().y,
            ScrollTarget::List(l) => l.is_following_tail() || Self::list_at_end(l, l.scroll_px_offset_for_scrollbar().y),
        }
    }

    /// The scrolled element's on-screen bounds.
    pub fn viewport(&self) -> gpui::Bounds<Pixels> {
        match self {
            ScrollTarget::Handle(h) => h.bounds(),
            ScrollTarget::List(l) => l.viewport_bounds(),
        }
    }

    /// Scroll to an absolute offset (`y <= 0`). For a list this is applied
    /// as a delta from the current position, so it stays correct while
    /// heights are still being learned.
    pub fn set_offset(&self, offset: Point<Pixels>) {
        match self {
            ScrollTarget::Handle(h) => h.set_offset(offset),
            ScrollTarget::List(l) => {
                let current = l.scroll_px_offset_for_scrollbar().y;
                // Whole pixels only: the list re-expresses fractional
                // positions after layout, which would read as an external
                // move. And a list that is following its tail resumes
                // following whenever it ends up within a pixel of the end,
                // so the first step away from the end has to clear that;
                // smaller ones wait for the animation to catch up.
                let wanted = px(f32::from(offset.y).round());
                if wanted == current || (l.is_following_tail() && wanted - current < px(2.)) {
                    return;
                }
                if Self::list_at_end(l, wanted) {
                    // The end proper, and keep following new messages.
                    l.set_follow_mode(FollowMode::Tail);
                    return;
                }
                // Not `ListState::scroll_by`: at the end of a bottom-aligned
                // list it measures from the content's total height rather
                // than the last scroll position, and lands past the end. The
                // scrollbar entry point maps an absolute offset correctly.
                l.set_offset_from_scrollbar(point(offset.x, wanted));
            }
        }
    }

    /// The end proper: a list resumes following its tail (which also
    /// clears whatever its estimated range fell short by), a `div` goes
    /// to its maximum.
    pub fn go_to_end(&self) {
        match self {
            ScrollTarget::Handle(h) => {
                let o = h.offset();
                h.set_offset(point(o.x, -h.max_offset().y));
            }
            ScrollTarget::List(l) => l.set_follow_mode(FollowMode::Tail),
        }
    }

    /// Scroll by a delta in offset space (negative moves the content up).
    pub fn scroll_by(&self, delta_y: Pixels) {
        match self {
            ScrollTarget::Handle(h) => {
                let o = h.offset();
                h.set_offset(point(o.x, o.y + delta_y));
            }
            ScrollTarget::List(l) => {
                let o = l.scroll_px_offset_for_scrollbar();
                self.set_offset(point(o.x, o.y + delta_y));
                let _ = l;
            }
        }
    }

    pub fn position(&self) -> Position {
        match self {
            ScrollTarget::Handle(h) => {
                let o = h.offset();
                Position(0, o.x, o.y)
            }
            ScrollTarget::List(l) => {
                let top = l.logical_scroll_top();
                Position(top.item_ix, px(0.), top.offset_in_item)
            }
        }
    }

    /// The scrollbar is being dragged: a list freezes its content height
    /// for the duration so the thumb maps consistently.
    pub fn drag_started(&self) {
        if let ScrollTarget::List(l) = self {
            l.scrollbar_drag_started();
        }
    }

    pub fn drag_ended(&self) {
        if let ScrollTarget::List(l) = self {
            l.scrollbar_drag_ended();
        }
    }

    /// Absolute scroll for the scrollbar's thumb, which maps its track to
    /// the (possibly frozen) content height.
    pub fn set_offset_from_scrollbar(&self, offset: Point<Pixels>) {
        match self {
            ScrollTarget::Handle(h) => h.set_offset(offset),
            ScrollTarget::List(l) => {
                if Self::list_at_end(l, offset.y) {
                    l.set_follow_mode(FollowMode::Tail);
                } else {
                    l.set_offset_from_scrollbar(offset);
                }
            }
        }
    }

    /// Whether an offset means "the end" of a list. The list's own range
    /// includes its padding, which `max_offset_for_scrollbar` leaves out,
    /// so an offset at our maximum would otherwise stop a few pixels short
    /// of the end and never resume following the tail.
    fn list_at_end(l: &ListState, offset_y: Pixels) -> bool {
        let max = l.max_offset_for_scrollbar().y;
        max > px(0.) && -offset_y >= max - px(2.)
    }
}
