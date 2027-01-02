//! Trouter real-time push client.
//!
//! Teams delivers new-message notifications over a long-lived WebSocket to
//! `go.trouter.teams.microsoft.com` using legacy socket.io 0.9 text framing.
//! The flow is: connect → authenticate with the ic3 bearer → receive a
//! `trouter.connected` event carrying a callback URL (`surl`) → register that
//! URL with the registrar so the messaging service posts notifications to it →
//! consume `3:::` message frames.
//!
//! This runs as an enhancement on top of polling: if anything fails we log and
//! reconnect, and the poller still keeps the UI fresh.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

use crate::auth::TokenManager;
use crate::consts;
use crate::util::urlencode;

pub use super::events::*;

const CLIENT_VERSION: &str = "1415/26080200616";

/// What a connection may say of the user's activity (`user.activity`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityReporting {
    /// As the app last commanded, `initial_active` until its first
    /// command: the app the user works in.
    Commanded { initial_active: bool },
    /// Inactive on every connect, whatever is commanded: a second copy
    /// beside the app the user works in (an observer), which must never
    /// tell the service the user is here and so hold the phone's
    /// notifications back.
    NeverActive,
}

impl ActivityReporting {
    /// What a connection reports before any command.
    fn initial(self) -> bool {
        match self {
            ActivityReporting::Commanded { initial_active } => initial_active,
            ActivityReporting::NeverActive => false,
        }
    }

    /// What a connection reports when commanded `active`.
    fn reported(self, active: bool) -> bool {
        match self {
            ActivityReporting::Commanded { .. } => active,
            ActivityReporting::NeverActive => false,
        }
    }
}

/// Connect and stay connected, as the web client's Trouter stack does
/// (its rules read from the `cmd-trouter` bundle, captured 2026-09-17):
/// a ping every 40 s answered within 5 s or the socket is taken for dead;
/// a socket lost once registered is reconnected at once, a connect that
/// did not get that far after an exponential backoff (1 s doubling to
/// 30 s); the reconnect goes to the host the service assigned, resuming
/// the session with the parameters it gave (fresh allocation through
/// `go.trouter` when those are within an hour of expiring, or after a
/// "dup" close before registering or two in a row soon after); the
/// registration is made after every connect and
/// renewed 30 s before its TTL ends. Emits a [`TrouterEvent`] for every
/// new message. `epid` is a stable client endpoint GUID. Each connection
/// reports the user's activity as `reporting` allows: as last commanded,
/// from its initial state, or never active.
pub async fn run_trouter(
    tokens: Arc<TokenManager>,
    epid: String,
    tx: futures::channel::mpsc::UnboundedSender<TrouterEvent>,
    commands: tokio::sync::mpsc::UnboundedReceiver<Command>,
    reporting: ActivityReporting,
) {
    stay_connected(tokens, epid, tx, commands, reporting, None).await
}

/// [`run_trouter`], from the session `resume` if there is one.
async fn stay_connected(
    tokens: Arc<TokenManager>,
    epid: String,
    tx: futures::channel::mpsc::UnboundedSender<TrouterEvent>,
    mut commands: tokio::sync::mpsc::UnboundedReceiver<Command>,
    reporting: ActivityReporting,
    mut resume: Option<Resume>,
) {
    let mut active = reporting.initial();
    // The correlation id and connection number are the page's, kept over
    // reconnects.
    let cor_id = uuid::Uuid::new_v4().to_string();
    let con_num = format!("{}_0", now_ms());
    let mut backoff = Backoff::default();
    let mut dup_before = false;
    loop {
        if resume.as_ref().is_some_and(|r| r.expires_within(std::time::Duration::from_secs(3600))) {
            log::info!("trouter: dropping expired cached connection parameters");
            resume = None;
        }
        let mut registered = None;
        let outcome = connect_once(&tokens, &epid, &cor_id, &con_num, &tx, &mut commands, reporting, &mut active, &mut resume, &mut registered).await;
        let lasted = registered.map(|at: std::time::Instant| at.elapsed());
        match outcome {
            Ok(Closed::ByServer { reason }) if reason == "dup" => {
                if hopeless_duplicate(dup_before, lasted) {
                    log::warn!("trouter: closed as a duplicate {}; making a new allocation", if dup_before { "again" } else { "before registering" });
                    resume = None;
                }
                dup_before = true;
            }
            Ok(_) => {}
            Err(e) => log::warn!("trouter: {e:#}"),
        }
        dup_before &= lasted.is_none_or(|lasted| lasted < STEADY);
        if let Some(wait) = backoff.after(lasted) {
            tokio::time::sleep(wait).await;
        }
    }
}

/// Whether a session closed as a duplicate, after being registered for
/// `lasted`, is to be given up: before it registered, or soon after when the
/// last one ended so too (`dup_before`). Not told by the time between the
/// two, which grows with the backoff.
fn hopeless_duplicate(dup_before: bool, lasted: Option<std::time::Duration>) -> bool {
    lasted.is_none_or(|lasted| dup_before && lasted < STEADY)
}

