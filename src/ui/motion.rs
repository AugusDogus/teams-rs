//! The app's motion language, in one place: the durations and curves every
//! entrance shares, and the helpers that apply them.
//!
//! The rules (Emil Kowalski's animation guidance, Apple's fluid-interface
//! principles), translated to gpui:
//! - Entrances ease out on a strong curve and stay well under 300 ms;
//!   exits are instant, and nothing keyboard-driven or seen hundreds of
//!   times a day (the hover reactor bar, list selection) animates at all.
//! - Popovers arrive from their trigger's side (a few pixels of travel
//!   toward the pointer); modals rise in place under a fading scrim.
//! - The desktop's reduced-motion preference (GNOME's
//!   `enable-animations`) trims motion to short cross-fades; travel and
//!   slides are dropped, opacity is kept so state changes still read.
//!
//! gpui has no transforms on elements, so travel is a small relative offset
//! and "scale from 0.95" becomes "rise a few pixels": the same cue, that
//! something arrived rather than switched on.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{percentage, px, Animation, AnimationExt as _, AnyElement, Element, Hsla, IntoElement, ParentElement as _, Styled, Transformation};

use super::scroll::CubicBezier;

/// Menus, pickers, flyouts.
pub const POPOVER: Duration = Duration::from_millis(150);
/// Dialogs and the lightbox.
pub const MODAL: Duration = Duration::from_millis(220);
/// Panels sliding open (sidebar, thread panel): Settings > Appearance >
/// Panel animations, in ms (0 is instant).
static PANEL_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(200);

/// How long a panel takes to slide open or closed (never zero: an
/// animation of no length divides by it; 1 ms reads as instant).
pub fn panel() -> Duration {
    Duration::from_millis(u64::from(PANEL_MS.load(std::sync::atomic::Ordering::Relaxed).max(1)))
}

pub fn set_panel_ms(ms: u16) {
    PANEL_MS.store(u32::from(ms), std::sync::atomic::Ordering::Relaxed);
}
/// A toggle's knob.
pub const TOGGLE: Duration = Duration::from_millis(140);
/// What everything shrinks to under reduced motion: a quick cross-fade.
const REDUCED: Duration = Duration::from_millis(90);

/// Strong ease-out, `cubic-bezier(0.23, 1, 0.32, 1)`: immediate movement
/// that settles, so a 150 ms entrance reads as instant.
pub fn ease_out() -> impl Fn(f32) -> f32 {
    let curve = CubicBezier::new(0.23, 1.0, 0.32, 1.0);
    move |t| curve.solve(f64::from(t.clamp(0.0, 1.0))) as f32
}

/// Whether the desktop asked for reduced motion: `TEAMS_REDUCED_MOTION`,
/// or GNOME's `org.gnome.desktop.interface enable-animations` being off.
/// Read once; it's a session setting.
pub fn reduced() -> bool {
    static REDUCED_MOTION: OnceLock<bool> = OnceLock::new();
    *REDUCED_MOTION.get_or_init(|| {
        if std::env::var_os("TEAMS_REDUCED_MOTION").is_some() {
            return true;
        }
        #[cfg(target_os = "macos")]
        return std::process::Command::new("defaults")
            .args(["read", "com.apple.universalaccess", "reduceMotion"])
            .output()
            .ok()
            .is_some_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "1");
        #[cfg(not(target_os = "macos"))]
        std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .output()
            .ok()
            .is_some_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "false")
    })
}

/// A popover arriving from its trigger: fades in while travelling `dx`,
/// `dy` pixels to rest (pass the direction it opens *toward*, negated:
/// a menu below the pointer takes `dy = -4`, one beside it `dx = -4`).
pub fn pop_in<E: Element + Styled>(id: impl Into<gpui::ElementId>, panel: E, dx: f32, dy: f32) -> AnyElement {
    let reduce = reduced();
    let duration = if reduce { REDUCED } else { POPOVER };
    panel
        .with_animation(id, Animation::new(duration).with_easing(ease_out()), move |panel, t| {
            let panel = panel.opacity(t);
            if reduce {
                panel
            } else {
                panel.relative().left(px(dx * (1.0 - t))).top(px(dy * (1.0 - t)))
            }
        })
        .into_any_element()
}

/// A modal's scrim and panel arriving together: the scrim fades in, and
/// the centred panel rises a few pixels into place (the padding above it
/// shrinks, so the scrim never shows a gap).
pub fn modal_in<E: Element + Styled>(id: impl Into<gpui::ElementId>, overlay: E) -> AnyElement {
    let reduce = reduced();
    let duration = if reduce { REDUCED } else { MODAL };
    overlay
        .with_animation(id, Animation::new(duration).with_easing(ease_out()), move |overlay, t| {
            let overlay = overlay.opacity(t);
            if reduce {
                overlay
            } else {
                overlay.pt(px(16.0 * (1.0 - t)))
            }
        })
        .into_any_element()
}

