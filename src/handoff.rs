//! A link opened from outside while the app runs. The desktop starts the
//! app's binary with the link (the launcher entry's `%U`); that copy
//! hands it to the one running over a socket and ends, and the running
//! one opens it. With none running, the copy started goes on to start
//! and opens the link itself.
//!
//! The socket is the live copy's (`$XDG_RUNTIME_DIR/teams-client-open.sock`,
//! the cache directory where there is no runtime directory). A test copy
//! (`TEAMS_NO_PERSIST=1`) neither listens there nor hands anything to
//! it, so a test never opens a chat in the user's app; given a socket of
//! its own (`TEAMS_OPEN_SOCKET`) it does both, on that.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

/// The link this copy was started with, for it to open once it is up.
static LAUNCH: OnceLock<String> = OnceLock::new();

/// How long either end waits on the other.
const WAIT: Duration = Duration::from_secs(2);

/// The socket this copy uses, when it may use one (see the module).
fn socket() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("TEAMS_OPEN_SOCKET") {
        return Some(PathBuf::from(path));
    }
    if !crate::store::persists() {
        return None;
    }
    Some(match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("teams-client-open.sock"),
        None => crate::store::cache_dir().join("open.sock"),
    })
}

/// Why a link was not handed to a running copy.
#[derive(Debug)]
pub enum NotHandedOver {
    /// This copy uses no socket (a test copy without one of its own).
    NoSocket,
    /// Nothing answers on the socket: no copy is running, or one from
    /// before 2026-12-02, which does not listen.
    NobodyListening,
    /// A copy took the connection and did not say it had the link.
    NotTaken(String),
}

/// Hand `link` to the running copy.
pub fn send(link: &str) -> Result<(), NotHandedOver> {
    let path = socket().ok_or(NotHandedOver::NoSocket)?;
    let mut stream = UnixStream::connect(&path).map_err(|_| NotHandedOver::NobodyListening)?;
    let said = (|| {
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
        stream.write_all(format!("{link}\n").as_bytes())?;
        let mut answer = String::new();
        BufReader::new(&stream).read_line(&mut answer)?;
        Ok::<_, std::io::Error>(answer)
    })()
    .map_err(|e| NotHandedOver::NotTaken(e.to_string()))?;
    if said.trim() == "ok" { Ok(()) } else { Err(NotHandedOver::NotTaken(format!("it answered {said:?}"))) }
}

/// Keep `link` for this copy to open once it is up.
pub fn open_at_launch(link: String) {
    let _ = LAUNCH.set(link);
}

/// The link this copy was started with, if any.
pub fn launch_link() -> Option<&'static str> {
    LAUNCH.get().map(String::as_str)
}

/// Take links from copies started after this one, each given to
/// `on_link` (on a thread of the listener's). `Ok(false)` where this copy
/// uses no socket. A socket file left by a copy that is gone is replaced:
/// the live copy is the only one (it holds the live lock), and a test
/// copy's socket is its own.
pub fn listen(on_link: impl Fn(String) + Send + 'static) -> std::io::Result<bool> {
    let Some(path) = socket() else { return Ok(false) };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            std::fs::remove_file(&path)?;
            UnixListener::bind(&path)?
        }
        Err(e) => return Err(e),
    };
    std::thread::Builder::new().name("teams-open-links".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = stream.set_read_timeout(Some(WAIT));
            let _ = stream.set_write_timeout(Some(WAIT));
            let mut line = String::new();
            // A link is a line, and no longer than a link gets.
            let read = BufReader::new((&stream).take(8192)).read_line(&mut line);
            let link = line.trim();
            if read.is_err() || link.is_empty() {
                let _ = stream.write_all(b"no link\n");
                continue;
            }
            on_link(link.to_string());
            let _ = stream.write_all(b"ok\n");
        }
    })?;
    log::info!("links opened from outside come in at {}", path.display());
    Ok(true)
}
