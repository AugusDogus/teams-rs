//! The container's live op stream, as the web client's driver takes it
//! (captured 2026-09-22): a socket.io (Engine.IO 4) socket to the push
//! service, the `/fluid` namespace joined, `connect_document` sent with
//! the session's token, and every `op` event's messages passed on. The
//! service pings (`2`) and is answered (`3`). A closed socket is reopened
//! after a moment, and the caller told, so it can fetch a snapshot for
//! whatever passed meanwhile. Connected for writing, ops handed in are
//! submitted (`submitOp`, each with the client's sequence and the last
//! sequence seen); a document that refuses writing is reconnected for
//! reading.

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

use super::edit::Attribution;
use crate::api::client::LoopSession;

/// What the socket reports.
#[derive(Debug)]
pub enum NotesEvent {
    /// The document is connected, ops from `checkpoint` on will follow;
    /// `writable` when the connection may submit, `who` the writer as the
    /// service names them.
    Connected { checkpoint: i64, writable: bool, who: Option<Attribution> },
    /// Others' sequenced messages, as the container's `op` events carry them.
    Ops(Vec<serde_json::Value>),
    /// One of ours came back sequenced.
    Acked { sequence: i64 },
    /// The socket went away; it is being reopened.
    Disconnected,
}

/// Keep the document's op stream open until `stop` is dropped. Ops sent on
/// `outgoing` (wrapped as the container carries them) are submitted.
pub async fn run(
    session: LoopSession,
    tx: futures::channel::mpsc::UnboundedSender<NotesEvent>,
    mut outgoing: tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    let mut write = true;
    loop {
        let outcome = tokio::select! {
            r = connect_once(&session, &tx, &mut outgoing, write) => r,
            _ = stop.changed() => return,
        };
        match outcome {
            Ok(()) => log::info!("notes socket: closed"),
            Err(e) => {
                log::warn!("notes socket: {e:#}");
                if write && format!("{e:#}").contains("refused") {
                    log::info!("notes socket: reconnecting for reading only");
                    write = false;
                }
            }
        }
        if tx.unbounded_send(NotesEvent::Disconnected).is_err() {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {}
            _ = stop.changed() => return,
        }
    }
}

