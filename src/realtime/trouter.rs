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
    pub conversation_id: String,
    /// The message itself when the push was a new message (not an edit,
    /// reaction or read receipt), for notifying without a round trip.
    pub message: Option<PushMessage>,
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

/// Connect and stay connected, reconnecting on failure. Emits a [`TrouterEvent`]
/// for every new message. `epid` is a stable client endpoint GUID.
pub async fn run_trouter(
    tokens: Arc<TokenManager>,
    epid: String,
    tx: futures::channel::mpsc::UnboundedSender<TrouterEvent>,
) {
    loop {
        if let Err(e) = connect_once(&tokens, &epid, &tx).await {
            log::warn!("trouter: {e:#}");
        }
        // Backoff before reconnecting.
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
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
    loop {
        let msg = tokio::select! {
            m = ws.next() => match m {
                Some(m) => m.context("trouter websocket read")?,
                None => break,
            },
            _ = ping.tick() => {
                ping_id += 1;
                ws.send(Message::Text(format!("5:{ping_id}+::{{\"name\":\"ping\"}}"))).await?;
                continue;
            }
        };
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
                            if let Some(surl) = info.get("surl").and_then(|s| s.as_str()) {
                                register(tokens, epid, surl).await?;
                                log::info!("trouter: registered, receiving push notifications");
                            }
                        }
                    }
                }
            }
            "3" => {
                if !id.is_empty() {
                    ws.send(Message::Text(format!("6:::{id}"))).await.ok();
                }
                match parse_new_message(data) {
                    Some((conv, message)) => {
                        match &message {
                            Some(m) => log::info!("trouter: new message in {conv} from {} ({})", m.sender_name, m.message_type),
                            None => log::debug!("trouter: message update in {conv}"),
                        }
                        let _ = tx.unbounded_send(TrouterEvent { conversation_id: conv, message });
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

/// Parse a `3:::` push envelope and return the conversation id if it is a new
/// message. The envelope is `{url, body: "<json string>"}`, where the inner
/// body has `resourceType` and a `resource` with a `conversationLink`.
fn parse_new_message(data: &str) -> Option<(String, Option<PushMessage>)> {
    let envelope: serde_json::Value = serde_json::from_str(data).ok()?;
    let body_str = envelope.get("body")?.as_str()?;
    let body: serde_json::Value = serde_json::from_str(body_str).ok()?;
    let rt = body.get("resourceType").and_then(|r| r.as_str()).unwrap_or("");
    if !matches!(rt, "NewMessage" | "MessageUpdate") {
        return None;
    }
    let resource = body.get("resource")?;
    let text = |k: &str| resource.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let message = (rt == "NewMessage").then(|| PushMessage {
        id: text("id"),
        sender_name: text("imdisplayname"),
        // `from` is a contacts URL ending in the MRI.
        sender_mri: text("from").rsplit('/').next().unwrap_or("").to_string(),
        content: text("content"),
        message_type: text("messagetype"),
    });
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
    Some((conv, message))
}

#[cfg(test)]
mod push_tests {
    use super::parse_new_message;

    #[test]
    fn a_new_message_push_yields_the_message() {
        let inner = serde_json::json!({
            "resourceType": "NewMessage",
            "resource": {
                "id": "1788275351664",
                "conversationLink": "https://x/v1/users/ME/conversations/19:abc@thread.v2",
                "from": "https://x/v1/users/ME/contacts/8:orgid:1111",
                "imdisplayname": "Henry Langford",
                "messagetype": "RichText/Html",
                "content": "<p>hello</p>"
            }
        });
        let envelope = serde_json::json!({ "url": "u", "body": inner.to_string() });
        let (conv, msg) = parse_new_message(&envelope.to_string()).unwrap();
        assert_eq!(conv, "19:abc@thread.v2");
        let msg = msg.unwrap();
        assert_eq!(msg.sender_name, "Henry Langford");
        assert_eq!(msg.sender_mri, "8:orgid:1111");
        assert_eq!(msg.content, "<p>hello</p>");
    }

    #[test]
    fn an_update_push_carries_no_message() {
        let inner = serde_json::json!({ "resourceType": "MessageUpdate", "resource": { "conversationid": "19:abc@thread.v2" } });
        let envelope = serde_json::json!({ "url": "u", "body": inner.to_string() });
        let (conv, msg) = parse_new_message(&envelope.to_string()).unwrap();
        assert_eq!(conv, "19:abc@thread.v2");
        assert!(msg.is_none());
    }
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
