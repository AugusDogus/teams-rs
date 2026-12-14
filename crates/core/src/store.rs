//! Tiny on-disk cache so the app shows the last-known sidebar and open
//! conversation instantly on startup instead of a blank list, then refreshes
//! live in the background. Everything here is best-effort: a missing or corrupt
//! cache file simply means we fall back to a live fetch.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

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

/// The directories [`set_dirs`] put in place of the user's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub cache: PathBuf,
    pub data: PathBuf,
    config: Option<PathBuf>,
}

static DIRS: OnceLock<Dirs> = OnceLock::new();

/// A second [`set_dirs`], refused: the directories already in force.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirsAlreadySet(pub Dirs);

impl std::fmt::Display for DirsAlreadySet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the cache and data directories were already set (cache {}, data {}) and are left so; set_dirs is called once per process, before anything reads them",
            self.0.cache.display(),
            self.0.data.display()
        )
    }
}

impl std::error::Error for DirsAlreadySet {}

/// Put the cache and data directories at `cache` and `data` for the rest
/// of the process, in place of `~/.cache/teams-client` and
/// `~/.local/share/teams-client`: for tests and fixtures, which would
/// otherwise have to change `HOME` under each other. Set once, before
/// anything reads them; a second call naming others changes nothing.
pub fn set_dirs(cache: PathBuf, data: PathBuf) -> Result<(), DirsAlreadySet> {
    install_dirs(Dirs { cache, data, config: None })
}

/// Override the entire account, including credentials, before logging or sign-in.
/// A canary uses set_dirs instead so it still shares the live session and lock.
pub fn set_profile(cache: PathBuf, data: PathBuf, config: PathBuf) -> Result<(), DirsAlreadySet> {
    install_dirs(Dirs { cache, data, config: Some(config) })
}

pub fn profile_config() -> Option<&'static Path> {
    DIRS.get()?.config.as_deref()
}

fn install_dirs(wanted: Dirs) -> Result<(), DirsAlreadySet> {
    let set = DIRS.get_or_init(|| wanted.clone());
    if *set == wanted {
        Ok(())
    } else {
        Err(DirsAlreadySet(set.clone()))
    }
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
    if let Some(dirs) = DIRS.get() {
        return dirs.cache.clone();
    }
    #[cfg(windows)]
    let base = windows_dirs().cache_dir().to_owned();
    #[cfg(not(windows))]
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    #[cfg(not(windows))]
    let base = base.join(".cache").join("teams-client");
    base
}

/// Write `bytes` to `path` so that no reader ever sees half of them: into
/// `<name>.tmp-<pid>-<n>` beside it, then renamed over it. Another process
/// reading the file (the app beside this one) finds the old contents or
/// the new, never a torn file. A file replaced keeps its permissions, as
/// one written over in place does. On failure the temporary file is
/// removed and `path` is as it was.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with_mode(path, bytes, false)
}

/// Replace a private file atomically, with owner-only permissions on Unix.
pub fn write_private_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with_mode(path, bytes, true)
}

fn write_atomic_with_mode(path: &Path, bytes: &[u8], private: bool) -> std::io::Result<()> {
    use std::io::Write as _;
    // A number per write as well as the pid: two threads saving the same
    // name at once each write a file of their own.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("no file name in {}", path.display())))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let tmp = path.with_file_name(tmp_name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let result = file.write_all(bytes).and_then(|()| {
        if !private {
            if let Ok(old) = std::fs::metadata(path) {
                file.set_permissions(old.permissions())?;
            }
        }
        drop(file);
        std::fs::rename(&tmp, path)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// A filesystem-safe key for a conversation id (`19:…@unq.gbl.spaces`).
/// `~/.local/share/teams-client` (or under `$XDG_DATA_HOME`): what the app
/// keeps for good rather than as a cache, such as its ffmpeg.
pub fn data_dir() -> PathBuf {
    let dir = data_root();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Where [`data_dir`] is, without creating it: for a reader that writes
/// nothing, such as the rune app reading which agents the MCP server let in.
pub fn data_root() -> PathBuf {
    if let Some(dirs) = DIRS.get() {
        return dirs.data.clone();
    }
    #[cfg(windows)]
    let base = windows_dirs().data_local_dir().to_owned();
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    #[cfg(not(windows))]
    let base = base.join("teams-client");
    base
}

#[cfg(windows)]
fn windows_dirs() -> &'static directories::ProjectDirs {
    static PROJECT: OnceLock<directories::ProjectDirs> = OnceLock::new();
    PROJECT.get_or_init(|| {
        // Never put the live lock, messages or drafts in the launch directory.
        directories::ProjectDirs::from("gg", "augie", "teams-client")
            .unwrap_or_else(|| panic!("Windows could not locate your AppData folder. Check your user profile and restart Teams."))
    })
}

/// The lock the live copy of the app holds, in the cache directory.
const LIVE_LOCK: &str = "live.lock";

/// Held while this process is the live copy of the app: the one that
/// writes the cache, drafts and session it shares with any other copy,
/// and changes the service. Released when dropped, or when the process
/// ends however it ends.
#[must_use = "the live lock is released as soon as this is dropped"]
#[derive(Debug)]
pub struct LiveLock {
    _file: std::fs::File,
    path: PathBuf,
}

impl LiveLock {
    /// The lock file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Why [`live_lock`] didn't take the lock.
#[derive(Debug)]
pub enum LiveLockError {
    /// Another process held it for the whole wait: `holder` is the pid it
    /// wrote there, when it could be read.
    Held { path: PathBuf, waited: Duration, holder: Option<u32> },
    /// The lock file couldn't be opened or locked.
    Io { path: PathBuf, source: std::io::Error },
}

impl std::fmt::Display for LiveLockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LiveLockError::Held { path, waited, holder } => {
                let by = holder.map(|pid| format!(" (process {pid})")).unwrap_or_default();
                write!(f, "another live Teams instance{by} holds {} (waited {:.1} s)", path.display(), waited.as_secs_f64())
            }
            LiveLockError::Io { path, source } => write!(f, "couldn't lock {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for LiveLockError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LiveLockError::Held { .. } => None,
            LiveLockError::Io { source, .. } => Some(source),
        }
    }
}

