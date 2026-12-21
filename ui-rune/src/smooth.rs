//! Wheel scrolling that feels like Chromium's, as the GPUI app's
//! (`src/ui/scroll.rs`, a port of the compositor's
//! `cc::ScrollOffsetAnimationCurve` for mouse wheels), on every list whose
//! offset a scrollbar watches (`scrollbar::watch`):
//! - a notch is 120 points (`MouseWheelEvent::kWheelDelta`);
//! - the offset animates to the target on an ease-in-out cubic bezier
//!   (0.42, 0, 0.58, 1) whose duration shrinks with distance (12 frames
//!   at 120 points or less down to 6 at 480 or more, at 60 a second, so
//!   200 ms for one notch);
//! - a notch during the animation retargets from the current position to
//!   the old target plus the notch, the bezier's first control point
//!   re-sloped so the velocity carries over, the duration bounded by how
//!   long the current velocity would need to cover the new distance;
//! - precise deltas (trackpads, high-resolution wheels) scroll as they
//!   come, and after the fingers lift the list coasts on Chromium's fling
//!   ([`crate::fling`]), off macOS, whose own momentum comes as deltas.
//!
//! The list's `on_wheel` takes each vertical delta before rune scrolls it,
//! and the poll steps the glide with an instant offset or, in a transcript,
//! a displacement from a visible message so row measurements carry it along.
//! Offsets here are rune's: points down from the content's top.

use std::time::Duration;

use rune::{CubicBezier, GesturePhase, Tx, WheelEvent};

use crate::fling;
use crate::scrollbar::Surface;
use crate::state::Teams;

/// Chromium's `MouseWheelEvent::kWheelDelta`: points per wheel notch.
const WHEEL_DELTA: f32 = 120.0;

/// Native wheel events carry the raw line count. The points in `dy`
/// vary with platform and OS settings. Older synthetic input supplies
/// only points, at 40 per line.
pub(crate) fn wheel_lines(e: &WheelEvent) -> f32 {
    e.ticks.unwrap_or(e.dy / 40.0)
}

// `cc/animation/scroll_offset_animation_curve.cc`
const DURATION_DIVISOR: f64 = 60.0;
const INVERSE_DELTA_RAMP_START: f64 = 120.0;
const INVERSE_DELTA_RAMP_END: f64 = 480.0;
const INVERSE_DELTA_MIN_DURATION: f64 = 6.0;
const INVERSE_DELTA_MAX_DURATION: f64 = 12.0;
const INVERSE_DELTA_SLOPE: f64 = (INVERSE_DELTA_MIN_DURATION - INVERSE_DELTA_MAX_DURATION) / (INVERSE_DELTA_RAMP_END - INVERSE_DELTA_RAMP_START);
const INVERSE_DELTA_OFFSET: f64 = INVERSE_DELTA_MAX_DURATION - INVERSE_DELTA_RAMP_START * INVERSE_DELTA_SLOPE;
const EPSILON: f64 = 0.01;
/// Chromium's ease-in-out with the initial slope carried over on retarget.
/// Keep time and offsets in f64 and sample only the unit curve in Rune.
fn ease_in_out(slope: Option<f64>) -> CubicBezier {
    let slope = slope.unwrap_or_default().clamp(-1000.0, 1000.0) as f32;
    CubicBezier::new(0.42, 0.42 * slope, 0.58, 1.0)
}

/// `cc::ScrollOffsetAnimationCurve` for `kMouseWheel` / `kInverseDelta`, on
/// the one axis a list scrolls.
#[derive(Debug)]
struct Curve {
    initial: f64,
    target: f64,
    timing: CubicBezier,
    /// Seconds, on the curve's own clock (`started`).
    total_duration: f64,
    last_retarget: f64,
    /// When it started, on the app's clock.
    started: f64,
}

impl Curve {
    fn new(initial: f64, target: f64, now: f64) -> Self {
        Self { initial, target, timing: ease_in_out(None), total_duration: Self::segment_duration(target - initial), last_retarget: 0.0, started: now }
    }

