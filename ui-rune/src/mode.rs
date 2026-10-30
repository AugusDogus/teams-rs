//! What this process is, decided once at start: offline (the cache only:
//! headless runs, scenes, `TEAMS_OFFLINE=1`) or an observer beside the GPUI
//! app, reading the service with the session that app saved. There is no
//! live mode yet: this copy never signs in or out, saves no tokens and
//! writes none of the shared state.

use teams_core::auth::Session;

/// How the window runs.
pub enum Mode {
    Offline,
    /// The session the GPUI app saved, read and never written.
    Observer(Session),
}

/// Why the window can't run as an observer.
#[derive(Debug)]
pub enum ModeError {
    /// No `session.json`: the GPUI app never signed in here.
    NoSession,
    /// `session.json` couldn't be read or parsed.
    Session(anyhow::Error),
}

impl std::fmt::Display for ModeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModeError::NoSession => write!(
                f,
                "no saved session: sign in with teams-client first. This copy only reads the session it saves (~/.config/teams-client/session.json) and never signs in itself; nothing was changed. TEAMS_OFFLINE=1 shows the cache without one"
            ),
            ModeError::Session(e) => write!(
                f,
                "the saved session can't be read ({e:#}); nothing was changed. Start teams-client, which signs in again if it must, then this copy; TEAMS_OFFLINE=1 shows the cache meanwhile"
            ),
        }
    }
}

impl std::error::Error for ModeError {}

/// Offline when rune renders headless (`--snap`, `--tree`, `--script`,
/// ...) or starts from a scene, or `TEAMS_OFFLINE` is set; else an
/// observer, when the GPUI app's session can be read.
pub fn decide() -> Result<Mode, ModeError> {
    let args = rune::tooling::Args::parse();
    if args.headless() || args.script.is_some() || args.scene.is_some() || std::env::var_os("TEAMS_OFFLINE").is_some() {
        return Ok(Mode::Offline);
    }
    match Session::load() {
        Ok(Some(session)) => Ok(Mode::Observer(session)),
        Ok(None) => Err(ModeError::NoSession),
        Err(e) => Err(ModeError::Session(e)),
    }
}
