//! Multi-account registry and per-account directory layout.
//!
//! The primary account keeps the historical root paths (`session.json`,
//! `cookies.txt`, root cache and data folders) so single-account users never
//! need a migration. Additional accounts live under `accounts/<id>/` in
//! config, data, and cache, while app-wide preferences (`prefs.json`) stay
//! shared in the root config directory.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::session::{refuse_unless_persisting, Session, SessionLocation};

const FILE: &str = "accounts.json";

/// Metadata for one signed-in Microsoft Teams account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountMeta {
    pub id: String,
    pub tenant_id: String,
    pub user_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub org_name: Option<String>,
    /// Primary account keeps the root config, data, and cache directories.
    #[serde(default)]
    pub is_primary: bool,
}

impl AccountMeta {
    pub fn from_session(session: &Session, is_primary: bool) -> Self {
        let org_name = session
            .org_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| session.email.as_deref().and_then(domain_org_name));
        Self {
            id: account_slug(&session.tenant_id, &session.user_id),
            tenant_id: session.tenant_id.clone(),
            user_id: session.user_id.clone(),
            display_name: session.display_name.clone(),
            email: session.email.clone(),
            org_name,
            is_primary,
        }
    }

    /// Best human-readable organization label for this account.
    pub fn display_org(&self) -> String {
        if let Some(org) = self.org_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return org.to_owned();
        }
        if let Some(org) = self.email.as_deref().and_then(domain_org_name) {
            return org;
        }
        if let Some(name) = self.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            return name.to_owned();
        }
        "Account".to_owned()
    }

    /// Where this account's session, cookies, and sign-in browser profile live.
    pub fn location(&self) -> Result<SessionLocation> {
        Ok(self.location_in(&Session::config_dir()?))
    }

    /// Same as [`AccountMeta::location`], rooted at `config_dir`.
    pub fn location_in(&self, config_dir: &Path) -> SessionLocation {
        if self.is_primary {
            SessionLocation::in_dir(config_dir)
        } else {
            SessionLocation::in_dir(&config_dir.join("accounts").join(&self.id))
        }
    }

    /// Whether this metadata refers to the same Microsoft identity as `session`.
    pub fn matches_session(&self, session: &Session) -> bool {
        self.tenant_id.eq_ignore_ascii_case(&session.tenant_id)
            && self.user_id.eq_ignore_ascii_case(&session.user_id)
    }

    /// Refresh cached display metadata from a newer session or profile fetch.
    pub fn update_from_session(&mut self, session: &Session) {
        if let Some(name) = session.display_name.as_deref().filter(|s| !s.trim().is_empty()) {
            self.display_name = Some(name.to_owned());
        }
        if let Some(email) = session.email.as_deref().filter(|s| !s.trim().is_empty()) {
            self.email = Some(email.to_owned());
        }
        if let Some(org) = session.org_name.as_deref().filter(|s| !s.trim().is_empty()) {
            self.org_name = Some(org.to_owned());
        } else if self.org_name.is_none() {
            self.org_name = self.email.as_deref().and_then(domain_org_name);
        }
    }
}

/// Persisted list of signed-in accounts and which one was active last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRegistry {
    pub active: String,
    pub accounts: Vec<AccountMeta>,
}

impl AccountRegistry {
    pub fn path() -> Result<PathBuf> {
        Ok(Session::config_dir()?.join(FILE))
    }

    pub fn load() -> Result<Option<Self>> {
        Self::load_from(&Self::path()?)
    }

