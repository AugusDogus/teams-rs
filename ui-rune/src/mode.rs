//! What this process is, decided once at start:
//! - Offline: the cache only. Headless runs (`--snap`, `--tree`,
//!   `--script`), scenes and `TEAMS_OFFLINE=1`.
//! - An observer beside the GPUI app, the default: it reads the service
//!   with the session that app saved, and writes none of the state it
//!   shares with it.
//! - Live, the one copy that writes: asked for with `TEAMS_RUNE_LIVE=1`,
//!   and taken only when no teams-client process is running and this copy
//!   holds the live lock (`store::live_lock`). It then writes what it
//!   shares (the store, the rotated session), the service takes its
//!   writes, its push channel says when the user is here, it registers a
//!   presence endpoint, and with no saved session it signs in as the GPUI
//!   app's `main` does. Refused, it is an observer, and its status line
//!   says why.
//!
//! [`choose`] makes the decision over what it is given (the environment,
//! the process scan, the lock), so tests decide without touching either.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use teams_core::api::gate::Canary;
use teams_core::auth::Session;
use teams_core::store::{self, LiveLock, LiveLockError};

/// How the window runs.
pub enum Mode {
    Offline,
    /// The session the GPUI app saved, read and never written.
    /// `live_refused` is why this copy isn't live when it was asked to be.
    Observer { session: Session, live_refused: Option<Refusal> },
    /// The one live copy. It holds `lock` for as long as it runs.
    Live { session: Session, lock: LiveLock, canary: Option<Canary> },
}

/// What the environment asks for, read once at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asked {
    /// Headless, a scene, a script or `TEAMS_OFFLINE`: nothing goes out.
    pub offline: bool,
    /// `TEAMS_RUNE_LIVE=1`.
    pub live: bool,
    /// `TEAMS_NO_PERSIST` is set: a test copy, which writes nothing it
    /// shares, so it is never live.
    pub no_persist: bool,
}

impl Asked {
    /// What is asked for, by rune's arguments (`headless`: a headless
    /// render, a script or a scene) and the environment as `var` reads it.
    pub fn read(headless: bool, var: impl Fn(&str) -> Option<OsString>) -> Asked {
        Asked {
            offline: headless || var("TEAMS_OFFLINE").is_some(),
            live: var("TEAMS_RUNE_LIVE").is_some_and(|v| v == "1"),
            no_persist: var("TEAMS_NO_PERSIST").is_some(),
        }
    }
}

/// The kind of copy [`choose`] decides on, before any session is read.
#[derive(Debug)]
pub enum Choice<L> {
    Offline,
    /// Live wasn't asked for.
    Observer,
    /// Live was asked for and refused: an observer, and why.
    Refused(Refusal),
    /// Live, holding the lock.
    Live(L),
}

/// Why this copy isn't live though `TEAMS_RUNE_LIVE=1` asked it to be.
#[derive(Debug)]
pub enum Refusal {
    /// `TEAMS_NO_PERSIST` is set too.
    NoPersist,
    /// A teams-client process is running. The GPUI app's release before
    /// the live lock doesn't take it, so it is looked for by its binary.
    Running(Running),
    /// The running processes couldn't be read, so another copy may be
    /// live.
    Scan(std::io::Error),
    /// Another copy holds the live lock, or it couldn't be taken.
    Lock(LiveLockError),
}

impl Refusal {
    /// What to do to run live.
    pub fn remedy(&self) -> &'static str {
        match self {
            Refusal::NoPersist => "unset TEAMS_NO_PERSIST to run live",
            Refusal::Running(_) => "quit teams-client, then start this copy again to run live",
            Refusal::Scan(_) => "check that /proc can be read, then start this copy again",
            Refusal::Lock(_) => "quit the copy that holds it, then start this one again",
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoPersist => write!(f, "TEAMS_NO_PERSIST is set, and a test copy writes nothing it shares"),
            Refusal::Running(r) => write!(f, "teams-client is running (process {}, {})", r.pid, r.exe.display()),
            Refusal::Scan(e) => write!(f, "the running processes couldn't be read ({e})"),
            Refusal::Lock(e) => write!(f, "{e}"),
        }
    }
}