/// The web client's reconnect backoff: doubling from a second, capped at
/// 30 s, with a fifth of jitter.
#[derive(Default)]
struct Backoff {
    count: u32,
}

impl Backoff {
    fn next(&mut self) -> std::time::Duration {
        let base = 1000.0 * 2f64.powi(self.count.min(10) as i32);
        let jitter = 1.0 + 0.4 * (rand_unit() - 0.5);
        self.count += 1;
        std::time::Duration::from_millis((base * jitter).round().min(30_000.0) as u64)
    }
    /// How long to wait after a connection ended that had been `registered`
    /// for so long: not at all after a steady one (straight back, resuming
    /// the session).
    fn after(&mut self, registered: Option<std::time::Duration>) -> Option<std::time::Duration> {
        if registered.is_some_and(|lasted| lasted >= STEADY) {
            self.count = 0;
            return None;
        }
        Some(self.next())
    }
}

fn rand_unit() -> f64 {
    let b = uuid::Uuid::new_v4().as_bytes()[0];
    f64::from(b) / 255.0
}

/// What the service gave on connecting, for resuming the session on the
/// next socket: the host to go back to, the connected-client id, and the
/// connect parameters (a signed ticket with its expiry), plus the
/// callback URL registered.
#[derive(Debug, Clone)]
struct Resume {
    reconnect_url: String,
    ccid: String,
    connectparams: serde_json::Value,
    surl: String,
}

impl Resume {
    fn from_connected(info: &serde_json::Value) -> Option<Resume> {
        Some(Resume {
            reconnect_url: info.get("reconnectUrl")?.as_str()?.to_string(),
            ccid: info.get("ccid")?.as_str()?.to_string(),
            connectparams: info.get("connectparams")?.clone(),
            surl: info.get("surl")?.as_str()?.to_string(),
        })
    }

    /// Whether the session ticket (`se`, epoch ms) ends within `within`.
    fn expires_within(&self, within: std::time::Duration) -> bool {
        let se = match self.connectparams.get("se") {
            Some(serde_json::Value::String(s)) => s.parse::<u128>().ok(),
            Some(serde_json::Value::Number(n)) => n.as_u64().map(u128::from),
            _ => None,
        };
        se.is_some_and(|se| se <= now_ms() + within.as_millis())
    }
}

/// How a connection ended without an error.
enum Closed {
    /// The service closed it, with its reason (`dup` for a duplicate).
    ByServer { reason: String },
    /// A ping went unanswered, or the stream ended.
    Dead,
}

/// The `user.activity` event's text: the state and a correlation vector
/// (sixteen random bytes in base64, as the web client's).
fn activity_event(id: u64, active: bool) -> String {
    use base64::Engine as _;
    let cv = base64::engine::general_purpose::STANDARD_NO_PAD.encode(uuid::Uuid::new_v4().into_bytes());
    let state = if active { "active" } else { "inactive" };
    format!("5:{id}+::{{\"name\":\"user.activity\",\"args\":[{{\"state\":\"{state}\",\"cv\":\"{cv}.0\"}}]}}")
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// The web client's `pingTimeoutMs` and `pongTimeoutMs`.
const PING_EVERY: std::time::Duration = std::time::Duration::from_secs(40);
const PONG_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);
/// How long a registration must have held for its connection to have been a
/// good one, made again at once.
const STEADY: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a handshake, and then a registration, may take: no ping is
/// answered or missed meanwhile.
const CONNECT_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);
/// The registration's TTL, and how long before its end it is renewed.
const REGISTRATION_TTL_SECS: u64 = 3600;
const RENEW_BEFORE_END: std::time::Duration = std::time::Duration::from_secs(30);