    /// The offsets it runs between moved by `dy` while nothing scrolled
    /// (rows above the view measured, content spliced in above it).
    fn shift(&mut self, dy: f64) {
        self.initial += dy;
        self.target += dy;
    }

    /// `EaseInOutSegmentDuration` with `kInverseDelta`.
    fn segment_duration(delta: f64) -> f64 {
        let frames = (INVERSE_DELTA_OFFSET + delta.abs() * INVERSE_DELTA_SLOPE).clamp(INVERSE_DELTA_MIN_DURATION, INVERSE_DELTA_MAX_DURATION);
        frames / DURATION_DIVISOR
    }

    fn t(&self, now: f64) -> f64 {
        (now - self.started).max(0.0)
    }

    /// `GetValue`.
    fn value(&self, t: f64) -> f64 {
        let duration = self.total_duration - self.last_retarget;
        let t = t - self.last_retarget;
        if duration == 0.0 || t >= duration {
            return self.target;
        }
        if t <= 0.0 {
            return self.initial;
        }
        self.initial + (self.target - self.initial) * f64::from(self.timing.eval((t / duration) as f32))
    }

    fn finished(&self, t: f64) -> bool {
        t >= self.total_duration
    }

    /// `CalculateVelocity`: points a second.
    fn velocity(&self, t: f64) -> f64 {
        let duration = self.total_duration - self.last_retarget;
        let (_, slope) = self.timing.eval_with_slope(((t - self.last_retarget) / duration) as f32);
        f64::from(slope) * ((self.target - self.initial) / duration)
    }

    /// `VelocityBasedDurationBound`.
    fn velocity_bound(velocity: f64, new_delta: f64) -> f64 {
        if new_delta.abs() < EPSILON {
            return 0.0;
        }
        if velocity.abs() < EPSILON {
            return f64::MAX;
        }
        let bound = (new_delta / velocity) * 2.5;
        if bound < 0.0 { f64::MAX } else { bound }
    }

    /// `UpdateTarget` (ease-in-out branch, no event delay).
    fn update_target(&mut self, t: f64, new_target: f64) {
        let t = t.max(self.last_retarget);
        if (self.target - new_target).abs() < EPSILON {
            self.target = new_target;
            return;
        }
        let current = self.value(t);
        let new_delta = new_target - current;
        if new_delta.abs() < EPSILON {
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
        let new_slope = velocity * (new_duration / new_delta);
        self.timing = ease_in_out(Some(new_slope));
        self.initial = current;
        self.target = new_target;
        self.total_duration = t + new_duration;
        self.last_retarget = t;
    }
}

/// Where a list is scrolled to, as its viewport last reported it (or as
/// asked since), and how far it can go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub offset: f32,
    pub max: f32,
}

impl View {
    fn clamp(&self, y: f64) -> f64 {
        y.clamp(0.0, f64::from(self.max.max(0.0)))
    }

    /// Whether a move of `step` (positive down the content) has run into
    /// the content's end in its direction, landing at `at`.
    fn hit_end(&self, at: f64, step: f64) -> bool {
        (step > 0.0 && at >= f64::from(self.max) - 0.01) || (step < 0.0 && at <= 0.01)
    }
}

/// What a wheel event does to a list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    /// Not the list's to take (mostly sideways): rune routes it.
    Pass,
    /// Taken, nothing to move now (a glide began or retargeted, a fling).
    Took,
    /// Taken: move the list to this offset now.
    Jump(f32),
}

/// One frame of the glide or the fling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    /// Where the list goes this frame.
    pub to: Option<f32>,
    /// Frames still to come.
    pub running: bool,
}

/// One list's wheel glide and trackpad momentum (the GPUI app's
/// `SmoothScroll`).
#[derive(Debug, Default)]
pub struct Smooth {
    curve: Option<Curve>,
    /// Trackpad momentum in flight.
    fling: Option<fling::Curve>,
    finger: fling::Sampler,
    booster: fling::Booster,
}

impl Smooth {
    /// Whether a glide or a fling is under way.
    pub fn running(&self) -> bool {
        self.curve.is_some() || self.fling.is_some()
    }

