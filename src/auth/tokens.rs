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

    /// Silent SSO renewal: `GET authorize?prompt=none` with the persisted login
    /// cookies yields a fresh auth code in the redirect fragment, which we then
    /// redeem for a new token set (including a fresh refresh token). Mirrors the
    /// web SPA's hidden-iframe refresh.
    async fn silent_reauth(&self, tenant: &str, scope: &str) -> Result<TokenResponse> {
        let cookies = read_login_cookies().context("no persisted login cookies")?;
        if cookies.is_empty() {
            bail!("login cookie jar is empty");
        }

        // PKCE: fresh verifier/challenge for this exchange.
        let verifier = random_verifier();
        let challenge = {
            use sha2::{Digest, Sha256};
            let digest = Sha256::digest(verifier.as_bytes());
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
        };
        let state = random_verifier();
        let nonce = random_verifier();

        // A no-redirect authorize request: the auth code (or an error) comes
        // back in the Location fragment.
        let no_redirect = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("building silent-auth http client")?;
        let authorize = format!(
            "https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"
        );
        let resp = no_redirect
            .get(&authorize)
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
                ("state", &state),
                ("nonce", &nonce),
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

        // Redeem the code for tokens (PKCE verifier proves this is the same client).
        let token_url = format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token");
        let redeemed: TokenResponse = self
            .http
            .post(&token_url)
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
        log::info!("silent re-auth succeeded (no interactive login needed)");
        Ok(redeemed)
    }
}

/// Read `login.microsoftonline.com` cookies from the WebKit Netscape jar into a
/// `Cookie:` header value. Returns `None` if the jar file is absent.
fn read_login_cookies() -> Option<String> {
    let path = Session::cookie_path()?;
    let text = std::fs::read_to_string(path).ok()?;
    let mut pairs = Vec::new();
    for line in text.lines() {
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
