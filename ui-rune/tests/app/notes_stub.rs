//! A stub of the meeting notes' services on this machine's loopback, for
//! the notes tests: the collab service's meeting contents, a Loop page's
//! op stream (its latest snapshot and joinSession) and the push service's
//! socket.io socket, on one port, over plain HTTP and WebSocket, as
//! teams-core's client reaches them once pointed at it
//! (`TeamsClient::with_notes_stub`). Anything else the client asks comes
//! to the stub as its proxy and is refused and kept, so a test can say
//! nothing else went out. The page is a snapshot in ODSP's compact form,
//! built here from a text chunk. Nothing here reaches the network.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use futures::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;

/// The page's container, as the notes link's `nav` names it.
pub const DRIVE: &str = "fx-drive";
pub const ITEM: &str = "fx-item";
/// The canvas store the page's text is in.
pub const STORE: &str = "fx-canvas";
/// The sequence number the snapshot covers.
pub const CHECKPOINT: i64 = 7;
/// Our connection, as the socket names it.
pub const CLIENT_ID: &str = "fx-client";

/// A request the stub answered.
#[derive(Clone, Debug)]
pub struct Asked {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub binary: Option<Vec<u8>>,
}

impl Asked {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

#[derive(Default)]
struct Seen {
    asked: Vec<Asked>,
    /// What the client asked of anywhere else (the stub as its proxy).
    stray: Vec<String>,
    /// The socket's text frames from the client, in order.
    frames: Vec<String>,
    /// The open socket's way out.
    say: Option<tokio::sync::mpsc::UnboundedSender<String>>,
}

pub struct Stub {
    pub port: u16,
    seen: Arc<Mutex<Seen>>,
    sequence: Arc<AtomicI64>,
    /// The snapshot served.
    snapshot: Arc<Mutex<Vec<u8>>>,
}

/// Said down the socket to close it.
const CLOSE: &str = "<close>";

/// The sharing link the collab service gives for the meeting's notes: its
/// `nav` names the drive and item, so no share lookup is needed.
pub fn notes_link() -> String {
    let nav = format!("s=%2Fpersonal%2Ffx&d={DRIVE}&f={ITEM}&c=%2F&fluid=1&a=Teams&p=%40fluidx%2Floop-page-container");
    let nav = base64::engine::general_purpose::STANDARD.encode(nav).replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
    format!("https://fixture-my.sharepoint.com/:fl:/g/personal/fx_fixture_example/IQFxNotes?nav={nav}")
}

impl Stub {
    /// The stub on `rt`, serving `chunk` as the page's text, its socket
    /// letting the client do what `scopes` say.
    pub fn start(rt: &tokio::runtime::Runtime, chunk: Value, scopes: &'static [&'static str]) -> Stub {
        let listener = rt.block_on(TcpListener::bind(("127.0.0.1", 0))).unwrap_or_else(|e| panic!("a loopback port for the stub: {e}"));
        let port = listener.local_addr().map(|a| a.port()).unwrap_or_else(|e| panic!("the stub's address: {e}"));
        let seen = Arc::new(Mutex::new(Seen::default()));
        let sequence = Arc::new(AtomicI64::new(CHECKPOINT));
        let snapshot = Arc::new(Mutex::new(snapshot(&chunk)));
        let (s, n, page) = (seen.clone(), sequence.clone(), snapshot.clone());
        rt.spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let page = page.lock().map(|p| p.clone()).unwrap_or_default();
                tokio::spawn(serve(stream, s.clone(), n.clone(), Arc::new(page), scopes));
            }
        });
        Stub { port, seen, sequence, snapshot }
    }

    /// Serve `chunk` as the page's text from now on.
    pub fn set_page(&self, chunk: Value) {
        if let Ok(mut p) = self.snapshot.lock() {
            *p = snapshot(&chunk);
        }
    }

    /// Close the socket, as the service does now and then.
    pub fn drop_socket(&self) {
        let say = self.with(|s| s.say.take());
        assert!(say.is_some_and(|say| say.send(CLOSE.to_owned()).is_ok()), "the stub's socket is open");
    }

    fn with<T>(&self, f: impl FnOnce(&mut Seen) -> T) -> T {
        f(&mut self.seen.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.with(|s| s.asked.clone())
    }

    pub fn stray(&self) -> Vec<String> {
        self.with(|s| s.stray.clone())
    }

    pub fn frames(&self) -> Vec<String> {
        self.with(|s| s.frames.clone())
    }

    /// The `submitOp` frames the client sent, as JSON.
    pub fn submitted(&self) -> Vec<Value> {
        self.frames().iter().filter(|f| f.starts_with(r#"42/fluid,["submitOp""#)).filter_map(|f| serde_json::from_str(&f["42/fluid,".len()..]).ok()).collect()
    }

    /// The `connect_document` the client sent, as JSON.
    pub fn connected(&self) -> Option<Value> {
        self.frames().iter().find(|f| f.starts_with(r#"42/fluid,["connect_document""#)).and_then(|f| serde_json::from_str::<Value>(&f["42/fluid,".len()..]).ok()).map(|v| v[1].clone())
    }

    /// Someone else's text op (`op`, a merge-tree op) on the page,
    /// sequenced next, as the socket's `op` event carries it.
    pub fn others_op(&self, op: Value) {
        let sequence = self.sequence.fetch_add(1, Ordering::SeqCst) + 1;
        let contents = teams_core::notes::edit::wrap_op(STORE, op).to_string();
        let message = json!({"clientId": "fx-other", "sequenceNumber": sequence, "contents": contents});
        let frame = format!("42/fluid,{}", json!(["op", "fx-doc", [message]]));
        let say = self.with(|s| s.say.clone());
        let sent = say.is_some_and(|say| say.send(frame).is_ok());
        assert!(sent, "the stub's socket is open");
    }
}

/// One connection: the socket when it asks to be one, else one request.
async fn serve(mut stream: TcpStream, seen: Arc<Mutex<Seen>>, sequence: Arc<AtomicI64>, snapshot: Arc<Vec<u8>>, scopes: &'static [&'static str]) {
    let mut peeked = [0u8; 4096];
    let head = loop {
        let n = match stream.peek(&mut peeked).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let text = String::from_utf8_lossy(&peeked[..n]).to_string();
        if text.contains("\r\n\r\n") || n == peeked.len() {
            break text;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    };
    if head.to_ascii_lowercase().contains("upgrade: websocket") {
        return socket(stream, seen, sequence, scopes).await;
    }
    let Some(asked) = read_request(&mut stream).await else { return };
    let link = notes_link();
    let ops = format!("/_api/v2.1/drives/{DRIVE}/items/{ITEM}/opStream/");
    let stray = asked.method == "CONNECT" || asked.target.starts_with("http");
    let (status, kind, extra, body): (&str, &str, &str, Vec<u8>) = if stray {
        ("502 Bad Gateway", "text/plain", "", b"the notes stub refuses anything but the notes".to_vec())
    } else if asked.method == "GET" && asked.target.starts_with("/api/mcps/us/contents/") {
        // A meeting asked by the calendar id `fx-no-notes` has none.
        let resources = if asked.target.contains("iCalUid=fx-no-notes") { json!([]) } else { json!([{"type": "notes", "location": link}]) };
        ("200 OK", "application/json", "", json!({"resources": resources}).to_string().into_bytes())
    } else if asked.method == "POST" && asked.target.starts_with(&format!("{ops}snapshots/trees/latest")) {
        ("200 OK", "application/json", "x-fluid-epoch: fx-epoch\r\n", snapshot.to_vec())
    } else if asked.method == "POST" && asked.target.starts_with(&format!("{ops}joinSession")) {
        let session = json!({"deltaStreamSocketUrl": "https://fx-push.fixture.example/fluid", "id": "fx-doc", "runtimeTenantId": "fx-tenant", "socketToken": "fx-socket-token"});
        ("200 OK", "application/json", "", session.to_string().into_bytes())
    } else {
        ("404 Not Found", "text/plain", "", b"not in the stub".to_vec())
    };
    {
        let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
        match stray {
            true => seen.stray.push(format!("{} {}", asked.method, asked.target)),
            false => seen.asked.push(asked),
        }
    }
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _client_disconnected = stream.write_all(head.as_bytes()).await;
    let _client_disconnected = stream.write_all(&body).await;
    let _client_disconnected = stream.shutdown().await;
}

/// A request's line, headers and body (by its Content-Length).
pub(super) async fn read_request(stream: &mut TcpStream) -> Option<Asked> {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 4096];
    let end = loop {
        let n = stream.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        bytes.extend_from_slice(&buf[..n]);
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_owned(), first.next()?.to_owned());
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect();
    let length = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
    while bytes.len() < end + length {
        let n = stream.read(&mut buf).await.ok()?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    let payload = &bytes[end..(end + length).min(bytes.len())];
    let binary = headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && matches!(v.as_str(), "application/octet-stream" | "application/zip")).then(|| payload.to_vec());
    let body = String::from_utf8_lossy(payload).to_string();
    Some(Asked { method, target, headers, body, binary })
}

/// The push service's socket, as the web client's driver meets it: the
/// Engine.IO open, the `/fluid` namespace, `connect_document` answered
/// with `scopes`, each of our ops sequenced back to us, and the test's
/// frames (others' ops) passed on.
async fn socket(stream: TcpStream, seen: Arc<Mutex<Seen>>, sequence: Arc<AtomicI64>, scopes: &'static [&'static str]) {
    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else { return };
    let (say, mut said) = tokio::sync::mpsc::unbounded_channel::<String>();
    seen.lock().unwrap_or_else(|e| e.into_inner()).say = Some(say);
    if ws.send(Message::Text(r#"0{"sid":"fx-sid","upgrades":[],"pingInterval":25000,"pingTimeout":20000}"#.into())).await.is_err() {
        return;
    }
    loop {
        tokio::select! {
            m = ws.next() => {
                let Some(Ok(Message::Text(t))) = m else { return };
                let t = t.to_string();
                seen.lock().unwrap_or_else(|e| e.into_inner()).frames.push(t.clone());
                let reply = if t == "40/fluid," {
                    Some(r#"40/fluid,{"sid":"fx-ns"}"#.to_owned())
                } else if t.starts_with(r#"42/fluid,["connect_document""#) {
                    let user = json!({"id": "fx-me@fixture.example", "name": "Theo Hartley", "email": "alex@fixture.example", "oid": "fx-me"});
                    let info = json!({"clientId": CLIENT_ID, "checkpointSequenceNumber": CHECKPOINT, "claims": {"scopes": scopes, "user": user}});
                    Some(format!("42/fluid,{}", json!(["connect_document_success", info])))
                } else if t.starts_with(r#"42/fluid,["submitOp""#) {
                    let submit: Value = serde_json::from_str(&t["42/fluid,".len()..]).unwrap_or_default();
                    let contents = submit[2][0][0]["contents"].clone();
                    let n = sequence.fetch_add(1, Ordering::SeqCst) + 1;
                    let message = json!({"clientId": CLIENT_ID, "sequenceNumber": n, "contents": contents});
                    Some(format!("42/fluid,{}", json!(["op", "fx-doc", [message]])))
                } else {
                    None
                };
                if let Some(reply) = reply
                    && ws.send(Message::Text(reply)).await.is_err()
                {
                    return;
                }
            }
            s = said.recv() => {
                let Some(s) = s else { return };
                if s == CLOSE {
                    let _client_disconnected = ws.close(None).await;
                    return;
                }
                if ws.send(Message::Text(s)).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// A compact snapshot (`teams_core::notes::compact`) of a Loop page whose
/// canvas store [`STORE`] holds `chunk` as its text channel's content, at
/// sequence [`CHECKPOINT`].
fn snapshot(chunk: &Value) -> Vec<u8> {
    enum Item {
        Set(Vec<Item>),
        List(Vec<Item>),
        Str(String),
        Int(u32),
        Bytes(Vec<u8>),
    }
    fn s(v: &str) -> Item {
        Item::Str(v.to_owned())
    }
    fn node(name: &str, blob: Option<&str>, children: Vec<Item>) -> Item {
        let mut pairs = vec![s("name"), s(name)];
        if let Some(blob) = blob {
            pairs.extend([s("value"), s(blob)]);
        }
        pairs.extend([s("children"), Item::List(children)]);
        Item::Set(pairs)
    }
    fn blob(id: &str, data: &str) -> Item {
        Item::Set(vec![s("id"), s(id), s("data"), Item::Bytes(data.as_bytes().to_vec())])
    }
    fn put(item: &Item, out: &mut Vec<u8>) {
        match item {
            Item::Set(items) | Item::List(items) => {
                let (open, close) = if matches!(item, Item::Set(_)) { (51, 52) } else { (49, 50) };
                out.push(open);
                for i in items {
                    put(i, out);
                }
                out.push(close);
            }
            // Four-byte lengths and values, little-endian.
            Item::Str(v) => {
                out.push(16);
                out.extend((v.len() as u32).to_le_bytes());
                out.extend(v.as_bytes());
            }
            Item::Int(n) => {
                out.push(7);
                out.extend(n.to_le_bytes());
            }
            Item::Bytes(b) => {
                out.push(35);
                out.extend((b.len() as u32).to_le_bytes());
                out.extend(b);
            }
        }
    }
    let content = node("content", None, vec![node("header", Some("b-header"), vec![])]);
    let text = node("text", None, vec![content]);
    let store = node(STORE, None, vec![node(".component", Some("b-component"), vec![]), node(".channels", None, vec![text])]);
    let app = node(".app", None, vec![node(".channels", None, vec![store])]);
    let component = json!({"pkg": "[\"@fluidx/loop-page-container\",\"LoopCanvasComponentSingleton\"]"}).to_string();
    let top = Item::Set(vec![
        s("lsn"),
        Item::Int(CHECKPOINT as u32),
        s("snapshot"),
        Item::Set(vec![s("treeNodes"), Item::List(vec![app])]),
        s("blobs"),
        Item::List(vec![blob("b-component", &component), blob("b-header", &chunk.to_string())]),
    ]);
    let mut out = Vec::new();
    put(&top, &mut out);
    out
}

#[test]
fn the_stub_snapshot_reads_back_as_its_page() {
    let chunk = teams_rune::call::scenes::fixture_notes_chunk();
    let text = teams_core::notes::text_from_snapshot(&snapshot(&chunk)).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!((text.store.as_str(), text.sequence), (STORE, CHECKPOINT));
    assert_eq!(text.doc.plain_text(), teams_core::notes::Doc::from_chunk(&chunk).map(|d| d.plain_text()).unwrap_or_default());
    let file = teams_core::api::client::LoopFile::from_link(&notes_link()).unwrap_or_else(|| panic!("the link names its container"));
    assert_eq!((file.drive_id.as_str(), file.item_id.as_str()), (DRIVE, ITEM));
}
