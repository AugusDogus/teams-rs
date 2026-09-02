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
use std::time::Duration;

use gpui::{px, Animation, AnimationExt as _, AnyElement, Element, IntoElement, Styled};

use super::scroll::CubicBezier;

/// Menus, pickers, flyouts.
pub const POPOVER: Duration = Duration::from_millis(150);
/// Dialogs and the lightbox.
pub const MODAL: Duration = Duration::from_millis(220);
/// Panels sliding open (sidebar, thread panel).
pub const PANEL: Duration = Duration::from_millis(200);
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
