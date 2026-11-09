use std::collections::HashMap;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::auth::Session;
use crate::consts;

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    id_token: Option<String>,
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

/// What becomes of a rotated refresh token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rotation {
    /// Written back to `session.json`, so the next launch resumes.
    Persisted,
    /// Kept in memory only, `session.json` left as it is.
    InMemory,
}

/// Mints and caches per-resource access tokens from a single MSAL refresh token.
///
/// The refresh token rotates on every redemption; the newest value is persisted
/// back to the [`Session`] file so a restart can resume without re-login
/// (unless the manager is [`TokenManager::ephemeral`]).
pub struct TokenManager {
    http: reqwest::Client,
    inner: Mutex<Inner>,
    rotation: Rotation,
    /// A token handed out for every resource, the token endpoint never
    /// asked ([`TokenManager::fixed`]).
    fixed: Option<String>,
}

impl TokenManager {
    /// The signed-in directory (tenant) id.
    pub async fn tenant_id(&self) -> String {
        self.inner.lock().await.session.tenant_id.clone()
    }

    pub fn new(session: Session) -> Self {
        Self::with_rotation(session, Rotation::Persisted)
    }

    /// A manager that keeps each rotated refresh token in memory and never
    /// writes `session.json`: for a second copy of the app beside the one
    /// the user runs (an observer), which reads the session that app
    /// signed in with and must not write its own over it. The session it
    /// started from stays valid for the app that saved it.
    pub fn ephemeral(session: Session) -> Self {
        Self::with_rotation(session, Rotation::InMemory)
    }

    /// A manager that hands out `token` for every resource and never asks
    /// the token endpoint, so nothing is minted or rotated: for a client
    /// whose requests all go to a stub on this machine (tests).
    pub fn fixed(session: Session, token: impl Into<String>) -> Self {
        Self { fixed: Some(token.into()), ..Self::with_rotation(session, Rotation::InMemory) }
    }

    fn with_rotation(session: Session, rotation: Rotation) -> Self {
        Self {
            http: reqwest::Client::new(),
            inner: Mutex::new(Inner {
                session,
                cache: HashMap::new(),
            }),
            rotation,
            fixed: None,
        }
    }