/// A teams-client process found running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub pid: u32,
    /// Its binary.
    pub exe: PathBuf,
}

/// Decide what this copy is from `asked`. Live is taken only when asked
/// for, when this isn't a test copy, when `running` finds no teams-client
/// process and `lock` takes the live lock; each is tried only when the
/// ones before it allow Live, so nothing is scanned or locked otherwise,
/// and the lock file isn't touched while another copy runs.
pub fn choose<L>(asked: Asked, running: impl FnOnce() -> std::io::Result<Option<Running>>, lock: impl FnOnce() -> Result<L, LiveLockError>) -> Choice<L> {
    if asked.offline {
        return Choice::Offline;
    }
    if !asked.live {
        return Choice::Observer;
    }
    if asked.no_persist {
        return Choice::Refused(Refusal::NoPersist);
    }
    match running() {
        Ok(None) => {}
        Ok(Some(other)) => return Choice::Refused(Refusal::Running(other)),
        Err(e) => return Choice::Refused(Refusal::Scan(e)),
    }
    match lock() {
        Ok(held) => Choice::Live(held),
        Err(e) => Choice::Refused(Refusal::Lock(e)),
    }
}

/// The first teams-client among `processes` (each a pid and its binary)
/// other than `own`: a binary named `teams-client`, or `teams-client
/// (deleted)` once it was rebuilt under the running process.
pub fn teams_client_among(processes: impl IntoIterator<Item = (u32, PathBuf)>, own: u32) -> Option<Running> {
    processes.into_iter().find(|(pid, exe)| *pid != own && exe.file_name().is_some_and(|n| n == "teams-client" || n == "teams-client (deleted)")).map(|(pid, exe)| Running { pid, exe })
}

/// Another teams-client process on this computer, from `/proc`. A process
/// whose binary can't be read (another user's, or one just ended) is
/// passed over.
#[cfg(target_os = "linux")]
pub fn running_teams_client() -> std::io::Result<Option<Running>> {
    let processes = std::fs::read_dir("/proc")?.flatten().filter_map(|entry| {
        let pid = entry.file_name().to_str()?.parse().ok()?;
        let exe = std::fs::read_link(entry.path().join("exe")).ok()?;
        Some((pid, exe))
    });
    Ok(teams_client_among(processes, std::process::id()))
}

// Only Linux shipped a teams-client predating live.lock. On macOS the
// GPUI app takes the same lock, and Windows has no legacy client.
#[cfg(not(target_os = "linux"))]
pub fn running_teams_client() -> std::io::Result<Option<Running>> {
    Ok(None)
}

/// Why the window can't start.
#[derive(Debug)]
pub enum ModeError {
    Canary(String),
    /// No `session.json`: the GPUI app never signed in here.
    NoSession,
    /// `session.json` couldn't be read or parsed.
    Session(anyhow::Error),
    /// Live, with no saved session: signing in didn't finish.
    SignIn(anyhow::Error),
}

impl std::fmt::Display for ModeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModeError::Canary(why) => write!(f, "guarded live test could not start: {why}"),
            ModeError::NoSession => write!(
                f,
                "no saved session: sign in with teams-client first. This copy only reads the session it saves (~/.config/teams-client/session.json) and never signs in itself; nothing was changed. TEAMS_OFFLINE=1 shows the cache without one"
            ),
            ModeError::Session(e) => write!(
                f,
                "the saved session can't be read ({e:#}); nothing was changed. Start teams-client, which signs in again if it must, then this copy; TEAMS_OFFLINE=1 shows the cache meanwhile"
            ),
            ModeError::SignIn(e) => write!(
                f,
                "signing in didn't finish ({e:#}), so no session was saved. Start this copy again to sign in, or sign in with teams-client"
            ),
        }
    }
}

impl std::error::Error for ModeError {}

fn launch_mode() -> Asked {
    let args = rune::tooling::Args::parse();
    let headless = args.headless() || args.script.is_some() || args.scene.is_some();
    launch_policy(headless, cfg!(feature = "desktop-launch") && !cfg!(feature = "canary"), |name| std::env::var_os(name))
}

