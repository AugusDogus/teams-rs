//! Eased wheel scrolling. gpui applies each wheel notch to a `ScrollHandle`
//! instantly (its own handler runs before any listener), which reads as a
//! jump per notch on a mouse wheel. [`SmoothScroll`] takes that new offset as
//! the target, puts the handle back where it was last drawn, and moves it
//! toward the target a little every frame.

use std::time::Instant;

use gpui::{point, px, Pixels, Point, ScrollHandle};

/// Time constant of the ease: ~63% of the remaining distance per `TAU`.
const TAU_SECS: f32 = 0.09;

#[derive(Default)]
pub struct SmoothScroll {
    /// Offset as last drawn (what the handle held after our last tick).
    shown: Option<Point<Pixels>>,
    /// Where the wheel wants to be, while an ease is in flight.
    target: Option<Point<Pixels>>,
    last_tick: Option<Instant>,
}

impl SmoothScroll {
    /// Call from the container's `on_scroll_wheel` listener, after gpui has
    /// applied the delta to `handle`.
    pub fn on_wheel(&mut self, handle: &ScrollHandle) {
        let after = handle.offset();
        let shown = self.shown.unwrap_or(after);
        let delta = after - shown;
        // Accumulate onto an in-flight target so quick notches add up, and
        // let the handle clamp the sum to the scrollable range.
        let wanted = self.target.unwrap_or(shown) + delta;
        handle.set_offset(wanted);
        let target = handle.offset();
        handle.set_offset(shown);
        self.target = Some(target);
        self.last_tick = Some(Instant::now());
    }

    /// Call once per render. Moves the handle toward the target; returns
    /// `true` while an ease is still in flight (request another frame).
    pub fn tick(&mut self, handle: &ScrollHandle) -> bool {
        let Some(target) = self.target else {
            self.shown = Some(handle.offset());
            return false;
        };
        let now = Instant::now();
        let dt = self.last_tick.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(0.016).min(0.1);
        self.last_tick = Some(now);
        let cur = handle.offset();
        let k = 1.0 - (-dt / TAU_SECS).exp();
        let next = point(
            cur.x + (target.x - cur.x) * k,
            cur.y + (target.y - cur.y) * k,
        );
        let remaining = (target.y - next.y).abs() + (target.x - next.x).abs();
        if remaining < px(0.5) {
            handle.set_offset(target);
            self.shown = Some(target);
            self.target = None;
            false
        } else {
            handle.set_offset(next);
            self.shown = Some(next);
            true
        }
    }
}
