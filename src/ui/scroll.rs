//! Wheel scrolling that feels like Chromium's (so like Electron Teams):
//! a port of the compositor's `cc::ScrollOffsetAnimationCurve` for mouse
//! wheels, driven from gpui's `ScrollHandle`.
//!
//! What Chromium does for a discrete wheel notch (`ScrollType::kMouseWheel`):
//! - the notch is 120 px (`MouseWheelEvent::kWheelDelta`, X11 and Wayland);
//! - the offset animates to the target on an ease-in-out cubic bezier
//!   (0.42, 0, 0.58, 1) whose duration shrinks with distance
//!   (`DurationBehavior::kInverseDelta`: 12 frames at ≤120 px down to 6 at
//!   ≥480 px, at 60 fps, so 200 ms for one notch);
//! - a notch during the animation retargets from the current position to
//!   `old target + delta`, with the bezier's first control point re-sloped so
//!   the velocity carries over, and the duration bounded by how long the
//!   current velocity would need to cover the new distance;
//! - precise deltas (trackpads, high-resolution mice) are never animated.
//!
//! Measured against Edge on this machine before writing this: one notch
//! scrolls 120 px in ~190 ms with the symmetric ease (60 px at 100 ms); three
//! notches 45 ms apart end at 360 px after ~270 ms with no reversal.
//!
//! gpui applies each wheel delta to the handle before any listener runs, so
//! `on_wheel` puts the handle back where it was drawn and takes over.
//!
//! Trackpad swipes keep going after the fingers lift: see [`super::fling`].

use std::time::Instant;

use gpui::{point, px, Pixels, Point, ScrollDelta, ScrollWheelEvent, Size, TouchPhase};

use super::fling;
use super::scroll_target::{Position, ScrollTarget};

/// Chromium's `MouseWheelEvent::kWheelDelta`: pixels per wheel notch.
const WHEEL_DELTA_PX: f32 = 120.0;
/// gpui reports one notch as this many lines (`SCROLL_LINES` in its Linux
/// backends).
const GPUI_LINES_PER_NOTCH: f32 = 3.0;

// `cc/animation/scroll_offset_animation_curve.cc`
const DURATION_DIVISOR: f64 = 60.0;
const INVERSE_DELTA_RAMP_START_PX: f64 = 120.0;
const INVERSE_DELTA_RAMP_END_PX: f64 = 480.0;
const INVERSE_DELTA_MIN_DURATION: f64 = 6.0;
const INVERSE_DELTA_MAX_DURATION: f64 = 12.0;
const INVERSE_DELTA_SLOPE: f64 =
    (INVERSE_DELTA_MIN_DURATION - INVERSE_DELTA_MAX_DURATION) / (INVERSE_DELTA_RAMP_END_PX - INVERSE_DELTA_RAMP_START_PX);
const INVERSE_DELTA_OFFSET: f64 = INVERSE_DELTA_MAX_DURATION - INVERSE_DELTA_RAMP_START_PX * INVERSE_DELTA_SLOPE;
const EPSILON: f64 = 0.01;
/// `kEaseInOutControlPoints`.
const EASE_IN_OUT: (f64, f64, f64, f64) = (0.42, 0.0, 0.58, 1.0);

/// `ui/gfx/geometry/cubic_bezier.cc`: solve y for x on a CSS cubic bezier.
pub(super) struct CubicBezier {
    ax: f64,
    bx: f64,
    cx: f64,
    ay: f64,
    by: f64,
    cy: f64,
    spline: [f64; 11],
}

impl CubicBezier {
    const BEZIER_EPSILON: f64 = 1e-7;
    const MAX_NEWTON_ITERATIONS: usize = 4;

    pub(super) fn new(p1x: f64, p1y: f64, p2x: f64, p2y: f64) -> Self {
        let cx = 3.0 * p1x;
        let bx = 3.0 * (p2x - p1x) - cx;
        let ax = 1.0 - cx - bx;
        let cy = 3.0 * p1y;
        let by = 3.0 * (p2y - p1y) - cy;
        let ay = 1.0 - cy - by;
        let mut b = Self { ax, bx, cx, ay, by, cy, spline: [0.0; 11] };
        let delta_t = 1.0 / (b.spline.len() as f64 - 1.0);
        for i in 0..b.spline.len() {
            b.spline[i] = b.sample_x(i as f64 * delta_t);
        }
        b
    }

