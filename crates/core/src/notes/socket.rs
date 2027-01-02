//! The container's live op stream, as the web client's driver takes it
//! (captured 2026-09-22): a socket.io (Engine.IO 4) socket to the push
//! service, the `/fluid` namespace joined, `connect_document` sent with
//! the session's token, and every `op` event's messages passed on. The
//! service pings (`2`) and is answered (`3`). A closed socket is reopened
//! after a moment, and the caller told, so it can fetch a snapshot for
//! whatever passed meanwhile. Connected for writing, ops handed in are
//! submitted (`submitOp`, each with the client's sequence and the last
//! sequence seen); a document that refuses writing is reconnected for
//! reading. Only a session the write gate gave leave to
//! ([`LoopSession::write`]) connects for writing and submits anything: an
//! observer's connects for reading, and an op handed to it, or to any
//! connection the service doesn't let write, is dropped, never sent.

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

use super::edit::Attribution;
use crate::api::client::LoopSession;
use crate::api::LoopWrite;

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
    let mut write = session.write.as_ref().ok();
    loop {
        let outcome = tokio::select! {
            r = connect_once(&session, &tx, &mut outgoing, write) => r,
            _ = stop.changed() => return,
        };
        match outcome {
            Ok(()) => log::info!("notes socket: closed"),
            Err(e) => {
                log::warn!("notes socket: {e:#}");
                if write.is_some() && format!("{e:#}").contains("the service refused the document") {
                    log::info!("notes socket: reconnecting for reading only");
                    write = None;
                }
            }
        }
        if tx.unbounded_send(NotesEvent::Disconnected).is_err() {
            return;
        }
        // (Placed on a page that is read again before the next connection.)
        while outgoing.try_recv().is_ok() {}
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {}
            _ = stop.changed() => return,
        }
    }
}

/// How long a handshake may take, and the service's first word after it.
const CONNECT_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

