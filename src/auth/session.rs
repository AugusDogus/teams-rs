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