    fn sample_x(&self, t: f64) -> f64 {
        ((self.ax * t + self.bx) * t + self.cx) * t
    }

    fn sample_y(&self, t: f64) -> f64 {
        ((self.ay * t + self.by) * t + self.cy) * t
    }

    fn sample_dx(&self, t: f64) -> f64 {
        (3.0 * self.ax * t + 2.0 * self.bx) * t + self.cx
    }

    fn sample_dy(&self, t: f64) -> f64 {
        (3.0 * self.ay * t + 2.0 * self.by) * t + self.cy
    }

    /// `SolveCurveX`: t for a given x (spline guess, Newton, then bisection).
    fn solve_curve_x(&self, x: f64, epsilon: f64) -> f64 {
        let mut t0 = 0.0;
        let mut t1 = 1.0;
        let mut t2 = x;
        let delta_t = 1.0 / (self.spline.len() as f64 - 1.0);
        for i in 1..self.spline.len() {
            if x <= self.spline[i] {
                t1 = delta_t * i as f64;
                t0 = t1 - delta_t;
                t2 = t0 + (t1 - t0) * (x - self.spline[i - 1]) / (self.spline[i] - self.spline[i - 1]);
                break;
            }
        }
        let newton_epsilon = Self::BEZIER_EPSILON.min(epsilon);
        let mut x2 = 0.0;
        for _ in 0..Self::MAX_NEWTON_ITERATIONS {
            x2 = self.sample_x(t2) - x;
            if x2.abs() < newton_epsilon {
                return t2;
            }
            let d2 = self.sample_dx(t2);
            if d2.abs() < Self::BEZIER_EPSILON {
                break;
            }
            t2 -= x2 / d2;
        }
        if x2.abs() < epsilon {
            return t2;
        }
        while t0 < t1 {
            let x2 = self.sample_x(t2);
            if (x2 - x).abs() < epsilon {
                return t2;
            }
            if x > x2 {
                t0 = t2;
            } else {
                t1 = t2;
            }
            t2 = (t1 + t0) * 0.5;
        }
        t2
    }

    /// `Solve`: y at x, for x in [0, 1].
    pub(super) fn solve(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        self.sample_y(self.solve_curve_x(x, Self::BEZIER_EPSILON))
    }

    /// `Slope`: dy/dx at x.
    fn slope(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        let t = self.solve_curve_x(x, Self::BEZIER_EPSILON);
        let dx = self.sample_dx(t);
        let dy = self.sample_dy(t);
        if dx == 0.0 && dy == 0.0 {
            return 0.0;
        }
        let s = dy / dx;
        if s.is_finite() {
            s
        } else if s > 0.0 {
            f64::MAX
        } else {
            f64::MIN
        }
    }
}

fn ease_in_out(slope: Option<f64>) -> CubicBezier {
    let (x1, y1, x2, y2) = EASE_IN_OUT;
    match slope {
        // `EaseInOutWithInitialSlope`: scale the first control point by the slope.
        Some(s) => CubicBezier::new(x1, x1 * s.clamp(-1000.0, 1000.0), x2, y2),
        None => CubicBezier::new(x1, y1, x2, y2),
    }
}

fn maximum_dimension(d: Point<f64>) -> f64 {
    if d.x.abs() > d.y.abs() {
        d.x
    } else {
        d.y
    }
}

/// `cc::ScrollOffsetAnimationCurve` for `kMouseWheel` / `kInverseDelta`.
/// How long the "Scroll to end" glide takes, whatever the distance.
const GLIDE_TO_END_SECS: f64 = 0.35;

struct Curve {
    initial: Point<f64>,
    target: Point<f64>,
    timing: CubicBezier,
    /// Seconds, on the curve's own clock (`started`).
    total_duration: f64,
    last_retarget: f64,
    started: Instant,
}

impl Curve {
    /// The offsets it runs between moved by `dy` while nothing scrolled
    /// (content spliced in above the view).
    fn shift(&mut self, dy: f64) {
        self.initial.y += dy;
        self.target.y += dy;
    }