    pub fn load_from(path: &Path) -> Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let mut reg: Self = serde_json::from_slice(&bytes)
                    .with_context(|| format!("account list at {} is corrupt", path.display()))?;
                reg.normalize();
                Ok(Some(reg))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Load the saved account registry, or synthesize a single-account registry
    /// for an existing primary session when `accounts.json` does not exist yet.
    pub fn load_or_init(primary: &Session) -> Self {
        let mut reg = Self::load().ok().flatten().unwrap_or_default();
        if reg.accounts.is_empty() {
            let meta = AccountMeta::from_session(primary, true);
            reg.active = meta.id.clone();
            reg.accounts.push(meta);
        } else if !reg.accounts.iter().any(|a| a.matches_session(primary))
            && !reg.accounts.iter().any(|a| a.is_primary)
        {
            let meta = AccountMeta::from_session(primary, true);
            reg.accounts.insert(0, meta);
        }
        reg.normalize();
        reg
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        refuse_unless_persisting("saving the account list", "accounts.json is left untouched")?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating config dir {}", parent.display()))?;
        }
        let json = serde_json::to_vec_pretty(self)?;
        crate::store::write_private_atomic(path, &json)
            .with_context(|| format!("writing {}", path.display()))?;
        Ok(())
    }

    /// Load all accounts whose saved sessions can be read from disk, returning
    /// `(meta, session, location)` with the active account guaranteed valid.
    pub fn load_sessions(&self) -> Vec<(AccountMeta, Session, SessionLocation)> {
        let Ok(config_dir) = Session::config_dir() else {
            return Vec::new();
        };
        self.load_sessions_in(&config_dir)
    }

    pub fn load_sessions_in(&self, config_dir: &Path) -> Vec<(AccountMeta, Session, SessionLocation)> {
        let mut out = Vec::new();
        for meta in &self.accounts {
            let loc = meta.location_in(config_dir);
            match Session::load_from(&loc.session) {
                Ok(Some(session)) => out.push((meta.clone(), session, loc)),
                Ok(None) => log::warn!("account {} has no saved session at {}", meta.id, loc.session.display()),
                Err(e) => log::warn!("account {} session unreadable: {e:#}", meta.id),
            }
        }
        out
    }

    /// Find an account by exact id, email, org name, tenant id, or display name
    /// (case-insensitive), falling back to a unique substring match.
    pub fn find(&self, query: &str) -> Option<&AccountMeta> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        if let Some(m) = self.accounts.iter().find(|a| {
            a.id.eq_ignore_ascii_case(q)
                || a.tenant_id.eq_ignore_ascii_case(q)
                || a.email.as_deref().is_some_and(|e| e.eq_ignore_ascii_case(q))
                || a.display_org().eq_ignore_ascii_case(q)
                || a.display_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(q))
        }) {
            return Some(m);
        }
        let lower = q.to_ascii_lowercase();
        let mut matches = self.accounts.iter().filter(|a| {
            a.display_org().to_ascii_lowercase().contains(&lower)
                || a.email.as_deref().is_some_and(|e| e.to_ascii_lowercase().contains(&lower))
                || a.display_name.as_deref().is_some_and(|n| n.to_ascii_lowercase().contains(&lower))
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    pub fn active_meta(&self) -> Option<&AccountMeta> {
        self.accounts
            .iter()
            .find(|a| a.id == self.active)
            .or_else(|| self.accounts.first())
    }

    pub fn set_active(&mut self, id: &str) -> bool {
        if self.accounts.iter().any(|a| a.id == id) {
            self.active = id.to_owned();
            true
        } else {
            false
        }
    }

    /// Insert or refresh an account entry from `session`. Returns `(id, is_new)`.
    pub fn upsert_from_session(&mut self, session: &Session, is_primary: bool) -> (String, bool) {
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.matches_session(session)) {
            existing.update_from_session(session);
            return (existing.id.clone(), false);
        }
        let mut meta = AccountMeta::from_session(session, is_primary);
        if self.accounts.iter().any(|a| a.id == meta.id) {
            let base = meta.id.clone();
            let mut n = 2usize;
            while self.accounts.iter().any(|a| a.id == format!("{base}-{n}")) {
                n += 1;
            }
            meta.id = format!("{base}-{n}");
        }
        let id = meta.id.clone();
        self.accounts.push(meta);
        if self.active.is_empty() {
            self.active = id.clone();
        }
        (id, true)
    }

    /// Install a freshly signed-in account from `staging` into `config_dir`,
    /// deduplicating against existing accounts, moving its session and cookies
    /// into place atomically, and persisting `accounts.json`.
    pub fn install_staged_in(
        config_dir: &Path,
        staging: &SessionLocation,
        session: &Session,
    ) -> Result<(Self, AccountMeta, bool)> {
        refuse_unless_persisting("adding an account", "no account files were changed")?;
        let reg_path = config_dir.join(FILE);
        let mut reg = Self::load_from(&reg_path)?.unwrap_or_default();
        if reg.accounts.is_empty() {
            if let Ok(Some(primary)) = Session::load_from(&SessionLocation::in_dir(config_dir).session) {
                let meta = AccountMeta::from_session(&primary, true);
                reg.active = meta.id.clone();
                reg.accounts.push(meta);
            }
        }
        let is_primary = reg.accounts.is_empty();
        let (id, is_new) = reg.upsert_from_session(session, is_primary);
        let meta = reg
            .accounts
            .iter()
            .find(|a| a.id == id)
            .cloned()
            .context("inserted account missing from registry")?;
        let target = meta.location_in(config_dir);
        if let Some(parent) = target.session.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating account dir {}", parent.display()))?;
        }
        session.save_to(&target.session)?;
        if staging.cookies.is_file() && staging.cookies != target.cookies {
            let jar = std::fs::read(&staging.cookies)
                .with_context(|| format!("reading staged cookies {}", staging.cookies.display()))?;
            crate::store::write_private_atomic(&target.cookies, &jar)
                .with_context(|| format!("writing account cookies {}", target.cookies.display()))?;
        }
        reg.active = meta.id.clone();
        reg.save_to(&reg_path)?;
        Ok((reg, meta, is_new))
    }

    /// Sign out one account: remove its credentials and per-account directories
    /// and update `accounts.json`.
    pub fn remove_account_in(
        &mut self,
        id: &str,
        config_dir: &Path,
        data_root: &Path,
        cache_root: &Path,
    ) -> Result<Option<AccountMeta>> {
        refuse_unless_persisting("signing out an account", "account files are untouched")?;
        let Some(ix) = self.accounts.iter().position(|a| a.id == id) else {
            return Ok(None);
        };
        let removed = self.accounts.remove(ix);
        if removed.is_primary {
            let loc = removed.location_in(config_dir);
            Session::delete_location(&loc)?;
        } else {
            let acct_config = config_dir.join("accounts").join(&removed.id);
            let acct_data = data_root.join("accounts").join(&removed.id);
            let acct_cache = cache_root.join("accounts").join(&removed.id);
            for dir in [acct_config, acct_data, acct_cache] {
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => log::warn!("could not remove {}: {e}", dir.display()),
                }
            }
        }
        if self.active == removed.id {
            self.active = self.accounts.first().map(|a| a.id.clone()).unwrap_or_default();
        }
        let reg_path = config_dir.join(FILE);
        if self.accounts.is_empty() {
            match std::fs::remove_file(&reg_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| format!("removing {}", reg_path.display())),
            }
        } else {
            self.save_to(&reg_path)?;
        }
        Ok(Some(removed))
    }

    fn normalize(&mut self) {
        self.accounts.retain(|a| !a.id.is_empty() && is_safe_slug(&a.id));
        if !self.accounts.iter().any(|a| a.id == self.active) {
            self.active = self.accounts.first().map(|a| a.id.clone()).unwrap_or_default();
        }
    }
}

