//! Trackpad momentum the way Chromium does it on Linux, so a swipe in the
//! transcript coasts like it does in Electron Teams.
//!
//! Three pieces, each a port of the Chromium file named on it:
//! - [`Sampler`]: the fling's starting velocity. Chromium's Wayland backend
//!   (`wayland_event_source.cc`, `ComputeFlingVelocity`) starts a fling when a
//!   `wl_pointer.axis_stop` arrives in a frame with no movement, with the
//!   velocity from a linear regression over the last three finger frames,
//!   or nothing if the fingers rested for more than 200 ms first.
//! - [`Curve`]: the motion. Linux and Windows use the "experimental" curve
//!   (`physics_based_fling_curve.cc`, on by default): the distance a body
//!   with the finger's velocity travels under a fixed physical deceleration
//!   (2.7559e-5 inch/ms² at 96 dpi), capped at three window heights, played
//!   back on a cubic bezier whose duration is `velocity / 2300` seconds (at
//!   most 2 s) and whose first control point is tilted so the curve leaves
//!   at the finger's speed. Each frame's delta of 0.1 px or less is dropped,
//!   not carried (`fling_controller.cc`, `kMinInertialScrollDelta`).
//! - [`Booster`]: repeated swipes add up (`fling_booster.cc`): a swipe that
//!   interrupts a fling still moving at 350 px/s or more, keeps its direction,
//!   and lifts within 50 ms of its last frame flings at the sum of the two
//!   starting velocities, with the distance cap scaled up to match.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::scroll::CubicBezier;

/// `kPointerScrollDataSetMaxSize`: finger frames the regression looks at.
const SAMPLE_FRAMES: usize = 3;
/// `kFlingStartTimeoutMs`: fingers resting longer than this before lifting
/// don't fling.
const START_TIMEOUT: Duration = Duration::from_millis(200);

// `physics_based_fling_curve.cc`
const P1: (f64, f64) = (0.2, 1.0);
const P2: (f64, f64) = (0.55, 1.0);
/// px/s; the curve's duration is `velocity / this`.
const PIXEL_DECELERATION: f64 = 2300.0;
const MAX_CURVE_DURATION: f64 = 2.0;
/// inch/ms².
const PHYSICAL_DECELERATION: f64 = 2.7559e-5;
/// `input::kDefaultPixelsPerInch`: what Chromium's fling scheduler reports
/// on every platform but Windows. Gesture coordinates are device-independent
/// pixels, like gpui's, so the display's scale plays no part.
const PIXELS_PER_INCH: f64 = 96.0;
/// `kDefaultBoundsMultiplier`: the distance cap in window heights.
const BOUNDS_MULTIPLIER: f64 = 3.0;

// `fling_controller.cc`
/// `kMinInertialScrollDelta`: a frame's delta at or under this is not sent.
const MIN_INERTIAL_DELTA: f64 = 0.1;
const FRAME: Duration = Duration::from_micros(16_667);
/// `kMaxMicrosecondsFromFlingTimestampToFirstProgress`: if the first frame
/// comes later than this after the last finger frame, the curve is restarted
/// one frame before it instead of jumping ahead.
const MAX_TO_FIRST_PROGRESS: Duration = Duration::from_micros(33_333);

// `fling_booster.cc`
const MIN_BOOST_FLING_SPEED: f64 = 350.0;
const MIN_BOOST_SCROLL_SPEED: f64 = 150.0;
const BOOST_TIMEOUT: Duration = Duration::from_millis(50);

/// Finger frames as they arrive, newest first, for the lift's velocity.
#[derive(Default)]
pub struct Sampler {
    /// `(dy, seconds since the previous frame)`.
    frames: VecDeque<(f64, f64)>,
    last_frame: Option<Instant>,
}

impl Sampler {
    /// A finger frame scrolled by `dy` (px) at `now`.
    pub fn record(&mut self, dy: f64, now: Instant) {
        let dt = self.last_frame.map(|t| now.duration_since(t).as_secs_f64()).unwrap_or(0.0);
        if self.frames.len() == SAMPLE_FRAMES {
            self.frames.pop_back();
        }
        self.frames.push_front((dy, dt));
        self.last_frame = Some(now);
    }

    /// Something other than a finger scrolled (a wheel notch): Chromium's
    /// regression stops at a non-finger frame, so there is nothing to fling
    /// from until fingers move again.
    pub fn interrupt(&mut self, now: Instant) {
        self.frames.clear();
        self.last_frame = Some(now);
    }