    fn new(initial: Point<f64>, target: Point<f64>, now: Instant) -> Self {
        let delta = point(target.x - initial.x, target.y - initial.y);
        Self {
            initial,
            target,
            timing: ease_in_out(None),
            total_duration: Self::segment_duration(delta),
            last_retarget: 0.0,
            started: now,
        }
    }

    /// `EaseInOutSegmentDuration` with `kInverseDelta`.
    fn segment_duration(delta: Point<f64>) -> f64 {
        let frames = (INVERSE_DELTA_OFFSET + maximum_dimension(delta).abs() * INVERSE_DELTA_SLOPE)
            .clamp(INVERSE_DELTA_MIN_DURATION, INVERSE_DELTA_MAX_DURATION);
        frames / DURATION_DIVISOR
    }

    fn t(&self, now: Instant) -> f64 {
        now.duration_since(self.started).as_secs_f64()
    }

    /// `GetValue`.
    fn value(&self, t: f64) -> Point<f64> {
        let duration = self.total_duration - self.last_retarget;
        let t = t - self.last_retarget;
        if duration == 0.0 || t >= duration {
            return self.target;
        }
        if t <= 0.0 {
            return self.initial;
        }
        let progress = self.timing.solve(t / duration);
        point(
            self.initial.x + (self.target.x - self.initial.x) * progress,
            self.initial.y + (self.target.y - self.initial.y) * progress,
        )
    }

    fn finished(&self, t: f64) -> bool {
        t >= self.total_duration
    }

    /// `CalculateVelocity`: px/s along the dominant axis.
    fn velocity(&self, t: f64) -> f64 {
        let duration = self.total_duration - self.last_retarget;
        let slope = self.timing.slope((t - self.last_retarget) / duration);
        let delta = point(self.target.x - self.initial.x, self.target.y - self.initial.y);
        slope * (maximum_dimension(delta) / duration)
    }

    /// `VelocityBasedDurationBound`.
    fn velocity_bound(velocity: f64, new_delta: Point<f64>) -> f64 {
        let dim = maximum_dimension(new_delta);
        if dim.abs() < EPSILON {
            return 0.0;
        }
        if velocity.abs() < EPSILON {
            return f64::MAX;
        }
        let bound = (dim / velocity) * 2.5;
        if bound < 0.0 {
            f64::MAX
        } else {
            bound
        }
    }

    /// `UpdateTarget` (ease-in-out branch, no event delay).
    fn update_target(&mut self, t: f64, new_target: Point<f64>) {
        let t = t.max(self.last_retarget);
        let same = point(self.target.x - new_target.x, self.target.y - new_target.y);
        if maximum_dimension(same).abs() < EPSILON {
            self.target = new_target;
            return;
        }
        let current = self.value(t);
        let new_delta = point(new_target.x - current.x, new_target.y - current.y);
        if maximum_dimension(new_delta).abs() < EPSILON {
            self.last_retarget = t;
            self.total_duration = t;
            self.target = new_target;
            return;
        }
        let old_duration = self.total_duration - self.last_retarget;
        if old_duration == 0.0 {
            self.total_duration = Self::segment_duration(new_delta);
            self.target = new_target;
            return;
        }
        let velocity = self.velocity(t);
        let new_duration = Self::segment_duration(new_delta).min(Self::velocity_bound(velocity, new_delta));
        if new_duration < EPSILON {
            self.target = new_target;
            self.total_duration = t;
            return;
        }
        // Re-slope the curve so the old velocity carries into the new segment.
        let new_slope = velocity * (new_duration / maximum_dimension(new_delta));
        self.timing = ease_in_out(Some(new_slope));
        self.initial = current;
        self.target = new_target;
        self.total_duration = t + new_duration;
        self.last_retarget = t;
    }
}

fn to_f64(p: Point<Pixels>) -> Point<f64> {
    point(f64::from(f32::from(p.x)), f64::from(f32::from(p.y)))
}

fn to_px(p: Point<f64>) -> Point<Pixels> {
    point(px(p.x as f32), px(p.y as f32))
}

#[derive(Default)]
pub struct SmoothScroll {
    /// Offset as last drawn (what the target held after our last tick),
    /// with the logical position it corresponded to.
    shown: Option<(Point<Pixels>, Position)>,
    curve: Option<Curve>,
    /// Trackpad momentum in flight.
    fling: Option<fling::Curve>,
    finger: fling::Sampler,
    booster: fling::Booster,
    /// The running curve is a glide to the end: when it is over, land at
    /// the end proper (a list's range is an estimate until every item has
    /// been measured, so the curve's target can fall short of it).
    to_end: bool,
}