    /// A wheel event at `now` over the list at `view`, in a window `window_h`
    /// points tall (a fling goes at most three of those).
    pub fn on_wheel(&mut self, e: &WheelEvent, view: View, now: f64, window_h: f32) -> Wheel {
        // macOS supplies momentum events itself, including final deltas.
        if !cfg!(target_os = "macos") && e.phase == GesturePhase::Ended {
            self.fingers_lifted(f64::from(window_h), now);
            return Wheel::Took;
        }
        if e.dx.abs() > e.dy.abs() || e.dy == 0.0 {
            return Wheel::Pass;
        }
        // Any real input lands on top of a fling and takes over from it.
        if self.fling.take().is_some() {
            self.booster.fling_interrupted(now);
        }
        let dy = f64::from(e.dy);
        if e.precise {
            // Chromium scrolls these as they come and drops any glide.
            self.finger.record(dy, now);
            self.booster.scroll_update(dy, now);
            self.curve = None;
            return Wheel::Jump(view.clamp(f64::from(view.offset) - dy) as f32);
        }
        self.finger.interrupt(now);
        self.booster.reset();
        // Page scrolling already carries the viewport-relative distance.
        let notch = if e.page { -dy } else { -f64::from(wheel_lines(e)) * f64::from(WHEEL_DELTA) };
        let shown = view.clamp(f64::from(view.offset));
        let running = self.curve.as_ref().filter(|c| !c.finished(c.t(now)));
        let base = running.map_or(shown, |c| c.target);
        // The target clamped to the range here: an unclamped one would run
        // past the end, and the way back would first have to eat that
        // phantom distance.
        let target = view.clamp(base + notch);
        match &mut self.curve {
            Some(c) if !c.finished(c.t(now)) => c.update_target(c.t(now), target),
            // Nothing to do at the boundary (Chromium returns early on a zero
            // delta rather than start a 200 ms animation of nothing).
            _ if (target - shown).abs() < EPSILON => self.curve = None,
            _ => self.curve = Some(Curve::new(shown, target, now)),
        }
        Wheel::Took
    }

    /// The trackpad's fingers came off at `now`: momentum from their speed.
    fn fingers_lifted(&mut self, window_h: f64, now: f64) {
        let (velocity, last_frame) = self.finger.lift(now);
        if velocity == 0.0 {
            // Chromium: a zero-velocity fling start ends whatever was running
            // and forgets any boost.
            self.fling = None;
            self.booster.reset();
            return;
        }
        let (velocity, boost) = self.booster.fling_start(velocity, now);
        let curve = fling::Curve::new(velocity, window_h, boost, last_frame.unwrap_or(now));
        log::trace!("fling: {velocity:.0} points a second over {:.0} in {:.2} s", curve.distance(), curve.duration());
        self.fling = Some(curve);
        self.curve = None;
    }

    /// Rows above the view measured, or content came in above it: the list
    /// moved by `dy` though nothing scrolled it, and a glide keeps going
    /// from where it is.
    pub fn shift(&mut self, dy: f32) {
        if let Some(c) = &mut self.curve {
            c.shift(f64::from(dy));
        }
    }

    /// Someone else moved the list (its scrollbar dragged, a jump to the
    /// newest message, the page keys): that wins, as a programmatic scroll
    /// aborts Chromium's animation.
    pub fn stop(&mut self) {
        if self.running() {
            log::trace!("wheel glide dropped: the list moved under it");
        }
        self.curve = None;
        self.fling = None;
        self.booster.reset();
    }

