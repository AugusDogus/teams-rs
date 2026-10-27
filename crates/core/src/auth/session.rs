use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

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
}

impl Session {
    fn path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("session.json"))
    }

    fn config_dir() -> Result<PathBuf> {
        let dirs = directories::ProjectDirs::from("gg", "augie", "teams-client")
            .context("could not determine a config directory for this platform")?;
        Ok(dirs.config_dir().to_path_buf())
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
        let data = crate::store::data_dir();
        let cache = crate::store::cache_dir();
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
        let path = Self::path()?;
        match std::fs::read(&path) {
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
    /// shows the login window again.
    pub fn delete() -> Result<()> {
        for path in [Self::path()?].into_iter().chain(Self::cookie_path()) {
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
            }
        }
        for path in Self::browser_leftovers() {
            let result = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            match result {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
            }
        }
        Ok(())
    }

    /// Persist the session, creating the config directory if needed.
    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating config dir {}", parent.display()))?;
        }
        let json = serde_json::to_vec_pretty(self)?;
        std::fs::write(&path, json).with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }
}