impl SmoothScroll {
    /// Call from the container's `on_scroll_wheel` listener. `gpui_applied`
    /// says whether gpui already scrolled precise (pixel) deltas into the
    /// target itself, as a scrolled `div` does; a list we intercept ahead of
    /// gets them applied here. `window` is the window's size: a fling is
    /// capped at three window heights, like Chromium's root viewport.
    /// "Scroll to end": glide from where the view is to the end of the
    /// content over a fixed, short time, the way T3 Code's list animates
    /// its scroll to end, instead of jumping there.
    pub fn glide_to_end(&mut self, handle: &ScrollTarget) {
        let now = Instant::now();
        self.fling = None;
        self.booster.reset();
        let shown = handle.clamp(self.shown.map(|(s, _)| s).unwrap_or_else(|| handle.offset()));
        let target = point(shown.x, -handle.max_offset().y);
        if to_px(to_f64(shown)) == to_px(to_f64(target)) {
            handle.go_to_end();
            return;
        }
        let mut curve = Curve::new(to_f64(shown), to_f64(target), now);
        curve.total_duration = GLIDE_TO_END_SECS;
        self.curve = Some(curve);
        self.to_end = true;
        self.shown = Some((shown, handle.position()));
    }

    /// Glide the view down by `dy` (up when negative) over the same short
    /// time as the glide to the end: a jump to a message whose place is
    /// known, rather than a cut to it. It starts from where the target is
    /// now, so a cut made just before it (to a screen above a far message)
    /// is taken as the start, not as a move that cancels the glide.
    pub fn glide_by(&mut self, handle: &ScrollTarget, dy: Pixels) {
        let now = Instant::now();
        self.fling = None;
        self.booster.reset();
        self.to_end = false;
        let shown = handle.clamp(handle.offset());
        let target = handle.clamp(point(shown.x, shown.y - dy));
        if to_px(to_f64(shown)) == to_px(to_f64(target)) {
            return;
        }
        log::trace!("glide by {dy:?}: from {:?} to {:?}, at {:?}", shown.y, target.y, handle.position());
        let mut curve = Curve::new(to_f64(shown), to_f64(target), now);
        curve.total_duration = GLIDE_TO_END_SECS;
        self.curve = Some(curve);
        self.shown = Some((shown, handle.position()));
    }

    /// A running glide's end moved to `dy` below where the view is drawn
    /// now (above when negative): the curve is retargeted from its present
    /// value with its velocity kept, as a wheel notch retargets one, so a
    /// jump whose distance firms up as rows get measured stays one motion.
    pub fn glide_retarget(&mut self, dy: Pixels) {
        let Some(curve) = &mut self.curve else { return };
        // From the offset last drawn, which `dy` was measured against, not
        // the curve's value now: the step since would count twice.
        let Some((drawn, _)) = self.shown else { return };
        let drawn = to_f64(drawn);
        let target = point(drawn.x, drawn.y - f64::from(f32::from(dy)));
        if (target.y - curve.target.y).abs() < 2.0 {
            return;
        }
        log::trace!("glide retargeted by {dy:?}: end {:?} -> {:?}", curve.target.y, target.y);
        curve.update_target(curve.t(Instant::now()), target);
    }

    /// Whether a glide is under way.
    pub fn is_gliding(&self) -> bool {
        self.curve.is_some()
    }

