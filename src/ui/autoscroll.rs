//! Middle-click autoscroll, matching Chromium (and so Electron) on Linux.
//! Ported from blink's `AutoscrollController` (middle-click parts) and the
//! `FixedVelocityCurve` its synthetic fling runs on:
//!
//! - A middle press on a scroll area starts a session anchored at the press.
//! - Per axis, pointer offsets from the anchor within 15 px count as zero.
//!   Beyond that the speed is `|offset|^2.2 * 0.000008` in the fling's
//!   units, which `FixedVelocityCurve` scales by 5000 per second: about
//!   30 px/s at 20 px, 1000 px/s at 100 px, 4600 px/s at 200 px, no cap.
//! - Modes: the session starts `Initial`; the first time the pointer leaves
//!   the dead zone while the button is held it becomes `Holding`, and then
//!   ends on release. Releasing while still `Initial` makes it `Toggled`
//!   (sticky), which ends on the next press of any button; that press is
//!   consumed.
//! - Chromium draws no anchor marker on Linux; the cursor is the feedback:
//!   `all-scroll` inside the dead zone, `n-resize`/`s-resize` while moving.

use std::time::Instant;

use gpui::{point, px, CursorStyle, Pixels, Point, ScrollHandle};

/// Chromium's `kNoMiddleClickAutoscrollRadius`, in CSS px.
pub const DEAD_ZONE: f32 = 15.;
/// `kExponent` and `kMultiplier` from blink's autoscroll controller, and the
/// `kConstantMultiplier` from `ui::FixedVelocityCurve` (per second).
const EXPONENT: f32 = 2.2;
const MULTIPLIER: f32 = 0.000008;
const PER_SECOND: f32 = 5000.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Pressed, pointer not yet left the dead zone.
    Initial,
    /// Pressed and moved: a drag, ends on release.
    Holding,
    /// Released without moving: sticky until the next press.
    Toggled,
}

pub struct AutoScroll {
    handle: ScrollHandle,
    anchor: Point<Pixels>,
    mouse: Point<Pixels>,
    last_tick: Instant,
    mode: Mode,
}

impl AutoScroll {
    pub fn start(handle: ScrollHandle, anchor: Point<Pixels>) -> Self {
        Self { handle, anchor, mouse: anchor, last_tick: Instant::now(), mode: Mode::Initial }
    }

    /// Whether the middle button is still down.
    pub fn held(&self) -> bool {
        self.mode != Mode::Toggled
    }

    pub fn moved(&mut self, to: Point<Pixels>) {
        self.mouse = to;
        if self.mode == Mode::Initial && self.velocity() != 0. {
            self.mode = Mode::Holding;
        }
    }

    /// The middle button came up. `true` when the session is over (it was a
    /// drag); `false` when it toggles into the sticky mode.
    pub fn released(&mut self) -> bool {
        match self.mode {
            Mode::Initial => {
                self.mode = Mode::Toggled;
                false
            }
            Mode::Holding => true,
            Mode::Toggled => false,
        }
    }

    /// Vertical speed for the current pointer position, px/s, positive
    /// meaning the content moves up (the pointer is below the anchor).
    fn velocity(&self) -> f32 {
        speed(f32::from(self.mouse.y - self.anchor.y))
    }

    /// The cursor Chromium shows for this state.
    pub fn cursor(&self) -> CursorStyle {
        let v = self.velocity();
        if v > 0. {
            CursorStyle::ResizeDown
        } else if v < 0. {
            CursorStyle::ResizeUp
        } else {
            // Chromium: `all-scroll`; gpui has no such style, and this area
            // only scrolls vertically, so the two-headed vertical arrow.
            CursorStyle::ResizeUpDown
        }
    }

    /// Scroll for the time since the last tick. `true` if the offset moved.
    pub fn tick(&mut self, now: Instant) -> bool {
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        let v = self.velocity();
        if v == 0. || dt == 0. {
            return false;
        }
        let offset = self.handle.offset();
        let max = self.handle.max_offset();
        let y = (offset.y - px(v * dt)).clamp(-max.y.max(px(0.)), px(0.));
        if y == offset.y {
            return false;
        }
        self.handle.set_offset(point(offset.x, y));
        true
    }
}

/// Signed scroll speed (px/s) for a pointer `distance` px from the anchor
/// along one axis: Chromium's dead zone, then its power curve.
pub fn speed(distance: f32) -> f32 {
    if distance.abs() <= DEAD_ZONE {
        return 0.;
    }
    distance.abs().powf(EXPONENT) * MULTIPLIER * PER_SECOND * distance.signum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_matches_chromiums_curve() {
        assert_eq!(speed(0.), 0.);
        assert_eq!(speed(15.), 0.);
        assert_eq!(speed(-15.), 0.);
        // 16^2.2 * 0.000008 * 5000 ≈ 18 px/s: it starts as a crawl.
        assert!((speed(16.) - 17.9).abs() < 0.5, "{}", speed(16.));
        assert!((speed(100.) - 1004.8).abs() < 1., "{}", speed(100.));
        assert!((speed(200.) - 4617.).abs() < 5., "{}", speed(200.));
        assert_eq!(speed(-100.), -speed(100.));
    }

    #[test]
    fn release_without_leaving_the_dead_zone_toggles_a_drag_ends() {
        let handle = ScrollHandle::new();
        let mut a = AutoScroll::start(handle.clone(), point(px(100.), px(100.)));
        a.moved(point(px(104.), px(110.)));
        assert!(!a.released(), "still inside the dead zone: sticky");
        assert!(!a.held());
        let mut b = AutoScroll::start(handle, point(px(100.), px(100.)));
        b.moved(point(px(100.), px(160.)));
        b.moved(point(px(100.), px(100.)));
        assert!(b.released(), "left the dead zone once while held: a drag, over on release");
    }

    #[test]
    fn cursor_follows_direction() {
        let handle = ScrollHandle::new();
        let mut a = AutoScroll::start(handle, point(px(100.), px(100.)));
        assert_eq!(a.cursor(), CursorStyle::ResizeUpDown);
        a.moved(point(px(100.), px(140.)));
        assert_eq!(a.cursor(), CursorStyle::ResizeDown);
        a.moved(point(px(100.), px(40.)));
        assert_eq!(a.cursor(), CursorStyle::ResizeUp);
    }
}