async fn connect_once(
    session: &LoopSession,
    tx: &futures::channel::mpsc::UnboundedSender<NotesEvent>,
    outgoing: &mut tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>,
    write: bool,
) -> Result<()> {
    let url = format!("wss://{}/socket.io/?EIO=4&transport=websocket", session.socket_host);
    let mut request = url.into_client_request().context("building the notes socket request")?;
    request.headers_mut().insert("Origin", HeaderValue::from_static("https://teams.cloud.microsoft"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.context("notes socket connect failed")?;
    log::debug!("notes socket: connected to {}", session.socket_host);
    let container = uuid::Uuid::new_v4().to_string();
    let mode = if write { "write" } else { "read" };
    let mut client_id: Option<String> = None;
    let mut last_sequence: i64 = 0;
    let mut client_sequence: i64 = 0;
    loop {
        let msg = tokio::select! {
            m = ws.next() => match m {
                Some(m) => m,
                None => break,
            },
            op = outgoing.recv(), if client_id.is_some() => {
                let Some(op) = op else { break };
                let Some(id) = client_id.as_deref() else { continue };
                client_sequence += 1;
                let batch = format!("{}_[{client_sequence}]", uuid::Uuid::new_v4());
                let envelope = json!([{
                    "contents": op.to_string(),
                    "metadata": {"batchId": batch},
                    "referenceSequenceNumber": last_sequence,
                    "type": "op",
                    "clientSequenceNumber": client_sequence
                }]);
                let frame = format!("42/fluid,{}", json!(["submitOp", id, [envelope]]));
                log::debug!("notes socket: >> op {client_sequence} at {last_sequence}");
                ws.send(Message::Text(frame)).await?;
                continue;
            }
        };
        let text = match msg.context("notes socket read")? {
            Message::Text(t) => {
                log::debug!("notes socket: << {}", t.chars().take(160).collect::<String>());
                t
            }
            Message::Ping(p) => {
                ws.send(Message::Pong(p)).await.ok();
                continue;
            }
            Message::Close(_) => break,
            _ => continue,
        };
        let text: &str = &text;
        if text == "2" {
            ws.send(Message::Text("3".into())).await?;
            continue;
        }
        if text.starts_with("0{") {
            // Engine.IO open: join the namespace.
            ws.send(Message::Text("40/fluid,".into())).await?;
            continue;
        }
        if text.starts_with("40/fluid,") {
            let connect = json!({
                "client": {
                    "details": {"capabilities": {"interactive": true}, "environment": format!("; loaderVersion:2.103.0; containerId:{container}")},
                    "mode": mode, "permission": [], "scopes": [], "user": {"id": ""}
                },
                "id": session.document_id,
                "mode": mode,
                "tenantId": session.tenant_id,
                "token": session.token,
                "versions": ["^0.4.0", "^0.3.0", "^0.2.0", "^0.1.0"],
                "driverVersion": "3.0.2",
                "nonce": uuid::Uuid::new_v4().to_string(),
                "epoch": session.epoch,
                "relayUserAgent": format!("; loaderVersion:2.103.0; containerId:{container}; driverVersion:3.0.2"),
                "supportedFeatures": {"api_get_ops": true, "submit_signals_v2": true}
            });
            let frame = format!("42/fluid,{}", json!(["connect_document", connect]));
            ws.send(Message::Text(frame)).await?;
            continue;
        }
        let Some(payload) = text.strip_prefix("42/fluid,") else { continue };
        let Ok(serde_json::Value::Array(parts)) = serde_json::from_str::<serde_json::Value>(payload) else { continue };
        match parts.first().and_then(|p| p.as_str()) {
            Some("connect_document_success") => {
                let info = parts.get(1).cloned().unwrap_or_default();
                let checkpoint = info.get("checkpointSequenceNumber").and_then(|c| c.as_i64()).unwrap_or(0);
                last_sequence = last_sequence.max(checkpoint);
                client_id = info.get("clientId").and_then(|c| c.as_str()).map(String::from);
                let scopes: Vec<&str> = info.pointer("/claims/scopes").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
                let writable = write && scopes.contains(&"doc:write");
                let user = info.pointer("/claims/user");
                let who = user.map(|u| {
                    let s = |k: &str| u.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
                    Attribution { id: s("id"), name: s("name"), email: s("email"), oid: s("oid") }
                });
                log::info!("notes socket: document connected at {checkpoint} ({mode}, writable {writable})");
                if tx.unbounded_send(NotesEvent::Connected { checkpoint, writable, who }).is_err() {
                    return Ok(());
                }
            }
            Some("connect_document_error") => {
                anyhow::bail!("the service refused the document: {}", parts.get(1).map(|p| p.to_string()).unwrap_or_default().chars().take(300).collect::<String>());
            }
            Some("op") => {
                if let Some(serde_json::Value::Array(msgs)) = parts.get(2) {
                    let mut others = Vec::new();
                    for m in msgs {
                        let seq = m.get("sequenceNumber").and_then(|s| s.as_i64()).unwrap_or(0);
                        last_sequence = last_sequence.max(seq);
                        // One of ours, sequenced: applied when it was made.
                        if m.get("clientId").and_then(|c| c.as_str()) == client_id.as_deref() {
                            if tx.unbounded_send(NotesEvent::Acked { sequence: seq }).is_err() {
                                return Ok(());
                            }
                        } else {
                            others.push(m.clone());
                        }
                    }
                    if !others.is_empty() && tx.unbounded_send(NotesEvent::Ops(others)).is_err() {
                        return Ok(());
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}
