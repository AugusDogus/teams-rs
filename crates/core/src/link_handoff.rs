//! Optional Unix test harness input. Native launches use Rune's instance service.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(2);

pub fn listen(on_link: impl Fn(String) + Send + 'static) -> std::io::Result<bool> {
    let Some(path) = std::env::var_os("TEAMS_OPEN_SOCKET").map(PathBuf::from) else { return Ok(false) };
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
