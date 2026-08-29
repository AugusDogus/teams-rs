//! Middle-click autoscroll, as in Chromium/Electron: a middle click on a
//! scroll area drops an anchor; the area then scrolls by itself, faster the
//! further the pointer is from the anchor, until the session ends.
//!
//! Two ways to use it, both Chromium's: hold the middle button and drag
//! (the session ends on release), or click and release without moving (the
//! session sticks until any button is clicked).

use std::time::Instant;

use gpui::{point, px, Pixels, Point, ScrollHandle};

/// Pointer distance from the anchor (px) within which nothing scrolls.
const DEAD_ZONE: f32 = 8.;
/// Ceiling on the scroll speed, px/s.
const MAX_SPEED: f32 = 4000.;
/// A press shorter than this that moved less than `CLICK_SLOP` is a click
/// (sticky session), not a drag.
const CLICK_MS: u128 = 300;
const CLICK_SLOP: f32 = 5.;

pub struct AutoScroll {
    handle: ScrollHandle,
    anchor: Point<Pixels>,
    mouse: Point<Pixels>,
    started: Instant,
    last_tick: Instant,
    /// The middle button is still down (drag mode, or a click in progress).
    held: bool,
}

impl AutoScroll {
    pub fn start(handle: ScrollHandle, anchor: Point<Pixels>) -> Self {
        let now = Instant::now();
        Self { handle, anchor, mouse: anchor, started: now, last_tick: now, held: true }
    }

    pub fn anchor(&self) -> Point<Pixels> {
        self.anchor
    }

    pub fn held(&self) -> bool {
        self.held
    }

    pub fn moved(&mut self, to: Point<Pixels>) {
        self.mouse = to;
    }

    /// The middle button came up. `true` when the session is over (it was a
    /// drag); `false` when it was a click and the session sticks.
    pub fn released(&mut self) -> bool {
        self.held = false;
        let quick = self.started.elapsed().as_millis() < CLICK_MS;
        let dx = f32::from(self.mouse.x - self.anchor.x);
        let dy = f32::from(self.mouse.y - self.anchor.y);
        let still = (dx * dx + dy * dy).sqrt() < CLICK_SLOP;
        !(quick && still)
    }

    /// Scroll for the time since the last tick. `true` if the offset moved.
    pub fn tick(&mut self, now: Instant) -> bool {
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        let v = speed(f32::from(self.mouse.y - self.anchor.y));
        if v == 0. || dt == 0. {
            return false;
        }
        let offset = self.handle.offset();
        let max = self.handle.max_offset();
        // Pointer below the anchor scrolls the content up (offset goes more
        // negative), like dragging the page the other way.
        let y = (offset.y - px(v * dt)).clamp(-max.y.max(px(0.)), px(0.));
        if y == offset.y {
            return false;
        }
        self.handle.set_offset(point(offset.x, y));
        true
    }
}

/// Signed scroll speed (px/s) for a pointer `distance` px from the anchor:
/// nothing inside the dead zone, then growing a little faster than linearly
/// so small offsets crawl and big ones fly.
pub fn speed(distance: f32) -> f32 {
    let d = distance.abs();
    if d <= DEAD_ZONE {
        return 0.;
    }
    ((d - DEAD_ZONE).powf(1.3) * 4.).min(MAX_SPEED) * distance.signum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_has_a_dead_zone_and_grows_with_distance() {
        assert_eq!(speed(0.), 0.);
        assert_eq!(speed(5.), 0.);
        assert_eq!(speed(-5.), 0.);
        assert!(speed(20.) > 0. && speed(20.) < 150.);
        assert!(speed(100.) > speed(20.) * 3.);
        assert_eq!(speed(-100.), -speed(100.));
        assert_eq!(speed(10_000.), MAX_SPEED);
    }

    #[test]
    fn quick_still_release_sticks_and_a_drag_ends() {
        let handle = ScrollHandle::new();
        let mut a = AutoScroll::start(handle.clone(), point(px(100.), px(100.)));
        assert!(!a.released(), "a click should leave the session running");
        assert!(!a.held());
        let mut b = AutoScroll::start(handle, point(px(100.), px(100.)));
        b.moved(point(px(100.), px(160.)));
        assert!(b.released(), "a drag should end on release");
    }
}
