//! Named states for `--snap --scene`, drawn from the synthetic fixtures in
//! `tests/fixtures` (invented people and chats), so a scene draws the same
//! wherever it runs and never reads the cache.

use std::collections::HashMap;

use crate::services::Cache;
use crate::state::Teams;

/// The fixtures' cache files, by name.
const FIXTURES: &[(&str, &str)] = &[
    ("sidebar.json", include_str!("../tests/fixtures/sidebar.json")),
];

/// The fixture files as a cache.
fn fixture_cache() -> Cache {
    Cache::Fixtures(FIXTURES.iter().map(|(name, json)| (name.to_string(), json.to_string())).collect())
}

/// The fixtures' window.
pub fn fixtures() -> Teams {
    Teams::from_cache(fixture_cache())
}

/// A window with no cache at all.
pub fn no_cache() -> Teams {
    Teams::from_cache(Cache::Fixtures(HashMap::new()))
}

pub const SCENES: &[(&str, fn(&mut Teams))] = &[
    ("default", |s| *s = fixtures()),
    ("no-cache", |s| *s = no_cache()),
];