    pub fn on_wheel(&mut self, handle: &ScrollTarget, e: &ScrollWheelEvent, window: Size<Pixels>, gpui_applied: bool) {
        let now = Instant::now();
        self.to_end = false;
        // macOS supplies momentum events itself, including final pixel deltas.
        if !cfg!(target_os = "macos") && e.touch_phase == TouchPhase::Ended {
            self.fingers_lifted(handle, window, now);
            return;
        }
        let delta = &e.delta;
        // Any real input lands on top of a fling and takes over from it.
        if self.fling.take().is_some() {
            self.booster.fling_interrupted(now);
        }
        match delta {
            ScrollDelta::Pixels(p) => {
                let dy = f64::from(f32::from(p.y));
                self.finger.record(dy, now);
                self.booster.scroll_update(dy, now);
            }
            ScrollDelta::Lines(_) => {
                self.finger.interrupt(now);
                self.booster.reset();
            }
        }
        if let (ScrollDelta::Pixels(p), false) = (delta, gpui_applied) {
            handle.scroll_by(p.y);
        }
        let applied = handle.offset();
        // `shown` is what we saw at the last render, which runs before layout:
        // right after a programmatic jump (a chat opens and slams to the
        // bottom with a huge offset) it can be the unclamped value, and using
        // it as the base would aim the first notch at nothing. Clamp it to
        // the current range first.
        let shown = handle.clamp(self.shown.map(|(s, _)| s).unwrap_or(applied));
        match delta {
            // Precise deltas (trackpad, high-resolution wheel): Chromium
            // scrolls these as they come, and drops any running animation.
            ScrollDelta::Pixels(_) => {
                self.curve = None;
                self.shown = Some((applied, handle.position()));
            }
            ScrollDelta::Lines(lines) => {
                // Chromium's notch is 120 px, not gpui's 3 × line height.
                let notch_delta = point(
                    px(lines.x / GPUI_LINES_PER_NOTCH * WHEEL_DELTA_PX),
                    px(lines.y / GPUI_LINES_PER_NOTCH * WHEEL_DELTA_PX),
                );
                let now = Instant::now();
                let base = match &self.curve {
                    Some(c) if !c.finished(c.t(now)) => to_px(c.target),
                    _ => shown,
                };
                // Clamp the target to the scrollable range ourselves: the
                // handle only clamps at layout, so an unclamped target would
                // run past the end and the way back would first have to eat
                // that phantom distance (a burst into the end, then a reverse,
                // felt dead for several notches).
                let target = to_f64(handle.clamp(base + notch_delta));
                // gpui scrolled a `div` by the raw notch before we got here;
                // put it back where we drew it so only the curve moves it.
                // (An intercepted list was never moved, and `shown` is in a
                // pixel space the list may have re-measured since.)
                if gpui_applied {
                    handle.set_offset(shown);
                }
                self.shown = Some((shown, handle.position()));
                log::trace!("wheel notch: shown={:?} target={:?}", shown.y, target.y);
                match &mut self.curve {
                    Some(c) if !c.finished(c.t(now)) => c.update_target(c.t(now), target),
                    // Nothing to do at the boundary (Chromium returns early on
                    // a zero delta rather than start a 200 ms animation of nothing).
                    _ if to_px(to_f64(shown)) == to_px(target) => {}
                    _ => self.curve = Some(Curve::new(to_f64(shown), target, now)),
                }
            }
        }
    }

    /// Content changed above the view (older messages spliced into a list):
    /// the target's pixel offsets and item indices moved though nothing
    /// scrolled. Re-anchor to where it is now without dropping a running
    /// animation, which would otherwise read the change as an external
    /// move and stop dead.
    pub fn rebase(&mut self, handle: &ScrollTarget) {
        let offset = handle.offset();
        if let (Some((shown, _)), Some(curve)) = (self.shown, &mut self.curve) {
            curve.shift(f64::from(f32::from(offset.y - shown.y)));
        }
        self.shown = Some((offset, handle.position()));
    }

    /// The trackpad's fingers came off: start momentum from their speed.
    fn fingers_lifted(&mut self, handle: &ScrollTarget, window: Size<Pixels>, now: Instant) {
        let (velocity, last_frame) = self.finger.lift(now);
        if velocity == 0.0 {
            // Chromium: a zero-velocity fling start ends whatever was running
            // and forgets any boost.
            self.fling = None;
            self.booster.reset();
            return;
        }
        let (velocity, boost) = self.booster.fling_start(velocity, now);
        let bounding = f64::from(f32::from(window.height));
        let curve = fling::Curve::new(velocity, bounding, boost, last_frame.unwrap_or(now));
        log::trace!("fling: {velocity:.0} px/s over {:.0} px in {:.2} s", curve.distance(), curve.duration());
        self.fling = Some(curve);
        self.curve = None;
        self.shown = Some((handle.offset(), handle.position()));
    }

