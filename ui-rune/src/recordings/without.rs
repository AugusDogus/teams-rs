//! The Recordings view in a build without calls (no `calls` feature): it
//! has no teams-call to read the recordings or play them, so the view says
//! so.

use rune::{El, Tx};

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
    pub fn recordings_shown(&mut self) {}

    pub fn recordings_started(&mut self) {}

    pub fn record_calls_turned_on(&mut self) {}

    pub fn tick_recordings(&mut self) -> bool {
        false
    }

    pub fn recordings_poll(&mut self, _: &mut Tx) -> bool {
        false
    }
}

/// The note in the view's place.
pub fn view(_: &Teams, _: f32) -> El {
    let t = Look::current();
    anomaly_rune_ui::EmptyState::new("view-placeholder", &crate::icons::RECORDINGS, "No recordings")
        .description("This build has no recordings. Open a build with calls enabled to view them.")
        .build(t.paint()).grow(1.0).min_h(0.0).justify_center().px(8.0)
}