/// Stable, filesystem-safe ASCII identifier for an account directory.
pub fn account_slug(tenant_id: &str, user_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let clean = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let mut hasher = Sha256::new();
    hasher.update(tenant_id.to_ascii_lowercase().as_bytes());
    hasher.update(b":");
    hasher.update(user_id.to_ascii_lowercase().as_bytes());
    let digest = hasher.finalize();
    let hash: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    let t = clean(tenant_id);
    let u = clean(user_id);
    if !t.is_empty() && !u.is_empty() {
        format!("{t}-{u}-{hash}")
    } else {
        format!("acct-{hash}")
    }
}

fn is_safe_slug(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Derive a clean organization display name from a work email domain
/// (e.g. `theo@larkspur.example` -> `Larkspur`, `theo@alder-works.example` -> `Alder Works`).
pub fn domain_org_name(email: &str) -> Option<String> {
    let domain = email.trim().rsplit_once('@')?.1.trim();
    if domain.is_empty() {
        return None;
    }
    let labels: Vec<&str> = domain.split('.').filter(|s| !s.is_empty()).collect();
    if labels.is_empty() {
        return None;
    }
    // For `<org>.onmicrosoft.com`, pick `<org>`; otherwise pick the second-level label.
    let raw = if labels.len() >= 3 && labels[labels.len() - 2].eq_ignore_ascii_case("onmicrosoft") {
        labels[labels.len() - 3]
    } else if labels.len() >= 2 {
        labels[labels.len() - 2]
    } else {
        labels[0]
    };
    let words: Vec<String> = raw
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str().to_ascii_lowercase()),
                None => String::new(),
            }
        })
        .collect();
    let out = words.join(" ");
    (!out.is_empty()).then_some(out)
}

