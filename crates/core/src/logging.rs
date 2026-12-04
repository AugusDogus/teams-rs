//! Where the app's log goes. A launcher swallows stderr, so every line also
//! lands in `~/.local/share/teams-client/teams.log` (rotated once at 5 MB
//! on launch), and with no `RUST_LOG` the app's own crates log at info:
//! enough to see each push arrive and why it did or didn't become a
//! notification. A second app beside it logs to a file of its own
//! ([`init_at`]). Lines are written by a thread of their own, so a thread
//! that logs never waits on the disk: a call's network thread, logging
//! as it goes, had stalled behind a busy disk while datagrams piled up
//! unread. What is queued is written out as the process exits.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const MAX_BYTES: u64 = 5 * 1024 * 1024;

/// The file [`init`] or [`init_at`] opened.
static ACTIVE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The writer thread's queue, once logging has started.
static WRITER: std::sync::OnceLock<mpsc::Sender<Line>> = std::sync::OnceLock::new();

/// How long the process's exit waits for the queued lines to be written.
const EXIT_FLUSH_WAIT: Duration = Duration::from_secs(2);

/// What the writer thread is handed.
enum Line {
    Bytes(Vec<u8>),
    /// Answered once everything queued before it is written.
    Flush(mpsc::Sender<()>),
}

/// Start the thread that writes each line to stderr and to `file`.
fn spawn_writer(mut file: Option<std::fs::File>) -> std::io::Result<mpsc::Sender<Line>> {
    let (tx, rx) = mpsc::channel::<Line>();
    std::thread::Builder::new().name("teams-log".into()).spawn(move || {
        for line in rx {
            match line {
                Line::Bytes(bytes) => {
                    let _ = std::io::stderr().write_all(&bytes);
                    if let Some(f) = file.as_mut() {
                        let _ = f.write_all(&bytes);
                    }
                }
                Line::Flush(done) => {
                    if let Some(f) = file.as_mut() {
                        let _ = f.flush();
                    }
                    let _ = std::io::stderr().flush();
                    let _ = done.send(());
                }
            }
        }
    })?;
    Ok(tx)
}

/// Wait (up to `wait`) for what `writer` has queued to be written.
fn flush_queue(writer: &mpsc::Sender<Line>, wait: Duration) {
    let (done, written) = mpsc::channel();
    if writer.send(Line::Flush(done)).is_ok() {
        let _ = written.recv_timeout(wait);
    }
}

/// Write out the queued lines before the process goes: run by `exit`,
/// which returning from `main` calls too.
extern "C" fn flush_at_exit() {
    flush();
}

/// Wait (briefly) for the queued lines to be written: for a process that
/// may be going without reaching `exit`, such as one that panicked.
pub fn flush() {
    if let Some(writer) = WRITER.get() {
        flush_queue(writer, EXIT_FLUSH_WAIT);
    }
}

/// stderr and the log file, each line to both, through the writer thread
/// (or here, should it not have started).
struct Tee {
    writer: Result<mpsc::Sender<Line>, Option<std::fs::File>>,
}

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match &mut self.writer {
            Ok(writer) => {
                let _ = writer.send(Line::Bytes(buf.to_vec()));
            }
            Err(file) => {
                let _ = std::io::stderr().write_all(buf);
                if let Some(f) = file.as_mut() {
                    let _ = f.write_all(buf);
                }
            }
        }
        Ok(buf.len())
    }

    /// Nothing to wait for: the writer thread writes as lines come
    /// (env_logger flushes after every line).
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The log file's path: the one this process logs to, `teams.log` until
/// it starts logging.
pub fn path() -> PathBuf {
    ACTIVE.get().cloned().unwrap_or_else(|| path_of("teams.log"))
}

/// Where a log file named `file_name` goes: the data directory.
pub fn path_of(file_name: &str) -> PathBuf {
    crate::store::data_dir().join(file_name)
}

/// The filter used when `RUST_LOG` is unset: each crate target at info,
/// or at the level an entry names (`transcribe_cpp=warn`).
fn default_filter(targets: &[&str]) -> String {
    targets.iter().map(|t| if t.contains('=') { t.to_string() } else { format!("{t}=info") }).collect::<Vec<_>>().join(",")
}

/// The GPUI app's crates, as log targets, and transcribe.cpp's warnings and
/// errors. The app's own modules are `teams::…` since its binary took
/// that name (2026-12-01; with `teams_client` alone nothing of the app's
/// was logged from then on), and `teams_client` is still what a few lines
/// name themselves. A filter matches by prefix, so `teams` is every crate
/// of the workspace.
pub const GPUI_TARGETS: &[&str] = &["teams", "teams_client", "teams_core", "teams_call", "teams_mcp", "teams_desktop", "transcribe_cpp=warn"];

/// Whether a log over 5 MB is moved aside to `<name>.log.1` as it is
/// opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rotation {
    AtStart,
    Never,
}