    /// Whether a rotated refresh token is written back to `session.json`.
    pub fn persists_rotation(&self) -> bool {
        self.rotation == Rotation::Persisted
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
        if let Some(token) = &self.fixed {
            return Ok(token.clone());
        }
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

        let mut body: TokenResponse = resp.json().await.context("parsing token response")?;

        // The SPA refresh token has a fixed 24h lifetime. When it expires, do
        // the silent `authorize?prompt=none` renewal the web client does, using
        // the long-lived login cookies captured at sign-in — no interactive
        // login. Falls through to the original error if silent auth can't run
        // (no cookies yet, or the session cookie itself lapsed).
        if body.error.as_deref() == Some("invalid_grant") {
            match self.silent_reauth(&tenant, &scope).await {
                Ok(fresh) => body = fresh,
                Err(e) => log::warn!("silent re-auth unavailable, need interactive login: {e:#}"),
            }
        }

        if let Some(err) = body.error {
            let desc = body.error_description.unwrap_or_default();
            bail!("token refresh for {resource} failed: {err}: {desc}");
        }

        let access_token = body
            .access_token
            .context("token response missing access_token")?;
        let expires_in = body.expires_in.unwrap_or(3600);

        // Persist the rotated refresh token so the next launch can resume
        // (an ephemeral manager keeps it in memory).
        if let Some(new_rt) = body.refresh_token {
            inner.session.refresh_token = new_rt;
            match self.rotation {
                Rotation::Persisted => {
                    if let Err(e) = inner.session.save() {
                        log::warn!("failed to persist rotated refresh token: {e:#}");
                    }
                }
                Rotation::InMemory => log::debug!("rotated refresh token kept in memory; session.json is left as it was"),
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

    /// Silent SSO renewal: mint a fresh token set from the persisted login
    /// cookies (mirrors the web SPA's hidden-iframe refresh).
    async fn silent_reauth(&self, tenant: &str, scope: &str) -> Result<TokenResponse> {
        let redeemed = cookie_authorize(&self.http, tenant, scope).await?;
        log::info!("silent re-auth succeeded (no interactive login needed)");
        Ok(redeemed)
    }
}

/// Bootstrap a full [`Session`] from the login cookies alone — no scraped
/// refresh token needed. Runs the silent authorize/redeem, then reads the
/// user's object id, tenant, and name out of the returned `id_token`. This is
/// what login uses: capture cookies, mint a session, then close the login window.
pub async fn bootstrap_session() -> Result<Session> {
    let http = reqwest::Client::new();
    // `common` matches the web client's authorize; the id_token then carries the
    // real tenant (tid) and object id (oid).
    let scope = format!("{} openid profile offline_access", consts::RES_MT);
    let resp = cookie_authorize(&http, "common", &scope)
        .await
        .context("bootstrapping session from login cookies")?;
    let refresh_token = resp
        .refresh_token
        .context("cookie sign-in returned no refresh token")?;
    let claims = resp
        .id_token
        .as_deref()
        .and_then(decode_id_token_claims)
        .context("cookie sign-in returned no id_token to identify the user")?;
    let user_id = claims
        .get("oid")
        .and_then(|v| v.as_str())
        .context("id_token missing oid")?
        .to_string();
    let tenant_id = claims
        .get("tid")
        .and_then(|v| v.as_str())
        .unwrap_or("organizations")
        .to_string();
    let display_name = claims
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    Ok(Session {
        refresh_token,
        tenant_id,
        user_id,
        display_name,
    })
}

/// `GET authorize?prompt=none` with the login cookies → auth code in the
/// redirect fragment → redeem for a token set. The shared core of silent
/// renewal and cookie bootstrap.
async fn cookie_authorize(
    http: &reqwest::Client,
    tenant: &str,
    scope: &str,
) -> Result<TokenResponse> {
    let cookies = read_login_cookies().context("no persisted login cookies")?;
    if cookies.is_empty() {
        bail!("login cookie jar is empty");
    }

    let verifier = random_verifier();
    let challenge = {
        use sha2::{Digest, Sha256};
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
    };

    // No-redirect: the code (or error) comes back in the Location fragment.
    let no_redirect = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("building silent-auth http client")?;
    let resp = no_redirect
        .get(format!(
            "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"
        ))
        .header("Cookie", &cookies)
        .query(&[
            ("client_id", consts::CLIENT_ID),
            ("scope", scope),
            ("redirect_uri", consts::REDIRECT_URI),
            ("response_type", "code"),
            ("response_mode", "fragment"),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("prompt", "none"),
            ("state", &random_verifier()),
            ("nonce", &random_verifier()),
            ("client_info", "1"),
        ])
        .send()
        .await
        .context("silent authorize request failed")?;

    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .context("silent authorize did not redirect (session cookie lapsed?)")?
        .to_string();
    let fragment = location.split_once('#').map(|(_, f)| f).unwrap_or("");
    let params: HashMap<_, _> = url_form_pairs(fragment).collect();
    if let Some(err) = params.get("error") {
        bail!("silent authorize returned {err} (interactive login required)");
    }
    let code = params
        .get("code")
        .context("silent authorize returned neither code nor error")?;

    let redeemed: TokenResponse = http
        .post(format!(
            "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"
        ))
        .header("Origin", consts::ORIGIN)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", consts::CLIENT_ID),
            ("scope", scope),
            ("code", code),
            ("redirect_uri", consts::REDIRECT_URI),
            ("code_verifier", &verifier),
            ("client_info", "1"),
        ])
        .send()
        .await
        .context("code redemption request failed")?
        .json()
        .await
        .context("parsing code-redemption response")?;
    if let Some(err) = &redeemed.error {
        bail!(
            "code redemption failed: {err}: {}",
            redeemed.error_description.clone().unwrap_or_default()
        );
    }
    Ok(redeemed)
}

/// Decode a JWT's claims payload (the middle segment) without verifying the
/// signature — we only read our own freshly-minted id_token for identity.
fn decode_id_token_claims(jwt: &str) -> Option<serde_json::Value> {
    let payload = jwt.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Read `login.microsoftonline.com` cookies from the WebKit Netscape jar into a
/// `Cookie:` header value. Returns `None` if the jar file is absent.
fn read_login_cookies() -> Option<String> {
    let path = Session::cookie_path()?;
    let text = std::fs::read_to_string(path).ok()?;
    let mut pairs = Vec::new();
    for line in text.lines() {
        // HttpOnly cookies (ESTSAUTHPERSISTENT et al.) are written with a
        // `#HttpOnly_` prefix — those are cookies, not comments. Strip it;
        // skip only genuine comment/blank lines.
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        // Netscape format: domain \t flag \t path \t secure \t expiry \t name \t value
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() >= 7 && f[0].contains("microsoftonline") {
            pairs.push(format!("{}={}", f[5], f[6]));
        }
    }
    Some(pairs.join("; "))
}

/// A URL-safe, high-entropy PKCE verifier / state / nonce.
fn random_verifier() -> String {
    use rand::Rng as _;
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    let mut rng = rand::thread_rng();
    (0..64).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

/// Parse `a=b&c=d` (URL-decoding values) into pairs.
fn url_form_pairs(s: &str) -> impl Iterator<Item = (String, String)> + '_ {
    s.split('&').filter_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        Some((k.to_string(), urldecode(v)))
    })
}

fn urldecode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
                out.push(bytes[i]);
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session { refresh_token: "rt".into(), tenant_id: "t".into(), user_id: "u".into(), display_name: None }
    }

    #[test]
    fn only_an_ephemeral_manager_keeps_rotated_tokens_to_itself() {
        assert!(TokenManager::new(session()).persists_rotation());
        assert!(!TokenManager::ephemeral(session()).persists_rotation());
    }
}