/// Validate a staging directory supplied to `--add-account <dir>`.
pub fn staging_location(dir: &Path) -> Result<SessionLocation> {
    if !dir.is_absolute() {
        bail!("--add-account staging directory must be an absolute path");
    }
    Ok(SessionLocation::in_dir(dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_session(tid: &str, uid: &str, name: &str, email: &str) -> Session {
        Session {
            refresh_token: format!("rt-{tid}-{uid}"),
            tenant_id: tid.into(),
            user_id: uid.into(),
            display_name: Some(name.into()),
            email: Some(email.into()),
            org_name: domain_org_name(email),
        }
    }

    #[test]
    fn domain_org_name_formats_domains_cleanly() {
        assert_eq!(domain_org_name("theo@larkspur.example").as_deref(), Some("Larkspur"));
        assert_eq!(domain_org_name("theo@alder-works.example").as_deref(), Some("Alder Works"));
        assert_eq!(domain_org_name("theo@larkspur.onmicrosoft.com").as_deref(), Some("Larkspur"));
        assert_eq!(domain_org_name("not-an-email"), None);
    }

    #[test]
    fn account_slug_is_safe_and_deterministic() {
        let a = account_slug("11111111-2222", "aaaa-bbbb");
        let b = account_slug("11111111-2222", "AAAA-BBBB");
        let c = account_slug("../etc/passwd", "u/1");
        assert_eq!(a, b);
        assert!(is_safe_slug(&a));
        assert!(is_safe_slug(&c));
        assert!(!c.contains('/') && !c.contains(".."));
    }

    #[test]
    fn install_switch_and_remove_isolate_secondary_accounts_from_primary() {
        let _serial = crate::store::READ_ONLY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("config");
        let data = dir.path().join("data");
        let cache = dir.path().join("cache");
        let primary = fixture_session("tid-larkspur", "uid-theo-1", "Theo Hartley", "theo@larkspur.example");
        let secondary = fixture_session("tid-alder", "uid-theo-2", "Theo Hartley", "theo@alder-works.example");

        let was_ro = crate::store::read_only();
        crate::store::set_read_only(false);
        if !crate::store::persists() {
            crate::store::set_read_only(was_ro);
            return;
        }

        primary.save_to(&SessionLocation::in_dir(&config).session).expect("primary session");
        std::fs::write(SessionLocation::in_dir(&config).cookies, "primary-cookies").expect("primary cookies");

        let staging_dir = dir.path().join("staging");
        std::fs::create_dir_all(&staging_dir).expect("staging dir");
        let staging = SessionLocation::in_dir(&staging_dir);
        std::fs::write(&staging.cookies, "alder-cookies").expect("staged cookies");

        let (mut reg, added, is_new) =
            AccountRegistry::install_staged_in(&config, &staging, &secondary).expect("install secondary");
        assert!(is_new);
        assert!(!added.is_primary);
        assert_eq!(added.display_org(), "Alder Works");
        assert_eq!(reg.accounts.len(), 2);
        assert_eq!(reg.active, added.id);

        // Primary session and cookies stayed at root paths untouched.
        let primary_meta = reg.accounts.iter().find(|a| a.is_primary).cloned().expect("primary");
        assert_eq!(primary_meta.location_in(&config).session, config.join("session.json"));
        assert_eq!(std::fs::read_to_string(config.join("cookies.txt")).unwrap(), "primary-cookies");
        assert_eq!(
            std::fs::read_to_string(added.location_in(&config).cookies).unwrap(),
            "alder-cookies"
        );

        // Lookup by org, email, tenant, and id works.
        assert_eq!(reg.find("Alder Works").map(|a| a.id.as_str()), Some(added.id.as_str()));
        assert_eq!(reg.find("theo@larkspur.example").map(|a| a.id.as_str()), Some(primary_meta.id.as_str()));

        // Re-adding the same account updates tokens in place without duplicating.
        let mut refreshed = secondary.clone();
        refreshed.refresh_token = "rt-alder-refreshed".into();
        let (reg2, updated, is_new2) =
            AccountRegistry::install_staged_in(&config, &staging, &refreshed).expect("re-install");
        assert!(!is_new2);
        assert_eq!(reg2.accounts.len(), 2);
        let back = Session::load_from(&updated.location_in(&config).session).unwrap().unwrap();
        assert_eq!(back.refresh_token, "rt-alder-refreshed");

        // Removing secondary account leaves primary intact and resets active.
        std::fs::create_dir_all(data.join("accounts").join(&added.id)).unwrap();
        std::fs::create_dir_all(cache.join("accounts").join(&added.id)).unwrap();
        let removed = reg.remove_account_in(&added.id, &config, &data, &cache).expect("remove");
        assert!(removed.is_some());
        assert_eq!(reg.accounts.len(), 1);
        assert_eq!(reg.active, primary_meta.id);
        assert!(!config.join("accounts").join(&added.id).exists());
        assert!(!data.join("accounts").join(&added.id).exists());
        assert!(!cache.join("accounts").join(&added.id).exists());
        assert!(config.join("session.json").is_file());

        crate::store::set_read_only(was_ro);
    }

    #[test]
    fn read_only_refuses_saving_accounts_registry() {
        let _serial = crate::store::READ_ONLY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("accounts.json");
        let reg = AccountRegistry::default();
        let was_ro = crate::store::read_only();
        crate::store::set_read_only(true);
        assert!(reg.save_to(&path).is_err());
        assert!(!path.exists());
        crate::store::set_read_only(was_ro);
    }
}
