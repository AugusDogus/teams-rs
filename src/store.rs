//! Tiny on-disk cache so the app shows the last-known sidebar and open
//! conversation instantly on startup instead of a blank list, then refreshes
//! live in the background. Everything here is best-effort: a missing or corrupt
//! cache file simply means we fall back to a live fetch.

use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::Serialize;

/// `~/.cache/teams-client`, created on demand. Falls back to the working dir
/// if `$HOME` is unset.
fn cache_dir() -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join(".cache").join("teams-client");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// A filesystem-safe key for a conversation id (`19:…@unq.gbl.spaces`).
pub fn conv_key(conversation_id: &str) -> String {
    conversation_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Load and deserialize `name` from the cache, or `None` if absent/unreadable.
pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    let bytes = std::fs::read(cache_dir().join(name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Serialize `value` to `name` in the cache. Best-effort; errors are ignored
/// because a failed cache write must never break the live app.
pub fn save<T: Serialize>(name: &str, value: &T) {
    if let Ok(bytes) = serde_json::to_vec(value) {
        let _ = std::fs::write(cache_dir().join(name), bytes);
    }
}
