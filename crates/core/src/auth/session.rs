use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// Where one account's credentials and temporary sign-in profile live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLocation {
    pub session: PathBuf,
    pub cookies: PathBuf,
    pub browser: PathBuf,
}

impl SessionLocation {
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            session: dir.join("session.json"),
            cookies: dir.join("cookies.txt"),
            browser: dir.join("login-webkit"),
        }
    }
}

/// Persisted login state. The refresh token is the master credential: with it we
/// can mint per-resource access tokens indefinitely (until it expires or is revoked).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    /// MSAL refresh token (rotates on every redemption — always persist the newest).
    pub refresh_token: String,
    /// Directory (tenant) id, used for the tenant-scoped token endpoint.
    pub tenant_id: String,
    /// The signed-in user's AAD object id (`8:orgid:<id>` without the prefix).
    pub user_id: String,
    /// Display name, if known.
    pub display_name: Option<String>,
    /// User principal name / work email from the ID token, if known.
    #[serde(default)]
    pub email: Option<String>,
    /// Organization display name, if known.
    #[serde(default)]
    pub org_name: Option<String>,
}

impl Session {
    fn path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("session.json"))
    }

    pub fn config_dir() -> Result<PathBuf> {
        if let Some(config) = crate::store::profile_config() {
            return Ok(config.to_owned());
        }
        let dirs = directories::ProjectDirs::from("gg", "augie", "teams-client")
            .context("could not determine a config directory for this platform")?;
        // Windows' roaming profile must not carry the session to another machine.
        Ok(dirs.config_local_dir().to_path_buf())
    }

    /// Default (primary) credential paths.
    pub fn default_location() -> Result<SessionLocation> {
        Ok(SessionLocation::in_dir(&Self::config_dir()?))
    }

    /// Netscape-format cookie jar the login window persists auth cookies to, and
    /// token refresh reads for silent re-auth. `None` if no config dir exists.
    pub fn cookie_path() -> Option<PathBuf> {
        Self::config_dir().ok().map(|d| d.join("cookies.txt"))
    }

    /// The login window's own WebKit profile (its localStorage, IndexedDB,
    /// service workers, caches). Wiped before every sign-in and on sign-out,
    /// so the window is always a fresh browser: otherwise the Teams web app
    /// inside it stays signed in through its cached tokens after our cookies
    /// are gone, and shows the chat with a "sign in again" banner instead of
    /// the sign-in page.
    pub fn login_browser_dir() -> Option<PathBuf> {
        Self::config_dir().ok().map(|d| d.join("login-webkit"))
    }

    /// Everything a sign-in leaves on disk besides the session and cookies:
    /// the login browser profile, and the data WebKitGTK's default context
    /// wrote into our data and cache directories before the login window had
    /// a profile of its own.
    fn browser_leftovers() -> Vec<PathBuf> {
        let data = crate::store::data_root();
        let cache = crate::store::cache_root();
        let mut paths: Vec<PathBuf> = Self::login_browser_dir().into_iter().collect();
        paths.extend(
            ["databases", "deviceidhashsalts", "hsts-storage.sqlite", "localstorage", "mediakeys", "serviceworkers", "storage", "webview"]
                .into_iter()
                .map(|name| data.join(name)),
        );
        paths.extend(["CacheStorage", "WebKitCache"].into_iter().map(|name| cache.join(name)));
        paths
    }

    /// Load a saved session, returning `Ok(None)` if none exists yet.
    pub fn load() -> Result<Option<Session>> {
        Self::load_from(&Self::path()?)
    }

    /// Load a saved session from `path`, returning `Ok(None)` if missing.
    pub fn load_from(path: &Path) -> Result<Option<Session>> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let session = serde_json::from_slice(&bytes)
                    .with_context(|| format!("session file at {} is corrupt", path.display()))?;
                Ok(Some(session))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Forget the saved session and login cookies (sign out); the next start
    /// shows the login window again. Refused in a process that writes
    /// nothing it shares with the app the user runs (`store::persists`: a
    /// read-only copy, or a test copy run with `TEAMS_NO_PERSIST=1`).
    pub fn delete() -> Result<()> {
        Self::delete_at(&Self::path()?, Self::cookie_path().as_deref(), &Self::browser_leftovers())
    }

    /// Forget one account's session, cookies, and login browser profile.
    pub fn delete_location(location: &SessionLocation) -> Result<()> {
        let mut leftovers = vec![location.browser.clone()];
        if Self::path().ok().is_some_and(|p| p == location.session) {
            leftovers = Self::browser_leftovers();
        }
        Self::delete_at(&location.session, Some(&location.cookies), &leftovers)
    }

    /// [`Session::delete`] of the files at these paths.
    fn delete_at(session: &Path, cookies: Option<&Path>, leftovers: &[PathBuf]) -> Result<()> {
        refuse_unless_persisting("signing out", "session.json and the login cookies are untouched (sign out from that app)")?;
        for path in std::iter::once(session).chain(cookies) {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
            }
        }
        for path in leftovers {
            let result = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
            match result {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
            }
        }
        Ok(())
    }

    /// Persist the session, creating the config directory if needed: whole
    /// or not at all (`store::write_private_atomic`), so a crash or a reader at the
    /// wrong moment never finds a torn file, which `load` would refuse.
    /// Refused in a process that writes nothing it shares
    /// (`store::persists`), which would write its copy over the session of
    /// the app the user runs.
    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    /// [`Session::save`] to `path`.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        refuse_unless_persisting("saving the session", "session.json is left as that app wrote it")?;
        self.write_to(path)
    }

    fn write_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating config dir {}", parent.display()))?;
        }
        let json = serde_json::to_vec_pretty(self)?;
        crate::store::write_private_atomic(path, &json).with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }
}

