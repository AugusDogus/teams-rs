//! The activity spinner: a three-quarter ring turning once a second, or
//! under reduced motion breathing in opacity instead (the GPUI app's
//! `motion::spinner`): rune stills loops then, so the breathing is
//! stepped by the poll's clock ([`Teams::breathe`]). rune-kit's `Loader`
//! stands still under reduced motion (gap G17), hence this. Everything
//! else moves as rune-kit's own controls and overlays do (`docs/app.md`'s
//! Motion table); what the GPUI app's motion was is in its
//! `src/ui/motion.rs`.

use std::cell::Cell;

use rune::{Color, El, icon};

use crate::state::Teams;

/// How long the reduced-motion spinner takes to breathe out and in (the
/// GPUI app's 1.4 s), and how often its opacity is stepped.
const BREATH: f64 = 1.4;
const BREATH_STEP: f64 = 1.0 / 30.0;

/// Whether a spinner breathed in the last view, so the poll steps it.
#[derive(Default)]
pub struct Breathing(Cell<bool>);

/// A small, quiet activity glyph keyed `key`: a three-quarter ring turning
/// once a second, or under reduced motion breathing in place, its opacity
/// from the poll's clock (the GPUI app's `motion::spinner`).
pub fn spinner(s: &Teams, key: &str, size: f32, color: Color) -> El {
    let glyph = icon(&crate::icons::LOADER_CIRCLE, size).key(key).color(color);
    if !s.m.read().media.reduced_motion() {
        return glyph.looping(rune::LoopSpec::rotation(1.0));
    }
    s.ui.shell.breathing.0.set(true);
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
    /// step of its breath is asked for. Whether one is breathing.
    pub fn breathe(&mut self, tx: &mut rune::Tx) -> bool {
        let breathing = self.ui.shell.breathing.0.replace(false);
        if breathing {
            tx.wake_after(std::time::Duration::from_secs_f64(BREATH_STEP));
        }
        breathing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_breath_runs_from_full_to_a_third_and_back() {
        assert!((breath(0.0) - 0.35).abs() < 1e-4);
        assert!((breath(BREATH / 2.0) - 1.0).abs() < 1e-4);
        assert!((breath(BREATH) - 0.35).abs() < 1e-3);
        assert!(breath(BREATH / 4.0) > 0.6 && breath(BREATH / 4.0) < 0.7);
    }
}
