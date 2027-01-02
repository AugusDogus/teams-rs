use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use base64::Engine as _;
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::auth::{Session, SessionLocation};
use crate::consts;
use crate::expiry::Expiry;

use super::accounts::domain_org_name;
use super::cookies::{self, Renewal};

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
    expires: Expiry,
}

impl CachedToken {
    /// The token, unless it is within a minute of expiring.
    fn live(&self) -> Option<String> {
        self.expires.outlasts(Duration::from_secs(60)).then(|| self.access_token.clone())
    }
}

struct Inner {
    session: Session,
    cache: HashMap<String, CachedToken>,
    /// By resource: held while its token is minted, so callers wanting the
    /// same one share a single exchange.
    minting: HashMap<String, Arc<Mutex<()>>>,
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
///
/// Resources are minted side by side, as the web client mints them: a start
/// needs about seven, and a token already held is never kept waiting by
/// another's exchange. Redeeming a refresh token doesn't revoke it, so
/// exchanges under way together may all use the same one.
pub struct TokenManager {
    http: reqwest::Client,
    /// Never held across a request.
    inner: Mutex<Inner>,
    /// Held while the session is renewed from the login cookies, so
    /// exchanges refused together renew it once.
    renewing: Mutex<()>,
    /// The sign-in service's origin (a loopback one in tests).
    authority: String,
    rotation: Rotation,
    /// Per-account credential location, when not using the primary root paths.
    location: Option<SessionLocation>,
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
        Self::with_rotation(session, Rotation::Persisted, None)
    }

    /// A persisted manager bound to one account's session and cookie paths.
    pub fn for_account(session: Session, location: SessionLocation) -> Self {
        Self::with_rotation(session, Rotation::Persisted, Some(location))
    }

    /// A manager that keeps each rotated refresh token in memory and never
    /// writes `session.json`: for a second copy of the app beside the one
    /// the user runs (an observer), which reads the session that app
    /// signed in with and must not write its own over it. The session it
    /// started from stays valid for the app that saved it.
    pub fn ephemeral(session: Session) -> Self {
        Self::with_rotation(session, Rotation::InMemory, None)
    }

    /// An ephemeral manager bound to one account's cookie jar for read-only
    /// silent re-auth without writing back to disk.
    pub fn ephemeral_for_account(session: Session, location: SessionLocation) -> Self {
        Self::with_rotation(session, Rotation::InMemory, Some(location))
    }

    /// A manager that hands out `token` for every resource and never asks
    /// the token endpoint, so nothing is minted or rotated: for a client
    /// whose requests all go to a stub on this machine (tests).
    pub fn fixed(session: Session, token: impl Into<String>) -> Self {
        Self { fixed: Some(token.into()), ..Self::with_rotation(session, Rotation::InMemory, None) }
    }

