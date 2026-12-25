//! Durations the app's motion shares.

use std::time::Duration;

/// How long a panel (the sidebar, the thread panel) takes to slide open or
/// closed when Settings > Appearance > Panel animations is left alone.
pub const PANEL_MS: u16 = 200;
/// How long a load may take before anything shows for it: quick ones
/// finish unannounced rather than flashing an indicator.
pub const LOADING_DELAY: Duration = Duration::from_millis(250);
