//! The MCP server's own sign-in: an OAuth 2.1 authorization server, as
//! the MCP spec has clients expect of an HTTP server, with the approval
//! step a card in the app rather than a web page. A client registers
//! itself (dynamic registration), sends the user to `/authorize`, the app
//! shows "Allow <client> to read…" and the held request answers with a
//! code once the user decides, the client redeems it (PKCE) for a token
//! that never expires, and the token's hash is kept here with the
//! client's name so Settings can list and revoke it. Restarting the app
//! changes nothing the client holds.

use std::{
    collections::HashMap,
    convert::Infallible,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use base64::Engine as _;
use http_body_util::{combinators::BoxBody, BodyExt, Full};
use hyper::{body::Bytes, Request, Response, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};

/// An agent the user let in: its token's hash, never the token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkedAgent {
    pub client_id: String,
    pub client_name: String,
    pub token_hash: String,
    /// RFC 3339.
    pub linked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RegisteredClient {
    client_id: String,
    client_name: String,
    redirect_uris: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Persisted {
    #[serde(default)]
    clients: Vec<RegisteredClient>,
    #[serde(default)]
    agents: Vec<LinkedAgent>,
}

struct PendingCode {
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    issued: Instant,
}

/// The clients registered and the agents let in, on disk at
/// `mcp-auth.json` in the app's data directory (`TEAMS_MCP_STORE` moves
/// it, for a test copy), plus the codes in flight.
pub struct AuthStore {
    persisted: Persisted,
    path: PathBuf,
    codes: HashMap<String, PendingCode>,
}

/// A client asking to be let in, for the app to put to the user.
pub struct ApprovalRequest {
    pub client_name: String,
    pub reply: oneshot::Sender<bool>,
}

const CODE_TTL: Duration = Duration::from_secs(10 * 60);
const APPROVAL_WAIT: Duration = Duration::from_secs(5 * 60);

fn hash(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

fn fresh_secret() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// A redirect a CLI's callback would use: loopback over plain HTTP.
fn loopback_redirect(uri: &str) -> bool {
    url::Url::parse(uri).ok().is_some_and(|u| u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1") | Some("localhost") | Some("[::1]")))
}

/// Where the store is: `TEAMS_MCP_STORE`, else `mcp-auth.json` in the
/// app's data directory.
pub fn store_path() -> PathBuf {
    std::env::var_os("TEAMS_MCP_STORE").map(PathBuf::from).unwrap_or_else(|| crate::store::data_dir().join("mcp-auth.json"))
}

impl AuthStore {
    pub fn load() -> Self {
        Self::load_from(store_path())
    }

    /// The store at `path`.
    pub fn load_from(path: PathBuf) -> Self {
        let persisted = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Self { persisted, path, codes: HashMap::new() }
    }

    fn save(&self) {
        let write = || -> Result<()> {
            std::fs::write(&self.path, serde_json::to_string_pretty(&self.persisted)?)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(())
        };
        if let Err(e) = write() {
            log::warn!("mcp: the linked agents were not saved to {}: {e:#}", self.path.display());
        }
    }

    pub fn agents(&self) -> Vec<LinkedAgent> {
        self.persisted.agents.clone()
    }

    /// Forget an agent: its token stops working at once.
    pub fn revoke(&mut self, token_hash: &str) {
        self.persisted.agents.retain(|a| a.token_hash != token_hash);
        self.save();
    }

    pub fn token_ok(&self, token: &str) -> bool {
        let h = hash(token);
        self.persisted.agents.iter().any(|a| a.token_hash == h)
    }

    fn register(&mut self, client_name: String, redirect_uris: Vec<String>) -> RegisteredClient {
        let client = RegisteredClient { client_id: uuid::Uuid::new_v4().to_string(), client_name, redirect_uris };
        self.persisted.clients.push(client.clone());
        self.save();
        client
    }

    fn client(&self, client_id: &str) -> Option<&RegisteredClient> {
        self.persisted.clients.iter().find(|c| c.client_id == client_id)
    }

    fn issue_code(&mut self, client_id: &str, redirect_uri: &str, code_challenge: &str) -> String {
        let now = Instant::now();
        self.codes.retain(|_, c| now.duration_since(c.issued) < CODE_TTL);
        let code = fresh_secret();
        self.codes.insert(code.clone(), PendingCode { client_id: client_id.into(), redirect_uri: redirect_uri.into(), code_challenge: code_challenge.into(), issued: now });
        code
    }

    /// A code and its PKCE verifier for a token: the agent is kept.
    fn redeem(&mut self, code: &str, verifier: &str, client_id: &str, redirect_uri: &str) -> Result<String, &'static str> {
        let pending = self.codes.remove(code).ok_or("unknown or used code")?;
        if pending.issued.elapsed() > CODE_TTL {
            return Err("the code has expired");
        }
        if pending.client_id != client_id || pending.redirect_uri != redirect_uri {
            return Err("the code was issued to another client");
        }
        let expected = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        if expected != pending.code_challenge {
            return Err("the code verifier does not match");
        }
        let client_name = self.client(client_id).map(|c| c.client_name.clone()).unwrap_or_else(|| "an agent".into());
        let token = fresh_secret();
        self.persisted.agents.push(LinkedAgent { client_id: client_id.into(), client_name, token_hash: hash(&token), linked_at: chrono::Utc::now().to_rfc3339() });
        self.save();
        Ok(token)
    }
}

type Body = BoxBody<Bytes, Infallible>;

fn respond(status: StatusCode, content_type: &'static str, body: String) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(hyper::header::CONTENT_TYPE, content_type)
        .header(hyper::header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::from(body)).boxed())
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new()).boxed()))
}