    /// The fingers lifted at `now`: the velocity (px/s) to fling with, zero
    /// for none, and when the last finger frame was. Consumes the frames.
    pub fn lift(&mut self, now: Instant) -> (f64, Option<Instant>) {
        let last = self.last_frame;
        let frames: Vec<_> = self.frames.drain(..).collect();
        let count = frames.len();
        if count == 0 {
            return (0.0, last);
        }
        let stop_dt = last.map(|t| now.duration_since(t)).unwrap_or_default();
        if stop_dt > START_TIMEOUT {
            return (0.0, last);
        }
        let stop_dt = stop_dt.as_secs_f64();
        if count == 1 {
            // What Chromium computes for a single frame (dx * dt, not dx / dt):
            // effectively no fling from a one-frame flick. Kept as is, since
            // the point is to feel the same.
            let (dy, dt) = frames[0];
            return (dy * (dt + stop_dt), last);
        }
        // Least squares over cumulative time and distance walking back from
        // the lift; the slope is the velocity.
        let (mut tt, mut t_sum, mut ty, mut y_sum) = (0.0, 0.0, 0.0, 0.0);
        let mut time = stop_dt;
        let mut y = 0.0;
        for (dy, dt) in &frames {
            time += dt;
            y += dy;
            tt += time * time;
            t_sum += time;
            ty += time * y;
            y_sum += y;
        }
        let n = count as f64;
        let det = n * tt - t_sum * t_sum;
        if det == 0.0 {
            return (if t_sum != 0.0 { y / t_sum } else { 0.0 }, last);
        }
        ((n * ty - t_sum * y_sum) / det, last)
    }
}

/// What a frame of the fling asks for.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Scroll by this many px (offset space: the sign of the finger deltas).
    Move(f64),
    /// Too little to send this frame; keep the frames coming.
    Hold,
    /// The curve has run out.
    Done,
}

/// `PhysicsBasedFlingCurve` plus `FlingController::ProgressFling`'s framing.
pub struct Curve {
    /// Signed px the whole fling covers.
    distance: f64,
    /// Seconds.
    duration: f64,
    bezier: CubicBezier,
    start: Instant,
    first_step_done: bool,
    /// Offset along the curve at the last step (what has been asked for,
    /// dropped frames included).
    last_offset: f64,
    /// For the velocity estimate: the previous frame's offset and time.
    prev: (f64, f64),
    /// Current velocity (px/s), for the booster.
    velocity: f64,
}

impl Curve {
    /// `velocity` in px/s, `bounding` the window height in px, `boost` the
    /// booster's multiplier on the distance cap; the curve starts at
    /// `start`, the last finger frame.
    pub fn new(velocity: f64, bounding: f64, boost: f64, start: Instant) -> Self {
        let distance = Self::end_point(velocity / 1000.0, (bounding * boost * BOUNDS_MULTIPLIER).floor());
        let duration = MAX_CURVE_DURATION.min(velocity.abs() / PIXEL_DECELERATION);
        // `CalculateDurationAndConfigureControlPoints`: tilt the first control
        // point so the curve leaves at the finger's speed.
        let slope = (velocity * duration / distance).abs();
        let (mut p1x, mut p1y) = P1;
        if slope * p1x < 1.0 {
            p1y = p1x * slope;
        } else {
            p1x = p1y / slope;
        }
        Self {
            distance,
            duration,
            bezier: CubicBezier::new(p1x, p1y, P2.0, P2.1),
            start,
            first_step_done: false,
            last_offset: 0.0,
            prev: (0.0, 0.0),
            velocity,
        }
    }

    /// `CalculateEndPoint`: how far a body at `v` px/ms gets under the
    /// physical deceleration, capped at `bound` px.
    fn end_point(v: f64, bound: f64) -> f64 {
        let deceleration = PIXELS_PER_INCH * PHYSICAL_DECELERATION;
        let duration = (v / deceleration).abs();
        let offset = ((v.abs() - deceleration * duration * 0.5) * duration).copysign(v);
        if offset.abs() > bound {
            bound.copysign(offset)
        } else {
            offset
        }
    }

