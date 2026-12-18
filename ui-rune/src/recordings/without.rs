//! Builds without calls have no local recording library. The browser
//! demo provides a single bundled meeting with its own decoder.

use rune::Tx;

#[cfg(target_arch = "wasm32")]
pub use crate::web::recording::view;
#[cfg(not(target_arch = "wasm32"))]
use crate::look::Look;
use crate::state::Teams;

/// Nothing to keep.
#[derive(Default)]
pub struct RecordingsUi;

impl RecordingsUi {
    pub fn of(_: &crate::services::Cache) -> RecordingsUi {
        RecordingsUi
    }

    pub fn wake_with(&mut self, _: rune::Waker) {}
}

impl Teams {
    pub fn recordings_shown(&mut self) {
        #[cfg(target_arch = "wasm32")]
        self.sample_meeting();
    }

    pub fn recordings_started(&mut self) {}

    pub fn record_calls_turned_on(&mut self) {}

    pub fn tick_recordings(&mut self) -> bool {
        false
    }

    pub fn recordings_poll(&mut self, _: &mut Tx) -> bool {
        #[cfg(target_arch = "wasm32")]
        if self.ui.shell.view != teams_model::AppView::Recordings
            && self.ui.layers.video_player.as_ref().is_some_and(|v| matches!(v.source, crate::video::Source::Recording(_)))
        {
            self.ui.layers.video_player = None;
            return true;
        }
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