/// The GPUI app's log: `teams.log`, its crates at info. For the live
/// copy only, which rotates it.
pub fn init() {
    start("teams-client", "teams.log", GPUI_TARGETS, Rotation::AtStart);
}

/// `teams.log` appended to and never rotated: for a GPUI copy that isn't
/// the live one and stops, which logs why where the user looks, while the
/// live copy's log stays where it is (rotating it under that copy would
/// send the rest of its lines to `teams.log.1`).
pub fn init_appending() {
    start("teams-client", "teams.log", GPUI_TARGETS, Rotation::Never);
}

/// Log to `file_name` in the data directory instead, with `targets` (crate
/// names as log targets, `teams_rune`) at info when `RUST_LOG` is unset:
/// for a second app beside the GPUI one, which would otherwise append to
/// and rotate the `teams.log` that app is writing, and whose own crate
/// the default filter leaves out. The file is rotated at 5 MB on start,
/// as `teams.log` is.
pub fn init_at(file_name: &str, targets: &[&str]) {
    let app = file_name.strip_suffix(".log").unwrap_or(file_name);
    start(app, file_name, targets, Rotation::AtStart);
}

fn start(app: &str, file_name: &str, targets: &[&str], rotation: Rotation) {
    let path = path_of(file_name);
    let file = open(&path, rotation);
    let (writer, failed) = match file.as_ref().map(|f| f.try_clone()).transpose() {
        Ok(copy) => match spawn_writer(copy) {
            Ok(writer) => (Ok(writer), None),
            Err(e) => (Err(file), Some(format!("starting the log's writer thread: {e}"))),
        },
        Err(e) => (Err(file), Some(format!("sharing the log file with its writer thread: {e}"))),
    };
    if let Ok(writer) = &writer {
        if WRITER.set(writer.clone()).is_ok() {
            // SAFETY: registering a function with no arguments, which only
            // sends on a channel and waits on another.
            unsafe { libc::atexit(flush_at_exit) };
        }
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_filter(targets)))
        .target(env_logger::Target::Pipe(Box::new(Tee { writer })))
        .init();
    let _ = ACTIVE.set(path.clone());
    log::info!("{app} starting; log at {}", path.display());
    if let Some(why) = failed {
        log::warn!("{why}; each line is written as it is logged instead");
    }
}

/// The log at `path` opened to append, moved aside first when it is over
/// 5 MB and `rotation` says so.
fn open(path: &Path, rotation: Rotation) -> Option<std::fs::File> {
    if rotation == Rotation::AtStart && std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpui_apps_filter_is_unchanged() {
        assert_eq!(default_filter(GPUI_TARGETS), "teams=info,teams_client=info,teams_core=info,teams_call=info,teams_mcp=info,teams_desktop=info,transcribe_cpp=warn");
    }

    #[test]
    fn a_second_app_logs_its_own_crates_to_its_own_file() {
        crate::store::test_dirs();
        assert_eq!(default_filter(&["teams_rune", "teams_core"]), "teams_rune=info,teams_core=info");
        assert_eq!(path_of("teams-rune.log").file_name().and_then(|n| n.to_str()), Some("teams-rune.log"));
        assert_eq!(path_of("teams-rune.log").with_extension("log.1").file_name().and_then(|n| n.to_str()), Some("teams-rune.log.1"));
        assert_eq!(path_of("teams-rune.log").parent(), path_of("teams.log").parent());
    }

    #[test]
    fn a_line_logged_is_in_the_file_once_the_queue_is_flushed() {
        let dir = std::env::temp_dir().join(format!("teams-core-log-writer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join("teams.log");
        let writer = spawn_writer(open(&path, Rotation::Never)).expect("writer thread");
        let mut tee = Tee { writer: Ok(writer.clone()) };
        tee.write_all(b"queued\n").expect("handed over");
        flush_queue(&writer, Duration::from_secs(5));
        assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), Some("queued\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_the_live_copy_rotates_a_full_log() {
        let dir = std::env::temp_dir().join(format!("teams-core-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let path = dir.join("teams.log");
        std::fs::File::create(&path).and_then(|f| f.set_len(MAX_BYTES + 1)).expect("a log over 5 MB");

        // A copy that stops appends its line to the full log, left in place.
        let mut file = open(&path, Rotation::Never).expect("opened");
        file.write_all(b"refused\n").expect("written");
        assert_eq!(std::fs::metadata(&path).map(|m| m.len()).ok(), Some(MAX_BYTES + 1 + 8));
        assert!(!path.with_extension("log.1").exists(), "nothing moved aside");

        // The live copy moves it aside and starts afresh.
        drop(open(&path, Rotation::AtStart).expect("opened"));
        assert_eq!(std::fs::metadata(&path).map(|m| m.len()).ok(), Some(0));
        assert_eq!(std::fs::metadata(path.with_extension("log.1")).map(|m| m.len()).ok(), Some(MAX_BYTES + 1 + 8));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