#[allow(clippy::too_many_arguments)]
async fn connect_once(
    tokens: &Arc<TokenManager>,
    epid: &str,
    cor_id: &str,
    con_num: &str,
    tx: &futures::channel::mpsc::UnboundedSender<TrouterEvent>,
    commands: &mut tokio::sync::mpsc::UnboundedReceiver<Command>,
    reporting: ActivityReporting,
    active: &mut bool,
    resume: &mut Option<Resume>,
    registered: &mut Option<std::time::Instant>,
) -> Result<Closed> {
    let tc = json!({"cv":"2026.29.01.1","ua":"TeamsCDL","hr":"","v":CLIENT_VERSION}).to_string();
    let (base, ccid) = match resume.as_ref() {
        Some(r) => (r.reconnect_url.clone(), r.ccid.clone()),
        None => ("wss://go.trouter.teams.microsoft.com/v4/c".to_string(), String::new()),
    };
    let url = format!(
        "{base}?tc={}&timeout={}&epid={epid}&ccid={ccid}&dom=teams.cloud.microsoft&cor_id={cor_id}&con_num={con_num}",
        urlencode(&tc),
        PING_EVERY.as_secs()
    );

    let mut request = url.into_client_request().context("building trouter ws request")?;
    request.headers_mut().insert(
        "Origin",
        HeaderValue::from_static("https://teams.cloud.microsoft"),
    );

    let (mut ws, _resp) = tokio::time::timeout(CONNECT_WITHIN, tokio_tungstenite::connect_async(request))
        .await
        .with_context(|| format!("trouter websocket handshake unanswered for {} s", CONNECT_WITHIN.as_secs()))?
        .context("trouter websocket connect failed")?;
    log::info!("trouter: websocket connected{}", if resume.is_some() { " (resuming the session)" } else { "" });

    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut ping_id: u64 = 100;
    let mut pong_due: Option<tokio::time::Instant> = None;
    let mut awaiting_pong: Option<u64> = None;
    // Renewal after a registration; armed once one is made.
    let renew = tokio::time::sleep(std::time::Duration::from_secs(u64::MAX / 4));
    tokio::pin!(renew);
    loop {
        let pong_deadline = pong_due.map(tokio::time::sleep_until).unwrap_or_else(|| tokio::time::sleep_until(tokio::time::Instant::now() + std::time::Duration::from_secs(u64::MAX / 4)));
        let msg = tokio::select! {
            m = ws.next() => match m {
                Some(m) => m.context("trouter websocket read")?,
                None => return Ok(Closed::Dead),
            },
            _ = ping.tick() => {
                ping_id += 1;
                ws.send(Message::Text(format!("5:{ping_id}+::{{\"name\":\"ping\"}}"))).await?;
                awaiting_pong = Some(ping_id);
                pong_due = Some(tokio::time::Instant::now() + PONG_WITHIN);
                continue;
            }
            _ = pong_deadline => {
                log::warn!("trouter: ping unanswered for {} s; reconnecting", PONG_WITHIN.as_secs());
                return Ok(Closed::Dead);
            }
            _ = &mut renew => {
                let Some(r) = resume.as_ref() else { continue };
                register(tokens, epid, &r.surl).await.context("renewing the trouter registration")?;
                log::info!("trouter: registration renewed");
                renew.as_mut().reset(tokio::time::Instant::now() + std::time::Duration::from_secs(REGISTRATION_TTL_SECS) - RENEW_BEFORE_END);
                continue;
            }
            cmd = commands.recv() => {
                let Some(Command::Activity { active: commanded }) = cmd else { return Ok(Closed::Dead) };
                let now = reporting.reported(commanded);
                if now != commanded {
                    log::info!("trouter: asked to report the user active; this copy never does");
                }
                *active = now;
                ping_id += 1;
                ws.send(Message::Text(activity_event(ping_id, now))).await?;
                log::info!("trouter: reported the user {}", if now { "active" } else { "inactive" });
                continue;
            }
        };
        let text = match msg {
            Message::Text(t) => t,
            Message::Ping(p) => {
                ws.send(Message::Pong(p)).await.ok();
                continue;
            }
            Message::Close(frame) => {
                let reason = frame.map(|f| f.reason.to_string()).unwrap_or_default();
                log::info!("trouter: server closed connection ({reason})");
                return Ok(Closed::ByServer { reason });
            }
            _ => continue,
        };

        // socket.io 0.9 packet: type:id:endpoint:data
        let mut parts = text.splitn(4, ':');
        let ptype = parts.next().unwrap_or("");
        let id = parts.next().unwrap_or("");
        let _endpoint = parts.next().unwrap_or("");
        let data = parts.next().unwrap_or("");

        match ptype {
            "0" => {
                // A disconnect packet, its reason after the endpoint.
                let reason = data.to_string();
                log::info!("trouter: server disconnected ({reason})");
                return Ok(Closed::ByServer { reason });
            }
            "1" => {
                // Connected: authenticate with the ic3 bearer token, resuming
                // the session with the parameters the service gave last time.
                let token = tokio::time::timeout(CONNECT_WITHIN, tokens.token(consts::RES_CHATSVC))
                    .await
                    .with_context(|| format!("no token for the push channel in {} s", CONNECT_WITHIN.as_secs()))??;
                let mut args = json!({"headers": {
                    "Authorization": format!("Bearer {token}"),
                    "X-Ms-Test-User": "False",
                    "X-MS-Migration": "True",
                }});
                if let Some(r) = resume.as_ref() {
                    args["connectparams"] = r.connectparams.clone();
                }
                let auth = json!({"name": "user.authenticate", "args": [args]});
                ws.send(Message::Text(format!("5:::{auth}"))).await?;
            }
            "2" => {
                // Heartbeat: echo it back.
                ws.send(Message::Text("2::".into())).await?;
            }
            "6" => {
                // An ack (`6:::<event id>+<data>`): the pong for our ping,
                // or an event's acknowledgement.
                let acked = data.split('+').next().and_then(|n| n.parse::<u64>().ok());
                if acked.is_some() && acked == awaiting_pong {
                    awaiting_pong = None;
                    pong_due = None;
                }
            }
            "5" => {
                if !id.is_empty() {
                    ws.send(Message::Text(format!("6:::{id}"))).await.ok();
                }
                let Ok(ev) = serde_json::from_str::<serde_json::Value>(data) else { continue };
                match ev.get("name").and_then(|n| n.as_str()) {
                    Some("trouter.connected") => {
                        let Some(info) = ev.get("args").and_then(|a| a.get(0)) else { continue };
                        let Some(r) = Resume::from_connected(info) else {
                            anyhow::bail!("trouter.connected without the fields to resume by: {}", crate::util::excerpt(data, 300));
                        };
                        register(tokens, epid, &r.surl).await?;
                        *registered = Some(std::time::Instant::now());
                        log::info!("trouter: registered, receiving push notifications");
                        renew.as_mut().reset(tokio::time::Instant::now() + std::time::Duration::from_secs(REGISTRATION_TTL_SECS) - RENEW_BEFORE_END);
                        let surl = r.surl.clone();
                        *resume = Some(r);
                        let _ = tx.unbounded_send(TrouterEvent { conversation_id: String::new(), kind: PushKind::Connected { surl } });
                        ping_id += 1;
                        ws.send(Message::Text(activity_event(ping_id, *active))).await?;
                        log::info!("trouter: reported the user {}", if *active { "active" } else { "inactive" });
                    }
                    Some("trouter.message_loss") => {
                        // Flows dropped while we were away: the app resyncs
                        // (the Connected event's poll), and the service is
                        // told they were processed, as the web client tells it.
                        let dropped = ev.pointer("/args/0/droppedIndicators").cloned().unwrap_or(json!([]));
                        log::info!("trouter: message loss reported for {} flows", dropped.as_array().map_or(0, |a| a.len()));
                        ping_id += 1;
                        let processed = json!({"name": "trouter.processed_message_loss", "args": [{"droppedIndicators": dropped}]});
                        ws.send(Message::Text(format!("5:{ping_id}+::{processed}"))).await?;
                    }
                    Some("trouter.reconnect") => {
                        // The service asks us to move: to itself again, or to
                        // the host it names.
                        let target = ev.pointer("/args/0/target").and_then(|t| t.as_str()).unwrap_or("self");
                        let url = ev.pointer("/args/0/url").and_then(|u| u.as_str());
                        log::info!("trouter: reconnect requested (target {target})");
                        if let (Some(r), Some(url)) = (resume.as_mut(), url.filter(|_| target == "host")) {
                            r.reconnect_url = url.to_string();
                        }
                        return Ok(Closed::ByServer { reason: "reconnect".into() });
                    }
                    _ => {}
                }
            }
            "3" => {
                // A pushed request wants a response, as an HTTP one would;
                // the web client answers every one with a 200, and an
                // endpoint that never answers is one the service can't
                // deliver to.
                if let Some(reply) = push_reply(data) {
                    log::debug!("trouter: answered push {}", &reply[4..reply.find(",").unwrap_or(reply.len())]);
                    ws.send(Message::Text(reply)).await?;
                }
                match parse_push(data) {
                    Some(ev) => {
                        match &ev.kind {
                            PushKind::Message(m) => {
                                // The id is the send time: how long the push took.
                                let lag_ms = m.id.parse::<u128>().ok().map(|sent| now_ms().saturating_sub(sent));
                                log::info!(
                                    "trouter: new message in {} from {} ({}) id={} lag={}",
                                    ev.conversation_id,
                                    m.sender_name,
                                    m.message_type,
                                    m.id,
                                    lag_ms.map(|l| format!("{l}ms")).unwrap_or_else(|| "?".into())
                                )
                            }
                            PushKind::Typing { sender_name, active, .. } => {
                                log::debug!("trouter: {sender_name} typing={active} in {}", ev.conversation_id)
                            }
                            PushKind::Update => log::debug!("trouter: message update in {}", ev.conversation_id),
                            PushKind::Read { last_read_id } => {
                                log::debug!("trouter: {} read up to {last_read_id}", ev.conversation_id)
                            }
                            PushKind::Connected { .. } => {}
                            PushKind::Presence(people) => log::debug!("trouter: presence for {} people", people.len()),
                        }
                        let _ = tx.unbounded_send(ev);
                    }
                    None => log::debug!("trouter: push ignored: {}", crate::util::excerpt(data, 160)),
                }
            }
            _ => {}
        }
    }
}

