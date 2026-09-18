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

/// A real-time notification that a conversation changed.
#[derive(Debug, Clone)]
pub struct TrouterEvent {
    /// The conversation, without the `;messageid=…` suffix a channel reply
    /// carries (so it matches the channel as the sidebar knows it).
    pub conversation_id: String,
    pub kind: PushKind,
}

/// What a push was about.
#[derive(Debug, Clone)]
pub enum PushKind {
    /// A new message, carried whole for notifying without a round trip.
    Message(PushMessage),
    /// Someone started (`Control/Typing`) or stopped (`Control/ClearTyping`)
    /// composing a message.
    Typing { sender_mri: String, sender_name: String, active: bool },
    /// An edit, reaction, read receipt or other change to a message.
    Update,
    /// The conversation's own read position moved (a `ConversationUpdate`
    /// carrying `consumptionhorizon`): read on another device, or our own
    /// receipt echoed back. `last_read_id` is the id of the last message read.
    Read { last_read_id: i64 },
    /// The push channel is (again) registered: anything sent while it was
    /// down came without a push, and is only to be had by asking.
    Connected,
}

/// What a new-message push carries that a notification needs.
#[derive(Debug, Clone)]
pub struct PushMessage {
    pub id: String,
    pub sender_name: String,
    /// `8:orgid:<id>` of the sender.
    pub sender_mri: String,
    /// The message HTML.
    pub content: String,
    pub message_type: String,
}

const CLIENT_VERSION: &str = "1415/26080200616";

/// What the app tells the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Whether the user is at this client. The presence endpoint is
    /// registered with `activityReporting: Transport`: this connection is
    /// what reports the activity, as a `user.activity` event the web client
    /// sends once authenticated and again as the state changes. While a
    /// desktop is active the service holds the phone's notifications back.
    Activity { active: bool },
}

