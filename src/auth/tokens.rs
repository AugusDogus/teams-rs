use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::auth::Session;
use crate::consts;

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    error: Option<String>,
    error_description: Option<String>,
}

struct CachedToken {
    access_token: String,
    expires_at: Instant,
}

struct Inner {
    session: Session,
    cache: HashMap<String, CachedToken>,
}

/// Mints and caches per-resource access tokens from a single MSAL refresh token.
///
/// The refresh token rotates on every redemption; the newest value is persisted
/// back to the [`Session`] file so a restart can resume without re-login.
pub struct TokenManager {
    http: reqwest::Client,
    inner: Mutex<Inner>,
}

impl TokenManager {
    pub fn new(session: Session) -> Self {
        Self {
            http: reqwest::Client::new(),
            inner: Mutex::new(Inner {
                session,
                cache: HashMap::new(),
            }),
        }
    }

    /// The signed-in user's AAD object id.
    pub async fn user_id(&self) -> String {
        self.inner.lock().await.session.user_id.clone()
    }

    /// The signed-in user's display name, if known.
    pub async fn display_name(&self) -> Option<String> {
        self.inner.lock().await.session.display_name.clone()
    }

    /// Return a valid access token for `resource` (one of the `RES_*` scopes),
    /// refreshing it if the cached one is missing or within 60s of expiry.
    pub async fn token(&self, resource: &str) -> Result<String> {
        let mut inner = self.inner.lock().await;

        if let Some(cached) = inner.cache.get(resource) {
            if cached.expires_at > Instant::now() + Duration::from_secs(60) {
                return Ok(cached.access_token.clone());
            }
        }

        let tenant = inner.session.tenant_id.clone();
        let refresh_token = inner.session.refresh_token.clone();
        let scope = format!("{resource} openid profile offline_access");

        let url = format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token");
        let resp = self
            .http
            .post(&url)
            .header("Origin", consts::ORIGIN)
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", consts::CLIENT_ID),
                ("scope", &scope),
                ("client_info", "1"),
                ("refresh_token", &refresh_token),
            ])
            .send()
            .await
            .context("token endpoint request failed")?;

        let body: TokenResponse = resp.json().await.context("parsing token response")?;

        if let Some(err) = body.error {
            let desc = body.error_description.unwrap_or_default();
            bail!("token refresh for {resource} failed: {err}: {desc}");
        }

        let access_token = body
            .access_token
            .context("token response missing access_token")?;
        let expires_in = body.expires_in.unwrap_or(3600);

        // Persist the rotated refresh token so the next launch can resume.
        if let Some(new_rt) = body.refresh_token {
            inner.session.refresh_token = new_rt;
            if let Err(e) = inner.session.save() {
                log::warn!("failed to persist rotated refresh token: {e:#}");
            }
        }

        inner.cache.insert(
            resource.to_string(),
            CachedToken {
                access_token: access_token.clone(),
                expires_at: Instant::now() + Duration::from_secs(expires_in),
            },
        );

        Ok(access_token)
    }
}