fn json(status: StatusCode, value: serde_json::Value) -> Response<Body> {
    respond(status, "application/json", value.to_string())
}

fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response<Body> {
    json(status, serde_json::json!({"error": error, "error_description": description}))
}

fn redirect(to: String) -> Response<Body> {
    Response::builder()
        .status(StatusCode::FOUND)
        .header(hyper::header::LOCATION, to)
        .body(Full::new(Bytes::new()).boxed())
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new()).boxed()))
}

/// The 401 that tells a client where to sign in.
pub fn unauthorized(base: &str) -> Response<Body> {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(hyper::header::WWW_AUTHENTICATE, format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource\""))
        .body(Full::new(Bytes::from_static(b"sign in: this server uses OAuth; its metadata is at /.well-known/oauth-protected-resource")).boxed())
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new()).boxed()))
}

fn query(req: &Request<hyper::body::Incoming>) -> HashMap<String, String> {
    req.uri().query().map(|q| url::form_urlencoded::parse(q.as_bytes()).into_owned().collect()).unwrap_or_default()
}

#[derive(Deserialize)]
struct Registration {
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

/// The sign-in routes. `None` when the path is not one of them.
pub async fn handle(req: Request<hyper::body::Incoming>, base: &str, store: &Arc<Mutex<AuthStore>>, approvals: &mpsc::UnboundedSender<ApprovalRequest>) -> Option<Response<Body>> {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    Some(match (method.as_str(), path.as_str()) {
        ("GET", p) if p.starts_with("/.well-known/oauth-protected-resource") => json(
            StatusCode::OK,
            serde_json::json!({"resource": format!("{base}/mcp"), "authorization_servers": [base], "bearer_methods_supported": ["header"], "scopes_supported": ["read"]}),
        ),
        ("GET", p) if p.starts_with("/.well-known/oauth-authorization-server") => json(
            StatusCode::OK,
            serde_json::json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/authorize"),
                "token_endpoint": format!("{base}/token"),
                "registration_endpoint": format!("{base}/register"),
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none"],
                "scopes_supported": ["read"],
            }),
        ),
        ("POST", "/register") => {
            let bytes = match req.into_body().collect().await {
                Ok(b) => b.to_bytes(),
                Err(_) => return Some(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", "the registration body could not be read")),
            };
            let reg: Registration = match serde_json::from_slice(&bytes) {
                Ok(r) => r,
                Err(e) => return Some(oauth_error(StatusCode::BAD_REQUEST, "invalid_client_metadata", &format!("the registration is not JSON the server reads: {e}"))),
            };
            if reg.redirect_uris.is_empty() || !reg.redirect_uris.iter().all(|u| loopback_redirect(u)) {
                return Some(oauth_error(StatusCode::BAD_REQUEST, "invalid_redirect_uri", "every redirect_uri must be http on 127.0.0.1, localhost or [::1]"));
            }
            let name = reg.client_name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "an agent".into());
            let client = store.lock().map(|mut s| s.register(name, reg.redirect_uris)).ok();
            let Some(client) = client else { return Some(oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "the client store is unavailable")) };
            json(
                StatusCode::CREATED,
                serde_json::json!({
                    "client_id": client.client_id,
                    "client_name": client.client_name,
                    "redirect_uris": client.redirect_uris,
                    "token_endpoint_auth_method": "none",
                    "grant_types": ["authorization_code"],
                    "response_types": ["code"],
                }),
            )
        }
        ("GET", "/authorize") => {
            let q = query(&req);
            let get = |k: &str| q.get(k).cloned().unwrap_or_default();
            let (client_id, redirect_uri, state, challenge, method) = (get("client_id"), get("redirect_uri"), get("state"), get("code_challenge"), get("code_challenge_method"));
            let client = store.lock().ok().and_then(|s| s.client(&client_id).cloned());
            let Some(client) = client else { return Some(oauth_error(StatusCode::BAD_REQUEST, "invalid_client", "unknown client_id: register first")) };
            if !client.redirect_uris.iter().any(|u| *u == redirect_uri) {
                return Some(oauth_error(StatusCode::BAD_REQUEST, "invalid_request", "redirect_uri is not one the client registered"));
            }
            let back = |params: &[(&str, &str)]| {
                let mut u = url::Url::parse(&redirect_uri).ok();
                if let Some(u) = u.as_mut() {
                    let mut qp = u.query_pairs_mut();
                    for (k, v) in params {
                        qp.append_pair(k, v);
                    }
                    if !state.is_empty() {
                        qp.append_pair("state", &state);
                    }
                }
                redirect(u.map(|u| u.to_string()).unwrap_or_default())
            };
            if get("response_type") != "code" {
                return Some(back(&[("error", "unsupported_response_type")]));
            }
            if challenge.is_empty() || method != "S256" {
                return Some(back(&[("error", "invalid_request"), ("error_description", "PKCE with S256 is required")]));
            }
            // The user decides in the app; the browser waits on this request.
            let (reply, decided) = oneshot::channel();
            if approvals.send(ApprovalRequest { client_name: client.client_name.clone(), reply }).is_err() {
                return Some(back(&[("error", "server_error"), ("error_description", "the app is closing")]));
            }
            let approved = matches!(tokio::time::timeout(APPROVAL_WAIT, decided).await, Ok(Ok(true)));
            if !approved {
                log::info!("mcp: {} was not let in", client.client_name);
                return Some(back(&[("error", "access_denied")]));
            }
            let code = store.lock().map(|mut s| s.issue_code(&client_id, &redirect_uri, &challenge)).ok();
            let Some(code) = code else { return Some(back(&[("error", "server_error")])) };
            log::info!("mcp: {} let in", client.client_name);
            back(&[("code", &code)])
        }
        ("POST", "/token") => {
            let bytes = match req.into_body().collect().await {
                Ok(b) => b.to_bytes(),
                Err(_) => return Some(oauth_error(StatusCode::BAD_REQUEST, "invalid_request", "the token request could not be read")),
            };
            let form: HashMap<String, String> = url::form_urlencoded::parse(&bytes).into_owned().collect();
            let get = |k: &str| form.get(k).cloned().unwrap_or_default();
            if get("grant_type") != "authorization_code" {
                return Some(oauth_error(StatusCode::BAD_REQUEST, "unsupported_grant_type", "only authorization_code is issued; the token never expires, so there is nothing to refresh"));
            }
            let redeemed = store.lock().map(|mut s| s.redeem(&get("code"), &get("code_verifier"), &get("client_id"), &get("redirect_uri")));
            match redeemed {
                Ok(Ok(token)) => json(StatusCode::OK, serde_json::json!({"access_token": token, "token_type": "Bearer", "scope": "read"})),
                Ok(Err(why)) => oauth_error(StatusCode::BAD_REQUEST, "invalid_grant", why),
                Err(_) => oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "the client store is unavailable"),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> AuthStore {
        AuthStore { persisted: Persisted::default(), path: std::env::temp_dir().join(format!("mcp-auth-test-{}.json", uuid::Uuid::new_v4())), codes: HashMap::new() }
    }

    #[test]
    fn a_code_redeems_once_with_its_verifier() {
        let mut s = store();
        let client = s.register("Codex".into(), vec!["http://127.0.0.1:1455/cb".into()]);
        let verifier = "a-verifier-that-is-long-enough-to-pass";
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let code = s.issue_code(&client.client_id, "http://127.0.0.1:1455/cb", &challenge);
        assert!(s.redeem(&code, "wrong", &client.client_id, "http://127.0.0.1:1455/cb").is_err());
        let code = s.issue_code(&client.client_id, "http://127.0.0.1:1455/cb", &challenge);
        let token = s.redeem(&code, verifier, &client.client_id, "http://127.0.0.1:1455/cb").expect("a token");
        assert!(s.token_ok(&token));
        assert!(s.redeem(&code, verifier, &client.client_id, "http://127.0.0.1:1455/cb").is_err(), "a code is single use");
        assert_eq!(s.agents()[0].client_name, "Codex");
        let hash = s.agents()[0].token_hash.clone();
        s.revoke(&hash);
        assert!(!s.token_ok(&token));
        let _ = std::fs::remove_file(&s.path);
    }

    #[test]
    fn only_loopback_redirects_register() {
        assert!(loopback_redirect("http://127.0.0.1:3000/callback"));
        assert!(loopback_redirect("http://localhost:3000/callback"));
        assert!(!loopback_redirect("https://evil.example/cb"));
        assert!(!loopback_redirect("http://10.0.0.5/cb"));
    }
}