    /// The frame at `now`, the list at `view`: where the glide or the fling
    /// puts it.
    pub fn tick(&mut self, now: f64, view: View) -> Tick {
        let shown = f64::from(view.offset);
        if let Some(fling) = &mut self.fling {
            let step = fling.step(now);
            let velocity = fling.velocity();
            return match step {
                fling::Step::Hold => Tick { to: None, running: true },
                fling::Step::Done => {
                    self.fling = None;
                    self.booster.reset();
                    Tick { to: None, running: false }
                }
                fling::Step::Move(d) => {
                    let to = view.clamp(shown - d);
                    if view.hit_end(to, -d) {
                        // Ran into the end of the content: nothing left to
                        // coast through.
                        self.fling = None;
                        self.booster.reset();
                        return Tick { to: Some(to as f32), running: false };
                    }
                    self.booster.observe_progress(velocity);
                    Tick { to: Some(to as f32), running: true }
                }
            };
        }
        let Some(curve) = &mut self.curve else { return Tick { to: None, running: false } };
        let t = curve.t(now);
        let to = view.clamp(curve.value(t));
        let hit = view.hit_end(to, to - shown);
        if curve.finished(t) || (hit && view.hit_end(curve.target, to - shown)) {
            self.curve = None;
            return Tick { to: Some(to as f32), running: false };
        }
        if hit {
            // A reversal carries the old velocity into the edge. Lose that
            // velocity, but keep the return target and its original deadline.
            curve.initial = to;
            curve.last_retarget = t;
            curve.timing = ease_in_out(None);
        }
        Tick { to: Some(to as f32), running: true }
    }
}

/// When an event arrived on the app's clock: `now` (the clock as its
/// handler runs, in the frame that took it) less how long it waited for
/// that frame (`Tx::input_time`), as the GPUI app stamps each wheel event
/// as it is dispatched. Headless input has no wait.
fn arrived(now: f64, waited: Option<Duration>) -> f64 {
    now - waited.map_or(0.0, |w| w.as_secs_f64())
}

impl Teams {
    /// A wheel event over `surface`'s viewport: a vertical one glides, or
    /// moves with the fingers and coasts after them; a sideways one is left
    /// to rune. Whether it was taken.
    pub(crate) fn smooth_wheel(&mut self, surface: Surface, e: &WheelEvent, window_h: f32, tx: &mut Tx) -> bool {
        if let Surface::Transcript(pane) = surface {
            self.cancel_scroll_jump(pane);
        }
        // The sheet's columns move sideways under the wheel first.
        if surface == Surface::SheetViewer && self.sheet_wheel(e) {
            return true;
        }
        // When it arrived: two finger frames rune hands over in one frame
        // keep their own times for the fling's speed.
        let frame = self.ui.clock.now();
        let now = if e.notch && let Some(at) = e.time {
            frame - (tx.clock() - at).max(0.0)
        } else {
            arrived(frame, tx.input_time().map(|at| at.elapsed()))
        };
        let Some((view, smooth)) = self.ui.scrollbars.smooth(surface) else { return false };
        // At the head of the ease curve a freshly delivered notch would
        // move a fraction of a pixel and paint the old position again.
        // Show at least the first 60 Hz step now. A queued notch may
        // already be farther along. Keep real times for retargets and fingers.
        let starting = e.notch && !e.precise && !smooth.running();
        let now = if starting { now.min(frame - 1.0 / DURATION_DIVISOR) } else { now };
        let mut wheel = smooth.on_wheel(e, view, now, window_h);
        if starting && let Some(to) = smooth.tick(frame, view).to {
            wheel = Wheel::Jump(to);
        }
        let running = smooth.running();
        match wheel {
            Wheel::Pass => return false,
            Wheel::Took => {}
            Wheel::Jump(to) => self.ui.scrollbars.ask(surface, to, tx),
        }
        if running {
            tx.wake_after(Duration::ZERO);
        }
        let cleared_hover = if let Surface::Transcript(pane) = surface {
            self.clear_unpinned_hover(pane)
        } else {
            false
        };
        if cleared_hover {
            self.ui.scrollbars.pulse_day(surface);
        } else {
            // Nothing the view reads changed: the list moves on rune's side.
            tx.live_only();
        }
        true
    }