    pub fn distance(&self) -> f64 {
        self.distance
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn velocity(&self) -> f64 {
        self.velocity
    }

    /// Offset along the curve at `t` seconds from its start.
    fn offset_at(&self, t: f64) -> (f64, bool) {
        let x = t / self.duration;
        if x < 1.0 {
            (self.distance * self.bezier.solve(x), true)
        } else {
            (self.distance, false)
        }
    }

    /// `ProgressFling`: what this frame scrolls.
    pub fn step(&mut self, now: Instant) -> Step {
        if !self.first_step_done {
            self.first_step_done = true;
            if now >= self.start + MAX_TO_FIRST_PROGRESS {
                self.start = now - FRAME;
            }
        }
        if now <= self.start {
            return Step::Hold;
        }
        let t = now.duration_since(self.start).as_secs_f64();
        let (offset, active) = self.offset_at(t);
        let (prev_offset, prev_t) = self.prev;
        if t > prev_t {
            self.velocity = (offset - prev_offset) / (t - prev_t);
        }
        self.prev = (offset, t);
        let delta = offset - self.last_offset;
        self.last_offset = offset;
        if !active {
            // Chromium ends the fling on the frame the curve completes
            // without sending that frame's remainder.
            return Step::Done;
        }
        if delta.abs() > MIN_INERTIAL_DELTA {
            Step::Move(delta)
        } else {
            Step::Hold
        }
    }
}

/// `FlingBooster`: lets successive swipes pile up their velocity.
#[derive(Default)]
pub struct Booster {
    /// Velocity the running (or just interrupted) fling started with; zero
    /// when nothing to boost.
    previous_start: f64,
    /// Where that fling's velocity had got to.
    current: f64,
    /// Latest time a new fling can start and still be boosted.
    cutoff: Option<Instant>,
    /// Time of the last finger frame since the interruption.
    previous_scroll: Option<Instant>,
}

impl Booster {
    /// `GetVelocityForFlingStart`: the velocity to fling with and the
    /// multiplier for the distance cap.
    pub fn fling_start(&mut self, velocity: f64, now: Instant) -> (f64, f64) {
        let boosted = if self.should_boost(velocity, now) { velocity + self.previous_start } else { velocity };
        self.reset();
        self.previous_start = boosted;
        self.current = boosted;
        let multiplier = if velocity != 0.0 { (boosted / velocity).abs() } else { 1.0 };
        (boosted, multiplier)
    }

    fn should_boost(&self, velocity: f64, now: Instant) -> bool {
        let Some(cutoff) = self.cutoff else { return false };
        self.previous_start != 0.0
            && now <= cutoff
            && self.previous_start * velocity > 0.0
            && self.current.abs() >= MIN_BOOST_FLING_SPEED
            && velocity.abs() >= MIN_BOOST_FLING_SPEED
    }

    /// Fingers came down on a running fling (`GestureFlingCancel` then
    /// `GestureScrollBegin`).
    pub fn fling_interrupted(&mut self, now: Instant) {
        if self.previous_start == 0.0 {
            return;
        }
        self.previous_scroll = None;
        self.cutoff = Some(now + BOOST_TIMEOUT);
    }

    /// A finger frame (`GestureScrollUpdate`) of `dy` px at `now`.
    pub fn scroll_update(&mut self, dy: f64, now: Instant) {
        if self.previous_start == 0.0 {
            return;
        }
        let Some(cutoff) = self.cutoff else { return };
        if now > cutoff {
            self.reset();
            return;
        }
        if self.previous_start * dy <= 0.0 {
            self.reset();
            return;
        }
        if let Some(prev) = self.previous_scroll {
            let dt = now.duration_since(prev).as_secs_f64();
            if dt >= 0.001 && (dy / dt).abs() < MIN_BOOST_SCROLL_SPEED {
                self.reset();
                return;
            }
        }
        self.previous_scroll = Some(now);
        self.cutoff = Some(now + BOOST_TIMEOUT);
    }

