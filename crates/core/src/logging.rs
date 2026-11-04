//! Where the app's log goes. A launcher swallows stderr, so every line also
//! lands in `~/.local/share/teams-client/teams.log` (rotated once at 5 MB
//! on launch), and with no `RUST_LOG` the app's own crates log at info:
//! enough to see each push arrive and why it did or didn't become a
//! notification.

use std::io::Write;

const MAX_BYTES: u64 = 5 * 1024 * 1024;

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

/// The log file's path.
pub fn path() -> std::path::PathBuf {
    crate::store::data_dir().join("teams.log")
}

pub fn init() {
    let path = path();
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("teams_client=info,teams_core=info,teams_call=info,whisper_rs=warn"))
        .target(env_logger::Target::Pipe(Box::new(Tee { file })))
        .init();
    log::info!("teams-client starting; log at {}", path.display());
}
