//! What the window reaches outside itself: the backend (offline only, for
//! now) and the cache conversations are first read from.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use teams_core::store;

/// The window's services, beside its model and UI state.
pub struct Services {
    pub backend: Backend,
    pub cache: Cache,
}

/// How the window reaches Teams.
pub enum Backend {
    /// It doesn't: everything shown comes from the cache. Scenes, `--snap`,
    /// `--tree` and every test run this way, and so does every run until
    /// the network lands (an `Online` backend holding the client, the
    /// runtime and the app's handle).
    Offline,
}

/// Where the cached sidebar and transcripts are read from. Nothing is ever
/// written to either.
pub enum Cache {
    /// A directory of cache files: the GPUI app's (teams-core's
    /// `store::cache_root`, `~/.cache/teams-client`). Only read, never
    /// created: teams-core's `store::load` would create it.
    Disk(PathBuf),
    /// Files held in memory by name (`sidebar.json`, `msg-<key>.json`):
    /// scenes and tests, which never read the disk, so they draw the same
    /// anywhere.
    Fixtures(HashMap<String, String>),
}

impl Cache {
    /// The cache file `name` parsed, or `None` when it is missing or
    /// doesn't parse (an older or newer app's shape): either way there is
    /// nothing cached to show, as for the GPUI app.
    pub fn load<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        match self {
            Cache::Disk(dir) => serde_json::from_slice(&std::fs::read(dir.join(name)).ok()?).ok(),
            Cache::Fixtures(files) => serde_json::from_str(files.get(name)?).ok(),
        }
    }

    /// The name a conversation's cached messages are kept under, as the
    /// GPUI app saves them.
    pub fn messages_file(conv_id: &str) -> String {
        format!("msg-{}.json", store::conv_key(conv_id))
    }
}
