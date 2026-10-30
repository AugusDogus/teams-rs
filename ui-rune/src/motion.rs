//! The app's motion language on rune, as the GPUI app's `src/ui/motion.rs`
//! applies teams-model's numbers: a popover arrives from its trigger (a
//! 150 ms fade on a strong ease-out, travelling 4 points to rest), a
//! dialog rises in place under its fading scrim (220 ms, 16 points), and
//! exits are instant (whoever closes one commits instantly, `Tx::instant`,
//! and the exit itself takes a millisecond, for the paths that can't).
//! Under reduced motion travel is dropped and what is left is a fade
//! (rune does that for every transition, its fade rune-motion's
//! `REDUCED_FADE`, 180 ms: the GPUI app's is 90 ms, a length rune leaves
//! no app to choose), and the activity spinner breathes in opacity
//! instead of turning: rune stills loops then, so the breathing is
//! stepped by the poll's clock ([`Teams::breathe`]).

use std::cell::Cell;

use rune::{Color, El, Spring, SpringPair, Transition, icon};
use teams_model::motion::{MODAL, POPOVER};

use crate::state::Teams;

/// A dialog's panel rises this far into place: the GPUI app's `modal_in`
/// shrinks the padding over its centred panel from 16 px to none, which
/// moves the panel half that.
pub const MODAL_RISE: f32 = 8.0;
/// A popover's travel toward its trigger (the GPUI app's 4 px).
pub const POP_TRAVEL: f32 = 4.0;
/// How long the reduced-motion spinner takes to breathe out and in (the
/// GPUI app's 1.4 s), and how often its opacity is stepped.
const BREATH: f64 = 1.4;
const BREATH_STEP: f64 = 1.0 / 30.0;

/// How an exit goes: at once, gone the frame after (rune's `Spring::NONE`,
/// which reduced motion leaves instant, where it stretched a millisecond's
/// spring into a fade). Most dismissals commit instantly (`Tx::instant`),
/// but rune hands a modal's own dismissal (Escape while focus is in it)
/// no `Tx`, and its exit would otherwise fade over rune's shortest, 100 ms.
const EXIT: Spring = Spring::NONE;

/// The enter springs at `entrance`'s length, and the exit at once.
fn springs(entrance: std::time::Duration) -> SpringPair {
    SpringPair::new(Spring::new(entrance.as_secs_f32(), 0.0), EXIT)
}

/// A popover arriving from its trigger: it fades in while travelling
/// `(dx, dy)` points to rest (the direction it opens toward, negated: a
/// menu under its trigger takes `dy = -4`), over [`POPOVER`].
pub fn pop_in(dx: f32, dy: f32) -> Transition {
    let enter = Transition::offset(dx, dy).combined(Transition::opacity());
    Transition::asymmetric(enter, Transition::opacity()).springs(springs(POPOVER))
}

/// A dialog arriving: its scrim fades in over [`MODAL`] and the panel,
/// riding it, rises [`MODAL_RISE`] points into place (`menu::modal` draws
/// the scrim tall enough that it never shows a gap).
pub fn modal_in() -> Transition {
    let enter = Transition::offset(0.0, MODAL_RISE).combined(Transition::opacity());
    Transition::asymmetric(enter, Transition::opacity()).springs(springs(MODAL))
}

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

    #[test]
    fn a_popover_and_a_dialog_arrive_on_their_lengths() {
        let pop = pop_in(0.0, -POP_TRAVEL);
        assert_eq!(pop.springs.enter.duration, 0.15);
        assert_eq!((pop.insertion.offset.y, pop.insertion.opacity), (-POP_TRAVEL, 0.0));
        assert_eq!(pop.removal.offset.y, 0.0, "nothing travels on the way out");
        assert!(pop.springs.exit.duration <= 0.001, "nor fades");
        let modal = modal_in();
        assert_eq!((modal.springs.enter.duration, modal.insertion.offset.y, modal.insertion.opacity), (0.22, MODAL_RISE, 0.0));
    }
}
