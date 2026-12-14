//! The activity spinner: a three-quarter ring turning once a second, or
//! under reduced motion breathing in opacity instead (the GPUI app's
//! `motion::spinner`): rune stills loops then, so the breathing is
//! stepped by the poll's clock ([`Teams::breathe`]). rune-kit's `Loader`
//! stands still under reduced motion (gap G17), hence this. Everything
//! else moves as rune-kit's own controls and overlays do (`docs/app.md`'s
//! Motion table); what the GPUI app's motion was is in its
//! `src/ui/motion.rs`.

use std::cell::Cell;
use std::time::Duration;

use rune::{Color, El, icon};

use crate::state::Teams;

/// How long the reduced-motion spinner takes to breathe out and in (the
/// GPUI app's 1.4 s), and how often its opacity is stepped.
const BREATH: f64 = 1.4;
const BREATH_STEP: f64 = 1.0 / 30.0;

/// Whether a spinner breathed in the last view, and when its next step is
/// due so unrelated frames never rebuild faster than [`BREATH_STEP`].
#[derive(Default)]
pub struct Breathing {
    seen: Cell<bool>,
    next_at: Option<f64>,
    woke_at: Option<f64>,
}

impl Breathing {
    fn clear(&mut self) {
        self.seen.set(false);
        self.next_at = None;
        self.woke_at = None;
    }
}

/// A small, quiet activity glyph keyed `key`: a three-quarter ring turning
/// once a second, or under reduced motion breathing in place, its opacity
/// from the poll's clock (the GPUI app's `motion::spinner`).
pub fn spinner(s: &Teams, key: &str, size: f32, color: Color) -> El {
    let glyph = icon(&crate::icons::LOADER_CIRCLE, size).key(key).color(color);
    if !s.m.read().media.reduced_motion() {
        return glyph.looping(rune::LoopSpec::rotation(1.0));
    }
    s.ui.shell.breathing.seen.set(true);
    glyph.opacity(breath(s.ui.clock.now())).instant_changes()
}

/// The breathing spinner's opacity at `now`: from full down to 0.35 and
/// back over [`BREATH`] seconds.
pub fn breath(now: f64) -> f32 {
    let t = (now / BREATH).fract() as f32;
    0.35 + 0.65 * (1.0 - (2.0 * t - 1.0).abs())
}

impl Teams {
    /// From the poll: a spinner breathed in the last view, so the next
    /// step of its breath is asked for at [`BREATH_STEP`]. Whether the view
    /// should step now.
    pub fn breathe(&mut self, tx: &mut rune::Tx) -> bool {
        if !self.m.read().media.reduced_motion() {
            self.ui.shell.breathing.clear();
            return false;
        }
        let now = self.ui.clock.now();
        let b = &mut self.ui.shell.breathing;
        if !b.seen.get() {
            b.next_at = None;
            b.woke_at = None;
            return false;
        }
        if let Some(at) = b.next_at {
            let remaining = at - now;
            if remaining > 1e-4 {
                if !b.woke_at.is_some_and(|w| w <= at + 1e-4 && w - now > 0.005) {
                    tx.wake_after(Duration::from_secs_f64(remaining));
                    b.woke_at = Some(at);
                }
                return false;
            }
        }
        b.seen.set(false);
        let next = now + BREATH_STEP;
        b.next_at = Some(next);
        b.woke_at = Some(next);
        tx.wake_after(Duration::from_secs_f64(BREATH_STEP));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::Cache;

    fn reduced_motion_teams() -> Teams {
        let s = Teams::from_cache(Cache::Fixtures(Default::default()), None);
        s.m.read().media.note_reduced_motion(true);
        s
    }

    #[test]
    fn the_breath_runs_from_full_to_a_third_and_back() {
        assert!((breath(0.0) - 0.35).abs() < 1e-4);
        assert!((breath(BREATH / 2.0) - 1.0).abs() < 1e-4);
        assert!((breath(BREATH) - 0.35).abs() < 1e-3);
        assert!(breath(BREATH / 4.0) > 0.6 && breath(BREATH / 4.0) < 0.7);
    }

    #[test]
    fn breathing_paces_steps_to_breath_step_and_stops_when_spinner_leaves() {
        let mut s = reduced_motion_teams();
        let mut tx = rune::Tx::default();
        s.ui.clock.polled(1.0);
        assert!(!s.breathe(&mut tx), "idle with no spinner");

        // View drew a spinner: first poll steps and schedules BREATH_STEP ahead.
        s.ui.shell.breathing.seen.set(true);
        assert!(s.breathe(&mut tx));
        assert!(s.ui.shell.breathing.next_at.is_some_and(|at| (at - (1.0 + BREATH_STEP)).abs() < 1e-9));

        // Another frame 10 ms later while the spinner is still shown skips a
        // redundant view rebuild until BREATH_STEP has elapsed.
        s.ui.shell.breathing.seen.set(true);
        s.ui.clock.polled(1.010);
        assert!(!s.breathe(&mut tx));

        // Once BREATH_STEP elapses, it steps again.
        s.ui.clock.polled(1.0 + BREATH_STEP);
        assert!(s.breathe(&mut tx));

        // Next poll after the spinner is gone stops cleanly.
        s.ui.clock.polled(1.0 + 2.0 * BREATH_STEP);
        assert!(!s.breathe(&mut tx));
        assert!(s.ui.shell.breathing.next_at.is_none());
        assert!(s.ui.shell.breathing.woke_at.is_none());
    }

    #[test]
    fn turning_off_reduced_motion_clears_breathing_immediately() {
        let mut s = reduced_motion_teams();
        let mut tx = rune::Tx::default();
        s.ui.clock.polled(2.0);
        s.ui.shell.breathing.seen.set(true);
        assert!(s.breathe(&mut tx));
        s.ui.shell.breathing.seen.set(true);
        s.m.read().media.note_reduced_motion(false);
        assert!(!s.breathe(&mut tx));
        assert!(!s.ui.shell.breathing.seen.get());
        assert!(s.ui.shell.breathing.next_at.is_none());
    }
}