/// Register the trouter callback URL so the messaging service posts here.
async fn register(tokens: &Arc<TokenManager>, epid: &str, surl: &str) -> Result<()> {
    tokio::time::timeout(CONNECT_WITHIN, post_registration(tokens, epid, surl))
        .await
        .with_context(|| format!("trouter registration unanswered for {} s", CONNECT_WITHIN.as_secs()))?
}

async fn post_registration(tokens: &Arc<TokenManager>, epid: &str, surl: &str) -> Result<()> {
    let token = tokens.token(consts::RES_CHATSVC).await?;
    let body = json!({
        "clientDescription": {
            "appId": "TeamsCDLWebWorker",
            "aesKey": "",
            "languageId": "en-US",
            "platform": "edge",
            "platformUIVersion": CLIENT_VERSION,
            "templateKey": "TeamsCDLWebWorker_2.6",
        },
        "registrationId": epid,
        "nodeId": "",
        "transports": {
            "TROUTER": [{ "context": "", "path": surl, "ttl": REGISTRATION_TTL_SECS }]
        }
    });
    let resp = reqwest::Client::new()
        .post(format!(
            "{}/registrar/prod/V2/registrations",
            consts::API_BASE
        ))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .context("trouter registrar request failed")?;
    if !resp.status().is_success() {
        anyhow::bail!("registrar returned {}", resp.status());
    }
    Ok(())
}