    /// Call once per render. Moves the target along the curve; returns `true`
    /// while an animation is still in flight (request another frame).
    pub fn tick(&mut self, handle: &ScrollTarget) -> bool {
        let current = handle.offset();
        let position = handle.position();
        // Someone else moved the target since we last drew it (a jump to the
        // bottom on a new message, layout clamping after the content shrank,
        // a scrollbar drag): that wins, like a programmatic scroll aborts
        // Chromium's animation. Compared by logical position: a list's pixel
        // offset also shifts when an item above the view gets measured, and
        // that is not a move.
        if self.shown.is_some_and(|(_, shown)| !shown.same_place(&position)) {
            if self.curve.is_some() || self.fling.is_some() {
                log::trace!("wheel animation dropped: target moved externally to {:?}", current.y);
            }
            self.curve = None;
            self.fling = None;
            self.to_end = false;
            self.booster.reset();
        }
        let shown = self.shown.map(|(s, _)| s).unwrap_or(current);
        let now = Instant::now();
        if let Some(fling) = &mut self.fling {
            let step = fling.step(now);
            let velocity = fling.velocity();
            return match step {
                fling::Step::Hold => true,
                fling::Step::Done => {
                    self.fling = None;
                    self.booster.reset();
                    self.shown = Some((current, position));
                    false
                }
                fling::Step::Move(d) => {
                    let value = handle.clamp(point(shown.x, shown.y + px(d as f32)));
                    Self::step_to(handle, shown, value);
                    self.shown = Some((value, handle.position()));
                    if Self::hit_end(handle, value.y - shown.y) {
                        // Ran into the end of the content: nothing left to
                        // coast through.
                        log::trace!("fling ended at the content's edge");
                        self.fling = None;
                        self.booster.reset();
                        return false;
                    }
                    self.booster.observe_progress(velocity);
                    true
                }
            };
        }
        let Some(curve) = &self.curve else {
            self.shown = Some((current, position));
            return false;
        };
        let t = curve.t(now);
        let value = handle.clamp(to_px(curve.value(t)));
        Self::step_to(handle, shown, value);
        log::trace!("curve t={t:.3}: {:?} -> {:?}, now at {:?} ({:?})", shown.y, value.y, handle.offset().y, handle.position());
        self.shown = Some((value, handle.position()));
        if curve.finished(t) || Self::hit_end(handle, value.y - shown.y) {
            self.curve = None;
            if std::mem::take(&mut self.to_end) {
                handle.go_to_end();
                self.shown = Some((handle.offset(), handle.position()));
            }
            false
        } else {
            true
        }
    }

    /// Whether a step of `step` (offset space: positive is up) has run into
    /// the end of the content in its direction.
    fn hit_end(handle: &ScrollTarget, step: Pixels) -> bool {
        (step > px(0.) && handle.at_top()) || (step < px(0.) && handle.at_end())
    }