/// Become the live copy of the app: an exclusive `flock` on `live.lock`
/// in the cache directory, tried until `wait` has passed (once, for
/// `Duration::ZERO`). Only one process holds it at a time, so two copies
/// never both write the shared files or change the service; one that
/// quits (or dies) lets the next take it. The holder writes its pid in
/// the file, for the error another one gets.
pub fn live_lock(wait: Duration) -> Result<LiveLock, LiveLockError> {
    use std::io::{Read as _, Seek as _, Write as _};
    let path = cache_dir().join(LIVE_LOCK);
    let io = |source| LiveLockError::Io { path: path.clone(), source };
    let mut file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(io)?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(source)) => return Err(io(source)),
        }
        let waited = start.elapsed();
        if waited >= wait {
            let mut text = String::new();
            let holder = file.read_to_string(&mut text).ok().and_then(|_| text.trim().parse().ok());
            return Err(LiveLockError::Held { path, waited, holder });
        }
        std::thread::sleep(Duration::from_millis(100).min(wait - waited));
    }
    // The pid is a note for whoever waits next; the lock holds without it.
    let _ = file.set_len(0).and_then(|()| file.rewind()).and_then(|()| writeln!(file, "{}", std::process::id()));
    Ok(LiveLock { _file: file, path })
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
/// Reads create no directory.
pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    let bytes = std::fs::read(cache_root().join(name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// How long ago the cache entry `name` was written, if it exists.
pub fn age(name: &str) -> Option<std::time::Duration> {
    std::fs::metadata(cache_root().join(name))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
}

/// How long ago the cached image `key` was written, if it exists.
pub fn image_age(key: &str) -> Option<std::time::Duration> {
    std::fs::metadata(img_root().join(conv_key(key)))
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
    let dir = img_root();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Where [`img_dir`] is, without creating it: what reads go to.
fn img_root() -> PathBuf {
    cache_root().join("img")
}

/// Raw cached image bytes for `key`, or `None` if not cached.
pub fn load_image(key: &str) -> Option<Vec<u8>> {
    std::fs::read(img_root().join(conv_key(key))).ok()
}

/// Where `key`'s image is kept, when it is (see `save_image`).
pub fn image_path(key: &str) -> Option<PathBuf> {
    let path = img_root().join(conv_key(key));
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
        let root = test_dirs();
        let _serial = READ_ONLY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let no_persist = std::env::var_os("TEAMS_NO_PERSIST").is_some();
        save("written.json", &vec![1, 2]);
        set_read_only(true);
        assert!(read_only());
        assert!(!persists());
        save("withheld.json", &vec![3]);
        set_read_only(false);
        assert!(!read_only());
        assert_eq!(persists(), !no_persist);
        if !no_persist {
            assert_eq!(load::<Vec<i32>>("written.json"), Some(vec![1, 2]));
            assert!(root.join("cache/written.json").is_file());
        }
        assert!(!root.join("cache/withheld.json").exists());
    }

    #[test]
    fn the_dirs_set_are_used_and_a_second_set_changes_nothing() {
        let root = test_dirs();
        assert_eq!(cache_root(), root.join("cache"));
        assert_eq!(data_dir(), root.join("data"));
        assert!(root.join("data").is_dir());
        assert!(set_dirs(root.join("cache"), root.join("data")).is_ok(), "the same dirs again");
        let refused = set_dirs(root.join("elsewhere"), root.join("data"));
        assert_eq!(refused, Err(DirsAlreadySet(Dirs { cache: root.join("cache"), data: root.join("data"), config: None })));
        assert_eq!(cache_root(), root.join("cache"));
    }

    #[test]
    fn one_process_at_a_time_holds_the_live_lock() {
        let root = test_dirs();
        let held = live_lock(Duration::ZERO).expect("the lock is free");
        assert_eq!(held.path(), root.join("cache/live.lock"));
        // flock locks per open file, so a second open in this process
        // contends as another process would.
        match live_lock(Duration::ZERO) {
            Err(LiveLockError::Held { holder, .. }) => assert_eq!(holder, Some(std::process::id())),
            other => panic!("taken twice: {other:?}"),
        }
        let started = Instant::now();
        match live_lock(Duration::from_millis(300)) {
            Err(e @ LiveLockError::Held { .. }) => assert!(e.to_string().starts_with("another live Teams instance (process "), "{e}"),
            other => panic!("taken twice: {other:?}"),
        }
        assert!(started.elapsed() >= Duration::from_millis(300), "gave up before the wait was over");
        drop(held);
        assert!(live_lock(Duration::ZERO).is_ok(), "free again once dropped");
    }
}

/// The test binary's cache and data directories, under the system's temp
/// dir: set once ([`set_dirs`]) by whichever test asks first, so no test
/// touches the cache of the user running them.
#[cfg(test)]
pub(crate) fn test_dirs() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("teams-core-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        if let Err(e) = set_dirs(root.join("cache"), root.join("data")) {
            panic!("{e}");
        }
        root
    })
}
