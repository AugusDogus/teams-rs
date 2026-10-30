//! Where the app's log goes. A launcher swallows stderr, so every line also
//! lands in `~/.local/share/teams-client/teams.log` (rotated once at 5 MB
//! on launch), and with no `RUST_LOG` the app's own crates log at info:
//! enough to see each push arrive and why it did or didn't become a
//! notification. A second app beside it logs to a file of its own
//! ([`init_at`]).

use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 5 * 1024 * 1024;

/// The file [`init`] or [`init_at`] opened.
static ACTIVE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// stderr and the log file, each line to both.
struct Tee {
    file: Option<std::fs::File>,
}

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Some(f) = self.file.as_mut() {
            let _ = f.write_all(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(f) = self.file.as_mut() {
            let _ = f.flush();
        }
        std::io::stderr().flush()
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
/// or at the level an entry names (`whisper_rs=warn`).
fn default_filter(targets: &[&str]) -> String {
    targets.iter().map(|t| if t.contains('=') { t.to_string() } else { format!("{t}=info") }).collect::<Vec<_>>().join(",")
}

/// The GPUI app's crates, as log targets, and whisper.cpp's warnings and
/// errors.
pub const GPUI_TARGETS: &[&str] = &["teams_client", "teams_core", "teams_call", "whisper_rs=warn"];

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
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_filter(targets)))
        .target(env_logger::Target::Pipe(Box::new(Tee { file })))
        .init();
    let _ = ACTIVE.set(path.clone());
    log::info!("{app} starting; log at {}", path.display());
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
        assert_eq!(default_filter(GPUI_TARGETS), "teams_client=info,teams_core=info,teams_call=info,whisper_rs=warn");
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
