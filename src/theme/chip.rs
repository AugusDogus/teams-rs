//! The colour of an inline chip's words, T3 Code's way (its
//! `contextChipVariables` and `solveOklchLightness`, pull request 25066):
//! a chip has no box, so its words carry it, in an accent that keeps its
//! hue and chroma and moves only in lightness until it reads at 5:1 on
//! every surface a chip stands on. A tinted pill with accent words on it
//! fell under 4.5:1 on coloured themes there.

use gpui::{Hsla, Rgba};

/// What a chip's words must reach against each surface: a margin over the
/// 4.5:1 of body text, a chip's label being short.
pub(super) const CONTRAST: f64 = 5.;

/// A colour as lightness, chroma and hue in degrees (OKLCH).
#[derive(Clone, Copy)]
pub(super) struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

/// T3 Code's accent for each kind of chip (`CONTEXT_CHIP_ACCENTS`), in its
/// order: the hue and chroma a kind keeps on every theme. Most are kinds
/// only T3 Code has; they are here whole so that what it checks of them is
/// checked here, and a kind added later takes its colour from the table.
pub(super) const ACCENTS: [(&str, Oklch); 23] = [
    ("image", Oklch { l: 0.62, c: 0.136, h: 237. }),
    ("video", Oklch { l: 0.62, c: 0.16, h: 48. }),
    ("file", Oklch { l: 0.62, c: 0.136, h: 237. }),
    ("mention", Oklch { l: 0.62, c: 0.11, h: 215. }),
    ("terminal", Oklch { l: 0.62, c: 0.134, h: 163. }),
    ("element", Oklch { l: 0.62, c: 0.134, h: 70. }),
    ("preview-annotation", Oklch { l: 0.62, c: 0.134, h: 70. }),
    ("review-comment", Oklch { l: 0.62, c: 0.16, h: 292. }),
    ("pull-request", Oklch { l: 0.62, c: 0.16, h: 277. }),
    ("pr-open", Oklch { l: 0.62, c: 0.134, h: 163. }),
    ("pr-draft", Oklch { l: 0.62, c: 0.02, h: 259. }),
    ("pr-merged", Oklch { l: 0.62, c: 0.16, h: 292. }),
    ("pr-closed", Oklch { l: 0.62, c: 0.16, h: 16. }),
    ("skill", Oklch { l: 0.62, c: 0.16, h: 322. }),
    ("model", Oklch { l: 0.62, c: 0.13, h: 105. }),
    ("thread", Oklch { l: 0.62, c: 0.12, h: 190. }),
    ("environment", Oklch { l: 0.62, c: 0.11, h: 145. }),
    ("citation", Oklch { l: 0.62, c: 0.16, h: 259. }),
    ("doc-pdf", Oklch { l: 0.62, c: 0.16, h: 24. }),
    ("doc-word", Oklch { l: 0.62, c: 0.136, h: 248. }),
    ("doc-spreadsheet", Oklch { l: 0.62, c: 0.134, h: 148. }),
    ("doc-slides", Oklch { l: 0.62, c: 0.134, h: 56. }),
    ("doc-epub", Oklch { l: 0.62, c: 0.16, h: 291. }),
];

/// The kinds of chip this app draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A person tagged.
    Mention,
    /// A picture's token with no picture behind it.
    Image,
}

impl Kind {
    pub(super) fn accent(self) -> Oklch {
        let name = match self {
            Kind::Mention => "mention",
            Kind::Image => "image",
        };
        ACCENTS.iter().find(|(kind, _)| *kind == name).map_or(ACCENTS[0].1, |(_, accent)| *accent)
    }
}

/// Whether a surface is a dark one, as T3 Code tells it.
pub(super) fn is_dark(surface: Srgb) -> bool {
    luminance(surface) < 0.179
}

/// sRGB channels, 0 to 1.
type Srgb = [f64; 3];

fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn from_linear(c: f64) -> f64 {
    let c = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1. / 2.4) - 0.055 };
    c.clamp(0., 1.)
}

#[cfg(test)]
pub(super) fn oklch_of(rgb: Srgb) -> Oklch {
    let [r, g, b] = rgb.map(to_linear);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    let a = 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s;
    let bb = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s;
    Oklch { l: 0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s, c: a.hypot(bb), h: bb.atan2(a).to_degrees().rem_euclid(360.) }
}

/// Linear sRGB, which a colour outside the gamut leaves 0 to 1.
fn linear_of(color: Oklch) -> [f64; 3] {
    let (a, b) = (color.c * color.h.to_radians().cos(), color.c * color.h.to_radians().sin());
    let l = (color.l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (color.l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (color.l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
}

/// The colour as the screen has it: its chroma brought into sRGB where it
/// is outside, each channel one of 256.
fn srgb_of(color: Oklch) -> Srgb {
    let fits = |c: f64| linear_of(Oklch { c, ..color }).iter().all(|channel| (-0.0001..=1.0001).contains(channel));
    let mut chroma = color.c;
    if !fits(chroma) {
        let (mut low, mut high) = (0., chroma);
        for _ in 0..24 {
            let mid = (low + high) / 2.;
            if fits(mid) { low = mid } else { high = mid }
        }
        chroma = low;
    }
    linear_of(Oklch { c: chroma, ..color }).map(|channel| (from_linear(channel) * 255.).round() / 255.)
}

fn luminance(rgb: Srgb) -> f64 {
    let [r, g, b] = rgb.map(to_linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub(super) fn contrast(a: Srgb, b: Srgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub(super) fn srgb(color: Hsla) -> Srgb {
    let Rgba { r, g, b, .. } = color.to_rgb();
    [f64::from(r), f64::from(g), f64::from(b)]
}

/// `top` laid over `base` by its alpha.
pub(super) fn over(base: Srgb, top: Hsla) -> Srgb {
    let (alpha, top) = (f64::from(top.a), srgb(top));
    [0, 1, 2].map(|i| top[i] * alpha + base[i] * (1. - alpha))
}

/// `accent` with its lightness moved, darker on light surfaces and lighter
/// on dark ones, until it reads at [`CONTRAST`] on each of `surfaces`
/// (opaque colours): as it is where it already does, and as near as black
/// or white comes where the surfaces are too far apart for one colour.
pub(super) fn solve(base: Oklch, surfaces: &[Srgb]) -> Hsla {
    let worst = |color: Srgb| surfaces.iter().map(|surface| contrast(color, *surface)).fold(f64::INFINITY, f64::min);
    let (black, white) = (worst([0.; 3]), worst([1.; 3]));
    let darker = black >= white;
    let wanted = CONTRAST.min(black.max(white));
    let reads = |l: f64| worst(srgb_of(Oklch { l, ..base })) >= wanted;
    let lightness = if reads(base.l) {
        base.l
    } else {
        // (`reads` holds at one end: black's or white's.)
        let (mut low, mut high) = if darker { (0., base.l) } else { (base.l, 1.) };
        for _ in 0..18 {
            let mid = (low + high) / 2.;
            match (reads(mid), darker) {
                (true, true) | (false, false) => low = mid,
                (true, false) | (false, true) => high = mid,
            }
        }
        if darker { low } else { high }
    };
    let [r, g, b] = srgb_of(Oklch { l: lightness, ..base });
    Rgba { r: r as f32, g: g as f32, b: b as f32, a: 1. }.into()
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
