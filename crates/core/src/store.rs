//! Tiny on-disk cache so the app shows the last-known sidebar and open
//! conversation instantly on startup instead of a blank list, then refreshes
//! live in the background. Everything here is best-effort: a missing or corrupt
//! cache file simply means we fall back to a live fetch.

use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::Serialize;

/// `~/.cache/teams-client`, created on demand. Falls back to the working dir
/// if `$HOME` is unset.
pub fn cache_dir() -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join(".cache").join("teams-client");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// A filesystem-safe key for a conversation id (`19:…@unq.gbl.spaces`).
/// `~/.local/share/teams-client` (or under `$XDG_DATA_HOME`): what the app
/// keeps for good rather than as a cache, such as its ffmpeg.
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("teams-client");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Where a shared video is kept for playback, under a key of the caller's
/// (the file's url hashed, say).
pub fn video_path(key: &str) -> PathBuf {
    let dir = cache_dir().join("video");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(key)
}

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

/// How long ago the cache entry `name` was written, if it exists.
pub fn age(name: &str) -> Option<std::time::Duration> {
    std::fs::metadata(cache_dir().join(name))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
}

/// How long ago the cached image `key` was written, if it exists.
pub fn image_age(key: &str) -> Option<std::time::Duration> {
    std::fs::metadata(img_dir().join(conv_key(key)))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
}

/// Serialize `value` to `name` in the cache. Best-effort; errors are ignored
/// because a failed cache write must never break the live app.
pub fn save<T: Serialize>(name: &str, value: &T) {
    // A test instance beside the real one (TEAMS_NO_PERSIST=1) keeps its
    // state to itself: it would otherwise write its own, stale, copy of
    // the drafts or the preferences over the running app's.
    if std::env::var_os("TEAMS_NO_PERSIST").is_some() {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(value) {
        let _ = std::fs::write(cache_dir().join(name), bytes);
    }
}

/// `img/` subdirectory for cached image bytes (avatars, message images).
fn img_dir() -> PathBuf {
    let dir = cache_dir().join("img");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Raw cached image bytes for `key`, or `None` if not cached.
pub fn load_image(key: &str) -> Option<Vec<u8>> {
    std::fs::read(img_dir().join(conv_key(key))).ok()
}

/// Where `key`'s image is kept, when it is (see `save_image`).
pub fn image_path(key: &str) -> Option<PathBuf> {
    let path = img_dir().join(conv_key(key));
    path.is_file().then_some(path)
}

/// Persist raw image bytes for `key`. Best-effort.
pub fn save_image(key: &str, bytes: &[u8]) {
    let _ = std::fs::write(img_dir().join(conv_key(key)), bytes);
}

/// Where the app's icon is installed for the desktop (`ensure_desktop_entry`
/// puts it there): the XDG data dir's hicolor theme.
pub fn installed_icon_path() -> Option<std::path::PathBuf> {
    let share = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share")))?;
    Some(share.join("icons/hicolor/scalable/apps/teams-client.svg"))
}