/// Connect and stay connected, reconnecting on failure. Emits a [`TrouterEvent`]
/// for every new message. `epid` is a stable client endpoint GUID. Each
/// connection reports the user's activity as last commanded.
pub async fn run_trouter(
    tokens: Arc<TokenManager>,
    epid: String,
    tx: futures::channel::mpsc::UnboundedSender<TrouterEvent>,
    mut commands: tokio::sync::mpsc::UnboundedReceiver<Command>,
) {
    let mut active = true;
    loop {
        match connect_once(&tokens, &epid, &tx, &mut commands, &mut active).await {
            // The service closes the socket on its own schedule (about an
            // hour in); the next one goes up at once, so as little as
            // possible is sent without a push meanwhile.
            Ok(()) => tokio::time::sleep(std::time::Duration::from_millis(200)).await,
            Err(e) => {
                log::warn!("trouter: {e:#}");
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        }
    }
}

/// How long without a frame from the service before the socket is taken
/// for dead: each ping (every 30 s) is answered, so a silent socket is one
/// the network dropped without a close (a sleep, a network change), which
/// reads as connected for as long as the kernel's own timeouts take.
const SILENCE_LIMIT: std::time::Duration = std::time::Duration::from_secs(100);

/// How often the registration is renewed while connected: it is made with
/// an hour's TTL, and the web client renews it well within that.
const RENEW_EVERY: std::time::Duration = std::time::Duration::from_secs(25 * 60);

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

async fn connect_once(
    tokens: &Arc<TokenManager>,
    epid: &str,
    tx: &futures::channel::mpsc::UnboundedSender<TrouterEvent>,
    commands: &mut tokio::sync::mpsc::UnboundedReceiver<Command>,
    active: &mut bool,
) -> Result<()> {
    let tc = json!({"cv":"2026.29.01.1","ua":"TeamsCDL","hr":"","v":CLIENT_VERSION}).to_string();
    let cor_id = uuid::Uuid::new_v4().to_string();
    let con_num = format!("{}_0", now_ms());
    let url = format!(
        "wss://go.trouter.teams.microsoft.com/v4/c/?tc={}&timeout=40&epid={}&cor_id={}&con_num={}",
        urlencode(&tc),
        epid,
        cor_id,
        con_num
    );

    let mut request = url.into_client_request().context("building trouter ws request")?;
    request.headers_mut().insert(
        "Origin",
        HeaderValue::from_static("https://teams.cloud.microsoft"),
    );

    let (mut ws, _resp) = tokio_tungstenite::connect_async(request)
        .await
        .context("trouter websocket connect failed")?;
    log::info!("trouter: websocket connected");

    // Client-side `ping` events keep the socket open (Trouter drops it after
    // ~200 s without one; the web client pings every 40 s).
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(30));
    ping.tick().await;
    let mut ping_id: u64 = 100;
    let mut last_frame = std::time::Instant::now();
    let mut surl: Option<String> = None;
    let mut renew = tokio::time::interval(RENEW_EVERY);
    renew.tick().await;
    loop {
        let msg = tokio::select! {
            m = ws.next() => match m {
                Some(m) => m.context("trouter websocket read")?,
                None => break,
            },
            _ = ping.tick() => {
                if last_frame.elapsed() > SILENCE_LIMIT {
                    anyhow::bail!("nothing from the service for {} s; reconnecting", last_frame.elapsed().as_secs());
                }
                ping_id += 1;
                ws.send(Message::Text(format!("5:{ping_id}+::{{\"name\":\"ping\"}}"))).await?;
                continue;
            }
            _ = renew.tick() => {
                if let Some(surl) = &surl {
                    register(tokens, epid, surl).await.context("renewing the trouter registration")?;
                    log::info!("trouter: registration renewed");
                }
                continue;
            }
            cmd = commands.recv() => {
                let Some(Command::Activity { active: now }) = cmd else { break };
                *active = now;
                ping_id += 1;
                ws.send(Message::Text(activity_event(ping_id, now))).await?;
                log::info!("trouter: reported the user {}", if now { "active" } else { "inactive" });
                continue;
            }
        };
        last_frame = std::time::Instant::now();
        let text = match msg {
            Message::Text(t) => t,
            Message::Ping(p) => {
                ws.send(Message::Pong(p)).await.ok();
                continue;
            }
            Message::Close(_) => {
                log::info!("trouter: server closed connection");
                break;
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
            "1" => {
                // Connected: authenticate with the ic3 bearer token.
                let token = tokens.token(consts::RES_CHATSVC).await?;
                let auth = json!({
                    "name": "user.authenticate",
                    "args": [{"headers": {
                        "Authorization": format!("Bearer {token}"),
                        "X-Ms-Test-User": "False",
                    }}]
                });
                ws.send(Message::Text(format!("5:::{auth}"))).await?;
            }
            "2" => {
                // Heartbeat: echo it back.
                ws.send(Message::Text("2::".into())).await?;
            }
            "5" => {
                if !id.is_empty() {
                    ws.send(Message::Text(format!("6:::{id}"))).await.ok();
                }
                if let Ok(ev) = serde_json::from_str::<serde_json::Value>(data) {
                    if ev.get("name").and_then(|n| n.as_str()) == Some("trouter.connected") {
                        if let Some(info) = ev.get("args").and_then(|a| a.get(0)) {
                            if let Some(url) = info.get("surl").and_then(|s| s.as_str()) {
                                register(tokens, epid, url).await?;
                                surl = Some(url.to_string());
                                log::info!("trouter: registered, receiving push notifications");
                                let _ = tx.unbounded_send(TrouterEvent { conversation_id: String::new(), kind: PushKind::Connected });
                                ping_id += 1;
                                ws.send(Message::Text(activity_event(ping_id, *active))).await?;
                                log::info!("trouter: reported the user {}", if *active { "active" } else { "inactive" });
                            }
                        }
                    }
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
                            PushKind::Connected => {}
                        }
                        let _ = tx.unbounded_send(ev);
                    }
                    None => log::debug!("trouter: push ignored: {}", &data[..data.len().min(160)]),
                }
            }
            _ => {}
        }
    }

    Ok(())
}

/// Register the trouter callback URL so the messaging service posts here.
async fn register(tokens: &Arc<TokenManager>, epid: &str, surl: &str) -> Result<()> {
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
            "TROUTER": [{ "context": "", "path": surl, "ttl": 3600 }]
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
    let conversation_id = conv.split(";messageid=").next().unwrap_or(&conv).to_string();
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

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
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
