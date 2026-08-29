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
//! - A frame's delta of 0.1 px or less is dropped, as Chromium's fling
//!   controller drops it (`kMinInertialScrollDelta`; cc ignores such deltas
//!   too), so the very lowest speeds move slightly less than the curve says.
//! - Motion is frame-paced: each tick advances by the velocity times the
//!   *typical* frame interval (a running average), never by a long gap. A
//!   dropped frame therefore delays the motion by a frame instead of
//!   jumping to catch up, which at crawl speeds (a pixel every few frames)
//!   is the difference between a steady tick and a visible hitch. Chromium
//!   integrates against wall-clock time, but it also doesn't drop frames.
//! - The applied offset is always a whole device pixel (Chromium snaps
//!   scroll offsets the same way). The fractional position lives in the
//!   session; without this, at crawl speeds text (positioned to a quarter
//!   pixel) and quads (snapped to whole pixels) creep out of step and the
//!   content judders.

use std::time::Instant;

use gpui::{point, px, CursorStyle, Pixels, Point};

use super::scroll_target::{Position, ScrollTarget};

/// Chromium's `kNoMiddleClickAutoscrollRadius`, in CSS px.
pub const DEAD_ZONE: f32 = 15.;
/// Chromium's `kMinInertialScrollDelta` (fling controller) and cc's
/// `kScrollEpsilon`: a frame whose scroll delta is at most this many px is
/// dropped, not carried over, so at the lowest speeds (high refresh rates,
/// pointer just outside the dead zone) nothing moves at all.
const MIN_FRAME_DELTA: f32 = 0.1;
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
    handle: ScrollTarget,
    anchor: Point<Pixels>,
    mouse: Point<Pixels>,
    last_tick: Instant,
    mode: Mode,
    /// Exact (fractional) vertical offset the session has scrolled to, the
    /// whole-pixel offset last handed to the target, and the logical
    /// position that put it at. When the target is no longer at that
    /// position, someone else moved it and `exact` restarts from wherever
    /// it is now.
    exact: Option<(f32, Pixels, Position)>,
    /// Running average of the interval between ticks (seconds), i.e. the
    /// frame period; caps how far a single tick may advance.
    frame_period: Option<f32>,
}

/// A tick may advance by at most this many typical frame periods.
const MAX_STEP_FRAMES: f32 = 1.25;

impl AutoScroll {
    pub fn start(handle: ScrollTarget, anchor: Point<Pixels>) -> Self {
        Self { handle, anchor, mouse: anchor, last_tick: Instant::now(), mode: Mode::Initial, exact: None, frame_period: None }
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
            // `CursorStyle::AllScroll` is our gpui patch (patches/), the
            // CSS `all-scroll` cursor Chromium shows here.
            CursorStyle::AllScroll
        }
    }

    /// Scroll for the time since the last tick; `scale` is the window's
    /// device scale factor, for pixel snapping. `true` if the offset moved.
    pub fn tick(&mut self, now: Instant, scale: f32) -> bool {
        let dt = now.duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        let v = self.velocity();
        if v == 0. || dt == 0. {
            return false;
        }
        let dt = paced_step(&mut self.frame_period, dt);
        if (v * dt).abs() <= MIN_FRAME_DELTA {
            return false;
        }
        let offset = self.handle.offset();
        let position = self.handle.position();
        let min = -f32::from(self.handle.max_offset().y).max(0.);
        // Still where we left it (by logical position; a list's pixel offset
        // shifts when items above get measured): keep the fraction. Else
        // restart from the current pixel offset.
        let exact = match self.exact {
            Some((exact, applied, at)) if at.same_place(&position) => exact + (f32::from(offset.y) - f32::from(applied)),
            _ => f32::from(offset.y),
        };
        let (exact, applied) = step(exact, v, dt, min, scale);
        if applied == offset.y {
            self.exact = Some((exact, applied, position));
            return false;
        }
        self.handle.set_offset(point(offset.x, applied));
        self.exact = Some((exact, applied, self.handle.position()));
        true
    }
}

/// Fold `dt` into the running frame period and return the step to use:
/// `dt` itself when it's an ordinary frame, else capped at
/// `MAX_STEP_FRAMES` typical periods (a dropped frame delays the motion
/// rather than jumping). Ticks that come faster than usual (an extra
/// render mid-frame) don't drag the average down.
fn paced_step(period: &mut Option<f32>, dt: f32) -> f32 {
    let Some(p) = *period else {
        *period = Some(dt);
        return dt;
    };
    let step = dt.min(p * MAX_STEP_FRAMES);
    if dt <= p * MAX_STEP_FRAMES {
        *period = Some(p * 0.9 + dt * 0.1);
    }
    step
}

/// Advance the exact offset by `-v * dt` (clamped to `[min, 0]`) and snap
/// it to the device pixel grid for display.
fn step(exact: f32, v: f32, dt: f32, min: f32, scale: f32) -> (f32, Pixels) {
    let exact = (exact - v * dt).clamp(min, 0.);
    let applied = px((exact * scale).round() / scale);
    (exact, applied)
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
        let handle = ScrollTarget::Handle(gpui::ScrollHandle::new());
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
    fn offsets_are_snapped_to_device_pixels_without_losing_the_fraction() {
        // 0.3 px per tick at 1x: nothing shows for three ticks, then 1 px.
        let mut exact = 0.;
        let mut shown = Vec::new();
        for _ in 0..4 {
            let (e, a) = step(exact, 30., 0.01, -1000., 1.);
            exact = e;
            shown.push(f32::from(a));
        }
        assert_eq!(shown, vec![-0., -1., -1., -1.]);
        assert!((exact + 1.2).abs() < 1e-5, "{exact}");
        // At 2x the grid is half a logical pixel.
        let (_, a) = step(0., 30., 0.01, -1000., 2.);
        assert_eq!(f32::from(a), -0.5);
        // Clamped at the end of the content.
        let (e, a) = step(-999.9, 1000., 0.1, -1000., 1.);
        assert_eq!((e, f32::from(a)), (-1000., -1000.));
    }

    #[test]
    fn a_late_frame_is_capped_instead_of_catching_up() {
        let mut period = None;
        let f = 1. / 60.;
        for _ in 0..20 {
            assert!((paced_step(&mut period, f) - f).abs() < 1e-6);
        }
        // A frame that arrives two periods late advances by at most 1.25.
        let step = paced_step(&mut period, 2. * f);
        assert!((step - 1.25 * f).abs() < 1e-6, "{step}");
        // ...and doesn't pull the average up.
        assert!((period.unwrap() - f).abs() < 1e-4);
        // A quick extra tick is used as-is.
        assert!((paced_step(&mut period, f / 4.) - f / 4.).abs() < 1e-6);
    }

    #[test]
    fn cursor_follows_direction() {
        let handle = ScrollTarget::Handle(gpui::ScrollHandle::new());
        let mut a = AutoScroll::start(handle, point(px(100.), px(100.)));
        assert_eq!(a.cursor(), CursorStyle::AllScroll);
        a.moved(point(px(100.), px(140.)));
        assert_eq!(a.cursor(), CursorStyle::ResizeDown);
        a.moved(point(px(100.), px(40.)));
        assert_eq!(a.cursor(), CursorStyle::ResizeUp);
    }
}