fn launch_policy(headless: bool, packaged: bool, var: impl Fn(&str) -> Option<OsString>) -> Asked {
    let mut asked = Asked::read(headless, &var);
    if packaged && !asked.offline && !asked.no_persist && var("TEAMS_RUNE_LIVE").is_none() && var("TEAMS_RUNE_LIVE_ONLY").is_none() {
        asked.live = true;
    }
    if var("TEAMS_OBSERVER").is_some_and(|v| v == "1") {
        asked.live = false;
    }
    asked
}

pub fn offline_launch() -> bool {
    launch_mode().offline
}

#[cfg(windows)]
pub fn handed_to_running_copy() -> bool {
    let asked = launch_mode();
    if asked.offline || !asked.live || asked.no_persist || cfg!(feature = "canary") || std::env::var_os("TEAMS_RUNE_LIVE_ONLY").is_some() {
        return false;
    }
    rune::url_schemes(["msteams"]);
    !rune::single_instance(crate::desktop::APP_ID)
}

/// Offline when rune renders headless or from a scene or a script, or
/// `TEAMS_OFFLINE` is set; live when `TEAMS_RUNE_LIVE=1` asks and nothing
/// refuses it ([`choose`]); else an observer, when the GPUI app's session
/// can be read.
pub fn decide() -> Result<Mode, ModeError> {
    let asked = launch_mode();
    let canary = canary_config(asked, cfg!(feature = "canary"), std::env::var_os("TEAMS_RUNE_LIVE_ONLY"))?;
    match choose(asked, running_teams_client, || store::live_lock(Duration::ZERO)) {
        Choice::Offline => Ok(Mode::Offline),
        Choice::Observer => observer(None),
        Choice::Refused(why) => {
            if canary.is_some() {
                return Err(ModeError::Canary(format!("{why}; {}", why.remedy())));
            }
            log::warn!("live refused: {why}; this copy runs as an observer, reading the service and writing nothing it shares. To run live, {}", why.remedy());
            observer(Some(why))
        }
        Choice::Live(lock) => live(lock, canary),
    }
}

fn canary_config(asked: Asked, required: bool, allowlist: Option<OsString>) -> Result<Option<Canary>, ModeError> {
    if asked.offline {
        return Ok(None);
    }
    match allowlist {
        Some(list) if asked.live => list.to_str()
            .and_then(|list| Canary::parse(list, chrono::Utc::now().timestamp_millis()))
            .map(Some)
            .ok_or_else(|| ModeError::Canary("set TEAMS_RUNE_LIVE_ONLY to 48:notes, optionally followed by a comma and the verified test group ID".into())),
        Some(_) => Err(ModeError::Canary("TEAMS_RUNE_LIVE_ONLY requires TEAMS_RUNE_LIVE=1".into())),
        None if asked.live && required => Err(ModeError::Canary("this build requires TEAMS_RUNE_LIVE_ONLY for Live".into())),
        None => Ok(None),
    }
}

fn observer(live_refused: Option<Refusal>) -> Result<Mode, ModeError> {
    match Session::load() {
        Ok(Some(session)) => Ok(Mode::Observer { session, live_refused }),
        Ok(None) => Err(ModeError::NoSession),
        Err(e) => Err(ModeError::Session(e)),
    }
}

/// The live copy, holding the lock: from here on it writes what it
/// shares, and with no saved session it signs in.
fn live(lock: LiveLock, canary: Option<Canary>) -> Result<Mode, ModeError> {
    if canary.is_some() {
        // Keep test drafts, preferences, and feed bookkeeping out of the
        // shared cache. The real live lock was acquired before this override.
        let scratch = std::env::var_os("TEAMS_RUNE_CANARY_STATE").map(PathBuf::from)
            .filter(|path| path.is_absolute() && path.is_dir())
            .ok_or_else(|| ModeError::Canary("set TEAMS_RUNE_CANARY_STATE to a private scratch directory".into()))?;
        store::set_dirs(scratch.join("cache"), scratch.join("data"))
            .map_err(|error| ModeError::Canary(error.to_string()))?;
    }
    store::set_read_only(false);
    log::info!("live: holding {}; this copy writes the cache, drafts and session, and the service takes its writes", lock.path().display());
    let session = if std::env::var_os("TEAMS_RUNE_SIGN_IN").is_some_and(|value| value == "1") {
        let session = teams_core::auth::interactive_login().map_err(ModeError::SignIn)?;
        session.save().map_err(ModeError::SignIn)?;
        session
    } else {
        match Session::load() {
            Ok(Some(session)) => session,
            Ok(None) => sign_in(canary.is_none())?,
            Err(e) => return Err(ModeError::Session(e)),
        }
    };
    Ok(Mode::Live { session, lock, canary })
}