/// The response to a `3:::` pushed request, as the web client sends it:
/// its id, status 200, the request's correlation vector extended by a
/// step, the `trouter-request` header echoed, our delay (none: the
/// request is answered on arrival) and an empty body.
fn push_reply(data: &str) -> Option<String> {
    let request: serde_json::Value = serde_json::from_str(data).ok()?;
    let id = request.get("id")?.as_u64()?;
    let header = |name: &str| request.get("headers").and_then(|h| h.get(name)).and_then(|v| v.as_str());
    let mut headers = serde_json::Map::new();
    if let Some(cv) = header("MS-CV") {
        headers.insert("MS-CV".into(), json!(format!("{cv}.0")));
    }
    if let Some(req) = header("trouter-request") {
        headers.insert("trouter-request".into(), json!(req));
    }
    headers.insert("trouter-client".into(), json!("{\"cd\":0}"));
    Some(format!(
        "3:::{}",
        json!({"id": id, "status": 200, "headers": headers, "body": ""})
    ))
}

/// Parse a `3:::` push envelope into an event, if it is about a message.
/// The envelope is `{url, body: "<json string>"}`, where the inner body has
/// `resourceType` and a `resource` with a `conversationLink`.
fn parse_push(data: &str) -> Option<TrouterEvent> {
    let envelope: serde_json::Value = serde_json::from_str(data).ok()?;
    let body_str = envelope.get("body")?.as_str()?;
    let body: serde_json::Value = serde_json::from_str(body_str).ok()?;
    // A presence push (captured 2026-09-22): `{"presence":[{mri, presence:{availability,…}}]}`
    // to the subscription's delivery path.
    if envelope.get("url").and_then(|u| u.as_str()).is_some_and(|u| u.ends_with("/unifiedPresenceService")) {
        let people: Vec<PushPresence> = body
            .get("presence")
            .and_then(|p| p.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        let mri = e.get("mri")?.as_str()?.to_string();
                        let presence = serde_json::from_value(e.get("presence")?.clone()).ok()?;
                        Some(PushPresence { mri, presence })
                    })
                    .collect()
            })
            .unwrap_or_default();
        return (!people.is_empty()).then(|| TrouterEvent { conversation_id: String::new(), kind: PushKind::Presence(people) });
    }
    let rt = body.get("resourceType").and_then(|r| r.as_str()).unwrap_or("");
    if rt == "ConversationUpdate" {
        return parse_read_push(&body);
    }
    if !matches!(rt, "NewMessage" | "MessageUpdate") {
        return None;
    }
    let resource = body.get("resource")?;
    let text = |k: &str| resource.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    // `from` is a contacts URL ending in the MRI.
    let sender_mri = text("from").rsplit('/').next().unwrap_or("").to_string();
    let message_type = text("messagetype");
    let kind = match (rt, message_type.as_str()) {
        ("NewMessage", "Control/Typing" | "Control/ClearTyping") => PushKind::Typing {
            sender_mri,
            // Typing pushes leave `imdisplayname` empty; the name is in the
            // token-derived field.
            sender_name: Some(text("imdisplayname")).filter(|n| !n.is_empty()).unwrap_or_else(|| text("fromDisplayNameInToken")),
            active: message_type == "Control/Typing",
        },
        ("NewMessage", _) => PushKind::Message(PushMessage {
            id: text("id"),
            sender_name: text("imdisplayname"),
            sender_mri,
            content: text("content"),
            message_type,
            mentions: mentioned_mris(resource.get("properties")),
            reply_to: None,
        }),
        _ => PushKind::Update,
    };
    // Prefer the explicit conversation link, then `to`, then `conversationid`.
    let conv = resource
        .get("conversationLink")
        .and_then(|c| c.as_str())
        .and_then(|link| link.rsplit('/').next())
        .map(|s| s.to_string())
        .or_else(|| {
            resource
                .get("to")
                .and_then(|t| t.as_str())
                .map(|s| s.to_string())
        })
        .or_else(|| {
            resource
                .get("conversationid")
                .and_then(|t| t.as_str())
                .map(|s| s.to_string())
        })?;
    // A channel reply's conversation is `<channel>;messageid=<root>`.
    let (conversation_id, root) = match conv.split_once(";messageid=") {
        Some((channel, root)) => (channel.to_string(), Some(root.to_string())),
        None => (conv.clone(), None),
    };
    let kind = match kind {
        PushKind::Message(msg) => PushKind::Message(PushMessage { reply_to: root, ..msg }),
        other => other,
    };
    Some(TrouterEvent { conversation_id, kind })
}

