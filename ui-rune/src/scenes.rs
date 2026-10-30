//! Named states for `--snap --scene`, drawn from the synthetic fixtures in
//! `tests/fixtures` (invented people and chats), so a scene draws the same
//! wherever it runs and never reads the cache.

use std::collections::HashMap;

use crate::services::Cache;
use crate::state::{Pane, Teams};

/// The fixtures' cache files, by name.
const FIXTURES: &[(&str, &str)] = &[
    ("sidebar.json", include_str!("../tests/fixtures/sidebar.json")),
    ("msg-19_fx_design_review_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_design_review_thread_v2.json")),
    ("msg-19_fx_me_fx_mira_unq_gbl_spaces.json", include_str!("../tests/fixtures/msg-19_fx_me_fx_mira_unq_gbl_spaces.json")),
    ("msg-19_fx_release_train_thread_v2.json", include_str!("../tests/fixtures/msg-19_fx_release_train_thread_v2.json")),
];

/// The fixtures' group chat with the longest transcript, which the `chat`
/// scene opens.
pub const DESIGN_REVIEW: &str = "19:fx-design-review@thread.v2";

/// The fixture files as a cache.
fn fixture_cache() -> Cache {
    Cache::Fixtures(FIXTURES.iter().map(|(name, json)| (name.to_string(), json.to_string())).collect())
}

/// The fixtures' window with nothing open.
pub fn fixtures() -> Teams {
    Teams::from_cache(fixture_cache(), None)
}

/// A window with no cache at all.
pub fn no_cache() -> Teams {
    Teams::from_cache(Cache::Fixtures(HashMap::new()), None)
}

pub const SCENES: &[(&str, fn(&mut Teams))] = &[
    ("default", |s| *s = fixtures()),
    ("chat", |s| {
        *s = fixtures();
        s.open(Pane::Main, DESIGN_REVIEW, None);
    }),
    ("no-cache", |s| *s = no_cache()),
];