/// A tab arriving on the edge it is attached by: it grows up out of that
/// edge, its content coming up with its top, while it fades in. `height`
/// is the tab's own. Under reduced motion it fades in where it is.
pub fn rise_in<E: IntoElement>(id: impl Into<gpui::ElementId>, tab: E, height: f32) -> AnyElement {
    let reduce = reduced();
    let duration = if reduce { REDUCED } else { panel() };
    gpui::div()
        .flex_none()
        .overflow_hidden()
        .child(tab)
        .with_animation(id, Animation::new(duration).with_easing(ease_out()), move |clip, t| {
            let clip = clip.opacity(t);
            if reduce {
                clip
            } else {
                clip.h(px(height * t))
            }
        })
        .into_any_element()
}

/// How far up its hop a dot of a row of three is, 0 at rest to 1 at its
/// top, `t` of the way through the row's cycle: each hops in turn in the
/// cycle's first part, and the row rests for the remainder.
pub fn dot_hop(t: f32, ix: usize) -> f32 {
    const HOP: f32 = 0.42;
    const STAGGER: f32 = 0.14;
    let phase = (t - ix as f32 * STAGGER).rem_euclid(1.0);
    if phase < HOP { (std::f32::consts::PI * phase / HOP).sin() } else { 0.0 }
}

/// How often what shows hopping dots draws again. Not every frame of the
/// display: each step is a whole frame of the app's, for as long as
/// someone types, and dots this small read as moving at a film's rate.
pub const DOTS_FRAME: Duration = Duration::from_millis(42);
const DOTS_CYCLE: Duration = Duration::from_millis(1300);

/// One of three dots that hop in turn, for someone at work on something
/// (typing): it rises a little and brightens. Under reduced motion it
/// brightens where it is. It is drawn where the clock has it, so whoever
/// shows it draws again every `DOTS_FRAME`.
pub fn hopping_dot(ix: usize, color: Hsla) -> gpui::Div {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    let cycle = DOTS_CYCLE.as_secs_f64();
    let hop = dot_hop((BEGAN.get_or_init(Instant::now).elapsed().as_secs_f64() % cycle / cycle) as f32, ix);
    let dot = gpui::div().flex_none().relative().size(px(4.)).rounded_full().bg(color.opacity(0.45 + 0.55 * hop));
    if reduced() { dot } else { dot.top(px(-2.5 * hop)) }
}

/// How long a load may take before anything shows for it: quick ones
/// finish unannounced rather than flashing an indicator.
pub const LOADING_DELAY: Duration = Duration::from_millis(250);

/// Whether a load that began at `since` has run long enough to show.
pub fn past_delay(since: Option<Instant>) -> bool {
    since.is_some_and(|at| at.elapsed() >= LOADING_DELAY)
}

/// A small, quiet activity glyph: a three-quarter ring turning once a
/// second. Under reduced motion it breathes in place instead of turning.
pub fn spinner(id: impl Into<gpui::ElementId>, size: f32, color: Hsla) -> AnyElement {
    let glyph = super::icons::icon("loader-circle", size, color);
    if reduced() {
        return glyph
            .with_animation(id, Animation::new(Duration::from_millis(1400)).repeat(), |glyph, t| {
                glyph.opacity(0.35 + 0.65 * (1.0 - (2.0 * t - 1.0).abs()))
            })
            .into_any_element();
    }
    glyph
        .with_animation(id, Animation::new(Duration::from_millis(1000)).repeat(), |glyph, t| {
            glyph.with_transformation(Transformation::rotate(percentage(t)))
        })
        .into_any_element()
}

/// A toggle's knob sliding between its two rests. Only for the flip the
/// user just made: a knob that is simply being drawn stays put.
pub fn knob_slide<E: Element + Styled>(id: impl Into<gpui::ElementId>, knob: E, from: f32, to: f32) -> AnyElement {
    if reduced() {
        return knob.ml(px(to)).into_any_element();
    }
    knob.with_animation(id, Animation::new(TOGGLE).with_easing(ease_out()), move |knob, t| {
        knob.ml(px(from + (to - from) * t))
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::dot_hop;

    #[test]
    fn three_dots_hop_in_turn_and_then_rest_together() {
        // Each begins at rest, later than the one before it, and has its top to itself.
        let top = |ix: usize| 0.21 + ix as f32 * 0.14;
        for ix in 0..3 {
            assert_eq!(dot_hop(ix as f32 * 0.14, ix), 0.0);
            assert!(dot_hop(top(ix), ix) > 0.99, "dot {ix} is at its top");
            for other in (0..3).filter(|other| *other != ix) {
                assert!(dot_hop(top(ix), other) < 0.6, "dot {other} is lower while {ix} is at its top");
            }
        }
        // The row rests before the cycle comes round, and comes round without a jump.
        for ix in 0..3 {
            assert_eq!(dot_hop(0.8, ix), 0.0);
            assert_eq!(dot_hop(0.99, ix), 0.0);
        }
        assert!(dot_hop(0.0, 0).abs() < 1e-6);
    }
}