/// A `ConversationUpdate` is about the conversation itself (its `id`) and
/// carries its properties, naming the changed ones in `propertiesUpdated`;
/// the one that matters here is the read position, `consumptionhorizon` as
/// `"<last read id>;<read time ms>;<last read id>"`. An update about
/// something else (membership, pinning, a mark-unread bookmark) carries the
/// unchanged horizon too and is dropped, as that isn't a read.
fn parse_read_push(body: &serde_json::Value) -> Option<TrouterEvent> {
    let resource = body.get("resource")?;
    let conversation_id = resource.get("id")?.as_str()?.to_string();
    let changed = resource.get("propertiesUpdated")?.as_array()?;
    if !changed.iter().any(|p| p.as_str() == Some("consumptionhorizon")) {
        return None;
    }
    let horizon = resource.get("properties")?.get("consumptionhorizon")?.as_str()?;
    let last_read_id = horizon.split(';').next()?.parse::<i64>().ok()?;
    Some(TrouterEvent { conversation_id, kind: PushKind::Read { last_read_id } })
}

#[cfg(test)]
mod push_tests {
    use super::{parse_push, push_reply, PushKind};

    fn envelope(inner: serde_json::Value) -> String {
        serde_json::json!({ "url": "u", "body": inner.to_string() }).to_string()
    }