async fn connect_once(
    session: &LoopSession,
    tx: &futures::channel::mpsc::UnboundedSender<NotesEvent>,
    outgoing: &mut tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>,
    write: Option<&LoopWrite>,
) -> Result<()> {
    let mut request = session.socket_url.as_str().into_client_request().context("building the notes socket request")?;
    request.headers_mut().insert("Origin", HeaderValue::from_static("https://teams.cloud.microsoft"));
    let (mut ws, _) = tokio::time::timeout(CONNECT_WITHIN, tokio_tungstenite::connect_async(request))
        .await
        .context("notes socket handshake unanswered")?
        .context("notes socket connect failed")?;
    log::debug!("notes socket: connected to {}", session.socket_host);
    let container = uuid::Uuid::new_v4().to_string();
    let mode = if write.is_some() { "write" } else { "read" };
    let mut client_id: Option<String> = None;
    // The leave to submit, once the service has said this connection may
    // write too.
    let mut submit: Option<&LoopWrite> = None;
    let mut last_sequence: i64 = 0;
    let mut client_sequence: i64 = 0;
    // The service pings, and says how often as the connection opens. Silent
    // for longer, it is gone, and what is typed would go nowhere.
    let mut silence = CONNECT_WITHIN;
    let mut gone = tokio::time::Instant::now() + silence;
    loop {
        let msg = tokio::select! {
            m = ws.next() => match m {
                Some(m) => {
                    gone = tokio::time::Instant::now() + silence;
                    m
                }
                None => break,
            },
            _ = tokio::time::sleep_until(gone) => anyhow::bail!("nothing heard for {} s", silence.as_secs()),
            op = outgoing.recv(), if client_id.is_some() => {
                let Some(op) = op else { break };
                let (Some(id), Some(leave)) = (client_id.as_deref(), submit) else {
                    log::warn!("notes socket: an edit was handed to a connection that may not write ({mode}); it was dropped and nothing was sent");
                    continue;
                };
                client_sequence += 1;
                let frame = submit_frame(leave, id, &op, client_sequence, last_sequence);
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
            let opened: serde_json::Value = serde_json::from_str(&text[1..]).unwrap_or_default();
            let ms = |key: &str, usual: u64| std::time::Duration::from_millis(opened.get(key).and_then(|v| v.as_u64()).unwrap_or(usual));
            silence = ms("pingInterval", 25_000) + ms("pingTimeout", 20_000);
            gone = tokio::time::Instant::now() + silence;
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
                let writable = write.is_some() && scopes.contains(&"doc:write");
                submit = write.filter(|_| writable);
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

/// The `submitOp` frame carrying `op` (wrapped as the container carries
/// it) as the web client's driver sends one: its contents as JSON text, a
/// batch id, the last sequence seen and our own count. Built only with the
/// gate's leave.
fn submit_frame(_leave: &LoopWrite, client_id: &str, op: &serde_json::Value, client_sequence: i64, last_sequence: i64) -> String {
    let batch = format!("{}_[{client_sequence}]", uuid::Uuid::new_v4());
    let envelope = json!([{
        "contents": op.to_string(),
        "metadata": {"batchId": batch},
        "referenceSequenceNumber": last_sequence,
        "type": "op",
        "clientSequenceNumber": client_sequence
    }]);
    format!("42/fluid,{}", json!(["submitOp", client_id, [envelope]]))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures::StreamExt as _;
    use futures_util::SinkExt as _;
    use serde_json::{json, Value};
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message;

    use super::{run, NotesEvent};
    use crate::api::client::LoopSession;
    use crate::api::Mode;

    /// A stub of the push service's socket on loopback, answering
    /// `connect_document` with `scopes`: every text frame the client sends
    /// goes to the test, and every frame the test sends goes out.
    async fn stub(scopes: Vec<&'static str>) -> (u16, mpsc::UnboundedReceiver<String>, mpsc::UnboundedSender<String>) {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("a loopback port");
        let port = listener.local_addr().expect("its address").port();
        let (heard_tx, heard) = mpsc::unbounded_channel();
        let (say, mut said) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else { return };
            let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else { return };
            if ws.send(Message::Text(r#"0{"sid":"fx-sid","upgrades":[],"pingInterval":25000,"pingTimeout":20000}"#.into())).await.is_err() {
                return;
            }
            loop {
                tokio::select! {
                    m = ws.next() => {
                        let Some(Ok(Message::Text(t))) = m else { return };
                        let t = t.to_string();
                        let reply = if t == "40/fluid," {
                            Some(r#"40/fluid,{"sid":"fx-ns"}"#.to_string())
                        } else if t.starts_with(r#"42/fluid,["connect_document""#) {
                            let user = json!({"id": "fx-me@fixture.example", "name": "Theo Fixture", "email": "alex@fixture.example", "oid": "fx-me"});
                            let info = json!({"clientId": "fx-client", "checkpointSequenceNumber": 7, "claims": {"scopes": scopes, "user": user}});
                            Some(format!("42/fluid,{}", json!(["connect_document_success", info])))
                        } else {
                            None
                        };
                        let _ = heard_tx.send(t);
                        if let Some(reply) = reply {
                            if ws.send(Message::Text(reply)).await.is_err() {
                                return;
                            }
                        }
                    }
                    s = said.recv() => {
                        let Some(s) = s else { return };
                        if ws.send(Message::Text(s)).await.is_err() {
                            return;
                        }
                    }
                }
            }
        });
        (port, heard, say)
    }

    fn client(mode: Mode) -> crate::api::TeamsClient {
        crate::store::test_dirs();
        let session = crate::auth::Session { refresh_token: "rt".into(), tenant_id: "fx-tenant".into(), user_id: "fx-me".into(), display_name: None, email: None, org_name: None };
        let tokens = std::sync::Arc::new(crate::auth::TokenManager::ephemeral(session));
        crate::api::TeamsClient::with_mode(tokens, mode)
    }

    fn session(port: u16, mode: Mode) -> LoopSession {
        LoopSession {
            socket_host: format!("127.0.0.1:{port}"),
            socket_url: format!("ws://127.0.0.1:{port}/socket.io/?EIO=4&transport=websocket"),
            document_id: "fx-doc".into(),
            tenant_id: "fx-tenant".into(),
            token: "fx-socket-token".into(),
            epoch: Some("fx-epoch".into()),
            write: client(mode).loop_write(),
        }
    }

    async fn next<T>(rx: &mut (impl futures::Stream<Item = T> + Unpin), what: &str) -> T {
        match tokio::time::timeout(Duration::from_secs(5), rx.next()).await {
            Ok(Some(v)) => v,
            _ => panic!("never: {what}"),
        }
    }

    async fn heard(rx: &mut mpsc::UnboundedReceiver<String>, what: &str) -> String {
        match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            Ok(Some(v)) => v,
            _ => panic!("never: {what}"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_connection_that_goes_silent_is_ended() {
        let (port, _heard, _says) = stub(vec!["doc:read"]).await;
        let (tx, mut events) = futures::channel::mpsc::unbounded();
        let (_out, out_rx) = mpsc::unbounded_channel();
        let (_stop, stop_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(run(session(port, Mode::Live), tx, out_rx, stop_rx));
        let ended = tokio::time::timeout(Duration::from_secs(600), async {
            while !matches!(events.next().await, Some(NotesEvent::Disconnected)) {}
        });
        assert!(ended.await.is_ok(), "the service pings every 25 s, and has not for ten minutes");
    }

    /// The JSON of a frame `42/fluid,[...]`.
    fn frame(text: &str) -> Value {
        serde_json::from_str(text.strip_prefix("42/fluid,").unwrap_or_else(|| panic!("not an event: {text}"))).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    #[tokio::test]
    async fn a_session_with_leave_joins_for_writing_and_submits_an_op_as_the_web_client_does() {
        let (port, mut stub_heard, stub_says) = stub(vec!["doc:read", "doc:write"]).await;
        let (tx, mut events) = futures::channel::mpsc::unbounded();
        let (out, out_rx) = mpsc::unbounded_channel();
        let (_stop, stop_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(run(session(port, Mode::Live), tx, out_rx, stop_rx));
        assert_eq!(heard(&mut stub_heard, "the namespace").await, "40/fluid,");
        let connect = frame(&heard(&mut stub_heard, "connect_document").await);
        assert_eq!(connect[0], "connect_document");
        let c = &connect[1];
        assert_eq!((c["mode"].as_str(), c["client"]["mode"].as_str()), (Some("write"), Some("write")));
        assert_eq!((c["id"].as_str(), c["tenantId"].as_str(), c["token"].as_str(), c["epoch"].as_str()), (Some("fx-doc"), Some("fx-tenant"), Some("fx-socket-token"), Some("fx-epoch")));
        match next(&mut events, "connected").await {
            NotesEvent::Connected { checkpoint, writable, who } => {
                assert_eq!((checkpoint, writable), (7, true));
                assert_eq!(who.map(|w| (w.name, w.oid)), Some(("Theo Fixture".into(), "fx-me".into())));
            }
            other => panic!("{other:?}"),
        }
        let op = crate::notes::edit::wrap_op("fx-canvas", json!({"pos1": 0, "seg": {"text": "hi", "props": {}}, "type": 0}));
        out.send(op.clone()).expect("the socket takes ops");
        let submit = frame(&heard(&mut stub_heard, "the op submitted").await);
        assert_eq!((submit[0].as_str(), submit[1].as_str()), (Some("submitOp"), Some("fx-client")));
        let message = &submit[2][0][0];
        assert_eq!(message["type"], "op");
        assert_eq!((message["clientSequenceNumber"].as_i64(), message["referenceSequenceNumber"].as_i64()), (Some(1), Some(7)));
        assert!(message["metadata"]["batchId"].as_str().is_some_and(|b| b.ends_with("_[1]")), "{message}");
        let contents: Value = serde_json::from_str(message["contents"].as_str().expect("the op as JSON text")).expect("JSON");
        assert_eq!(contents, op);
        // Ours back, sequenced, then someone else's.
        let ours = json!({"clientId": "fx-client", "sequenceNumber": 8, "contents": op.to_string()});
        let theirs = json!({"clientId": "fx-other", "sequenceNumber": 9, "contents": op.to_string()});
        stub_says.send(format!("42/fluid,{}", json!(["op", "fx-doc", [ours, theirs]]))).expect("the stub speaks");
        assert!(matches!(next(&mut events, "ours acked").await, NotesEvent::Acked { sequence: 8 }));
        match next(&mut events, "theirs").await {
            NotesEvent::Ops(msgs) => assert_eq!(msgs.iter().map(|m| m["clientId"].as_str()).collect::<Vec<_>>(), vec![Some("fx-other")]),
            other => panic!("{other:?}"),
        }
    }

    /// An observer's session, or one the service lets only read: it
    /// follows the page and sends nothing it is handed.
    async fn follows_and_drops(mode: Mode, scopes: Vec<&'static str>, joined_as: &str) {
        let (port, mut stub_heard, stub_says) = stub(scopes).await;
        let (tx, mut events) = futures::channel::mpsc::unbounded();
        let (out, out_rx) = mpsc::unbounded_channel();
        let (_stop, stop_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(run(session(port, mode), tx, out_rx, stop_rx));
        heard(&mut stub_heard, "the namespace").await;
        let connect = frame(&heard(&mut stub_heard, "connect_document").await);
        assert_eq!(connect[1]["mode"].as_str(), Some(joined_as));
        assert!(matches!(next(&mut events, "connected").await, NotesEvent::Connected { writable: false, .. }));
        out.send(json!({"type": "component"})).expect("the socket's channel open");
        tokio::time::sleep(Duration::from_millis(150)).await;
        let theirs = json!({"clientId": "fx-other", "sequenceNumber": 8, "contents": "{}"});
        stub_says.send(format!("42/fluid,{}", json!(["op", "fx-doc", [theirs]]))).expect("the stub speaks");
        assert!(matches!(next(&mut events, "theirs").await, NotesEvent::Ops(_)), "others' edits still arrive");
        tokio::time::sleep(Duration::from_millis(150)).await;
        let mut sent = Vec::new();
        while let Ok(t) = stub_heard.try_recv() {
            sent.push(t);
        }
        assert!(sent.iter().all(|t| !t.contains("submitOp")), "nothing submitted: {sent:?}");
    }

    #[tokio::test]
    async fn an_observer_session_joins_for_reading_and_drops_the_ops_it_is_handed() {
        let refused = client(Mode::Observer).loop_write().err().expect("the gate refuses an observer");
        assert_eq!((refused.what, refused.conv), ("editing the meeting's notes", None));
        follows_and_drops(Mode::Observer, vec!["doc:read", "doc:write"], "read").await;
    }

    #[tokio::test]
    async fn a_connection_the_service_lets_only_read_drops_the_ops_it_is_handed() {
        follows_and_drops(Mode::Live, vec!["doc:read"], "write").await;
    }
}
