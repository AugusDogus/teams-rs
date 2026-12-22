//! Builds without calls have no local recording library. The browser
//! demo plays bundled meetings with its own decoder.

#[cfg(not(target_arch = "wasm32"))]
use rune::Tx;

#[cfg(target_arch = "wasm32")]
mod item;
#[cfg(target_arch = "wasm32")]
mod view;
#[cfg(target_arch = "wasm32")]
#[path = "../../web/src/recording_catalog.rs"]
mod catalog;
#[cfg(target_arch = "wasm32")]
#[path = "../../web/src/recording.rs"]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::{RecordingsUi, view};
#[cfg(target_arch = "wasm32")]
pub(crate) use view::{SWITCH_WIDTH, layout_switch};

#[cfg(not(target_arch = "wasm32"))]
use crate::look::Look;
use crate::state::Teams;

#[cfg(not(target_arch = "wasm32"))]
/// Nothing to keep.
#[derive(Default)]
pub struct RecordingsUi;

#[cfg(not(target_arch = "wasm32"))]
impl RecordingsUi {
    pub fn of(_: &crate::services::Cache) -> RecordingsUi {
        RecordingsUi
    }

    pub fn wake_with(&mut self, _: rune::Waker) {}
}

impl Teams {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn recordings_shown(&mut self) {}

    pub fn recordings_started(&mut self) {}

    pub fn record_calls_turned_on(&mut self) {}

    pub fn tick_recordings(&mut self) -> bool {
        false
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn recordings_poll(&mut self, _: &mut Tx) -> bool {
        false
    }
}

/// The note in the view's place.
#[cfg(not(target_arch = "wasm32"))]
pub fn view(_: &Teams, _: f32) -> rune::El {
    let t = Look::current();
    anomaly_rune_ui::EmptyState::new("view-placeholder", &crate::icons::RECORDINGS, "No recordings")
        .description("This build has no recordings. Open a build with calls enabled to view them.")
        .build(t.paint()).grow(1.0).min_h(0.0).justify_center().px(8.0)
}