    #[test]
    fn a_new_message_push_yields_the_message() {
        let ev = parse_push(&envelope(serde_json::json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "1788275351664",
                "conversationLink": "https://x/v1/users/ME/conversations/19:abc@thread.v2",
                "from": "https://x/v1/users/ME/contacts/8:orgid:1111",
                "imdisplayname": "Henry Langford",
                "messagetype": "RichText/Html",
                "content": "<p>hello</p>"
            }
        })))
        .unwrap();
        assert_eq!(ev.conversation_id, "19:abc@thread.v2");
        let PushKind::Message(msg) = ev.kind else { panic!("not a message") };
        assert_eq!(msg.sender_name, "Henry Langford");
        assert_eq!(msg.sender_mri, "8:orgid:1111");
        assert_eq!(msg.content, "<p>hello</p>");
    }

    #[test]
    fn an_update_push_carries_no_message() {
        let ev = parse_push(&envelope(serde_json::json!({
            "resourceType": "MessageUpdate", "resource": { "conversationid": "19:abc@thread.v2" }
        })))
        .unwrap();
        assert_eq!(ev.conversation_id, "19:abc@thread.v2");
        assert!(matches!(ev.kind, PushKind::Update));
    }

    /// As captured on 2026-09-08: the chat's properties carry the read
    /// position, first field the id of the last message read.
    #[test]
    fn a_conversation_update_with_a_read_horizon_says_where_it_was_read_to() {
        let ev = parse_push(&envelope(serde_json::json!({
            "resourceType": "ConversationUpdate",
            "resource": {
                "id": "19:abc@thread.v2",
                "targetLink": "https://notifications.skype.net/v1/threads/19:abc@thread.v2",
                "propertiesUpdated": ["consumptionhorizon"],
                "properties": { "consumptionhorizon": "1788840242819;1788840243005;2379144148216979909" }
            }
        })))
        .unwrap();
        assert_eq!(ev.conversation_id, "19:abc@thread.v2");
        assert!(matches!(ev.kind, PushKind::Read { last_read_id: 1788840242819 }));
    }

    /// As captured on 2026-09-14: marking a chat unread echoes the
    /// conversation with its bookmark changed and its horizon as it was.
    #[test]
    fn a_conversation_update_that_didnt_move_the_read_horizon_is_ignored() {
        assert!(parse_push(&envelope(serde_json::json!({
            "resourceType": "ConversationUpdate",
            "resource": {
                "id": "19:abc@thread.v2",
                "propertiesUpdated": ["consumptionHorizonBookmark"],
                "properties": { "consumptionhorizon": "1788840242819;1788840243005;1788840242819", "consumptionHorizonBookmark": "0;1788840300000;0" }
            }
        })))
        .is_none());
        assert!(parse_push(&envelope(serde_json::json!({
            "resourceType": "ConversationUpdate",
            "resource": { "id": "19:abc@thread.v2", "properties": { "addedBy": "8:orgid:x" } }
        })))
        .is_none());
    }

    /// As captured on 2026-09-01: `imdisplayname` is empty and the name is
    /// in `fromDisplayNameInToken`.
    #[test]
    fn a_typing_push_names_the_typist() {
        let ev = parse_push(&envelope(serde_json::json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "1788275545759",
                "content": "",
                "from": "https://notifications.skype.net/v1/users/ME/contacts/8:orgid:3189",
                "imdisplayname": "",
                "messagetype": "Control/Typing",
                "contenttype": "Application/Message",
                "conversationLink": "https://notifications.skype.net/v1/users/ME/conversations/19:2d40_3189@unq.gbl.spaces",
                "fromDisplayNameInToken": "Lucas Bennett"
            }
        })))
        .unwrap();
        assert_eq!(ev.conversation_id, "19:2d40_3189@unq.gbl.spaces");
        match ev.kind {
            PushKind::Typing { sender_mri, sender_name, active } => {
                assert_eq!(sender_mri, "8:orgid:3189");
                assert_eq!(sender_name, "Lucas Bennett");
                assert!(active);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_channel_reply_belongs_to_its_channel() {
        let ev = parse_push(&envelope(serde_json::json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "2",
                "conversationLink": "https://x/v1/users/ME/conversations/19:chan@thread.tacv2;messageid=1788000000000",
                "from": "https://x/v1/users/ME/contacts/8:orgid:1111",
                "imdisplayname": "Henry",
                "messagetype": "Text",
                "content": "reply"
            }
        })))
        .unwrap();
        assert_eq!(ev.conversation_id, "19:chan@thread.tacv2");
        match ev.kind {
            PushKind::Message(m) => assert_eq!(m.reply_to.as_deref(), Some("1788000000000")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_push_names_who_it_mentions() {
        let ev = parse_push(&envelope(serde_json::json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "3",
                "conversationLink": "https://x/v1/users/ME/conversations/19:chan@thread.tacv2",
                "from": "https://x/v1/users/ME/contacts/8:orgid:1111",
                "imdisplayname": "Henry",
                "messagetype": "RichText/Html",
                "content": "<span itemtype=\"http://schema.skype.com/Mention\" itemid=\"0\">Augie</span> hi",
                "properties": { "mentions": "[{\"itemid\":0,\"mri\":\"8:orgid:2222\",\"mentionType\":\"person\",\"displayName\":\"Augie\"}]" }
            }
        })))
        .unwrap();
        match ev.kind {
            PushKind::Message(m) => {
                assert_eq!(m.mentions, vec!["8:orgid:2222".to_string()]);
                assert_eq!(m.reply_to, None);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_pushed_request_is_answered_with_a_200_carrying_its_correlation() {
        let data = r#"{"id":1000000007,"method":"POST","url":"/v4/f/fixture-route/fixture-endpoint","headers":{"MS-CV":"FixtureCorrelation0001.1","trouter-request":"{\"id\":\"00000000-0000-4000-8000-000000000105\",\"src\":\"192.0.2.11\",\"port\":3443}","X-Trouter-Delivery-Control":"async; ttl=600"},"body":"{}"}"#;
        let reply = push_reply(data).expect("a request with an id is answered");
        let (prefix, body) = reply.split_at(4);
        assert_eq!(prefix, "3:::");
        let body: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["id"], 1000000007);
        assert_eq!(body["status"], 200);
        assert_eq!(body["headers"]["MS-CV"], "FixtureCorrelation0001.1.0");
        assert_eq!(
            body["headers"]["trouter-request"],
            r#"{"id":"00000000-0000-4000-8000-000000000105","src":"192.0.2.11","port":3443}"#
        );
        assert_eq!(body["headers"]["trouter-client"], r#"{"cd":0}"#);
        assert_eq!(body["body"], "");
        assert!(push_reply(r#"{"url":"/x"}"#).is_none(), "no id, nothing to answer");
    }
}

#[cfg(test)]
mod reconnect_tests {
    use super::*;

    #[test]
    fn a_session_ticket_near_its_end_is_not_resumed() {
        let soon = now_ms() + 30 * 60 * 1000;
        let later = now_ms() + 3 * 3600 * 1000;
        let mk = |se: u128| Resume {
            reconnect_url: "wss://x/v4/c".into(),
            ccid: "c".into(),
            connectparams: json!({"sr": "s", "se": se.to_string()}),
            surl: "https://x/v4/f/s/".into(),
        };
        assert!(mk(soon).expires_within(std::time::Duration::from_secs(3600)));
        assert!(!mk(later).expires_within(std::time::Duration::from_secs(3600)));
    }

    #[test]
    fn the_backoff_doubles_from_a_second_and_caps_at_thirty() {
        let mut b = Backoff::default();
        let first = b.next().as_millis();
        assert!((800..=1200).contains(&first), "{first}");
        let second = b.next().as_millis();
        assert!((1600..=2400).contains(&second), "{second}");
        for _ in 0..10 {
            b.next();
        }
        assert_eq!(b.next().as_millis(), 30_000);
    }

    #[test]
    fn a_session_closed_as_a_duplicate_twice_is_given_up_however_long_the_wait_between() {
        let secs = std::time::Duration::from_secs;
        assert!(hopeless_duplicate(false, None), "before it registered");
        assert!(!hopeless_duplicate(false, Some(secs(2))), "once, it is resumed");
        assert!(hopeless_duplicate(true, Some(secs(2))));
        assert!(!hopeless_duplicate(true, Some(secs(3600))), "after an hour that is a first one");
    }

    #[test]
    fn a_connection_that_had_registered_is_made_again_at_once() {
        let mut b = Backoff::default();
        for _ in 0..8 {
            assert!(b.after(None).is_some());
        }
        assert!(b.after(Some(std::time::Duration::from_secs(1))).is_some(), "lost as soon as it registered");
        assert_eq!(b.after(Some(STEADY)), None);
        let next = b.after(None).expect("a wait").as_millis();
        assert!((800..=1200).contains(&next), "the count starts over: {next}");
    }

    /// A manager that needs no network: these tests' sockets are all here.
    fn tokens() -> Arc<TokenManager> {
        let session = crate::auth::Session { refresh_token: "rt".into(), tenant_id: "fx-tenant".into(), user_id: "fx-me".into(), display_name: None, email: None, org_name: None };
        Arc::new(TokenManager::fixed(session, "fx-token"))
    }

    /// The reconnect loop, sent to a service on this machine.
    async fn connecting_to(listener: &tokio::net::TcpListener) {
        let port = listener.local_addr().expect("a bound socket").port();
        let resume = Resume {
            reconnect_url: format!("ws://127.0.0.1:{port}/v4/c"),
            ccid: "c".into(),
            connectparams: json!({"sr": "s", "se": (now_ms() + 24 * 3600 * 1000).to_string()}),
            surl: "https://x/v4/f/s/".into(),
        };
        let (tx, _events) = futures::channel::mpsc::unbounded();
        let (_say, commands) = tokio::sync::mpsc::unbounded_channel();
        stay_connected(tokens(), "fx-epid".into(), tx, commands, ActivityReporting::NeverActive, Some(resume)).await;
    }

    // In real time: a paused clock runs on while a socket is waited for.
    #[tokio::test]
    async fn a_service_that_answers_and_hangs_up_is_asked_less_and_less_often() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let hangs_up = async {
            let began = tokio::time::Instant::now();
            for _ in 0..3 {
                let (tcp, _) = listener.accept().await.expect("a connection");
                let mut ws = tokio_tungstenite::accept_async(tcp).await.expect("a handshake");
                ws.send(Message::Text("0::".into())).await.expect("sent");
            }
            began.elapsed()
        };
        let took = tokio::select! {
            took = hangs_up => took,
            _ = connecting_to(&listener) => unreachable!("the loop never ends"),
        };
        // 1 + 2 seconds, less a fifth of jitter.
        assert!(took >= std::time::Duration::from_millis(2_400), "three connections in {took:?}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_handshake_nobody_answers_is_given_up_and_tried_again() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let two = async {
            // Held open, so the first is silent and not refused.
            let first = listener.accept().await.expect("a connection");
            let second = listener.accept().await.expect("a connection");
            (first, second)
        };
        let tried_again = tokio::select! {
            _ = two => true,
            _ = connecting_to(&listener) => unreachable!("the loop never ends"),
            _ = tokio::time::sleep(std::time::Duration::from_secs(600)) => false,
        };
        assert!(tried_again, "still waiting for the first after ten minutes");
    }
}

#[cfg(test)]
mod activity_tests {
    use super::*;

    #[test]
    fn the_live_app_reports_as_commanded_from_its_initial_state() {
        let live = ActivityReporting::Commanded { initial_active: true };
        assert!(live.initial());
        assert!(live.reported(true));
        assert!(!live.reported(false));
        assert!(!ActivityReporting::Commanded { initial_active: false }.initial());
    }

    #[test]
    fn an_observer_never_reports_the_user_active() {
        let observer = ActivityReporting::NeverActive;
        assert!(!observer.initial());
        assert!(!observer.reported(true));
        assert!(!observer.reported(false));
        assert!(activity_event(101, observer.initial()).contains(r#""state":"inactive""#));
    }
}