    /// `ObserveProgressFling`: the fling's velocity this frame.
    pub fn observe_progress(&mut self, velocity: f64) {
        if self.previous_start != 0.0 {
            self.current = velocity;
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn velocity_is_the_regression_slope_over_the_last_frames() {
        let t0 = Instant::now();
        let mut s = Sampler::default();
        // 10 px every 16 ms, then the lift 16 ms after the last frame.
        for i in 0..5 {
            s.record(10.0, at(t0, 16 * i));
        }
        let (v, last) = s.lift(at(t0, 16 * 5));
        assert!((v - 625.0).abs() < 1e-6, "{v}");
        assert_eq!(last, Some(at(t0, 64)));
        assert!(s.frames.is_empty(), "consumed");
    }

    #[test]
    fn direction_and_deceleration_show_in_the_velocity() {
        let t0 = Instant::now();
        let mut s = Sampler::default();
        // Slowing down; only the last three frames count.
        for (i, dy) in [-40.0, -30.0, -20.0, -10.0].iter().enumerate() {
            s.record(*dy, at(t0, 16 * i as u64));
        }
        let (v, _) = s.lift(at(t0, 64));
        // The fit over cumulative distance against time-before-the-lift for
        // (32 ms, 10 px), (48, 30), (64, 60): the earlier, faster frames pull
        // it above the last frame's own 625 px/s. Chromium's numbers.
        assert!((v + 1562.5).abs() < 1e-6, "{v}");
    }

    #[test]
    fn resting_fingers_do_not_fling() {
        let t0 = Instant::now();
        let mut s = Sampler::default();
        for i in 0..3 {
            s.record(10.0, at(t0, 16 * i));
        }
        assert_eq!(s.lift(at(t0, 32 + 250)).0, 0.0);
        assert_eq!(Sampler::default().lift(t0).0, 0.0);
    }

    #[test]
    fn curve_covers_the_physical_distance_on_a_tilted_bezier() {
        let t0 = Instant::now();
        let c = Curve::new(1000.0, 900.0, 1.0, t0);
        // v²/2a with a = 96 × 2.7559e-5 px/ms².
        assert!((c.distance() - 188.99).abs() < 0.05, "{}", c.distance());
        assert!((c.duration() - 1000.0 / 2300.0).abs() < 1e-9);
        assert!(c.offset_at(0.0).0.abs() < 1e-9);
        assert!((c.offset_at(c.duration()).0 - c.distance()).abs() < 1e-9);
        // Leaves at the finger's speed: 1000 px/s over the first 10 ms.
        let early = c.offset_at(0.01).0;
        assert!((early - 10.0).abs() < 1.0, "{early}");
        let mut last = 0.0;
        let mut step = 0.0;
        for i in 1..=100 {
            let y = c.offset_at(c.duration() * i as f64 / 100.0).0;
            assert!(y >= last, "monotonic");
            if i > 1 {
                assert!(y - last <= step + 1e-6, "decelerating at {i}: {} then {}", step, y - last);
            }
            step = y - last;
            last = y;
        }
        let down = Curve::new(-1000.0, 900.0, 1.0, t0);
        assert!((down.distance() + 188.99).abs() < 0.05);
    }

    #[test]
    fn distance_is_capped_at_three_window_heights() {
        let c = Curve::new(6000.0, 500.0, 1.0, Instant::now());
        assert_eq!(c.distance(), 1500.0);
        assert_eq!(c.duration(), 2.0);
        let boosted = Curve::new(6000.0, 500.0, 2.0, Instant::now());
        assert_eq!(boosted.distance(), 3000.0);
    }

    #[test]
    fn steps_drop_tiny_deltas_and_end_with_the_curve() {
        let t0 = Instant::now();
        let mut c = Curve::new(1000.0, 900.0, 1.0, t0);
        assert_eq!(c.step(t0), Step::Hold, "not before the start");
        let mut total = 0.0;
        let mut frames = 0;
        let mut ms = 16;
        loop {
            match c.step(at(t0, ms)) {
                Step::Move(d) => {
                    assert!(d > 0.1);
                    total += d;
                }
                Step::Hold => {}
                Step::Done => break,
            }
            frames += 1;
            ms += 16;
        }
        assert!(frames >= 26 && frames <= 28, "{frames} frames for a 435 ms fling");
        assert!(total > 180.0 && total <= c.distance(), "{total}");
    }

    #[test]
    fn late_first_frame_restarts_the_curve_a_frame_back() {
        let t0 = Instant::now();
        let mut c = Curve::new(1000.0, 900.0, 1.0, t0);
        // 100 ms after the last finger frame: the curve shouldn't jump ahead.
        match c.step(at(t0, 100)) {
            Step::Move(d) => assert!(d < 20.0, "{d}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_quick_same_direction_swipe_boosts() {
        let t0 = Instant::now();
        let mut b = Booster::default();
        assert_eq!(b.fling_start(1000.0, t0), (1000.0, 1.0));
        b.observe_progress(800.0);
        b.fling_interrupted(at(t0, 100));
        for i in 0..3 {
            b.scroll_update(10.0, at(t0, 110 + 16 * i));
        }
        let (v, m) = b.fling_start(1000.0, at(t0, 160));
        assert_eq!(v, 2000.0);
        assert_eq!(m, 2.0);
    }

    #[test]
    fn boost_needs_direction_speed_and_promptness() {
        let t0 = Instant::now();
        let mut b = Booster::default();
        b.fling_start(1000.0, t0);
        b.fling_interrupted(at(t0, 100));
        b.scroll_update(-10.0, at(t0, 110));
        assert_eq!(b.fling_start(-1000.0, at(t0, 130)), (-1000.0, 1.0), "reversed");

        let mut b = Booster::default();
        b.fling_start(1000.0, t0);
        b.observe_progress(100.0);
        b.fling_interrupted(at(t0, 100));
        b.scroll_update(10.0, at(t0, 110));
        assert_eq!(b.fling_start(1000.0, at(t0, 130)), (1000.0, 1.0), "fling too slow by then");

        let mut b = Booster::default();
        b.fling_start(1000.0, t0);
        b.fling_interrupted(at(t0, 100));
        b.scroll_update(10.0, at(t0, 110));
        assert_eq!(b.fling_start(1000.0, at(t0, 200)), (1000.0, 1.0), "lifted too late");

        let mut b = Booster::default();
        b.fling_start(1000.0, t0);
        b.fling_interrupted(at(t0, 100));
        b.scroll_update(10.0, at(t0, 110));
        b.scroll_update(1.0, at(t0, 126));
        assert_eq!(b.fling_start(1000.0, at(t0, 140)), (1000.0, 1.0), "fingers slowed");
    }
}
