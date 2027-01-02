//! Multi-account registry shared between the running Teams window and the MCP server.

use std::sync::{Arc, RwLock};

use serde::Serialize;

use crate::api::client::TeamsClient;

/// Public metadata for one signed-in account, returned by `list_accounts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountInfo {
    pub id: String,
    pub org: String,
    pub email: String,
    pub name: String,
    pub tenant_id: String,
    pub active: bool,
    pub unread: usize,
}

/// One live account's client and lookup labels inside the MCP server.
#[derive(Clone)]
pub struct AccountEntry {
    pub id: String,
    pub org: String,
    pub email: String,
    pub name: String,
    pub tenant_id: String,
    pub client: Arc<TeamsClient>,
}

struct Inner {
    active: String,
    entries: Vec<AccountEntry>,
}

/// Dynamic table of every live account's `TeamsClient`, updated as accounts are
/// added, removed, or switched in the app.
#[derive(Clone)]
pub struct AccountClients {
    inner: Arc<RwLock<Inner>>,
}

impl AccountClients {
    /// Single-account table (for tests and single-account startup).
    pub fn single(client: Arc<TeamsClient>) -> Self {
        Self::new(
            "primary".into(),
            vec![AccountEntry {
                id: "primary".into(),
                org: String::new(),
                email: String::new(),
                name: String::new(),
                tenant_id: String::new(),
                client,
            }],
        )
    }

    pub fn new(active: String, entries: Vec<AccountEntry>) -> Self {
        Self { inner: Arc::new(RwLock::new(Inner { active, entries })) }
    }

    pub fn set_active(&self, id: &str) {
        if let Ok(mut inner) = self.inner.write() {
            if inner.entries.iter().any(|e| e.id == id) {
                inner.active = id.to_owned();
            }
        }
    }

    pub fn upsert(&self, entry: AccountEntry) {
        if let Ok(mut inner) = self.inner.write() {
            if let Some(slot) = inner.entries.iter_mut().find(|e| e.id == entry.id) {
                *slot = entry;
            } else {
                if inner.active.is_empty() {
                    inner.active = entry.id.clone();
                }
                inner.entries.push(entry);
            }
        }
    }

    pub fn remove(&self, id: &str) {
        if let Ok(mut inner) = self.inner.write() {
            inner.entries.retain(|e| e.id != id);
            if inner.active == id {
                inner.active = inner.entries.first().map(|e| e.id.clone()).unwrap_or_default();
            }
        }
    }

    /// Resolve `selector` (`None` or blank = active account; otherwise match by
    /// id, tenant_id, email, org, or name case-insensitively).
    pub fn resolve(&self, selector: Option<&str>) -> Result<(String, Arc<TeamsClient>), String> {
        let inner = self.inner.read().map_err(|_| "account registry unavailable".to_owned())?;
        let q = selector.map(str::trim).filter(|s| !s.is_empty());
        let Some(q) = q else {
            let active = inner
                .entries
                .iter()
                .find(|e| e.id == inner.active)
                .or_else(|| inner.entries.first())
                .ok_or_else(|| "no signed-in Teams account".to_owned())?;
            return Ok((active.id.clone(), active.client.clone()));
        };
        // Unique identifier match first (id, tenant_id, email).
        if let Some(exact) = inner.entries.iter().find(|e| {
            e.id.eq_ignore_ascii_case(q)
                || (!e.tenant_id.is_empty() && e.tenant_id.eq_ignore_ascii_case(q))
                || (!e.email.is_empty() && e.email.eq_ignore_ascii_case(q))
        }) {
            return Ok((exact.id.clone(), exact.client.clone()));
        }
        // Exact org or display name match, requiring uniqueness.
        let exact_named: Vec<&AccountEntry> = inner
            .entries
            .iter()
            .filter(|e| {
                (!e.org.is_empty() && e.org.eq_ignore_ascii_case(q))
                    || (!e.name.is_empty() && e.name.eq_ignore_ascii_case(q))
            })
            .collect();
        match exact_named.as_slice() {
            [only] => return Ok((only.id.clone(), only.client.clone())),
            [_, _, ..] => {
                return Err(format!(
                    "account {q:?} is ambiguous; pass an exact id, org, or email: {}",
                    describe(&inner.entries)
                ));
            }
            [] => {}
        }
        let lower = q.to_ascii_lowercase();
        let matches: Vec<&AccountEntry> = inner
            .entries
            .iter()
            .filter(|e| {
                (!e.org.is_empty() && e.org.to_ascii_lowercase().contains(&lower))
                    || (!e.email.is_empty() && e.email.to_ascii_lowercase().contains(&lower))
                    || (!e.name.is_empty() && e.name.to_ascii_lowercase().contains(&lower))
            })
            .collect();
        match matches.as_slice() {
            [only] => Ok((only.id.clone(), only.client.clone())),
            [] => Err(format!("no signed-in account matches {q:?}; available: {}", describe(&inner.entries))),
            _ => Err(format!("account {q:?} is ambiguous; pass an exact id, org, or email: {}", describe(&inner.entries))),
        }
    }
}

fn describe(entries: &[AccountEntry]) -> String {
    if entries.is_empty() {
        return "none".into();
    }
    entries
        .iter()
        .map(|e| {
            if !e.org.is_empty() && !e.email.is_empty() {
                format!("{} ({}, id={})", e.org, e.email, e.id)
            } else if !e.org.is_empty() {
                format!("{} (id={})", e.org, e.id)
            } else {
                e.id.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_core::auth::{Session, TokenManager};

    fn fake_client(tid: &str, uid: &str) -> Arc<TeamsClient> {
        let session = Session {
            refresh_token: "rt".into(),
            tenant_id: tid.into(),
            user_id: uid.into(),
            display_name: Some("Theo Hartley".into()),
            email: None,
            org_name: None,
        };
        Arc::new(TeamsClient::new_observer(Arc::new(TokenManager::ephemeral(session))))
    }

    #[test]
    fn resolves_active_and_named_accounts_and_rejects_unknown() {
        let clients = AccountClients::new(
            "larkspur".into(),
            vec![
                AccountEntry {
                    id: "larkspur".into(),
                    org: "Larkspur".into(),
                    email: "theo@larkspur.example".into(),
                    name: "Theo Hartley".into(),
                    tenant_id: "tid-larkspur".into(),
                    client: fake_client("tid-larkspur", "u1"),
                },
                AccountEntry {
                    id: "alder".into(),
                    org: "Alder Works".into(),
                    email: "theo@alderworks.example".into(),
                    name: "Theo Hartley".into(),
                    tenant_id: "tid-alder".into(),
                    client: fake_client("tid-alder", "u2"),
                },
            ],
        );
        assert_eq!(clients.resolve(None).unwrap().0, "larkspur");
        assert_eq!(clients.resolve(Some("Alder Works")).unwrap().0, "alder");
        assert_eq!(clients.resolve(Some("theo@alderworks.example")).unwrap().0, "alder");
        assert_eq!(clients.resolve(Some("tid-alder")).unwrap().0, "alder");
        assert_eq!(clients.resolve(Some("alder")).unwrap().0, "alder");
        assert!(clients.resolve(Some("Theo Hartley")).err().expect("ambiguous").contains("ambiguous"));
        assert!(clients.resolve(Some("unknown")).err().expect("unknown").contains("Larkspur"));
        clients.set_active("alder");
        assert_eq!(clients.resolve(None).unwrap().0, "alder");
        clients.remove("alder");
        assert_eq!(clients.resolve(None).unwrap().0, "larkspur");
    }
}