    /// Move from the offset we last drew to `value`. Applied as a step, not
    /// an absolute offset: a list's pixel offsets shift as it measures items
    /// above the view, so an animation's absolute values go stale while its
    /// deltas stay right. A list holds whole pixels, so its step is the
    /// difference of the rounded values (a run of sub-pixel steps would
    /// otherwise each round away to nothing).
    fn step_to(handle: &ScrollTarget, shown: Point<Pixels>, value: Point<Pixels>) {
        let step = match handle {
            ScrollTarget::Handle(_) => value.y - shown.y,
            ScrollTarget::List(_) => px(f32::from(value.y).round() - f32::from(shown.y).round()),
        };
        handle.scroll_by(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn a_shifted_curve_keeps_its_progress() {
        let start = Instant::now();
        let mut c = Curve::new(point(0.0, 0.0), point(0.0, -120.0), start);
        let before = c.value(c.t(at(start, 100))).y;
        c.shift(-500.0);
        let after = c.value(c.t(at(start, 100))).y;
        assert!((after - (before - 500.0)).abs() < 1e-9);
        assert_eq!(c.value(c.t(at(start, 300))).y, -620.0);
    }

    #[test]
    fn bezier_matches_css_ease_in_out() {
        let b = ease_in_out(None);
        assert!((b.solve(0.0)).abs() < 1e-6);
        assert!((b.solve(1.0) - 1.0).abs() < 1e-6);
        assert!((b.solve(0.5) - 0.5).abs() < 1e-4);
        assert!(b.solve(0.25) < 0.2, "slow start");
        assert!(b.slope(0.5) > 1.5, "fast in the middle");
    }

    #[test]
    fn one_notch_takes_200ms_on_the_symmetric_ease() {
        let start = Instant::now();
        let c = Curve::new(point(0.0, 0.0), point(0.0, 120.0), start);
        assert!((c.total_duration - 0.2).abs() < 1e-9);
        let mid = c.value(c.t(at(start, 100))).y;
        assert!((mid - 60.0).abs() < 1.0, "half way at half time, got {mid}");
        assert_eq!(c.value(c.t(at(start, 200))).y, 120.0);
        // Edge's own per-frame samples for one notch (page time). The page's
        // wheel listener runs ~13 ms after the compositor's event timestamp,
        // which anchors the animation, so the samples sit 13 ms into the
        // curve. With that shift the fit is within 1 px.
        for (ms, expected) in [(22, 7.0), (38, 16.0), (55, 29.0), (72, 45.0), (88, 62.0), (106, 79.0), (122, 94.0), (139, 106.0), (156, 115.0)] {
            let y = c.value(c.t(at(start, ms + 13))).y;
            assert!((y - expected).abs() < 2.0, "{ms} ms: {y} vs Edge {expected}");
        }
    }

    #[test]
    fn zero_delta_retarget_stops_the_animation() {
        // Into the boundary: the clamped target equals the running target, so
        // Chromium's UpdateTarget leaves the curve alone; then a reverse notch
        // starts a fresh segment from where we are.
        let start = Instant::now();
        let mut c = Curve::new(point(0.0, 0.0), point(0.0, -120.0), start);
        c.update_target(c.t(at(start, 50)), point(0.0, -120.0));
        assert_eq!(c.target.y, -120.0);
        c.update_target(c.t(at(start, 80)), point(0.0, 0.0));
        let y80 = c.value(c.t(at(start, 80))).y;
        assert!(y80 < 0.0 && y80 > -120.0, "starts from the current position, got {y80}");
        assert_eq!(c.value(c.t(at(start, 500))).y, 0.0);
    }

    #[test]
    fn duration_shrinks_with_distance() {
        assert!((Curve::segment_duration(point(0.0, 120.0)) - 0.2).abs() < 1e-9);
        assert!((Curve::segment_duration(point(0.0, 480.0)) - 0.1).abs() < 1e-9);
        assert!((Curve::segment_duration(point(0.0, 5000.0)) - 0.1).abs() < 1e-9);
    }

    #[test]
    fn retargeting_carries_velocity_and_matches_edge() {
        // Three notches 60 ms apart (xdotool's spacing in the Edge run; the
        // page's own wheel timestamps came 44/54 ms apart because the main
        // thread lags the compositor). Edge reached 360 px after ~270 ms and
        // never reversed.
        let start = Instant::now();
        let mut c = Curve::new(point(0.0, 0.0), point(0.0, 120.0), start);
        c.update_target(c.t(at(start, 60)), point(0.0, 240.0));
        c.update_target(c.t(at(start, 120)), point(0.0, 360.0));
        assert!((c.total_duration - 0.282).abs() < 0.01, "total {}", c.total_duration);
        let mut last = 0.0;
        for ms in (120..=300).step_by(5) {
            let y = c.value(c.t(at(start, ms))).y;
            assert!(y >= last - 0.01, "reversed at {ms} ms: {y} < {last}");
            last = y;
        }
        assert_eq!(c.value(c.t(at(start, 300))).y, 360.0);
        // Edge's samples from the third notch on (page time + 20 ms lag):
        // 166 px at 133 ms, 205 at 149, 246 at 167, 284 at 183, 315 at 200,
        // 339 at 217, 353 at 233, 359 at 250.
        for (ms, expected) in [(133, 166.0), (149, 205.0), (167, 246.0), (183, 284.0), (200, 315.0), (217, 339.0), (233, 353.0), (250, 359.0)] {
            let y = c.value(c.t(at(start, ms + 20))).y;
            assert!((y - expected).abs() < 8.0, "{ms} ms: {y} vs Edge {expected}");
        }
    }
}