    fn with_rotation(session: Session, rotation: Rotation, location: Option<SessionLocation>) -> Self {
        Self {
            http: reqwest::Client::new(),
            inner: Mutex::new(Inner {
                session,
                cache: HashMap::new(),
                minting: HashMap::new(),
            }),
            renewing: Mutex::new(()),
            authority: "https://login.microsoftonline.com".to_owned(),
            rotation,
            location,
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
        let minting = {
            let mut inner = self.inner.lock().await;
            if let Some(token) = inner.cache.get(resource).and_then(CachedToken::live) {
                return Ok(token);
            }
            inner.minting.entry(resource.to_string()).or_default().clone()
        };
        let _minting = minting.lock().await;
        let mut session = {
            let inner = self.inner.lock().await;
            // Minted by the caller this one waited for.
            if let Some(token) = inner.cache.get(resource).and_then(CachedToken::live) {
                return Ok(token);
            }
            inner.session.clone()
        };
        let scope = format!("{resource} openid profile offline_access");
        // Held until a renewed session is stored below, so an exchange refused
        // with the old one finds it there.
        let mut _renewing = None;
        let body = loop {
            let body = self.redeem(&session, &scope).await?;
            if body.error.as_deref() != Some("invalid_grant") {
                break body;
            }
            // The SPA refresh token has a fixed 24h lifetime. When it expires, do
            // the silent `authorize?prompt=none` renewal the web client does, using
            // the long-lived login cookies captured at sign-in — no interactive
            // login. Falls through to the original error if silent auth can't run
            // (no cookies yet, or the session cookie itself lapsed).
            let renewing = self.renewing.lock().await;
            let current = self.inner.lock().await.session.clone();
            if current.refresh_token != session.refresh_token {
                // Renewed meanwhile: with that one, side by side again.
                session = current;
                continue;
            }
            match self.silent_reauth(&session, &scope).await {
                Ok(fresh) => {
                    _renewing = Some(renewing);
                    break fresh;
                }
                Err(e) => {
                    log::warn!("silent re-auth unavailable, need interactive login: {e:#}");
                    break body;
                }
            }
        };

        if let Some(err) = body.error {
            let desc = body.error_description.unwrap_or_default();
            bail!("token refresh for {resource} failed: {err}: {desc}");
        }

        let access_token = body
            .access_token
            .context("token response missing access_token")?;
        let expires_in = body.expires_in.unwrap_or(3600);

        // Persist the rotated refresh token so the next launch can resume
        // (an ephemeral manager keeps it in memory). Of exchanges under way
        // together the first to land rotates it: a late one never puts an
        // older session back over a renewed one.
        let mut inner = self.inner.lock().await;
        if let Some(new_rt) = body.refresh_token.filter(|_| _renewing.is_some() || inner.session.refresh_token == session.refresh_token) {
            inner.session.refresh_token = new_rt;
            match self.rotation {
                Rotation::Persisted => {
                    let saved = match &self.location {
                        Some(loc) => inner.session.save_to(&loc.session),
                        None => inner.session.save(),
                    };
                    if let Err(e) = saved {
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
                expires: Expiry::after(Duration::from_secs(expires_in)),
            },
        );

        Ok(access_token)
    }

    /// One exchange of `session`'s refresh token for a token of `scope`; the
    /// service's refusal is in the answer.
    async fn redeem(&self, session: &Session, scope: &str) -> Result<TokenResponse> {
        self.http
            .post(format!("{}/{}/oauth2/v2.0/token", self.authority, session.tenant_id))
            .header("Origin", consts::ORIGIN)
            .form(&[
                ("grant_type", "refresh_token"),
                ("client_id", consts::CLIENT_ID),
                ("scope", scope),
                ("client_info", "1"),
                ("refresh_token", &session.refresh_token),
            ])
            .send()
            .await
            .context("token endpoint request failed")?
            .json()
            .await
            .context("parsing token response")
    }

    /// Silent SSO renewal: mint a fresh token set from the persisted login
    /// cookies (mirrors the web SPA's hidden-iframe refresh).
    async fn silent_reauth(&self, session: &Session, scope: &str) -> Result<TokenResponse> {
        let cookie_path = self
            .location
            .as_ref()
            .map(|l| l.cookies.clone())
            .or_else(Session::cookie_path)
            .context("no persisted login cookie path")?;
        let (redeemed, renewal) = cookie_authorize(&self.http, &session.tenant_id, scope, cookie_path, None).await?;
        check_renewal_identity(session, redeemed.id_token.as_deref())?;
        if self.persists_rotation() {
            renewal.persist();
        }
        log::info!("silent re-auth succeeded (no interactive login needed)");
        Ok(redeemed)
    }
}

/// A browser can have several signed-in accounts. Never change the
/// identity of a running client, even when silent sign-in succeeds.
fn check_renewal_identity(session: &Session, id_token: Option<&str>) -> Result<()> {
    let claims = id_token.and_then(decode_id_token_claims)
        .context("silent sign-in did not identify the account. Sign in again")?;
    let matches = |key: &str, expected: &str| {
        claims.get(key).and_then(|v| v.as_str())
            .is_some_and(|id| !id.is_empty() && id.eq_ignore_ascii_case(expected))
    };
    if !matches("oid", &session.user_id) || !matches("tid", &session.tenant_id) {
        bail!("silent sign-in did not match the current account and organization. Sign in again");
    }
    Ok(())
}

/// Bootstrap a full [`Session`] from the login cookies alone — no scraped
/// refresh token needed. Runs the silent authorize/redeem, then reads the
/// user's object id, tenant, and name out of the returned `id_token`. This is
/// what login uses: capture cookies, mint a session, then close the login window.
pub async fn bootstrap_session() -> Result<Session> {
    let path = Session::cookie_path().context("no persisted login cookie path")?;
    bootstrap_session_at(&path).await
}

/// Same as [`bootstrap_session`], reading and updating `cookie_path`.
pub async fn bootstrap_session_at(cookie_path: &Path) -> Result<Session> {
    let (session, renewal) = bootstrap_from_cookies_at(cookie_path.to_path_buf(), None).await?;
    renewal.persist();
    Ok(session)
}

/// Keep an interactive attempt's exact snapshot separate until the
/// browser accepts the result. A cancelled attempt drops the renewal.
pub(super) async fn bootstrap_from_cookies_at(
    cookie_path: PathBuf,
    candidate: Option<String>,
) -> Result<(Session, Renewal)> {
    let http = reqwest::Client::new();
    // `common` matches the web client's authorize; the id_token then carries the
    // real tenant (tid) and object id (oid).
    let scope = format!("{} openid profile offline_access", consts::RES_MT);
    let (resp, renewal) = cookie_authorize(&http, "common", &scope, cookie_path, candidate)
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
    let email = ["preferred_username", "upn", "email"]
        .into_iter()
        .find_map(|k| claims.get(k).and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty()))
        .map(|s| s.to_string());
    let org_name = email.as_deref().and_then(domain_org_name);
    Ok((Session {
        refresh_token,
        tenant_id,
        user_id,
        display_name,
        email,
        org_name,
    }, renewal))
}

/// `GET authorize?prompt=none` with the login cookies → auth code in the
/// redirect fragment → redeem for a token set. The shared core of silent
/// renewal and cookie bootstrap.
async fn cookie_authorize(
    http: &reqwest::Client,
    tenant: &str,
    scope: &str,
    path: PathBuf,
    candidate: Option<String>,
) -> Result<(TokenResponse, Renewal)> {
    let authorize = reqwest::Url::parse(&format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"))?;
    let cookies = cookies::request_header(&path, &authorize, candidate.as_deref())?;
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
        .get(authorize.clone())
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
    let params: HashMap<_, _> = url::form_urlencoded::parse(fragment.as_bytes()).into_owned().collect();
    if let Some(err) = params.get("error") {
        bail!("silent authorize returned {err} (interactive login required)");
    }
    let code = params
        .get("code")
        .context("silent authorize returned neither code nor error")?;
    let renewal = Renewal::new(path, authorize, resp.headers(), candidate);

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
    Ok((redeemed, renewal))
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

/// A URL-safe, high-entropy PKCE verifier / state / nonce.
fn random_verifier() -> String {
    use rand::Rng as _;
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    let mut rng = rand::thread_rng();
    (0..64).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session { refresh_token: "rt".into(), tenant_id: "t".into(), user_id: "u".into(), display_name: None, email: None, org_name: None }
    }

    #[test]
    fn only_an_ephemeral_manager_keeps_rotated_tokens_to_itself() {
        assert!(TokenManager::new(session()).persists_rotation());
        assert!(!TokenManager::ephemeral(session()).persists_rotation());
    }

    /// The sign-in service on loopback. It answers each exchange with
    /// `answer(scope, refresh token)` once `together` of them have arrived,
    /// so a test that needs them side by side can't pass one at a time.
    async fn sign_in_service(together: usize, answer: fn(&str, &str) -> serde_json::Value) -> (TokenManager, Arc<std::sync::Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("loopback listener");
        let authority = format!("http://{}", listener.local_addr().expect("loopback address"));
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        let gate = Arc::new(tokio::sync::Barrier::new(together));
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (log, gate) = (log.clone(), gate.clone());
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let form: HashMap<String, String> = loop {
                        let mut chunk = [0; 4096];
                        let n = stream.read(&mut chunk).await.expect("read the exchange");
                        assert!(n > 0, "the exchange was cut short");
                        request.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&request).into_owned();
                        let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                        let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length: ")?.parse::<usize>().ok());
                        if Some(body.len()) == length {
                            break url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
                        }
                    };
                    let scope = form["scope"].split(' ').next().expect("a scope").to_owned();
                    log.lock().expect("log").push(scope.clone());
                    gate.wait().await;
                    let body = answer(&scope, &form["refresh_token"]).to_string();
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    stream.write_all((head + &body).as_bytes()).await.expect("answer the exchange");
                });
            }
        });
        (TokenManager { authority, ..TokenManager::ephemeral(session()) }, asked)
    }

    /// A token, and a rotated refresh token, that say what they came from.
    fn granted(scope: &str, refresh: &str) -> serde_json::Value {
        serde_json::json!({ "access_token": format!("{scope} from {refresh}"), "refresh_token": format!("{refresh}+{scope}"), "expires_in": 3600 })
    }

    async fn within<T>(work: impl std::future::Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), work).await.expect("the exchanges wait on each other")
    }

    #[tokio::test]
    async fn resources_are_minted_side_by_side_and_the_session_rotates_once() {
        let (tokens, asked) = sign_in_service(3, granted).await;
        // Each stores what it was given and returns without waiting between.
        let landed = std::sync::Mutex::new(Vec::new());
        let mint = async |scope: &'static str| {
            assert_eq!(tokens.token(scope).await.expect("minted"), format!("{scope} from rt"));
            landed.lock().expect("log").push(scope);
        };
        within(async { tokio::join!(mint("a"), mint("b"), mint("c")) })
        .await;
        assert_eq!(asked.lock().expect("log").len(), 3);
        let rotated = tokens.inner.lock().await.session.refresh_token.clone();
        assert_eq!(rotated, format!("rt+{}", landed.lock().expect("log")[0]), "the first to land, not the last");
        // Held now, each is given at once.
        assert_eq!(within(tokens.token("a")).await.expect("held"), "a from rt");
        assert_eq!(asked.lock().expect("log").len(), 3);
    }

    #[tokio::test]
    async fn callers_of_one_resource_share_an_exchange() {
        let (tokens, asked) = sign_in_service(1, granted).await;
        let all = within(futures::future::join_all((0..8).map(|_| tokens.token("a")))).await;
        assert!(all.into_iter().all(|t| t.expect("minted") == "a from rt"));
        assert_eq!(*asked.lock().expect("log"), ["a"]);
    }

    #[tokio::test]
    async fn a_held_token_never_waits_for_another_resources_exchange() {
        let (tokens, _) = sign_in_service(2, granted).await;
        let held = CachedToken { access_token: "held".into(), expires: Expiry::after(Duration::from_secs(3600)) };
        tokens.inner.lock().await.cache.insert("a".into(), held);
        // The service holds this exchange for a second that never comes.
        let stuck = tokens.token("b");
        tokio::pin!(stuck);
        assert!(tokio::time::timeout(Duration::from_millis(100), &mut stuck).await.is_err());
        assert_eq!(within(tokens.token("a")).await.expect("held"), "held");
    }

    #[tokio::test]
    async fn a_token_that_ran_out_while_the_machine_slept_is_minted_again() {
        let (tokens, asked) = sign_in_service(1, granted).await;
        within(tokens.token("a")).await.expect("minted");
        {
            let mut inner = tokens.inner.lock().await;
            let held = inner.cache.get_mut("a").expect("held");
            held.expires = held.expires.slept(Duration::from_secs(8 * 3600));
        }
        within(tokens.token("a")).await.expect("minted again");
        assert_eq!(*asked.lock().expect("log"), ["a", "a"]);
    }

    #[tokio::test]
    async fn exchanges_refused_together_all_use_the_session_renewed_meanwhile() {
        // Two at a time: both refused, then both minted side by side again.
        let (tokens, asked) = sign_in_service(2, |scope, refresh| match refresh {
            "rt" => serde_json::json!({ "error": "invalid_grant" }),
            _ => granted(scope, refresh),
        })
        .await;
        // A renewal under way, which has the exchanges wait for it.
        let renewing = tokens.renewing.lock().await;
        let both = async { tokio::join!(tokens.token("a"), tokens.token("b")) };
        let renewed = async {
            while asked.lock().expect("log").len() < 2 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            tokens.inner.lock().await.session.refresh_token = "renewed".into();
            drop(renewing);
        };
        let ((a, b), ()) = within(async { tokio::join!(both, renewed) }).await;
        assert!(a.expect("minted").starts_with("a from renewed"));
        assert!(b.expect("minted").starts_with("b from renewed"));
    }

    #[test]
    fn silent_renewal_requires_the_same_account_and_tenant() {
        let check = |claims: &str| {
            let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims);
            check_renewal_identity(&session(), Some(&format!("fixture.{payload}.")))
        };
        assert!(check(r#"{"oid":"U","tid":"T"}"#).is_ok());
        assert!(check(r#"{"oid":"other","tid":"t"}"#).is_err());
        assert!(check(r#"{"oid":"u","tid":"other"}"#).is_err());
        assert!(check(r#"{"oid":"u"}"#).is_err());
        assert!(check(r#"{"tid":"t"}"#).is_err());
        assert!(check_renewal_identity(&session(), None).is_err());
        assert!(check_renewal_identity(&session(), Some("invalid")).is_err());
    }
}
