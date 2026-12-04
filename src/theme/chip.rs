//! Convert GPUI theme colours for the shared chip contrast solver.

use gpui::{Hsla, Rgba};

pub use teams_model::theme::chip::Kind;
pub(super) use teams_model::theme::chip::{Oklch, is_dark};
#[cfg(test)]
pub(super) use teams_model::theme::chip::{ACCENTS, CONTRAST, contrast, oklch_of, srgb_of};
type Srgb = [f64; 3];

pub(super) fn srgb(color: Hsla) -> Srgb {
    let Rgba { r, g, b, .. } = color.to_rgb();
    [f64::from(r), f64::from(g), f64::from(b)]
}

/// `top` laid over `base` by its alpha.
pub(super) fn over(base: Srgb, top: Hsla) -> Srgb {
    let (alpha, top) = (f64::from(top.a), srgb(top));
    [0, 1, 2].map(|i| top[i] * alpha + base[i] * (1. - alpha))
}

pub(super) fn solve(base: Oklch, surfaces: &[Srgb]) -> Hsla {
    let value = teams_model::theme::chip::solve(base, surfaces);
    Rgba { r: value.r, g: value.g, b: value.b, a: value.a }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_goes_to_oklch_and_back() {
        let (_, mention) = ACCENTS[3];
        let back = oklch_of(srgb_of(mention));
        assert!((back.l - 0.62).abs() < 0.005 && (back.c - 0.11).abs() < 0.005 && (back.h - 215.).abs() < 1., "{} {} {}", back.l, back.c, back.h);
        // Black and white are the ends of lightness.
        assert!(oklch_of([0.; 3]).l.abs() < 1e-6 && (oklch_of([1.; 3]).l - 1.).abs() < 1e-4);
        assert!((contrast([0.; 3], [1.; 3]) - 21.).abs() < 1e-9);
    }

    #[test]
    fn an_accent_is_moved_only_as_far_as_it_must_be() {
        let accent = Kind::Mention.accent();
        for surface in [[0.07, 0.07, 0.08], [0.98, 0.98, 0.98], [0.2, 0.12, 0.1], [0.9, 0.95, 0.88]] {
            let solved = srgb(solve(accent, &[surface]));
            let reads = contrast(solved, surface);
            assert!(reads >= CONTRAST, "{surface:?}: {reads}");
            // No further from the surface than the target asks.
            let as_it_is = contrast(srgb_of(accent), surface);
            assert!(reads < CONTRAST + 0.2 || as_it_is >= CONTRAST, "{surface:?}: overshot to {reads}");
        }
        // One that reads already is left as it is.
        let (kept, was) = (srgb(solve(Oklch { l: 0.85, ..accent }, &[[0.07, 0.07, 0.08]])), srgb_of(Oklch { l: 0.85, ..accent }));
        assert!((0..3).all(|i| (kept[i] - was[i]).abs() < 1e-6), "{kept:?} from {was:?}");
    }

    #[test]
    fn surfaces_too_far_apart_get_the_best_one_colour_can_do() {
        // No colour reads at 5:1 on both a dark and a light surface: the
        // one that does best on the worse of them is taken.
        let surfaces = [[0.1, 0.1, 0.1], [0.9, 0.9, 0.9]];
        let solved = srgb(solve(Kind::Mention.accent(), &surfaces));
        let worst = surfaces.iter().map(|s| contrast(solved, *s)).fold(f64::INFINITY, f64::min);
        let ends = [[0.; 3], [1.; 3]].map(|end| surfaces.iter().map(|s| contrast(end, *s)).fold(f64::INFINITY, f64::min));
        assert!(worst >= ends[0].max(ends[1]) - 0.05, "{worst} against {ends:?}");
    }
}