/// The GPUI app's sign-in: a session from the saved login cookies, else
/// the sign-in window first; then saved.
fn sign_in(interactive: bool) -> Result<Session, ModeError> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| ModeError::SignIn(e.into()))?;
    let session = match rt.block_on(teams_core::auth::bootstrap_session()) {
        Ok(session) => session,
        Err(e) if interactive => {
            log::info!("no session from saved cookies ({e:#}); signing in");
            teams_core::auth::interactive_login().map_err(ModeError::SignIn)?
        }
        Err(e) => return Err(ModeError::SignIn(e)),
    };
    session.save().map_err(ModeError::SignIn)?;
    Ok(session)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// The environment `vars` names, as `Asked::read` reads it.
    fn asked(headless: bool, vars: &[(&str, &str)]) -> Asked {
        Asked::read(headless, |name| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| OsString::from(v)))
    }

    #[test]
    fn packaged_launch_respects_explicit_modes_and_scratch_runs() {
        let packaged = |headless, vars: &[(&str, &str)]| {
            launch_policy(headless, true, |name| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| OsString::from(value)))
        };
        assert!(packaged(false, &[]).live);
        assert!(packaged(true, &[]).offline);
        for env in [("TEAMS_OFFLINE", "1"), ("TEAMS_OBSERVER", "1"), ("TEAMS_NO_PERSIST", "1"), ("TEAMS_RUNE_LIVE", "0"), ("TEAMS_RUNE_LIVE_ONLY", "48:notes")] {
            assert!(!packaged(false, &[env]).live);
        }
        assert!(!packaged(false, &[("TEAMS_OBSERVER", "1"), ("TEAMS_RUNE_LIVE", "1")]).live);
        assert!(!launch_policy(false, false, |_| None).live);
    }

    #[test]
    fn guarded_live_fails_closed_with_a_missing_or_invalid_allowlist() {
        let live = asked(false, &[("TEAMS_RUNE_LIVE", "1")]);
        assert!(canary_config(live, true, None).is_err());
        assert!(canary_config(live, false, Some("48:notes,*".into())).is_err());
        assert!(canary_config(live, true, Some("48:notes".into())).unwrap().is_some());
        assert!(canary_config(live, false, None).unwrap().is_none());
        let observer = asked(false, &[]);
        assert!(canary_config(observer, false, Some("48:notes".into())).is_err());
    }

    /// The lock held, as a test sees it.
    #[derive(Debug, PartialEq)]
    struct Held;

    fn gpui(pid: u32) -> Running {
        Running { pid, exe: PathBuf::from("/home/u/teams/target/release/teams-client") }
    }

    fn held_elsewhere() -> LiveLockError {
        LiveLockError::Held { path: PathBuf::from("/c/live.lock"), waited: Duration::ZERO, holder: Some(42) }
    }

    /// `choose` over `asked`, the scan's and the lock's answers, and which
    /// of the two it asked.
    fn decided(asked: Asked, running: std::io::Result<Option<Running>>, lock: Result<Held, LiveLockError>) -> (Choice<Held>, bool, bool) {
        let (scanned, locked) = (Cell::new(false), Cell::new(false));
        let choice = choose(
            asked,
            || {
                scanned.set(true);
                running
            },
            || {
                locked.set(true);
                lock
            },
        );
        (choice, scanned.get(), locked.get())
    }

    #[test]
    fn live_only_when_asked_with_nothing_running_and_the_lock_held() {
        let (choice, scanned, locked) = decided(asked(false, &[("TEAMS_RUNE_LIVE", "1")]), Ok(None), Ok(Held));
        assert!(matches!(choice, Choice::Live(Held)), "{choice:?}");
        assert!(scanned && locked);
    }

    #[test]
    fn an_observer_unless_live_is_asked_for_and_nothing_is_scanned_or_locked() {
        for vars in [&[][..], &[("TEAMS_RUNE_LIVE", "0")], &[("TEAMS_RUNE_LIVE", "")], &[("TEAMS_RUNE_LIVE", "yes")]] {
            let (choice, scanned, locked) = decided(asked(false, vars), Ok(None), Ok(Held));
            assert!(matches!(choice, Choice::Observer), "{vars:?}: {choice:?}");
            assert!(!scanned && !locked, "{vars:?}");
        }
    }

    #[test]
    fn offline_is_never_live() {
        for (headless, vars) in [(true, &[("TEAMS_RUNE_LIVE", "1")][..]), (false, &[("TEAMS_RUNE_LIVE", "1"), ("TEAMS_OFFLINE", "1")])] {
            let (choice, scanned, locked) = decided(asked(headless, vars), Ok(None), Ok(Held));
            assert!(matches!(choice, Choice::Offline), "{choice:?}");
            assert!(!scanned && !locked);
        }
    }

    #[test]
    fn a_test_copy_is_refused_before_anything_is_scanned_or_locked() {
        let (choice, scanned, locked) = decided(asked(false, &[("TEAMS_RUNE_LIVE", "1"), ("TEAMS_NO_PERSIST", "1")]), Ok(None), Ok(Held));
        assert!(matches!(choice, Choice::Refused(Refusal::NoPersist)), "{choice:?}");
        assert!(!scanned && !locked);
    }

    #[test]
    fn a_running_teams_client_refuses_live_and_the_lock_is_left_alone() {
        let (choice, scanned, locked) = decided(asked(false, &[("TEAMS_RUNE_LIVE", "1")]), Ok(Some(gpui(4242))), Ok(Held));
        assert!(matches!(&choice, Choice::Refused(Refusal::Running(r)) if r.pid == 4242), "{choice:?}");
        assert!(scanned && !locked, "the lock file isn't touched while another copy runs");
    }

    #[test]
    fn a_scan_that_fails_refuses_live() {
        let (choice, _, locked) = decided(asked(false, &[("TEAMS_RUNE_LIVE", "1")]), Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)), Ok(Held));
        assert!(matches!(choice, Choice::Refused(Refusal::Scan(_))), "{choice:?}");
        assert!(!locked);
    }

    #[test]
    fn the_lock_held_elsewhere_refuses_live() {
        let (choice, scanned, locked) = decided(asked(false, &[("TEAMS_RUNE_LIVE", "1")]), Ok(None), Err(held_elsewhere()));
        assert!(matches!(choice, Choice::Refused(Refusal::Lock(LiveLockError::Held { holder: Some(42), .. }))), "{choice:?}");
        assert!(scanned && locked);
        let Choice::Refused(why) = choice else { unreachable!() };
        assert!(why.to_string().contains("process 42"), "the status line names the holder: {why}");
    }

    #[test]
    fn the_scan_finds_teams_client_by_its_binary_but_not_this_copy_or_others() {
        let procs = |list: &[(u32, &str)]| list.iter().map(|(pid, exe)| (*pid, PathBuf::from(exe))).collect::<Vec<_>>();
        let found = teams_client_among(procs(&[(10, "/usr/bin/bash"), (11, "/w/ui-rune/target/release/teams-rune"), (12, "/w/target/release/teams-client")]), 11);
        assert_eq!(found, Some(Running { pid: 12, exe: PathBuf::from("/w/target/release/teams-client") }));
        let rebuilt = teams_client_among(procs(&[(20, "/w/target/release/teams-client (deleted)")]), 1);
        assert_eq!(rebuilt.map(|r| r.pid), Some(20), "a binary rebuilt under it still counts");
        assert_eq!(teams_client_among(procs(&[(30, "/w/target/release/teams-client")]), 30), None, "not this process");
        assert_eq!(teams_client_among(procs(&[(40, "/usr/bin/teams-client-helper"), (41, "/opt/teams-client/electron")]), 1), None);
    }
}
