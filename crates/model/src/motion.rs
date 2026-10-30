//! The app's motion language as numbers: the durations every entrance
//! shares and its ease-out curve. Each UI applies them its own way (the
//! GPUI app's `src/ui/motion.rs` says how, and why).

use std::time::Duration;

/// Menus, pickers, flyouts.
pub const POPOVER: Duration = Duration::from_millis(150);
/// Dialogs and the lightbox.
pub const MODAL: Duration = Duration::from_millis(220);
/// How long a panel (the sidebar, the thread panel) takes to slide open or
/// closed when Settings > Appearance > Panel animations is left alone.
pub const PANEL_MS: u16 = 200;
/// A toggle's knob.
pub const TOGGLE: Duration = Duration::from_millis(140);
/// What everything shrinks to under reduced motion: a quick cross-fade.
pub const REDUCED: Duration = Duration::from_millis(90);
/// How long a load may take before anything shows for it: quick ones
/// finish unannounced rather than flashing an indicator.
pub const LOADING_DELAY: Duration = Duration::from_millis(250);
/// Strong ease-out, `cubic-bezier(0.23, 1, 0.32, 1)`: immediate movement
/// that settles, so a 150 ms entrance reads as instant.
pub const EASE_OUT: [f64; 4] = [0.23, 1.0, 0.32, 1.0];
