//! Tiny on-disk cache so the app shows the last-known sidebar and open
//! conversation instantly on startup instead of a blank list, then refreshes
//! live in the background. Everything here is best-effort: a missing or corrupt
//! cache file simply means we fall back to a live fetch.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::de::DeserializeOwned;
use serde::Serialize;

/// Set by [`set_read_only`]: this process writes none of the state it
/// shares with the app the user runs.
static READ_ONLY: AtomicBool = AtomicBool::new(false);

/// Make this process keep its state to itself (or let it write again): a
/// second copy of the app beside the one the user runs, which shares the
/// cache, the drafts and the session with it, writes none of them while
/// this is on: [`save`] writes nothing, as with `TEAMS_NO_PERSIST`.
pub fn set_read_only(on: bool) {
    READ_ONLY.store(on, Ordering::SeqCst);
}

/// Held by each test that turns [`set_read_only`] on, so tests running
/// at once don't see each other's.
#[cfg(test)]
pub(crate) static READ_ONLY_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Whether [`set_read_only`] is on.
pub fn read_only() -> bool {
    READ_ONLY.load(Ordering::SeqCst)
}

/// Whether this process writes the state it shares: not when it is read
/// only, nor when it is a test instance (`TEAMS_NO_PERSIST=1`).
pub fn persists() -> bool {
    !read_only() && std::env::var_os("TEAMS_NO_PERSIST").is_none()
}

/// `~/.cache/teams-client`, created on demand. Falls back to the working dir
/// if `$HOME` is unset.
pub fn cache_dir() -> PathBuf {
    let dir = cache_root();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Where [`cache_dir`] is, without creating it: for a reader that writes
/// nothing, such as the rune app.
pub fn cache_root() -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(".cache").join("teams-client")
}

/// Write `bytes` to `path` so that no reader ever sees half of them: into
/// `<name>.tmp-<pid>-<n>` beside it, then renamed over it. Another process
/// reading the file (the app beside this one) finds the old contents or
/// the new, never a torn file. A file replaced keeps its permissions, as
/// one written over in place does. On failure the temporary file is
/// removed and `path` is as it was.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // A number per write as well as the pid: two threads saving the same
    // name at once each write a file of their own.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("no file name in {}", path.display())))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let tmp = path.with_file_name(tmp_name);
    let result = std::fs::write(&tmp, bytes)
        .and_then(|()| match std::fs::metadata(path) {
            Ok(old) => std::fs::set_permissions(&tmp, old.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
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
    // A test instance beside the real one (TEAMS_NO_PERSIST=1), or a
    // read-only copy, keeps its state to itself: it would otherwise write
    // its own, stale, copy of the drafts or the preferences over the
    // running app's.
    if !persists() {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(value) {
        let _ = write_atomic(&cache_dir().join(name), &bytes);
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

/// Persist raw image bytes for `key`. Best-effort. Written in every mode
/// (an image is the same whoever fetched it), never torn.
pub fn save_image(key: &str, bytes: &[u8]) {
    let _ = write_atomic(&img_dir().join(conv_key(key)), bytes);
}

/// Where the app's icon is installed for the desktop (`ensure_desktop_entry`
/// puts it there): the XDG data dir's hicolor theme.
pub fn installed_icon_path() -> Option<std::path::PathBuf> {
    let share = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share")))?;
    Some(share.join("icons/hicolor/scalable/apps/teams-client.svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of the test's own under the system's temp dir, empty.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("teams-core-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("read scratch dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-"))
            .collect()
    }

    #[test]
    fn an_atomic_write_replaces_the_file_whole_and_leaves_nothing_beside_it() {
        let dir = scratch("atomic");
        let path = dir.join("sidebar.json");
        write_atomic(&path, b"{\"first\":true}").expect("first write");
        write_atomic(&path, b"{}").expect("second write");
        assert_eq!(std::fs::read(&path).expect("read back"), b"{}");
        assert!(leftovers(&dir).is_empty(), "temporary files left: {:?}", leftovers(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_replaced_atomically_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("atomic-mode");
        let path = dir.join("session.json");
        write_atomic(&path, b"old").expect("first write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        write_atomic(&path, b"new").expect("second write");
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_atomic_write_leaves_the_old_file_and_no_temporary_one() {
        let dir = scratch("atomic-fail");
        let path = dir.join("session.json");
        write_atomic(&path, b"old").expect("first write");
        // A directory where the file goes: the rename over it fails.
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(blocked.join("inside")).expect("blocking dir");
        assert!(write_atomic(&blocked, b"new").is_err());
        assert!(write_atomic(&dir.join("missing").join("x.json"), b"new").is_err());
        assert_eq!(std::fs::read(&path).expect("read back"), b"old");
        assert!(leftovers(&dir).is_empty(), "temporary files left: {:?}", leftovers(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_read_only_process_does_not_persist() {
        let _serial = READ_ONLY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        set_read_only(true);
        assert!(read_only());
        assert!(!persists());
        set_read_only(false);
        assert!(!read_only());
        assert_eq!(persists(), std::env::var_os("TEAMS_NO_PERSIST").is_none());
    }
}