    /// The glides' and flings' part of the poll at `now`: each moves its
    /// list a frame on, and asks for the next frame while it runs.
    /// Rune paces zero-delay polls to the monitor. A second deadline here
    /// can reject a slightly early refresh and leave the old offset up for two.
    pub(crate) fn smooth_poll(&mut self, now: f64, tx: &mut Tx) {
        for surface in self.ui.scrollbars.gliding() {
            let Some((view, smooth)) = self.ui.scrollbars.smooth(surface) else { continue };
            let tick = smooth.tick(now, view);
            if let Some(to) = tick.to {
                self.ui.scrollbars.ask(surface, to, tx);
            }
            if tick.running {
                tx.wake_after(Duration::ZERO);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> f64 {
        ms as f64 / 1000.0
    }

    #[test]
    fn a_poll_before_the_first_wheel_step_lands_does_not_repeat_it() {
        use crate::testing;
        let mut rt = testing::runtime(testing::fixtures());
        testing::tap(&mut rt, &format!("c-{}", testing::DESIGN_REVIEW));
        testing::settle(&mut rt);
        let list = Surface::Transcript(crate::state::Pane::Main);
        let distance = |s: &Teams| {
            let pos = s.scroll_pos(list).expect("visible transcript");
            pos.max[1] - pos.offset[1]
        };
        assert!(distance(&rt.state) < 0.5);
        rt.update(move |s, tx| {
            let event = WheelEvent::new(0.0, 120.0).notch(true).ticks(Some(1.0));
            assert!(s.smooth_wheel(list, &event, 760.0, tx));
            s.scrollbars_poll(s.ui.clock.now(), tx);
        });
        for _ in 0..16 {
            rt.frame(1.0 / 60.0);
        }
        let travelled = distance(&rt.state);
        assert!((travelled - 120.0).abs() < 0.5, "one notch moved {travelled}");
    }

    #[test]
    fn early_refreshes_move_the_glide_and_extra_polls_do_not_shift_its_curve() {
        use crate::testing;

        let mut rt = testing::runtime(testing::sidebar_of(300));
        testing::settle(&mut rt);
        let [x, y, w, h] = testing::element(&rt, "sidebar").rect;
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x + w / 2.0, y + h / 2.0).notch(true).ticks(Some(-1.0)));
        rt.frame(at(1));
        let offset = |s: &Teams| s.scroll_pos(Surface::Sidebar).expect("visible sidebar").offset[1];
        let first = offset(&rt.state);
        assert!(first > 0.0);
        let curve = Curve::new(0.0, 120.0, 0.0);
        let mut elapsed = 0;
        // A 60 Hz display sampled a little early, an unrelated input frame,
        // then more display ticks. Each must sample the original timeline.
        for ms in [16, 2, 15, 16, 17, 16, 17, 16, 17] {
            elapsed += ms;
            let before = offset(&rt.state);
            rt.frame(at(ms));
            let shown = offset(&rt.state);
            let expected = curve.value(at(elapsed) + 1.0 / DURATION_DIVISOR);
            assert!(shown > before && (f64::from(shown) - expected).abs() < 0.51, "{elapsed} ms: {shown} vs {expected}");
        }
        rt.frame(at(200));
        assert_eq!(offset(&rt.state), 120.0);
    }

    #[test]
    fn a_shifted_curve_keeps_its_progress() {
        let mut c = Curve::new(0.0, 120.0, 0.0);
        let before = c.value(c.t(at(100)));
        c.shift(500.0);
        let after = c.value(c.t(at(100)));
        assert!((after - (before + 500.0)).abs() < 1e-9);
        assert_eq!(c.value(c.t(at(300))), 620.0);
    }

    #[test]
    fn the_bezier_matches_css_ease_in_out() {
        let b = ease_in_out(None);
        assert!((b.eval(0.0)).abs() < 1e-6);
        assert!((b.eval(1.0) - 1.0).abs() < 1e-6);
        assert!((b.eval(0.5) - 0.5).abs() < 1e-4);
        assert!(b.eval(0.25) < 0.2, "slow start");
        assert!(b.eval_with_slope(0.5).1 > 1.5, "fast in the middle");
    }

    #[test]
    fn one_notch_takes_200ms_on_the_symmetric_ease() {
        let c = Curve::new(0.0, 120.0, 0.0);
        assert!((c.total_duration - 0.2).abs() < 1e-9);
        let mid = c.value(c.t(at(100)));
        assert!((mid - 60.0).abs() < 1.0, "half way at half time, got {mid}");
        assert_eq!(c.value(c.t(at(200))), 120.0);
        // Edge's own per-frame samples for one notch (page time), 13 ms into
        // the curve (the GPUI app's fit): within 2 points.
        for (ms, expected) in [(22, 7.0), (38, 16.0), (55, 29.0), (72, 45.0), (88, 62.0), (106, 79.0), (122, 94.0), (139, 106.0), (156, 115.0)] {
            let y = c.value(c.t(at(ms + 13)));
            assert!((y - expected).abs() < 2.0, "{ms} ms: {y} vs Edge {expected}");
        }
    }

    #[test]
    fn a_zero_delta_retarget_stops_the_animation() {
        // Into the boundary: the clamped target equals the running target, so
        // Chromium's UpdateTarget leaves the curve alone; then a reverse notch
        // starts a fresh segment from where it is.
        let mut c = Curve::new(0.0, 120.0, 0.0);
        c.update_target(c.t(at(50)), 120.0);
        assert_eq!(c.target, 120.0);
        c.update_target(c.t(at(80)), 0.0);
        let y80 = c.value(c.t(at(80)));
        assert!(y80 > 0.0 && y80 < 120.0, "starts from the current position, got {y80}");
        assert_eq!(c.value(c.t(at(500))), 0.0);
    }

    #[test]
    fn the_duration_shrinks_with_distance() {
        assert!((Curve::segment_duration(120.0) - 0.2).abs() < 1e-9);
        assert!((Curve::segment_duration(480.0) - 0.1).abs() < 1e-9);
        assert!((Curve::segment_duration(5000.0) - 0.1).abs() < 1e-9);
    }

    #[test]
    fn retargeting_carries_velocity_and_matches_edge() {
        // Three notches 60 ms apart; Edge reached 360 points after about
        // 270 ms and never reversed.
        let mut c = Curve::new(0.0, 120.0, 0.0);
        c.update_target(c.t(at(60)), 240.0);
        c.update_target(c.t(at(120)), 360.0);
        assert!((c.total_duration - 0.282).abs() < 0.01, "total {}", c.total_duration);
        let mut last = 0.0;
        for ms in (120..=300).step_by(5) {
            let y = c.value(c.t(at(ms)));
            assert!(y >= last - 0.01, "reversed at {ms} ms: {y} < {last}");
            last = y;
        }
        assert_eq!(c.value(c.t(at(300))), 360.0);
        for (ms, expected) in [(133, 166.0), (149, 205.0), (167, 246.0), (183, 284.0), (200, 315.0), (217, 339.0), (233, 353.0), (250, 359.0)] {
            let y = c.value(c.t(at(ms + 20)));
            assert!((y - expected).abs() < 8.0, "{ms} ms: {y} vs Edge {expected}");
        }
    }

    #[test]
    fn a_wheel_respects_page_scrolling_and_fractional_ticks() {
        let view = View { offset: 0.0, max: 1000.0 };
        for (event, expected) in [
            (WheelEvent::new(0.0, -430.0).page(true).ticks(Some(-1.0)), 430.0),
            (WheelEvent::new(0.0, -20.0).ticks(Some(-0.5)), 60.0),
        ] {
            let mut s = Smooth::default();
            assert_eq!(s.on_wheel(&event, view, 0.0, 760.0), Wheel::Took);
            assert_eq!(s.tick(0.2, view).to, Some(expected));
        }
    }

    #[test]
    fn a_notch_glides_120_points_and_a_swipe_moves_with_the_fingers() {
        let view = View { offset: 0.0, max: 1000.0 };
        let mut s = Smooth::default();
        let notch = WheelEvent::new(0.0, -120.0).notch(true).ticks(Some(-1.0));
        assert_eq!(s.on_wheel(&notch, view, 0.0, 760.0), Wheel::Took);
        assert_eq!(s.tick(0.1, view).to.map(|y| y.round()), Some(60.0));
        let end = s.tick(0.2, View { offset: 60.0, max: 1000.0 });
        assert_eq!(end, Tick { to: Some(120.0), running: false });
        let finger = WheelEvent::new(0.0, -7.0).precise(true);
        assert_eq!(s.on_wheel(&finger, View { offset: 120.0, max: 1000.0 }, 0.3, 760.0), Wheel::Jump(127.0));
        // Sideways is rune's.
        assert_eq!(s.on_wheel(&WheelEvent::new(-30.0, 4.0), view, 0.4, 760.0), Wheel::Pass);
    }

    #[test]
    fn finger_frames_handed_over_two_a_frame_fling_at_their_own_speed() {
        if cfg!(target_os = "macos") {
            // macOS sends its own momentum: no fling here.
            return;
        }
        // A touchpad reporting 10 points every 8.3 ms (1200 points a
        // second), its frames handed over two to a 60 Hz frame: frame k at
        // k/60 s takes the ones that came since, each having waited
        // (2k - i)/120 s. Stamped when they arrived, the fling leaves at the
        // fingers' speed; stamped with the frame's clock, at 900.
        let fling_speed = |stamp: &dyn Fn(f64, f64) -> f64| {
            let mut s = Smooth::default();
            let mut view = View { offset: 0.0, max: 10_000.0 };
            for i in 0..6u32 {
                let (sent, frame) = (f64::from(i) / 120.0, f64::from(i.div_ceil(2)) / 60.0);
                let e = WheelEvent::new(0.0, -10.0).precise(true);
                if let Wheel::Jump(to) = s.on_wheel(&e, view, stamp(frame, frame - sent), 760.0) {
                    view.offset = to;
                }
            }
            let lift = WheelEvent::new(0.0, 0.0).precise(true).phase(GesturePhase::Ended);
            s.on_wheel(&lift, view, stamp(3.0 / 60.0, 0.0), 760.0);
            s.fling.as_ref().map_or(0.0, |f| f.velocity().abs())
        };
        let arrival = fling_speed(&|frame, waited| arrived(frame, Some(Duration::from_secs_f64(waited))));
        assert!((arrival - 1200.0).abs() < 1.0, "the fingers' own speed: {arrival}");
        let framed = fling_speed(&|frame, _| frame);
        assert!((framed - 900.0).abs() < 1.0, "the frames' clock skews it: {framed}");
        assert_eq!(arrived(0.5, None), 0.5, "headless: the clock as it is");
    }

    #[test]
    fn the_fingers_lifting_starts_a_fling_that_stops_at_the_end() {
        let mut s = Smooth::default();
        let mut view = View { offset: 0.0, max: 100.0 };
        for i in 0..5 {
            let e = WheelEvent::new(0.0, -10.0).precise(true);
            if let Wheel::Jump(to) = s.on_wheel(&e, view, at(16 * i), 760.0) {
                view.offset = to;
            }
        }
        let lift = WheelEvent::new(0.0, 0.0).precise(true).phase(GesturePhase::Ended);
        if cfg!(target_os = "macos") {
            assert_eq!(s.on_wheel(&lift, view, at(80), 760.0), Wheel::Pass);
            let final_delta = WheelEvent::new(0.0, -5.0).precise(true).phase(GesturePhase::Ended);
            assert_eq!(s.on_wheel(&final_delta, view, at(81), 760.0), Wheel::Jump(55.0));
        } else {
            assert_eq!(s.on_wheel(&lift, view, at(80), 760.0), Wheel::Took);
        }
        assert_eq!(s.running(), !cfg!(target_os = "macos"));
        let mut ms = 96;
        while s.running() {
            let tick = s.tick(at(ms), view);
            if let Some(to) = tick.to {
                assert!(to >= view.offset, "coasting on down: {to} after {}", view.offset);
                view.offset = to;
            }
            ms += 16;
            assert!(ms < 3000, "the fling ends");
        }
        if !cfg!(target_os = "macos") {
            assert_eq!(view.offset, 100.0, "coasted into the end and stopped there");
        }
    }
}