/// `Ok` when this process writes the state it shares with the app the
/// user runs (`store::persists`); otherwise the refusal of `what`, saying
/// which copy this is and what is `kept`.
pub(super) fn refuse_unless_persisting(what: &str, kept: &str) -> Result<()> {
    if crate::store::persists() {
        return Ok(());
    }
    let copy = if crate::store::read_only() { "read-only" } else { "a test copy (TEAMS_NO_PERSIST is set)" };
    bail!("not {what}: this copy is {copy} beside the app you run, which shares the session with it; {kept}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(rt: &str) -> Session {
        Session { refresh_token: rt.into(), tenant_id: "t".into(), user_id: "u".into(), display_name: Some("N".into()), email: None, org_name: None }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("teams-core-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_saved_session_reads_back_whole_with_nothing_beside_it() {
        let dir = scratch("session");
        let path = dir.join("config").join("session.json");
        session("first").write_to(&path).expect("first save");
        session("rotated").write_to(&path).expect("second save");
        let back: Session = serde_json::from_slice(&std::fs::read(&path).expect("read back")).expect("parses");
        assert_eq!(back.refresh_token, "rotated");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let names: Vec<String> = std::fs::read_dir(path.parent().expect("parent")).expect("list").filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["session.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A session, its cookies and a sign-in's leftovers under `dir`, as
    /// the app beside this one left them.
    struct Signed {
        session: PathBuf,
        cookies: PathBuf,
        leftover: PathBuf,
    }

    impl Signed {
        fn at(dir: &Path) -> Signed {
            let signed = Signed { session: dir.join("config/session.json"), cookies: dir.join("config/cookies.txt"), leftover: dir.join("data/localstorage") };
            session("theirs").write_to(&signed.session).expect("their session");
            std::fs::write(&signed.cookies, "cookies").expect("their cookies");
            std::fs::create_dir_all(&signed.leftover).expect("their login profile");
            std::fs::write(signed.leftover.join("item"), "x").expect("in it");
            signed
        }

        /// Save over and delete them in this process: each must be
        /// refused (the refusal naming `copy`) and every file left as it
        /// was.
        fn assert_kept_from_a_copy_that_is(&self, copy: &str) {
            let saved = session("ours").save_to(&self.session);
            let deleted = Session::delete_at(&self.session, Some(&self.cookies), std::slice::from_ref(&self.leftover));
            assert!(saved.as_ref().is_err_and(|e| e.to_string().contains(copy)), "save: {saved:?}");
            assert!(deleted.as_ref().is_err_and(|e| e.to_string().contains(copy)), "delete: {deleted:?}");
            let back: Session = serde_json::from_slice(&std::fs::read(&self.session).expect("still there")).expect("parses");
            assert_eq!(back.refresh_token, "theirs");
            assert!(self.cookies.is_file() && self.leftover.join("item").is_file());
        }
    }

    #[test]
    fn a_read_only_process_neither_saves_nor_deletes_the_session() {
        let _serial = crate::store::READ_ONLY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch("session-kept");
        let signed = Signed::at(&dir);
        crate::store::set_read_only(true);
        signed.assert_kept_from_a_copy_that_is("read-only");
        crate::store::set_read_only(false);
        // A process that persists saves and deletes the same files.
        if crate::store::persists() {
            session("ours").save_to(&signed.session).expect("saved");
            Session::delete_at(&signed.session, Some(&signed.cookies), std::slice::from_ref(&signed.leftover)).expect("deleted");
            assert!(!signed.session.exists() && !signed.cookies.exists() && !signed.leftover.exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What [`a_test_copy_neither_saves_nor_deletes_the_session`] runs in
    /// a process of its own with `TEAMS_NO_PERSIST=1`; without it, nothing.
    #[test]
    #[ignore = "run by a_test_copy_neither_saves_nor_deletes_the_session in a process with TEAMS_NO_PERSIST=1"]
    fn in_a_test_copy() {
        if std::env::var_os("TEAMS_NO_PERSIST").is_none() {
            return;
        }
        let dir = scratch("session-test-copy");
        Signed::at(&dir).assert_kept_from_a_copy_that_is("TEAMS_NO_PERSIST");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_test_copy_neither_saves_nor_deletes_the_session() {
        // A process of its own: setting the variable here would reach
        // every test running beside this one.
        let exe = std::env::current_exe().expect("the test binary");
        let out = std::process::Command::new(exe)
            .args(["auth::session::tests::in_a_test_copy", "--exact", "--ignored", "--test-threads=1"])
            .env("TEAMS_NO_PERSIST", "1")
            .output()
            .expect("running the test binary");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
        assert!(stdout.contains("1 passed"), "the test copy's test didn't run: {stdout}");
    }
}
