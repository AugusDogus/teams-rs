use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde_json::json;

use crate::api::gate::{Change, Mode, Refused};
use crate::api::models::{EmojiCatalog, MessagesPage, FetchUsersResponse, Message, MessagesResponse, UpdatesResponse};
use crate::auth::TokenManager;
use crate::consts;

#[cfg(not(target_arch = "wasm32"))]
mod apps;
mod bots;
pub use bots::{BotIcon, BotProfile};
mod people;
pub use people::{OrgChart, OrgPerson, PeopleCard, PersonRef, RES_PEOPLE_CARDS};

/// A non-success HTTP response with any raw HTML stripped from its detail.
#[derive(Debug)]
pub struct HttpStatusError {
    pub kind: String,
    pub status: reqwest::StatusCode,
    pub detail: String,
    pub html: bool,
}

impl HttpStatusError {
    pub fn from_response(kind: impl Into<String>, status: reqwest::StatusCode, body: &str) -> Self {
        let kind = kind.into();
        if looks_like_html(body) {
            Self { kind, status, detail: extract_html_refs(body).unwrap_or_default(), html: true }
        } else {
            Self { kind, status, detail: truncate_plain(body), html: false }
        }
    }
}

impl std::fmt::Display for HttpStatusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.html {
            if self.detail.is_empty() {
                write!(f, "{} returned HTTP {}", self.kind, self.status)
            } else {
                write!(f, "{} returned HTTP {} ({})", self.kind, self.status, self.detail)
            }
        } else if self.detail.is_empty() {
            write!(f, "{} returned HTTP {}", self.kind, self.status)
        } else {
            write!(f, "{} returned {}: {}", self.kind, self.status, self.detail)
        }
    }
}

impl std::error::Error for HttpStatusError {}

/// Whether `body` looks like an HTML/XHTML error page (e.g. an Azure Front Door
/// 502/503/504 page) rather than a structured API response.
pub fn looks_like_html(body: &str) -> bool {
    let trimmed = body.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    let head: String = trimmed.chars().take(512).collect();
    let lower = head.to_ascii_lowercase();
    lower.starts_with("<!doctype")
        || lower.starts_with("<html")
        || lower.starts_with("<head")
        || lower.starts_with("<body")
        || lower.starts_with("<title")
        || lower.starts_with("<?xml")
        || lower.contains("<!doctype html")
        || lower.contains("<html")
        || lower.contains("</html>")
        || lower.contains("<body")
}

/// Extract safe Azure Front Door / edge reference identifiers (`Ref A`, `Ref B`)
/// from an HTML error page without keeping any markup.
pub fn extract_html_refs(body: &str) -> Option<String> {
    let mut parts = Vec::new();
    for label in ["Ref A:", "Ref B:"] {
        if let Some(value) = extract_ref_value(body, label) {
            parts.push(format!("{label} {value}"));
        }
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

fn extract_ref_value(body: &str, label: &str) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    let at = lower.find(&label.to_ascii_lowercase())?;
    let rest = body.get(at + label.len()..)?.trim_start();
    let token: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
        .take(48)
        .collect();
    (!token.is_empty()).then_some(token)
}

/// A transport failure while fetching a chat page or the sidebar. Decoding
/// JSON happens after the transfer, so malformed payloads are not retried.
pub fn interrupted_chat_read(error: &anyhow::Error) -> bool {
    error.downcast_ref::<reqwest::Error>().is_some_and(|e| {
        #[cfg(not(target_arch = "wasm32"))]
        if e.is_connect() {
            return true;
        }
        e.is_timeout() || e.is_request() || e.is_body() || e.is_decode()
    })
}

/// Whether an HTTP status indicates a transient upstream/gateway outage.
pub fn transient_http_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 502 | 503 | 504)
}

/// A transient failure on an idempotent chat read: transport drop/timeout or
/// upstream 502 / 503 / 504 gateway response.
pub fn transient_chat_read(error: &anyhow::Error) -> bool {
    interrupted_chat_read(error)
        || error.downcast_ref::<HttpStatusError>().is_some_and(|e| transient_http_status(e.status))
}

/// Replay idempotent GETs with the original cursor: `/updates` polls retry
/// transient 502/503/504 and network failures with short backoff; message
/// reads retry an interrupted transfer once.
async fn chat_get(kind: &str, get: impl Fn() -> reqwest::RequestBuilder) -> Result<String> {
    let is_updates = kind == "updates";
    let backoffs: &[std::time::Duration] = if is_updates {
        &[std::time::Duration::from_millis(300), std::time::Duration::from_millis(900)]
    } else {
        &[std::time::Duration::ZERO]
    };
    let read = || async {
        let resp = get().send().await.map_err(reqwest::Error::without_url)
            .with_context(|| format!("{kind} request failed"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_else(|e| e.without_url().to_string());
            return Err(HttpStatusError::from_response(format!("{kind} request"), status, &text).into());
        }
        resp.text().await.map_err(reqwest::Error::without_url)
            .with_context(|| format!("reading {kind} body"))
    };
    let mut attempt = 0;
    loop {
        match read().await {
            Err(e) if attempt < backoffs.len() && if is_updates { transient_chat_read(&e) } else { interrupted_chat_read(&e) } => {
                let delay = backoffs[attempt];
                attempt += 1;
                log::debug!(
                    "transient {kind} GET failure (attempt {attempt}/{}), retrying in {} ms: {e:#}",
                    backoffs.len() + 1,
                    delay.as_millis()
                );
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
            }
            result => return result,
        }
    }
}

/// Thin async client over the Teams middle-tier REST APIs.
/// Debug trace of every request (`RUST_LOG=teams_client::api=debug`).
/// `s` as one path segment of a URL: everything but unreserved
/// characters percent-encoded (a file name with spaces or `#`).
fn encode_path_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// A meeting to put on the calendar. Times are wall-clock in `time_zone`
/// (an IANA name), as the official client sends them; an all-day meeting
/// runs from midnight on its first day to midnight after its last.
pub struct NewEvent {
    pub subject: String,
    pub start: chrono::NaiveDateTime,
    pub end: chrono::NaiveDateTime,
    pub time_zone: String,
    pub all_day: bool,
    /// Each attendee's address and name.
    pub required: Vec<(String, String)>,
    pub optional: Vec<(String, String)>,
    pub location: String,
    pub body_html: String,
    /// A Teams meeting, with a join link.
    pub online: bool,
    /// "free", "tentative", "busy", "oof", "workingElsewhere".
    pub show_as: String,
    /// Minutes before the start, or no reminder.
    pub reminder: Option<i64>,
    pub categories: Vec<String>,
    pub private: bool,
    /// Graph's `recurrence` object, for a series.
    pub recurrence: Option<serde_json::Value>,
    pub response_requested: bool,
    pub hide_attendees: bool,
    pub allow_new_time_proposals: bool,
    /// Which of our calendars; the default when `None`.
    pub calendar_id: Option<String>,
}

/// A reminder Exchange holds for an event of ours.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphReminder {
    pub event_id: String,
    pub subject: String,
    pub location: String,
    pub start: chrono::DateTime<chrono::Utc>,
    pub fire: chrono::DateTime<chrono::Utc>,
}

/// One person's free/busy over a window, at fixed steps: a digit per step
/// (0 free, 1 tentative, 2 busy, 3 out of office, 4 working elsewhere).
#[derive(Clone, Debug)]
pub struct ScheduleView {
    pub email: String,
    pub view: String,
}

pub(crate) enum GraphBody {
    Json(serde_json::Value),
    Bytes(Vec<u8>),
    None,
}

/// Channels known to be classic (no threads modality), in the cache dir.
const CLASSIC_CHANNELS_FILE: &str = "classic-channels.json";

/// The browser the web client runs in, for services that turn away a
/// request without a browser-shaped User-Agent (AMS, OWA).
const BROWSER_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/152.0.0.0 Safari/537.36 Edg/152.0.0.0";

fn trace_request(method: &str, url: &str) {
    let delta = if url.contains("syncState=") { " [delta]" } else { "" };
    log::debug!(target: "teams_client::api", "{method} {}{delta}", url.split('?').next().unwrap_or(url));
}

#[derive(Clone)]
pub struct TeamsClient {
    http: reqwest::Client,
    tokens: Arc<TokenManager>,
    /// Channels the service refuses the threaded-posts query for ("undefined
    /// modality": classic channels, whose roots page carries their replies).
    /// Shared across clones, so each is asked only once.
    classic_channels: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// This run's OWA session id, sent with every OWA call as the web
    /// client sends its own.
    owa_session: uuid::Uuid,
    /// Whether this client may change what the service holds (see
    /// [`crate::api::gate`]).
    mode: Mode,
    /// Where the meeting notes' services are.
    notes_at: NotesAt,
    #[cfg(feature = "test-service")]
    test_service: Option<Arc<str>>,
}

/// Where a client reaches the meeting notes' services: the collab
/// service's meeting contents, a Loop page's op stream and its socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotesAt {
    /// The service's own hosts, over TLS.
    Service,
    /// A stub on this machine's loopback at this port, over plain HTTP
    /// and WebSocket (tests, which never reach the service).
    #[cfg(not(target_arch = "wasm32"))]
    Loopback(u16),
}

/// The SharePoint host a file link is on (`x.sharepoint.com`, or a
/// OneDrive's `x-my.sharepoint.com`). A link anywhere else is refused, so
/// no token is ever asked for, or sent to, another host.
pub fn sharepoint_host(url: &str) -> Result<String> {
    let host = url.strip_prefix("https://").and_then(|u| u.split(['/', '?', '#']).next()).unwrap_or_default().to_ascii_lowercase();
    if !host.ends_with(".sharepoint.com") || host.split('.').any(|label| label.is_empty() || !label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        bail!("not a SharePoint or OneDrive link (https://….sharepoint.com/…): {url}");
    }
    Ok(host)
}

/// Percent-encode a conversation id for use as a path segment
/// (`19:...@thread.v2` -> `19%3A...%40thread.v2`).
fn encode_conv_id(id: &str) -> String {
    let mut out = String::with_capacity(id.len() + 8);
    for c in id.chars() {
        match c {
            ':' => out.push_str("%3A"),
            '@' => out.push_str("%40"),
            ' ' => out.push_str("%20"),
            _ => out.push(c),
        }
    }
    out
}

/// A container's latest snapshot, and the epoch its op stream is on.
pub struct LoopSnapshot {
    pub bytes: Vec<u8>,
    pub epoch: Option<String>,
}

/// A joined container session: what its socket is told (see
/// [`crate::notes::socket`]).
#[derive(Debug, Clone)]
pub struct LoopSession {
    pub socket_host: String,
    /// Where the socket connects (`wss://<socket_host>/socket.io/…`).
    pub socket_url: String,
    pub document_id: String,
    pub tenant_id: String,
    pub token: String,
    pub epoch: Option<String>,
    /// Whether the joining client may write the page: its leave, or the
    /// gate's refusal (an observer's), when the socket follows the page
    /// for reading only.
    pub write: std::result::Result<crate::api::LoopWrite, Refused>,
}

/// A Loop page as a drive item: where its Fluid container is served from.
#[derive(Debug, Clone)]
pub struct LoopFile {
    pub host: String,
    pub drive_id: String,
    pub item_id: String,
    pub name: String,
    /// The sharing link the access comes through.
    pub share_link: String,
}

impl LoopFile {
    /// The container a Loop sharing link names, read from the link itself
    /// (captured 2026-10-07): its `nav` parameter, percent-encoded base64
    /// of a query string, carries the drive (`d`) and item (`f`) the web
    /// client opens the container with, so no share lookup is needed.
    /// None when the link carries no such ids.
    pub fn from_link(link: &str) -> Option<LoopFile> {
        use base64::Engine as _;
        let host = link.split('/').nth(2).filter(|h| !h.is_empty())?.to_string();
        let query = link.split_once('?')?.1;
        let nav = query.split('&').find_map(|p| p.strip_prefix("nav="))?;
        let nav = crate::util::percent_decode(nav);
        let nav = base64::engine::general_purpose::STANDARD_NO_PAD.decode(nav.trim_end_matches('=')).ok()?;
        let nav = String::from_utf8(nav).ok()?;
        let field = |name: &str| {
            nav.split('&')
                .find_map(|p| p.strip_prefix(name).and_then(|p| p.strip_prefix('=')))
                .map(crate::util::percent_decode)
                .filter(|v| !v.is_empty())
        };
        Some(LoopFile {
            host,
            drive_id: field("d")?,
            item_id: field("f")?,
            name: String::new(),
            share_link: link.to_string(),
        })
    }
}

#[cfg(target_arch = "wasm32")]
impl TeamsClient {
    pub async fn fetch_download(&self, _: &str, _: &str, _: u64, _: u64) -> Result<Vec<u8>> {
        bail!("File downloads require the desktop app")
    }

    pub async fn download_to_file(&self, _: &str, _: &std::path::Path) -> Result<u64> {
        bail!("File downloads require the desktop app")
    }
}

impl TeamsClient {
    /// The client of the app the user works in: every write goes.
    pub fn new(tokens: Arc<TokenManager>) -> Self {
        Self::with_mode(tokens, Mode::Live)
    }

    /// A client for a copy beside the live app (an observer): it reads
    /// everything, and refuses every write, before any request, but those
    /// to messages in the notes chat ([`crate::api::gate::NOTES_CONV`]).
    pub fn new_observer(tokens: Arc<TokenManager>) -> Self {
        Self::with_mode(tokens, Mode::Observer)
    }

    pub fn with_mode(tokens: Arc<TokenManager>, mode: Mode) -> Self {
        Self {
            http: reqwest::Client::new(),
            tokens,
            // Remembered across launches: a classic channel refuses the
            // threads query every time, so ask it once ever.
            classic_channels: Arc::new(std::sync::Mutex::new(crate::store::load(CLASSIC_CHANNELS_FILE).unwrap_or_default())),
            owa_session: uuid::Uuid::new_v4(),
            mode,
            notes_at: NotesAt::Service,
            #[cfg(feature = "test-service")]
            test_service: None,
        }
    }

    /// A synthetic identity on a test's loopback HTTP server. The same
    /// listener doubles as a mandatory proxy so absolute links and other
    /// hosts cannot escape the fixture. No session or cache is loaded.
    #[cfg(all(feature = "test-service", not(target_arch = "wasm32")))]
    pub fn test_service(port: u16, mode: Mode) -> Result<Self> {
        let base = format!("http://127.0.0.1:{port}");
        let http = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(&base)?)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .context("building the loopback Teams client")?;
        let session = crate::auth::Session {
            refresh_token: String::new(),
            tenant_id: "fx-tenant".into(),
            user_id: "fx-me".into(),
            display_name: Some("Theo Hartley".into()),
        };
        Ok(Self {
            http,
            tokens: Arc::new(TokenManager::fixed(session, "fx-token")),
            classic_channels: Default::default(),
            owa_session: uuid::Uuid::new_v4(),
            mode,
            notes_at: NotesAt::Loopback(port),
            test_service: Some(base.into()),
        })
    }

    fn api_base(&self) -> &str {
        #[cfg(feature = "test-service")]
        if let Some(base) = &self.test_service {
            return base;
        }
        consts::API_BASE
    }

    /// This client with the meeting notes' services (the collab service's
    /// meeting contents, a Loop page's op stream and its socket) on a stub
    /// at `127.0.0.1:port`, over plain HTTP and WebSocket: for tests, which
    /// never reach the service. Every other request the client makes goes
    /// to the stub as its proxy, which refuses it, so nothing the client
    /// asks leaves this machine.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_notes_stub(mut self, port: u16) -> Result<Self> {
        let stub = reqwest::Proxy::all(format!("http://127.0.0.1:{port}")).context("the notes stub as the client's proxy")?.no_proxy(reqwest::NoProxy::from_string("127.0.0.1"));
        self.http = reqwest::Client::builder().proxy(stub).build().context("building the client for the notes stub")?;
        self.notes_at = NotesAt::Loopback(port);
        Ok(self)
    }

    /// Whether this client may change what the service holds.
    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// The write gate, called by every method that changes the service
    /// before it makes any request: `what` (a phrase, "sending a message")
    /// goes when the mode permits `change`, and is otherwise logged and
    /// refused with a [`Refused`].
    pub(crate) fn write_guard(&self, what: &'static str, change: Change<'_>) -> Result<()> {
        self.gate(what, change).map_err(Into::into)
    }

    /// [`Self::write_guard`]'s judgement, its refusal as itself.
    fn gate(&self, what: &'static str, change: Change<'_>) -> std::result::Result<(), Refused> {
        let Some(refused) = self.mode.refusal(what, change) else { return Ok(()) };
        log::warn!("write gate: {refused}");
        Err(refused)
    }

    /// Leave to edit a Loop page through its op stream, which submits no
    /// op without it ([`crate::notes::socket`]): the write gate's, so an
    /// observer is refused before anything is typed or sent.
    pub fn loop_write(&self) -> std::result::Result<crate::api::LoopWrite, Refused> {
        self.gate("editing the meeting's notes", Change::Other).map(|()| crate::api::LoopWrite::granted())
    }

    /// Where the collab service's meeting contents are asked.
    fn collab_base(&self) -> String {
        match self.notes_at {
            NotesAt::Service => consts::API_BASE.to_string(),
            #[cfg(not(target_arch = "wasm32"))]
            NotesAt::Loopback(port) => format!("http://127.0.0.1:{port}"),
        }
    }

    /// Where a Loop page's op stream on `host` is asked.
    fn op_stream_base(&self, host: &str) -> String {
        match self.notes_at {
            NotesAt::Service => format!("https://{host}"),
            #[cfg(not(target_arch = "wasm32"))]
            NotesAt::Loopback(port) => format!("http://127.0.0.1:{port}"),
        }
    }

    /// Where a joined session's socket on `host` connects.
    fn notes_socket_url(&self, host: &str) -> String {
        match self.notes_at {
            NotesAt::Service => format!("wss://{host}/socket.io/?EIO=4&transport=websocket"),
            #[cfg(not(target_arch = "wasm32"))]
            NotesAt::Loopback(port) => format!("ws://127.0.0.1:{port}/socket.io/?EIO=4&transport=websocket"),
        }
    }

    fn note_classic_channel(&self, channel_id: &str) {
        if let Ok(mut c) = self.classic_channels.lock() {
            if c.insert(channel_id.to_string()) {
                crate::store::save(CLASSIC_CHANNELS_FILE, &*c);
            }
        }
    }

    pub fn tokens(&self) -> &Arc<TokenManager> {
        &self.tokens
    }

    /// Fetch the sidebar: recent chats, joined teams, and channels.
    ///
    /// Without a sync token this is a cold boot (epoch 0) returning the full
    /// list. With the `metadata.syncToken` of a previous response it's a
    /// delta: only the chats/teams that changed since, and no folder tree.
    /// The web client cold-boots once per page load and polls with deltas.
    /// The cold-boot `/updates` payload as text (probes; fields we don't
    /// model yet).
    pub async fn list_updates_raw(&self) -> Result<String> {
        let token = self.tokens.token(consts::RES_CSA).await?;
        use base64::Engine as _;
        let sync = base64::engine::general_purpose::STANDARD.encode(r#"{"ColdBootTimeEpoch":0,"ChatServiceSyncToken":""}"#);
        let url = format!(
            "{}/api/csa/{}/api/v3/teams/users/me/updates?isPrefetch=false&enableMembershipSummary=true&supportsAdditionalSystemGeneratedFolders=true&supportsSliceItems=true&enableEngageCommunities=true",
            self.api_base(),
            consts::REGION
        );
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .header("x-ms-region", consts::REGION)
            .header("x-ms-migration", "True")
            .header("x-ms-synctoken", sync)
            .send()
            .await
            .context("updates request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading updates body")?;
        if !status.is_success() {
            return Err(HttpStatusError::from_response("updates", status, &text).into());
        }
        Ok(text)
    }

    pub async fn list_updates(&self, sync_token: Option<&str>) -> Result<UpdatesResponse> {
        let token = self.tokens.token(consts::RES_CSA).await?;
        use base64::Engine as _;
        let sync = match sync_token {
            // Already the base64 `{"ChatServiceSyncToken": ...}` the server handed us.
            Some(t) => t.to_string(),
            None => base64::engine::general_purpose::STANDARD
                .encode(r#"{"ColdBootTimeEpoch":0,"ChatServiceSyncToken":""}"#),
        };
        let url = format!(
            "{}/api/csa/{}/api/v3/teams/users/me/updates\
             ?isPrefetch=false&enableMembershipSummary=true\
             &supportsAdditionalSystemGeneratedFolders=true&supportsSliceItems=true\
             &enableEngageCommunities=true",
            self.api_base(),
            consts::REGION
        );
        trace_request("GET", &url);
        let text = chat_get("updates", || {
            self.http.get(&url)
                .bearer_auth(&token)
                .header("behavioroverride", "redirectAs404")
                .header("x-ms-region", consts::REGION)
                .header("x-ms-migration", "True")
                .header("x-ms-synctoken", &sync)
                .header("Accept", "application/json")
        }).await?;
        serde_json::from_str(&text).context("parsing updates response")
    }

    /// Fetch recent messages for a conversation, newest last.
    pub async fn get_messages(&self, conv_id: &str, page_size: u32) -> Result<Vec<Message>> {
        Ok(self.get_messages_page(conv_id, page_size).await?.messages)
    }

    /// Like [`Self::get_messages`], also returning the sync URL for deltas.
    pub async fn get_messages_page(&self, conv_id: &str, page_size: u32) -> Result<MessagesPage> {
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages\
             ?view=msnp24Equivalent|supportsMessageProperties&pageSize={}&startTime=1",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
            page_size
        );
        self.get_messages_url(&url).await
    }

    /// The web client's chat jump. The timestamp is the numeric message ID.
    /// The service may return neighbors even if the original is unavailable.
    pub async fn get_messages_around(&self, conv_id: &str, timestamp: i64) -> Result<MessagesPage> {
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages/epochTimeStamp/{timestamp}\
             ?pageSize=42&direction=BIDIRECTIONAL&includeMetadata=true&locationType=Primary",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
        );
        self.get_messages_url(&url).await
    }

    /// Only what changed since a previous page: `sync_url` is the
    /// `_metadata.syncState` of that page (verbatim, as the web client does).
    pub async fn get_messages_delta(&self, sync_url: &str) -> Result<MessagesPage> {
        self.get_messages_url(sync_url).await
    }

    async fn get_messages_url(&self, url: &str) -> Result<MessagesPage> {
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        trace_request("GET", url);
        let text = chat_get("messages", || {
            self.http.get(url)
                .bearer_auth(&token)
                .header("behavioroverride", "redirectAs404")
                .header("Accept", "application/json")
        }).await?;
        let mut parsed: MessagesResponse =
            serde_json::from_str(&text).context("parsing messages response")?;
        // API returns newest first; present oldest first for a chat transcript.
        parsed.messages.reverse();
        let metadata = parsed.metadata.unwrap_or_default();
        Ok(MessagesPage {
            messages: parsed.messages,
            sync_state: metadata.sync_state,
            backward_link: metadata.backward_link,
        })
    }

    /// Fetch a public (unauthenticated) asset, e.g. Teams CDN emoji artwork.
    pub async fn fetch_public(&self, url: &str) -> Result<Vec<u8>> {
        trace_request("GET", url);
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .context("public asset request failed")?;
        let status = resp.status();
        if !status.is_success() {
            bail!("public asset fetch returned {status} for {url}");
        }
        Ok(resp.bytes().await.context("reading asset body")?.to_vec())
    }

    /// What a page is, for a link preview: the `urlp/v1/url/info` call the
    /// official client makes when a URL is composed. Returns
    /// `(title, description, thumbnail url)`.
    pub async fn url_info(&self, url: &str) -> Result<(String, String, String)> {
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let req_url = format!("https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/url/info?url={}", urlencode(url));
        trace_request("GET", &req_url);
        let resp = self
            .http
            .get(&req_url)
            .bearer_auth(token)
            .send()
            .await
            .context("url info request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading url info response")?;
        if !status.is_success() {
            bail!("url info returned {status}: {}", truncate(&text));
        }
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing url info")?;
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        Ok((s("title"), s("description"), s("thumbnail")))
    }

    /// A link preview's picture, through the service's thumbnail rendition
    /// (`urlp/v1/{me}/url/image/Thumbnail`) as the official client draws it.
    pub async fn fetch_link_thumbnail(&self, picture_url: &str) -> Result<Vec<u8>> {
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let me = self.tokens.user_id().await;
        let req_url = format!(
            "https://us-prod.asyncgw.teams.microsoft.com/urlp/v1/{me}/url/image/Thumbnail?url={}",
            urlencode(picture_url)
        );
        trace_request("GET", &req_url);
        let resp = self
            .http
            .get(&req_url)
            .bearer_auth(token)
            .send()
            .await
            .context("link thumbnail request failed")?;
        let status = resp.status();
        if !status.is_success() {
            bail!("link thumbnail returned {status}");
        }
        Ok(resp.bytes().await.context("reading link thumbnail")?.to_vec())
    }

    /// Per-member read positions for a thread. Returns `(mri, read_until_ms)`
    /// where `read_until_ms` is the timestamp of the newest message that member
    /// has consumed (messages whose numeric id is `<= read_until_ms` are read).
    pub async fn get_consumption_horizons(&self, conv_id: &str) -> Result<Vec<(String, i64)>> {
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/threads/{}/consumptionhorizons",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
        );
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .header("Accept", "application/json")
            .send()
            .await
            .context("consumption-horizons request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading horizons body")?;
        if !status.is_success() {
            bail!("consumption-horizons returned {status}: {}", truncate(&text));
        }
        let parsed: crate::api::models::ConsumptionHorizonsResponse =
            serde_json::from_str(&text).context("parsing consumption horizons")?;
        Ok(parsed
            .consumptionhorizons
            .into_iter()
            .filter_map(|h| {
                let ms = h.consumptionhorizon.split(';').next()?.parse::<i64>().ok()?;
                Some((h.id, ms))
            })
            .collect())
    }

    /// Exchange our AAD token for a Skype token (the `x-skypetoken` the calling
    /// plane authenticates with) and the calling endpoint URLs. `POST
    /// /api/authsvc/v1.0/authz` with an `api.spaces.skype.com` bearer, empty
    /// body. See docs/native-calling.md.
    pub async fn authorize_calling(&self) -> Result<crate::api::models::CallingAuth> {
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!("{}/api/authsvc/v1.0/authz", self.api_base());
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("Origin", consts::ORIGIN)
            .header("Content-Length", "0")
            .send()
            .await
            .context("authz (skype token) request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading authz body")?;
        if !status.is_success() {
            bail!("authz returned {status}: {}", truncate(&text));
        }
        let parsed: crate::api::models::AuthzResponse =
            serde_json::from_str(&text).context("parsing authz response")?;
        let skype_token = parsed
            .tokens
            .and_then(|t| t.skype_token)
            .context("authz response had no skypeToken")?;
        Ok(crate::api::models::CallingAuth {
            skype_token,
            call_controller_url: parsed
                .region_gtms
                .as_ref()
                .and_then(|g| g.calling_call_controller_service_url.clone()),
            call_store_url: parsed
                .region_gtms
                .and_then(|g| g.calling_call_store_url),
        })
    }

    /// Mark a conversation read up to `last_message_id`: the web client PUTs
    /// `"<id>;<now ms>;<id>"` as the `consumptionhorizon` property when a chat
    /// is open (this is what "read receipts" means to other clients).
    pub async fn set_consumption_horizon(&self, conv_id: &str, last_message_id: i64) -> Result<()> {
        self.write_guard("marking a chat read", Change::Read(conv_id))?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/properties?name=consumptionhorizon",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id)
        );
        let now_ms = chrono::Utc::now().timestamp_millis();
        let body = serde_json::json!({ "consumptionhorizon": format!("{last_message_id};{now_ms};{last_message_id}") });
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("consumption horizon request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("consumption horizon returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Edit one of our messages in place: PUT the new HTML over the old id.
    /// `properties` become the message's (see `util::edit_properties`):
    /// what it had and isn't named there is gone.
    pub async fn edit_message(&self, conv_id: &str, message_id: &str, html: &str, properties: serde_json::Value, ams_ids: &[String]) -> Result<()> {
        self.write_guard("editing a message", Change::OnMessage { conv: conv_id, id: message_id })?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let user_id = self.tokens.user_id().await;
        let display_name = self.tokens.display_name().await.unwrap_or_default();
        let mut body = serde_json::json!({
            "content": html,
            "messagetype": "RichText/Html",
            "contenttype": "Text",
            "imdisplayname": display_name,
            "from": format!("8:orgid:{user_id}"),
            "properties": properties,
        });
        // The pictures the edited message shows, as a send names them.
        if !ams_ids.is_empty() {
            body["amsreferences"] = serde_json::json!(ams_ids);
        }
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages/{}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
            message_id
        );
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("edit request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("edit returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// One message of ours edited to force no colour on its text or behind
    /// it (see [`crate::util::without_forced_colors`]): its markup as the
    /// service holds it with those taken out, and everything else it had
    /// sent back with it. False when it forced none. Refused, with nothing
    /// sent, for a message with pictures (an edit names them by ids that
    /// are not worked out here) and where the words would come out other
    /// than they were.
    pub async fn remove_forced_colors(&self, conv_id: &str, message_id: &str) -> Result<bool> {
        let msgs = self.get_messages(conv_id, 200).await?;
        let msg = msgs.iter().find(|m| m.id == message_id).context("the message is not among the conversation's newest 200")?;
        let content = msg.content.as_deref().unwrap_or_default();
        let cleaned = crate::util::without_forced_colors(content);
        if cleaned == content {
            return Ok(false);
        }
        if content.match_indices("<img").any(|(at, _)| !content[at..].split('>').next().is_some_and(|tag| tag.contains("schema.skype.com/Emoji") || tag.contains("schema.skype.com/CustomEmoji"))) {
            bail!("the message has pictures, which this cannot keep: edit the message and save it instead");
        }
        if crate::util::html_to_text(&cleaned) != crate::util::html_to_text(content) {
            bail!("taking the colours out would change the message's words: nothing was sent");
        }
        let held = msg.properties.as_ref().and_then(|p| p.as_object());
        let mut properties = crate::util::kept_properties(msg.properties.as_ref());
        for key in ["links", "mentions"] {
            let value = held.and_then(|held| held.get(key)).cloned().unwrap_or_else(|| serde_json::Value::String("[]".into()));
            properties.insert(key.into(), value);
        }
        let properties = crate::util::with_quoted_messages(serde_json::Value::Object(properties), &cleaned);
        self.edit_message(conv_id, message_id, &cleaned, properties, &[]).await?;
        Ok(true)
    }

    /// Remove our reaction `key` from a message. DELETE is what official
    /// clients do; a PUT of value 0 leaves a phantom entry they keep showing.
    pub async fn delete_reaction(&self, conv_id: &str, message_id: &str, key: &str) -> Result<()> {
        self.write_guard("removing a reaction", Change::OnMessage { conv: conv_id, id: message_id })?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages/{}/properties?name=emotions",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
            message_id
        );
        let body = serde_json::json!({ "emotions": { "key": key } });
        trace_request("DELETE", &url);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("reaction delete failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("reaction delete returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Add (`on = true`) or remove our reaction `key` on a message. Adding
    /// PUTs the `emotions` property with the key and the click's timestamp;
    /// removal goes through [`Self::delete_reaction`].
    /// Set one property on a message: `PUT .../messages/{id}/properties?name=<name>`
    /// with `{ "<name>": value }`, the shape the official client uses for
    /// reactions and for the activity feed's read marks.
    pub async fn set_message_property(&self, conv_id: &str, message_id: &str, name: &str, value: serde_json::Value) -> Result<()> {
        self.write_guard("setting a message's property", Change::OnMessage { conv: conv_id, id: message_id })?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages/{}/properties?name={name}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
            message_id
        );
        let body = serde_json::json!({ name: value });
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("message property request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("message property {name} returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Mark an activity feed row read: `isread` "true" on its message, as
    /// the official client does when the row is opened.
    pub async fn mark_activity_read(&self, message_id: &str) -> Result<()> {
        self.mark_feed_read("48:notifications", message_id).await
    }

    /// Mark a row of one of the feeds (`48:notifications`, `48:mentions`)
    /// read.
    pub async fn mark_feed_read(&self, feed: &str, message_id: &str) -> Result<()> {
        self.set_message_property(feed, message_id, "isread", serde_json::Value::from("true")).await
    }

    /// The feed's consumption horizon, as the official client sets it when
    /// Activity opens: `<newest id>;<now>;<newest's clump item>`.
    pub async fn set_activity_horizon(&self, newest_id: &str, newest_ref: &str) -> Result<()> {
        let now = chrono::Utc::now().timestamp_millis();
        self.set_conversation_property(
            "48:notifications",
            "consumptionhorizon",
            serde_json::Value::from(format!("{newest_id};{now};{newest_ref}")),
        )
        .await
    }

    pub async fn set_reaction(&self, conv_id: &str, message_id: &str, key: &str, on: bool) -> Result<()> {
        self.write_guard("reacting to a message", Change::OnMessage { conv: conv_id, id: message_id })?;
        if !on {
            return self.delete_reaction(conv_id, message_id, key).await;
        }
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages/{}/properties?name=emotions",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
            message_id
        );
        let body = serde_json::json!({ "emotions": { "key": key, "value": chrono::Utc::now().timestamp_millis() } });
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("reaction request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("reaction request returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    // ---- Presence (`/ups`) ----

    async fn ups_put(&self, path: &str, body: Option<serde_json::Value>) -> Result<()> {
        self.write_guard("changing your presence", Change::Other)?;
        let token = self.tokens.token(consts::RES_PRESENCE).await?;
        let url = format!("{}/ups/noam/v1/{}", self.api_base(), path);
        trace_request("PUT", &url);
        let mut req = self.http.put(&url).bearer_auth(token);
        req = match body {
            Some(b) => req.json(&b),
            // The official client resets with an empty PUT (no body at all).
            None => req.header("Content-Length", "0"),
        };
        let resp = req.send().await.context("presence request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("presence request {path} returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Register this client as a presence endpoint, keyed by the trouter
    /// endpoint id, so the service counts us as online: its activity is
    /// reported by "Transport" (the live trouter connection), and without
    /// an endpoint the account reads as Away no matter what availability
    /// was forced. The web client PUTs this right after registering with
    /// trouter, and again when its activity changes (a call).
    pub async fn register_presence_endpoint(&self, endpoint_id: &str, availability: &str, activity: &str) -> Result<()> {
        self.write_guard("registering this copy as a presence endpoint", Change::Other)?;
        let token = self.tokens.token(consts::RES_PRESENCE).await?;
        let url = format!("{}/ups/noam/v1/me/endpoints/", self.api_base());
        let body = serde_json::json!({
            "id": endpoint_id,
            "availability": availability,
            "activity": activity,
            "activityReporting": "Transport",
            "deviceType": "Web",
        });
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .header("x-ms-endpoint-id", endpoint_id)
            .json(&body)
            .send()
            .await
            .context("presence endpoint request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("presence endpoint returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Presence for a batch of users (`8:orgid:…` MRIs), ours included.
    /// Subscribe to people's presence, as the web client does (captured
    /// 2026-09-22): the service then pushes each change to our callback
    /// root's `unifiedPresenceService` path. `purge` drops what was
    /// subscribed before.
    pub async fn subscribe_presence(&self, endpoint_id: &str, trouter_surl: &str, mris: &[String], purge: bool) -> Result<()> {
        if mris.is_empty() {
            return Ok(());
        }
        let token = self.tokens.token(consts::RES_PRESENCE).await?;
        let url = format!("{}/ups/noam/v1/pubsub/subscriptions/{endpoint_id}", self.api_base());
        let body = json!({
            "trouterUri": format!("{}/unifiedPresenceService", trouter_surl.trim_end_matches('/')),
            "shouldPurgePreviousSubscriptions": purge,
            "subscriptionsToAdd": mris.iter().map(|m| json!({"mri": m, "source": "ups"})).collect::<Vec<_>>(),
            "subscriptionsToRemove": []
        });
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            // The service turns the request away without these (400).
            .header("x-ms-client-user-agent", "Teams-V2-Web")
            .header("x-ms-client-type", "cdlworker")
            .header("x-ms-endpoint-id", endpoint_id)
            .header("x-ms-client-caller", "presence-sync-strategy:TrouterStateChanged")
            .header("x-ms-client-version", "1415/26080200616")
            .header("x-ms-session-id", uuid::Uuid::new_v4().to_string())
            .header("x-ms-correlation-id", uuid::Uuid::new_v4().to_string())
            .json(&body)
            .send()
            .await
            .context("presence subscription request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("presence subscription returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    pub async fn get_presence(&self, mris: &[String]) -> Result<Vec<crate::api::models::PresenceEntry>> {
        let token = self.tokens.token(consts::RES_PRESENCE).await?;
        let url = format!("{}/ups/noam/v1/presence/getpresence/", self.api_base());
        trace_request("POST", &url);
        let body: Vec<serde_json::Value> = mris.iter().map(|m| serde_json::json!({ "mri": m })).collect();
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .context("presence request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading presence body")?;
        if !status.is_success() {
            bail!("getpresence returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).context("parsing presence response")
    }

    /// Force our availability ("Available", "Busy", "DoNotDisturb",
    /// "BeRightBack", "Away", "Offline"), optionally until `expires_at`
    /// (RFC 3339). "Offline" is sent with the "OffWork" activity, as the
    /// official client does.
    pub async fn set_availability(&self, availability: &str, expires_at: Option<&str>) -> Result<()> {
        let mut body = serde_json::json!({ "availability": availability });
        if availability == "Offline" {
            body["activity"] = serde_json::Value::from("OffWork");
        }
        if let Some(t) = expires_at {
            body["desiredExpirationTime"] = serde_json::Value::from(t);
        }
        self.ups_put("me/forceavailability/", Some(body)).await
    }

    /// Back to the availability the service works out on its own.
    pub async fn reset_availability(&self) -> Result<()> {
        self.ups_put("me/forceavailability/", None).await
    }

    /// Set the status message (plain text; wrapped in `<p>` like the official
    /// client) until `expires_at`, or clear it with an empty message.
    pub async fn publish_note(&self, message: &str, expires_at: Option<&str>) -> Result<()> {
        let body = if message.is_empty() {
            serde_json::json!({ "message": "" })
        } else {
            let escaped = message.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            serde_json::json!({
                "message": format!("<p>{escaped}</p>"),
                "expiry": expires_at.unwrap_or("9999-12-31T06:00:00.000Z"),
            })
        };
        self.ups_put("me/publishnote", Some(body)).await
    }

    /// Work location: 1 = Office, 2 = Remote, 0 = cleared; `expires_at`
    /// is when it lapses (the official client uses the end of the day).
    pub async fn set_work_location(&self, location: u8, expires_at: Option<&str>) -> Result<()> {
        let mut body = serde_json::json!({ "location": location });
        if let Some(t) = expires_at {
            body["expirationTime"] = serde_json::Value::from(t);
        }
        self.ups_put("me/workLocation/", Some(body)).await
    }

    // ---- Conversation folders (pinning, custom folders, ordering) ----

    pub async fn get_folders(&self) -> Result<crate::api::models::FoldersResponse> {
        let token = self.tokens.token(consts::RES_CSA).await?;
        let url = format!(
            "{}/api/csa/{}/api/v1/teams/users/me/conversationFolders?supportsAdditionalSystemGeneratedFolders=true&supportsSliceItems=true",
            self.api_base(),
            consts::REGION
        );
        trace_request("GET", &url);
        let resp = self.http.get(&url).bearer_auth(token).send().await.context("folders request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading folders body")?;
        if !status.is_success() {
            bail!("folders returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).context("parsing folders response")
    }

    /// Apply folder actions (`AddItem`, `RemoveItem`, `ReorderItems`…),
    /// echoing the hierarchy version from the last read; returns the new
    /// tree.
    pub async fn folder_actions(
        &self,
        version: u64,
        actions: Vec<serde_json::Value>,
    ) -> Result<crate::api::models::FoldersResponse> {
        self.folder_request(folder_request_body(version, actions, None)).await
    }

    /// Create a section named `name` holding `conv_id` (the web client's
    /// New section: an `AddFolder` action with the name alongside).
    pub async fn create_folder(&self, version: u64, name: &str, conv_id: &str) -> Result<crate::api::models::FoldersResponse> {
        let actions = vec![serde_json::json!({ "action": "AddFolder", "itemId": conv_id })];
        self.folder_request(folder_request_body(version, actions, Some(name))).await
    }

    async fn folder_request(&self, body: serde_json::Value) -> Result<crate::api::models::FoldersResponse> {
        self.write_guard("changing the chat folders", Change::Other)?;
        let token = self.tokens.token(consts::RES_CSA).await?;
        let url = format!(
            "{}/api/csa/{}/api/v1/teams/users/me/conversationFolders?supportsAdditionalSystemGeneratedFolders=true&supportsSliceItems=true",
            self.api_base(),
            consts::REGION
        );
        trace_request("POST", &url);
        let resp = self.http.post(&url).bearer_auth(token).json(&body).send().await.context("folders request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading folders body")?;
        if !status.is_success() {
            bail!("folder action returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).context("parsing folders response")
    }

    // ---- Conversation properties (mark unread, mute, hide) ----

    /// PUT one property of a conversation (`…/properties?name=<name>`).
    pub async fn set_conversation_property(&self, conv_id: &str, name: &str, value: serde_json::Value) -> Result<()> {
        self.write_guard("setting a chat's property", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/properties?name={}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
            name
        );
        let body = serde_json::json!({ name: value });
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("conversation property request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("property {name} returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Mark a chat unread: the bookmark "0;<now>;0" is what the official
    /// client writes.
    pub async fn mark_unread(&self, conv_id: &str) -> Result<()> {
        let now = chrono::Utc::now().timestamp_millis();
        self.set_conversation_property(conv_id, "consumptionHorizonBookmark", serde_json::Value::from(format!("0;{now};0")))
            .await
    }

    /// Mute (`alerts` "false") or unmute a chat.
    pub async fn set_muted(&self, conv_id: &str, muted: bool) -> Result<()> {
        self.set_conversation_property(conv_id, "alerts", serde_json::Value::from(if muted { "false" } else { "true" }))
            .await
    }

    /// Hide a chat from the list (it comes back when a message arrives).
    pub async fn hide_chat(&self, conv_id: &str) -> Result<()> {
        let now = chrono::Utc::now().timestamp_millis();
        self.set_conversation_property(conv_id, "unpinnedTime", serde_json::Value::from(now)).await?;
        self.set_conversation_property(conv_id, "hiddenTime", serde_json::Value::from(now.to_string())).await?;
        self.set_conversation_property(conv_id, "historyHiddenTime", serde_json::Value::from(now.to_string())).await
    }

    // ---- Messages: forward, delete ----

    /// Forward messages to other chats through the service's own forward
    /// call (which is what carries the "Forwarded" attribution). `note` is
    /// the message sent with them, as markup, above what is forwarded;
    /// empty for none. `cards` is the forwarded message's own `cards`
    /// property, which the official client sends along as the original's
    /// context (captured 2026-11-23 of a message that had none, `"[]"`).
    pub async fn forward_messages(&self, source_conv: &str, message_ids: &[String], targets: &[String], note: &str, cards: &serde_json::Value) -> Result<()> {
        self.write_guard("forwarding messages", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let user_id = self.tokens.user_id().await;
        let display_name = self.tokens.display_name().await.unwrap_or_default();
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages/forward",
            self.api_base(),
            consts::REGION,
            encode_conv_id(source_conv)
        );
        let first_target = targets.first().cloned().unwrap_or_default();
        let body = serde_json::json!({
            "targetThreadIds": targets,
            "messageIds": message_ids,
            "additionalMessage": {
                "id": "-1",
                "type": "Message",
                "conversationid": first_target,
                "conversationLink": format!("blah/{first_target}"),
                "from": format!("8:orgid:{user_id}"),
                "fromUserId": format!("8:orgid:{user_id}"),
                "composetime": now,
                "originalarrivaltime": now,
                "content": note,
                "messagetype": "RichText/Html",
                "contenttype": "Text",
                "imdisplayname": display_name,
                "clientmessageid": format!("{}", rand_i64()),
                "callId": "",
                "state": 0,
                "version": "0",
                "amsreferences": [],
                "properties": { "importance": "", "subject": "", "title": "", "cards": "[]", "links": "[]", "mentions": "[]", "onbehalfof": null, "policyViolation": null, "formatVariant": "TEAMS", "originalMessageContext": { "cards": cards } },
                "crossPostChannels": []
            },
            "templateId": "basic_forward_message_template",
        });
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("forward request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("forward returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Delete one of our messages (a soft delete, like the official client).
    pub async fn delete_message(&self, conv_id: &str, message_id: &str) -> Result<()> {
        self.write_guard("deleting a message", Change::OnMessage { conv: conv_id, id: message_id })?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages/{}?behavior=softDelete",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
            message_id
        );
        trace_request("DELETE", &url);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .send()
            .await
            .context("delete request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("delete returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    // ---- User properties (recent reactions) ----

    /// Our user properties (`recentReactions` among them: the official
    /// client's most-recently-used reaction keys, newest first).
    pub async fn get_user_properties(&self) -> Result<serde_json::Value> {
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!("{}/api/chatsvc/{}/v1/users/ME/properties", self.api_base(), consts::REGION);
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .send()
            .await
            .context("user properties request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading user properties")?;
        if !status.is_success() {
            bail!("user properties returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).context("parsing user properties")
    }

    pub async fn set_recent_reactions(&self, keys: &[String]) -> Result<()> {
        self.write_guard("saving the recent reactions", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!("{}/api/chatsvc/{}/v1/users/ME/properties?name=recentReactions", self.api_base(), consts::REGION);
        let body = serde_json::json!({ "recentReactions": serde_json::to_string(keys)? });
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("recent reactions request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("recent reactions returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    // ---- Microsoft Graph: calendars beyond the Teams feed ----

    /// A conversation's members as the web client's mention picker reads
    /// them: the chat service's thread members, every page, User, Admin and
    /// Guest roles (a channel's thread: the team's roster). Raw JSON pages.
    pub async fn thread_members_raw(&self, conv_id: &str, page_size: u32) -> Result<Vec<String>> {
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let mut url = format!(
            "{}/api/chatsvc/{}/v1/threads/{}/members?view=msnp24Equivalent&selectMemberRoles=User|Admin|Guest&pageSize={page_size}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id)
        );
        let mut pages = Vec::new();
        for _ in 0..50 {
            trace_request("GET", &url);
            let resp = self.http.get(&url).bearer_auth(&token).send().await.context("thread members request failed")?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                bail!("thread members returned {status}: {}", truncate(&text));
            }
            let next = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v.get("nextLink").and_then(|n| n.as_str()).map(String::from));
            pages.push(text);
            match next {
                Some(n) if !n.is_empty() => url = n,
                _ => break,
            }
        }
        Ok(pages)
    }

    /// A conversation's members' object ids (see [`Self::thread_members_raw`]):
    /// people only, with the roles the web client's mention picker takes.
    pub async fn thread_members(&self, conv_id: &str) -> Result<Vec<String>> {
        let mut ids = Vec::new();
        for page in self.thread_members_raw(conv_id, 200).await? {
            let v: serde_json::Value = serde_json::from_str(&page).context("parsing thread members")?;
            for m in v.get("members").and_then(|m| m.as_array()).into_iter().flatten() {
                let role = m.get("role").and_then(|r| r.as_str()).unwrap_or("");
                if !matches!(role, "User" | "Admin" | "Guest") {
                    continue;
                }
                if let Some(id) = m.get("id").and_then(|i| i.as_str()).and_then(|i| i.strip_prefix("8:orgid:")) {
                    ids.push(id.to_string());
                }
            }
        }
        Ok(ids)
    }

    /// A channel's files folder: the drive it lives in and the folder's
    /// item id, from Graph (`teams/{group}/channels/{channel}/filesFolder`).
    pub async fn channel_files_folder(&self, group_id: &str, channel_id: &str) -> Result<(String, String)> {
        let text = self.graph_get(&format!("teams/{group_id}/channels/{}/filesFolder", urlencode(channel_id))).await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing files folder")?;
        let drive = v.pointer("/parentReference/driveId").and_then(|x| x.as_str()).context("files folder has no drive")?;
        let id = v.get("id").and_then(|x| x.as_str()).context("files folder has no id")?;
        Ok((drive.to_string(), id.to_string()))
    }

    /// What a folder holds, folders first then files, each by name.
    pub async fn drive_children(&self, drive_id: &str, item_id: &str) -> Result<Vec<crate::api::models::DriveEntry>> {
        let text = self
            .graph_get(&format!(
                "drives/{drive_id}/items/{item_id}/children?$top=200&$select=id,name,size,folder,file,lastModifiedDateTime,webUrl,@microsoft.graph.downloadUrl"
            ))
            .await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing folder children")?;
        let mut out: Vec<crate::api::models::DriveEntry> = v
            .get("value")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .map(|item| {
                let s = |k: &str| item.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                crate::api::models::DriveEntry {
                    id: s("id"),
                    name: s("name"),
                    size: item.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
                    is_folder: item.get("folder").is_some(),
                    modified: s("lastModifiedDateTime"),
                    web_url: s("webUrl"),
                    download_url: item.get("@microsoft.graph.downloadUrl").and_then(|x| x.as_str()).map(str::to_string),
                    child_count: item.pointer("/folder/childCount").and_then(|x| x.as_u64()).unwrap_or(0),
                }
            })
            .collect();
        out.sort_by(|a, b| b.is_folder.cmp(&a.is_folder).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(out)
    }

    /// A Graph GET's body, for probing what Graph answers.
    pub async fn graph_get_raw(&self, path_and_query: &str) -> Result<String> {
        self.graph_get(path_and_query).await
    }

    fn read_origin(&self, host: &str) -> String {
        #[cfg(feature = "test-service")]
        if let Some(base) = &self.test_service {
            return base.to_string();
        }
        format!("https://{host}")
    }

    async fn graph_get(&self, path_and_query: &str) -> Result<String> {
        let token = self.tokens.token(consts::RES_GRAPH).await?;
        let url = format!("{}/v1.0/{path_and_query}", self.read_origin("graph.microsoft.com"));
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("Prefer", "outlook.timezone=\"UTC\"")
            .send()
            .await
            .context("graph request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading graph body")?;
        if !status.is_success() {
            bail!("graph {path_and_query} returned {status}: {}", truncate(&text));
        }
        Ok(text)
    }

    /// A Graph request with a body: `method` on `path`, JSON or bytes.
    pub(crate) async fn graph_send(&self, method: reqwest::Method, path: &str, body: GraphBody) -> Result<String> {
        let token = self.tokens.token(consts::RES_GRAPH).await?;
        let url = format!("https://graph.microsoft.com/v1.0/{path}");
        trace_request(method.as_str(), &url);
        let req = self.http.request(method, &url).bearer_auth(token);
        let req = match body {
            GraphBody::Json(v) => req.json(&v),
            GraphBody::Bytes(b) => req.header("Content-Type", "application/octet-stream").body(b),
            GraphBody::None => req,
        };
        let resp = req.send().await.context("graph request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading graph body")?;
        if !status.is_success() {
            bail!("graph {path} returned {status}: {}", truncate(&text));
        }
        Ok(text)
    }

    /// An Exchange JSON request for an OWA action: the body under the
    /// header naming the mailbox's Windows time zone (`tz`).
    fn owa_request(action: &str, tz: &str, body: serde_json::Value) -> serde_json::Value {
        json!({
            "__type": format!("{action}JsonRequest:#Exchange"),
            "Header": {
                "__type": "JsonRequestHeaders:#Exchange",
                "RequestServerVersion": "V2018_01_08",
                "TimeZoneContext": {
                    "__type": "TimeZoneContext:#Exchange",
                    "TimeZoneDefinition": { "__type": "TimeZoneDefinitionType:#Exchange", "Id": tz }
                }
            },
            "Body": body,
        })
    }

    /// An Outlook Web (OWA) service call, as the web client's hosted
    /// calendar makes them (captured 2026-09-23): `request` rides in the
    /// `x-owa-urlpostdata` header, percent-encoded, with an empty body,
    /// under `action` and `x-owa-actionsource` naming it.
    async fn owa_call(&self, action: &str, request: serde_json::Value) -> Result<serde_json::Value> {
        let token = self.tokens.token(consts::RES_OUTLOOK).await?;
        let url = format!("https://outlook.office.com/owa/service.svc?action={action}&app=Calendar");
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("action", action)
            .header("x-owa-actionsource", action)
            .header("x-owa-urlpostdata", urlencode(&request.to_string()))
            .header("Content-Type", "application/json; charset=utf-8")
            .header("Prefer", "IdType=\"ImmutableId\", exchange.behavior=\"IncludeThirdPartyOnlineMeetingProviders\"")
            .header("x-owa-hosted-ux", "true")
            .header("x-owa-host-app", "teams_desktop")
            .header("x-req-source", "Calendar")
            .header("x-owa-correlationid", uuid::Uuid::new_v4().to_string())
            .header("x-owa-sessionid", self.owa_session.to_string())
            .header("x-client-version", "20260911013.06")
            .header("ms-cv", format!("{}.0", uuid::Uuid::new_v4().simple()))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            // The body is empty (it rides in the header), but the service
            // wants its length said (411 otherwise).
            .header("Content-Length", "0")
            .body(Vec::new())
            .send()
            .await
            .context("owa request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading owa body")?;
        if !status.is_success() {
            bail!("owa {action} returned {status}: {}", truncate(&text));
        }
        let v: serde_json::Value = serde_json::from_str(&text).with_context(|| format!("parsing owa {action} response"))?;
        if let Some(code) = v.pointer("/Body/ResponseCode").and_then(|c| c.as_str()).filter(|c| *c != "NoError") {
            bail!("owa {action} answered {code}: {}", truncate(&text));
        }
        Ok(v)
    }

    /// The mailbox's time zone as OWA names it ("Central Standard Time"),
    /// from the user's OWA configuration; UTC when it has none.
    pub async fn owa_time_zone(&self) -> Result<String> {
        // This one takes no Exchange request wrapper: the web client sends
        // `{}` and nothing else.
        let v = self.owa_call("GetOwaUserConfiguration", json!({})).await?;
        Ok(v.pointer("/UserOptions/TimeZone").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).unwrap_or("UTC").to_string())
    }

    /// A Graph event id as an EWS immutable item id, which OWA's calendar
    /// calls take: Outlook's `translateExchangeIds` (restId to ewsId, ids
    /// immutable by the Prefer header), as the web client converts ids.
    pub async fn owa_item_id(&self, graph_event_id: &str) -> Result<String> {
        let token = self.tokens.token(consts::RES_OUTLOOK).await?;
        let url = "https://outlook.office.com/api/beta/me/translateExchangeIds";
        trace_request("POST", url);
        let tenant = self.tokens.tenant_id().await;
        let resp = self
            .http
            .post(url)
            .bearer_auth(token)
            .header("Prefer", "IdType=\"ImmutableId\", exchange.behavior=\"IncludeThirdPartyOnlineMeetingProviders\"")
            .header("x-tenantid", tenant)
            .header("x-ms-appname", "owa-reactcalendar")
            .header("x-owa-sessionid", self.owa_session.to_string())
            .json(&json!({ "InputIds": [graph_event_id], "SourceIdType": "restId", "TargetIdType": "ewsId" }))
            .send()
            .await
            .context("translateExchangeIds failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading translateExchangeIds body")?;
        if !status.is_success() {
            bail!("translateExchangeIds returned {status}: {}", truncate(&text));
        }
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing translateExchangeIds")?;
        v.pointer("/value/0/TargetId")
            .and_then(|t| t.as_str())
            .map(str::to_string)
            .with_context(|| format!("translateExchangeIds answered without an id: {}", truncate(&text)))
    }

    /// RSVP to a meeting as the web client does: OWA's
    /// `RespondToCalendarEvent` with the response sent to the organizer and
    /// no note. `response` is `Accept`, `Tentative` or `Decline`.
    pub async fn respond_to_event(&self, graph_event_id: &str, response: &str) -> Result<()> {
        self.write_guard("answering a meeting invitation", Change::Other)?;
        let (item_id, tz) = futures::join!(self.owa_item_id(graph_event_id), self.owa_time_zone());
        let item_id = item_id?;
        let tz = tz.unwrap_or_else(|e| {
            log::warn!("owa time zone: {e:#}; responding in UTC");
            "UTC".into()
        });
        let body = json!({
            "__type": "RespondToCalendarEventRequest:#Exchange",
            "EventId": { "__type": "ItemId:#Exchange", "Id": item_id },
            "Response": response,
            "SendResponse": true,
            "Notes": { "__type": "BodyContentType:#Exchange", "BodyType": "HTML", "Value": "<div><br></div>" },
            "ProposedStartTime": "",
            "ProposedEndTime": "",
            "Attendance": 0,
            "Mode": 0
        });
        self.owa_call("RespondToCalendarEvent", Self::owa_request("RespondToCalendarEvent", &tz, body)).await?;
        Ok(())
    }

    /// My OneDrive: `(drive id, personal site url)`, the site being the
    /// drive's web url less its `/Documents` library.
    pub async fn my_drive(&self) -> Result<(String, String)> {
        let text = self.graph_get("me/drive?$select=id,webUrl").await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing my drive")?;
        let id = v.get("id").and_then(|i| i.as_str()).context("drive has no id")?.to_string();
        let web = v.get("webUrl").and_then(|u| u.as_str()).context("drive has no web url")?;
        let site = web.trim_end_matches('/').rsplit_once('/').map(|(site, _)| site).unwrap_or(web).to_string();
        Ok((id, site))
    }

    /// `bytes` into a Graph upload session at `upload_url` (pre-authorised:
    /// no token goes with it), in pieces; `progress` follows the bytes
    /// landed. The last piece's answer, which names what was made. Its
    /// errors never carry the URL, which is a credential while it lasts.
    pub(crate) async fn put_upload_session(&self, upload_url: &str, bytes: &[u8], progress: Option<&std::sync::atomic::AtomicU64>) -> Result<String> {
        let total = bytes.len();
        // A multiple of 320 KiB, as OneDrive requires, and under the 4 MB
        // a mail attachment's piece may be.
        const PIECE: usize = 8 * 320 * 1024;
        let mut last = String::new();
        for start in (0..total).step_by(PIECE) {
            let end = (start + PIECE).min(total);
            trace_request("PUT", &format!("{}… ({start}-{end}/{total})", &upload_url[..upload_url.len().min(60)]));
            let resp = self
                .http
                .put(upload_url)
                .header("Content-Range", format!("bytes {start}-{}/{total}", end - 1))
                .header("Content-Type", "application/octet-stream")
                .body(bytes[start..end].to_vec())
                .send()
                .await
                .map_err(reqwest::Error::without_url)
                .context("upload piece failed")?;
            let status = resp.status();
            last = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                bail!("upload piece {start}-{end} returned {status}: {}", truncate(&last));
            }
            if let Some(p) = progress {
                p.store(end as u64, std::sync::atomic::Ordering::Relaxed);
            }
        }
        Ok(last)
    }

    /// Put `bytes` in my OneDrive's "Microsoft Teams Chat Files" folder as
    /// `name` (renamed if taken), as the official client keeps chat
    /// uploads. Up to 4 MB goes in one request; larger files go through
    /// an upload session in 5 MB pieces.
    pub async fn upload_chat_file(
        &self,
        name: &str,
        bytes: Vec<u8>,
        progress: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    ) -> Result<crate::api::models::UploadedFile> {
        self.write_guard("uploading a file to OneDrive", Change::Other)?;
        use std::sync::atomic::Ordering;
        let path = format!("me/drive/root:/Microsoft Teams Chat Files/{}", encode_path_segment(name));
        let select = "$select=id,name,size,webUrl,eTag,sharepointIds,file,parentReference";
        let whole = bytes.len() as u64;
        // Up to a megabyte goes in one request; past that an upload session
        // in pieces, which also lets `progress` move as they land.
        let text = if bytes.len() <= 1024 * 1024 {
            self.graph_send(reqwest::Method::PUT, &format!("{path}:/content?@microsoft.graph.conflictBehavior=rename&{select}"), GraphBody::Bytes(bytes)).await?
        } else {
            let session = self
                .graph_send(
                    reqwest::Method::POST,
                    &format!("{path}:/createUploadSession"),
                    GraphBody::Json(serde_json::json!({ "item": { "@microsoft.graph.conflictBehavior": "rename", "name": name } })),
                )
                .await?;
            let session: serde_json::Value = serde_json::from_str(&session).context("parsing upload session")?;
            let upload_url = session.get("uploadUrl").and_then(|u| u.as_str()).context("upload session has no url")?.to_string();
            let last = self.put_upload_session(&upload_url, &bytes, progress.as_deref()).await?;
            // The last piece answers with the item, minus some fields.
            let v: serde_json::Value = serde_json::from_str(&last).context("parsing uploaded item")?;
            let id = v.get("id").and_then(|i| i.as_str()).context("uploaded item has no id")?;
            self.graph_get(&format!("me/drive/items/{id}?{select}")).await?
        };
        if let Some(p) = &progress {
            p.store(whole, Ordering::Relaxed);
        }
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing uploaded item")?;
        let str_at = |p: &str| v.pointer(p).and_then(|x| x.as_str()).map(str::to_string);
        Ok(crate::api::models::UploadedFile {
            id: str_at("/id").context("uploaded item has no id")?,
            name: str_at("/name").unwrap_or_else(|| name.to_string()),
            size: v.get("size").and_then(|n| n.as_u64()).unwrap_or(0),
            web_url: str_at("/webUrl").context("uploaded item has no web url")?,
            unique_id: str_at("/sharepointIds/listItemUniqueId").context("uploaded item has no unique id")?,
            site_id: str_at("/sharepointIds/siteId").unwrap_or_default(),
            mime: str_at("/file/mimeType"),
        })
    }

    /// A view link to one of my OneDrive items for everyone in the
    /// organisation: `(share url, share id)`.
    pub async fn create_org_link(&self, item_id: &str) -> Result<(String, String)> {
        self.write_guard("sharing a OneDrive file", Change::Other)?;
        let text = self
            .graph_send(
                reqwest::Method::POST,
                &format!("me/drive/items/{item_id}/createLink"),
                GraphBody::Json(serde_json::json!({ "type": "view", "scope": "organization" })),
            )
            .await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing share link")?;
        let url = v.pointer("/link/webUrl").and_then(|u| u.as_str()).context("share link has no url")?.to_string();
        let id = v.get("id").and_then(|i| i.as_str()).unwrap_or_default().to_string();
        Ok((url, id))
    }

    /// Delete one of my OneDrive items (the probe's cleanup).
    pub async fn delete_drive_item(&self, item_id: &str) -> Result<()> {
        self.write_guard("deleting a OneDrive file", Change::Other)?;
        self.graph_send(reqwest::Method::DELETE, &format!("me/drive/items/{item_id}"), GraphBody::None).await?;
        Ok(())
    }

    /// The working week as Outlook's settings give it (the days, and the
    /// hours each day, in the mailbox's time zone, which is taken to be
    /// this computer's).
    pub async fn working_hours(&self) -> Result<crate::api::models::WorkingHours> {
        let text = self.graph_get("me/mailboxSettings/workingHours").await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing the working hours")?;
        crate::api::models::WorkingHours::from_graph(&v).context("the working hours name no days or times")
    }

    /// Every calendar we can see: ours, plus shared ones (a department's).
    pub async fn graph_calendars(&self) -> Result<Vec<crate::api::models::GraphCalendar>> {
        let text = self.graph_get("me/calendars?$select=id,name,owner,isDefaultCalendar,canEdit&$top=50").await?;
        let list: crate::api::models::GraphList<crate::api::models::GraphCalendar> =
            serde_json::from_str(&text).context("parsing graph calendars")?;
        Ok(list.value)
    }

    /// Events of one calendar between two RFC 3339 instants (UTC).
    pub async fn graph_calendar_view(&self, calendar_id: &str, start: &str, end: &str) -> Result<Vec<crate::api::models::GraphEvent>> {
        let path = format!(
            "me/calendars/{}/calendarView?startDateTime={}&endDateTime={}&$top=200&$select=id,subject,bodyPreview,organizer,responseStatus,isOnlineMeeting,isAllDay,isCancelled,start,end,location,onlineMeeting,seriesMasterId",
            urlencode(calendar_id),
            urlencode(start),
            urlencode(end)
        );
        let text = self.graph_get(&path).await?;
        let list: crate::api::models::GraphList<crate::api::models::GraphEvent> =
            serde_json::from_str(&text).context("parsing graph calendar view")?;
        Ok(list.value)
    }

    /// The default calendar's events between two instants whose subject
    /// has `words` (a series as its occurrences): the first fifty of
    /// them, soonest first, or (`latest_first`) latest first.
    pub async fn graph_find_events(&self, words: &str, start: &str, end: &str, latest_first: bool) -> Result<Vec<crate::api::models::GraphEvent>> {
        let filter = format!("contains(subject,'{}')", words.replace('\'', "''"));
        let order = if latest_first { "start/dateTime desc" } else { "start/dateTime" };
        let path = format!(
            "me/calendarView?startDateTime={}&endDateTime={}&$filter={}&$orderby={}&$top=50&$select=id,subject,bodyPreview,organizer,responseStatus,isOnlineMeeting,isAllDay,isCancelled,start,end,location,onlineMeeting,seriesMasterId",
            urlencode(start),
            urlencode(end),
            urlencode(&filter),
            urlencode(order)
        );
        let text = self.graph_get(&path).await?;
        let list: crate::api::models::GraphList<crate::api::models::GraphEvent> = serde_json::from_str(&text).context("parsing the calendar's search")?;
        Ok(list.value)
    }

    /// One event with attendees, responses and the HTML body.
    /// Put a meeting on our calendar. With a Teams meeting asked for,
    /// Exchange makes the meeting and its join link, and it sends the
    /// invitations.
    pub async fn create_event(&self, ev: &NewEvent) -> Result<String> {
        self.write_guard("putting an event on the calendar", Change::Other)?;
        let stamp = |t: &chrono::NaiveDateTime| t.format("%Y-%m-%dT%H:%M:%S").to_string();
        let attendee = |(email, name): &(String, String), kind: &str| {
            serde_json::json!({ "emailAddress": { "address": email, "name": name }, "type": kind })
        };
        let attendees: Vec<serde_json::Value> = ev
            .required
            .iter()
            .map(|a| attendee(a, "required"))
            .chain(ev.optional.iter().map(|a| attendee(a, "optional")))
            .collect();
        let mut body = serde_json::json!({
            "subject": ev.subject,
            "body": { "contentType": "HTML", "content": ev.body_html },
            "start": { "dateTime": stamp(&ev.start), "timeZone": ev.time_zone },
            "end": { "dateTime": stamp(&ev.end), "timeZone": ev.time_zone },
            "isAllDay": ev.all_day,
            "location": { "displayName": ev.location },
            "attendees": attendees,
            "isOnlineMeeting": ev.online,
            "showAs": ev.show_as,
            "isReminderOn": ev.reminder.is_some(),
            "reminderMinutesBeforeStart": ev.reminder.unwrap_or(0),
            "categories": ev.categories,
            "sensitivity": if ev.private { "private" } else { "normal" },
            "responseRequested": ev.response_requested,
            "hideAttendees": ev.hide_attendees,
            "allowNewTimeProposals": ev.allow_new_time_proposals,
        });
        if ev.online {
            body["onlineMeetingProvider"] = serde_json::Value::from("teamsForBusiness");
        }
        if let Some(r) = &ev.recurrence {
            body["recurrence"] = r.clone();
        }
        let path = match &ev.calendar_id {
            Some(id) => format!("me/calendars/{id}/events"),
            None => "me/events".to_string(),
        };
        let text = self.graph_send(reqwest::Method::POST, &path, GraphBody::Json(body)).await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing the created event")?;
        v.get("id").and_then(|i| i.as_str()).map(String::from).context("created event has no id")
    }

    /// People's free/busy between `start` and `end` (wall-clock in
    /// `time_zone`), a digit per `interval` minutes.
    pub async fn get_schedule(&self, emails: &[String], start: chrono::NaiveDateTime, end: chrono::NaiveDateTime, time_zone: &str, interval: i64) -> Result<Vec<ScheduleView>> {
        if emails.is_empty() {
            return Ok(Vec::new());
        }
        let stamp = |t: chrono::NaiveDateTime| t.format("%Y-%m-%dT%H:%M:%S").to_string();
        let body = serde_json::json!({
            "schedules": emails,
            "startTime": { "dateTime": stamp(start), "timeZone": time_zone },
            "endTime": { "dateTime": stamp(end), "timeZone": time_zone },
            "availabilityViewInterval": interval,
        });
        let text = self.graph_send(reqwest::Method::POST, "me/calendar/getSchedule", GraphBody::Json(body)).await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing schedules")?;
        Ok(v
            .get("value")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|s| {
                Some(ScheduleView {
                    email: s.get("scheduleId")?.as_str()?.to_string(),
                    view: s.get("availabilityView").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                })
            })
            .collect())
    }

    /// Times when everyone is free, as Exchange suggests them (what the
    /// official client's Time suggestions show): UTC starts and ends.
    pub async fn find_meeting_times(&self, emails: &[String], from: chrono::DateTime<chrono::Utc>, to: chrono::DateTime<chrono::Utc>, minutes: i64, max: usize) -> Result<Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>> {
        let attendees: Vec<serde_json::Value> = emails.iter().map(|e| serde_json::json!({ "emailAddress": { "address": e }, "type": "required" })).collect();
        let stamp = |t: chrono::DateTime<chrono::Utc>| t.format("%Y-%m-%dT%H:%M:%S").to_string();
        let body = serde_json::json!({
            "attendees": attendees,
            "timeConstraint": { "timeslots": [{ "start": { "dateTime": stamp(from), "timeZone": "UTC" }, "end": { "dateTime": stamp(to), "timeZone": "UTC" } }] },
            "meetingDuration": format!("PT{minutes}M"),
            "maxCandidates": max,
            "minimumAttendeePercentage": 100,
            "returnSuggestionReasons": true,
        });
        let text = self.graph_send(reqwest::Method::POST, "me/findMeetingTimes", GraphBody::Json(body)).await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing suggestions")?;
        let parse = |s: &serde_json::Value| -> Option<chrono::DateTime<chrono::Utc>> {
            let raw = s.get("dateTime")?.as_str()?;
            let raw = raw.split('.').next().unwrap_or(raw);
            chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S").ok().map(|t| t.and_utc())
        };
        let mut out: Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)> = v
            .get("meetingTimeSuggestions")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let slot = s.get("meetingTimeSlot")?;
                Some((parse(slot.get("start")?)?, parse(slot.get("end")?)?))
            })
            .collect();
        out.sort();
        Ok(out)
    }

    /// Our Outlook categories: name and colour preset ("preset0"…).
    pub async fn master_categories(&self) -> Result<Vec<(String, String)>> {
        let text = self.graph_get("me/outlook/masterCategories").await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing categories")?;
        Ok(v
            .get("value")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|c| Some((c.get("displayName")?.as_str()?.to_string(), c.get("color").and_then(|x| x.as_str()).unwrap_or("").to_string())))
            .collect())
    }

    /// Our own address.
    pub async fn my_email(&self) -> Result<String> {
        let text = self.graph_get("me?$select=mail,userPrincipalName").await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing me")?;
        v.get("mail")
            .and_then(|m| m.as_str())
            .filter(|m| !m.is_empty())
            .or_else(|| v.get("userPrincipalName").and_then(|m| m.as_str()))
            .map(String::from)
            .context("no address on our profile")
    }

    /// An event's Graph path: through its calendar when it is on one
    /// other than our default (a shared calendar's events are addressed
    /// under that calendar), else under our events.
    fn event_path(calendar_id: Option<&str>, event_id: &str) -> String {
        match calendar_id {
            Some(cal) => format!("me/calendars/{cal}/events/{event_id}"),
            None => format!("me/events/{event_id}"),
        }
    }

    /// Move an event to new times (local wall-clock) without telling
    /// anyone, as the official client's calendar does when an event is
    /// dragged (captured 2026-10-06): OWA's `UpdateCalendarEvent` setting
    /// the start and end and their zones, with the update to attendees
    /// withheld. Graph's update has no such choice and Exchange would
    /// send every attendee a meeting update. Exchange knows only Windows
    /// zone names (an IANA one is a TimeZoneException), so the times go
    /// as UTC under a UTC context, and the event's own zone is set to the
    /// mailbox's, as the official client sets it.
    pub async fn move_event_quietly(&self, graph_event_id: &str, start: chrono::NaiveDateTime, end: chrono::NaiveDateTime) -> Result<()> {
        self.write_guard("moving a calendar event", Change::Other)?;
        let item_id = self.owa_item_id(graph_event_id).await?;
        // Exchange reads the times in the zone the item is given, so they
        // go as the wall time in the mailbox's zone, as the official
        // client sends them (captured 2026-10-06). Without the zone they
        // go as UTC under UTC.
        let zone = self.owa_time_zone().await.map_err(|e| log::warn!("owa time zone: {e:#}; the event's zone is left as UTC")).ok();
        let as_utc = zone.is_none();
        let stamp = move |t: chrono::NaiveDateTime| {
            let t = if as_utc { t.and_local_timezone(chrono::Local).single().map(|l| l.naive_utc()).unwrap_or(t) } else { t };
            t.format("%Y-%m-%dT%H:%M:%S%.3f").to_string()
        };
        let zone = zone.unwrap_or_else(|| "UTC".to_string());
        let set = |field: &str, value: serde_json::Value| {
            json!({
                "__type": "SetItemField:#Exchange",
                "Path": { "__type": "PropertyUri:#Exchange", "FieldURI": field },
                "Item": { "__type": "CalendarItem:#Exchange", field: value }
            })
        };
        let body = json!({
            "__type": "UpdateCalendarEventRequest:#Exchange",
            "EventId": { "__type": "ItemId:#Exchange", "Id": item_id },
            "ItemChange": {
                "__type": "ItemChange:#Exchange",
                "Updates": [
                    set("End", json!(stamp(end))),
                    set("EndTimeZoneId", json!(zone)),
                    set("Start", json!(stamp(start))),
                    set("StartTimeZoneId", json!(zone)),
                ],
                "ItemId": { "__type": "ItemId:#Exchange", "Id": item_id }
            },
            "EventScope": 0,
            "ShouldSendUpdateToAttendees": false,
            "TargetAudience": 0,
            "ClientSupportsIrm": true
        });
        self.owa_call("UpdateCalendarEvent", Self::owa_request("UpdateCalendarEvent", &zone, body)).await?;
        Ok(())
    }

    /// The reminders due between two instants (UTC): each names its event,
    /// when the event starts and when the reminder should fire.
    pub async fn reminder_view(&self, from: chrono::DateTime<chrono::Utc>, to: chrono::DateTime<chrono::Utc>) -> Result<Vec<GraphReminder>> {
        let stamp = |t: chrono::DateTime<chrono::Utc>| t.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let path = format!("me/reminderView(startDateTime='{}',endDateTime='{}')", stamp(from), stamp(to));
        let text = self.graph_get(&path).await?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing reminders")?;
        let time = |t: Option<&serde_json::Value>| -> Option<chrono::DateTime<chrono::Utc>> {
            let raw = t?.get("dateTime")?.as_str()?;
            let raw = raw.split('.').next().unwrap_or(raw);
            chrono::NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S").ok().map(|n| n.and_utc())
        };
        Ok(v
            .get("value")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
            .filter_map(|r| {
                Some(GraphReminder {
                    event_id: r.get("eventId")?.as_str()?.to_string(),
                    subject: r.get("eventSubject").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    location: r.pointer("/eventLocation/displayName").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    start: time(r.get("eventStartTime"))?,
                    fire: time(r.get("reminderFireTime"))?,
                })
            })
            .collect())
    }

    /// Take an event off the calendar: one of ours, or one on a shared
    /// calendar we may edit.
    pub async fn delete_event(&self, calendar_id: Option<&str>, event_id: &str) -> Result<()> {
        self.write_guard("taking an event off the calendar", Change::Other)?;
        self.graph_send(reqwest::Method::DELETE, &Self::event_path(calendar_id, event_id), GraphBody::None).await?;
        Ok(())
    }

    pub async fn graph_event(&self, event_id: &str) -> Result<crate::api::models::GraphEvent> {
        let path = format!(
            "me/events/{}?$select=id,subject,body,bodyPreview,organizer,attendees,responseStatus,isOnlineMeeting,isAllDay,start,end,location,onlineMeeting,seriesMasterId,webLink",
            urlencode(event_id)
        );
        let text = self.graph_get(&path).await?;
        serde_json::from_str(&text).context("parsing graph event")
    }

    /// Resolve display names for a batch of user MRIs (e.g. `8:orgid:<guid>`).
    /// Returns a map from MRI to display name; MRIs with no profile are omitted.
    pub async fn fetch_profiles(&self, mris: &[String]) -> Result<HashMap<String, String>> {
        Ok(self.fetch_profile_details(mris).await?.into_iter().map(|(mri, p)| (mri, p.name)).collect())
    }

    /// Everyone's profile by MRI: the directory's name, and for people
    /// from other organisations (asked of the federated lookup, as the
    /// web client does for external chat members) their address and
    /// organisation too.
    pub async fn fetch_profile_details(&self, mris: &[String]) -> Result<HashMap<String, crate::api::models::Profile>> {
        if mris.is_empty() {
            return Ok(HashMap::new());
        }
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!(
            "{}/api/mt/{}/beta/users/fetch\
             ?isMailAddress=false&enableGuest=true&skypeTeamsInfo=true\
             &canBeSmtpAddress=false&includeIBBarredUsers=true&includeDisabledAccounts=true",
            self.api_base(),
            consts::REGION
        );
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&mris)
            .send()
            .await
            .context("profile fetch request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading profile fetch body")?;
        if !status.is_success() {
            bail!("profile fetch returned {status}: {}", truncate(&text));
        }
        let parsed: FetchUsersResponse =
            serde_json::from_str(&text).context("parsing profile fetch response")?;
        let mut profiles: HashMap<String, crate::api::models::Profile> = parsed
            .value
            .into_iter()
            .filter_map(crate::api::models::UserProfile::into_directory_profile)
            .collect();
        // People from other organisations aren't in the tenant's directory:
        // the official client asks the federated lookup for whoever is left.
        let unresolved: Vec<String> = mris.iter().filter(|m| !profiles.contains_key(*m)).cloned().collect();
        if !unresolved.is_empty() {
            match self.fetch_federated_profiles(&unresolved).await {
                Ok(more) => profiles.extend(more),
                Err(e) => log::warn!("federated profile lookup failed: {e:#}"),
            }
        }
        Ok(profiles)
    }

    /// The people picker's search (`users/searchV2`, as the web client's
    /// picker asks for people to add to a chat or call): in-tenant users,
    /// guests (someone from another organisation invited in has one, and
    /// it is what a chat with them takes), bots. The mail-backed people
    /// search lists contacts that are no account at all.
    pub async fn search_users(&self, query: &str) -> Result<Vec<crate::api::models::Person>> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let text = self.search_users_raw(query).await?;
        let parsed: FetchUsersResponse = serde_json::from_str(&text).context("parsing user search response")?;
        Ok(parsed
            .value
            .into_iter()
            .filter_map(|u| {
                let object_id = u.mri.as_deref()?.strip_prefix("8:orgid:")?.to_string();
                Some(crate::api::models::Person { object_id, display_name: u.display_name.unwrap_or_default(), email: u.email.filter(|e| !e.is_empty()) })
            })
            .collect())
    }

    async fn search_users_raw(&self, query: &str) -> Result<String> {
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!(
            "{}/api/mt/{}/beta/users/searchV2?includeDLs=false&enableGuest=true&includeBots=true&searchRoom=true&searchExternalContacts=true&includeMTOUsers=true&skypeTeamsInfo=true&source=addToCall",
            self.api_base(),
            consts::REGION
        );
        trace_request("POST", &url);
        let resp = self.http.post(&url).bearer_auth(token).header("Content-Type", "application/json;charset=UTF-8").body(query.to_string()).send().await.context("user search request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading user search body")?;
        if !status.is_success() {
            bail!("user search returned {status}: {}", truncate(&text));
        }
        Ok(text)
    }

    /// The accounts behind email addresses (`fetchShortProfile`, as the
    /// web client resolves a picked address): object id, name, and for
    /// someone outside the tenant their organisation. The people search
    /// names a person by a mailbox contact whose id is not their account;
    /// this is what an add or a chat must use.
    pub async fn accounts_by_email(&self, emails: &[String]) -> Result<Vec<crate::api::models::Person>> {
        if emails.is_empty() {
            return Ok(Vec::new());
        }
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!(
            "{}/api/mt/{}/beta/users/fetchShortProfile?isMailAddress=true&enableGuest=true&skypeTeamsInfo=true&canBeSmtpAddress=false&includeIBBarredUsers=true&includeDisabledAccounts=true",
            self.api_base(),
            consts::REGION
        );
        trace_request("POST", &url);
        let resp = self.http.post(&url).bearer_auth(token).json(&emails).send().await.context("account lookup request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading account lookup body")?;
        if !status.is_success() {
            bail!("account lookup returned {status}: {}", truncate(&text));
        }
        let parsed: FetchUsersResponse = serde_json::from_str(&text).context("parsing account lookup response")?;
        Ok(parsed
            .value
            .into_iter()
            .filter_map(|u| {
                let object_id = u.mri.as_deref()?.strip_prefix("8:orgid:")?.to_string();
                // A Teams sign-in address may differ from the mailbox.
                let addresses = [u.email, u.mail, u.user_principal_name];
                let mut known = addresses.iter().flatten().filter(|e| !e.is_empty());
                let email = known.clone().find(|e| emails.iter().any(|asked| asked.eq_ignore_ascii_case(e))).or_else(|| known.next()).cloned();
                Some(crate::api::models::Person { object_id, display_name: u.display_name.unwrap_or_default(), email })
            })
            .collect())
    }

    /// The accounts other organisations have for these addresses
    /// (`fetchFederatedByEmails`, the web client's lookup of an outside
    /// person by address), by object id: name, address and organisation.
    /// Where the tenant also has a guest for the address,
    /// [`Self::accounts_by_email`] answers with the guest, which is not the
    /// account the person is signed in to at their own organisation; an
    /// address no organisation answers for is left out.
    pub async fn federated_by_email(&self, emails: &[String]) -> Result<Vec<(String, crate::api::models::Profile)>> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Answer {
            status: Option<String>,
            user_profile: Option<crate::api::models::UserProfile>,
        }
        if emails.is_empty() {
            return Ok(Vec::new());
        }
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!("{}/api/mt/{}/beta/users/fetchFederatedByEmails?includeDisabledAccounts=true", self.api_base(), consts::REGION);
        trace_request("POST", &url);
        let resp = self.http.post(&url).bearer_auth(token).json(&emails).send().await.context("federated address lookup request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading federated address lookup body")?;
        if !status.is_success() {
            bail!("federated address lookup returned {status}: {}", truncate(&text));
        }
        let answers: HashMap<String, Answer> = serde_json::from_str(&text).context("parsing federated address lookup response")?;
        Ok(answers
            .into_values()
            .filter(|a| a.status.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("success")))
            .filter_map(|a| {
                let u = a.user_profile?;
                let id = u.mri.as_deref()?.strip_prefix("8:orgid:")?.to_string();
                let profile = crate::api::models::Profile {
                    name: u.display_name?,
                    email: u.email.filter(|e| !e.is_empty()),
                    organisation: u.tenant_name.filter(|t| !t.is_empty()),
                    ..Default::default()
                };
                Some((id, profile))
            })
            .collect())
    }

    /// People outside the tenant (`fetchFederated`, as the web client calls
    /// it for external chat members): name, address and organisation.
    async fn fetch_federated_profiles(&self, mris: &[String]) -> Result<HashMap<String, crate::api::models::Profile>> {
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!(
            "{}/api/mt/{}/beta/users/fetchFederated?edEnabled=false&includeDisabledAccounts=true",
            self.api_base(),
            consts::REGION
        );
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&mris)
            .send()
            .await
            .context("federated profile fetch request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading federated profile fetch body")?;
        if !status.is_success() {
            bail!("federated profile fetch returned {status}: {}", truncate(&text));
        }
        let parsed: FetchUsersResponse =
            serde_json::from_str(&text).context("parsing federated profile fetch response")?;
        Ok(parsed
            .value
            .into_iter()
            .filter_map(|u| {
                let profile = crate::api::models::Profile {
                    name: u.display_name?,
                    email: u.email.filter(|e| !e.is_empty()),
                    organisation: u.tenant_name.filter(|t| !t.is_empty()),
                    ..Default::default()
                };
                Some((u.mri?, profile))
            })
            .collect())
    }

    /// The user's notification settings for a channel of a team (the
    /// team's own id for its General channel), from the notification
    /// settings service; `{}` means the defaults.
    pub async fn channel_notify_settings(&self, team_id: &str, channel_id: &str) -> Result<crate::api::models::ChannelNotifySettings> {
        let token = self.tokens.token(consts::RES_UIS).await?;
        let tenant = self.tokens.tenant_id().await;
        let url = format!(
            "{}/api/nss/{}/v1/me/notificationSettings/team/{team_id}/channel/{channel_id}?threadTenantId={tenant}",
            self.api_base(),
            consts::REGION
        );
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .send()
            .await
            .context("channel notification settings request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading channel notification settings body")?;
        if !status.is_success() {
            bail!("channel notification settings returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).context("parsing channel notification settings")
    }

    /// Full-text search Teams messages (substrate search service).
    pub async fn search_messages(&self, query: &str) -> Result<Vec<crate::api::models::MessageHit>> {
        use crate::api::models::MessageHit;
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let token = self.tokens.token(consts::RES_SUBSTRATE).await?;
        let body = json!({
            "EntityRequests": [{
                "entityType": "Message",
                "contentSources": ["Teams"],
                // The sender's mri rides on an extension the service only
                // sends when asked for (the official client's list).
                "fields": [
                    "Extension_SkypeSpaces_ConversationPost_Extension_FromSkypeInternalId_String",
                    "Extension_SkypeSpaces_ConversationPost_Extension_ParentMessageId_String",
                ],
                "propertySet": "Optimized",
                "query": {
                    "queryString": format!("NOT (isClientSoftDeleted:TRUE) AND {query}"),
                    "displayQueryString": query,
                },
                "size": 15,
            }],
            "Cvid": uuid::Uuid::new_v4().to_string(),
            "Scenario": { "Name": "teams.messagesearch" },
        });
        let resp = self
            .http
            .post("https://substrate.office.com/searchservice/api/v2/query")
            .bearer_auth(token)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .context("message search request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading message search body")?;
        if !status.is_success() {
            bail!("message search returned {status}: {}", truncate(&text));
        }
        let root: serde_json::Value =
            serde_json::from_str(&text).context("parsing message search response")?;

        let mut hits = Vec::new();
        let sets = root.get("EntitySets").and_then(|s| s.as_array());
        for set in sets.into_iter().flatten() {
            if set.get("EntityType").and_then(|e| e.as_str()) != Some("Message") {
                continue;
            }
            for rs in set.get("ResultSets").and_then(|r| r.as_array()).into_iter().flatten() {
                for res in rs.get("Results").and_then(|r| r.as_array()).into_iter().flatten() {
                    let src = res.get("Source").unwrap_or(res);
                    let conversation_id = src
                        .get("ClientThreadId")
                        .or_else(|| src.get("ClientConversationId"))
                        .and_then(|c| c.as_str());
                    let Some(conversation_id) = conversation_id else {
                        continue;
                    };
                    let text = |v: &serde_json::Value, key: &str| {
                        v.get(key).and_then(|p| p.as_str()).unwrap_or("").to_string()
                    };
                    let sender = src
                        .get("From")
                        .and_then(|f| f.get("EmailAddress"))
                        .map(|a| text(a, "Name"))
                        .unwrap_or_default();
                    let extension = |key: &str| {
                        src.get("Extensions")
                            .and_then(|e| e.get(format!("SkypeSpaces_ConversationPost_Extension_{key}")))
                            .and_then(|m| m.as_str())
                            .map(|s| s.to_string())
                    };
                    let sender_id = extension("FromSkypeInternalId").and_then(|m| m.strip_prefix("8:orgid:").map(|s| s.to_string()));
                    let message_id = text(src, "InternetMessageId");
                    let parent_id = extension("ParentMessageId").filter(|p| *p != message_id);
                    let summary = text(res, "HitHighlightedSummary");
                    hits.push(MessageHit {
                        conversation_id: conversation_id.to_string(),
                        message_id,
                        parent_id,
                        sender,
                        sender_id,
                        to: text(src, "DisplayTo"),
                        preview: if summary.is_empty() { text(src, "Preview") } else { summary },
                        time: src
                            .get("DateTimeReceived")
                            .and_then(|d| d.as_str())
                            .map(|s| s.to_string()),
                    });
                }
            }
        }
        Ok(hits)
    }

    /// Fetch an inline message image (AMS object) by id, via the async gateway
    /// with the ic3 token. Returns the raw bytes (PNG/JPEG). `imgo` is the
    /// view the web client shows inline.
    pub async fn fetch_object_image(&self, object_id: &str) -> Result<Option<Vec<u8>>> {
        self.fetch_object_view(object_id, "imgo").await
    }

    /// A recording's small thumbnail rendition.
    pub async fn fetch_object_thumbnail(&self, object_id: &str) -> Result<Option<Vec<u8>>> {
        self.fetch_object_view(object_id, "thumbnail_small").await
    }

    /// The full-resolution rendition of a message image: the
    /// `imgpsh_fullsize` view the web client fetches when an image is
    /// expanded.
    pub async fn fetch_object_image_fullsize(&self, object_id: &str) -> Result<Option<Vec<u8>>> {
        self.fetch_object_view(object_id, "imgpsh_fullsize").await
    }

    async fn fetch_object_view(&self, object_id: &str, view: &str) -> Result<Option<Vec<u8>>> {
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let me = self.tokens.user_id().await;
        let url = format!(
            "https://us-prod.asyncgw.teams.microsoft.com/v1/{me}/objects/{object_id}/views/{view}?v=1"
        );
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .context("object image request failed")?;
        if !picture_answered(resp.status())? {
            return Ok(None);
        }
        let bytes = resp.bytes().await.context("reading object image")?;
        (!bytes.is_empty()).then(|| Ok(bytes.to_vec())).transpose()
    }

    /// A channel's posts as the official threads view shows them. Two
    /// queries, as the web client makes them: `modality=conversational`
    /// lists every root (`threadedPostsOnly` alone drops posts nobody has
    /// answered), `threadedPostsOnly=true` carries each answered chain's
    /// replies. Merged by post id.
    pub async fn get_channel_posts(&self, channel_id: &str, team_id: &str) -> Result<crate::api::models::PostsResponse> {
        let roots = self.channel_posts_page(channel_id, team_id, "modality=conversational");
        let classic = self.classic_channels.lock().map(|c| c.contains(channel_id)).unwrap_or(false);
        if classic {
            return roots.await;
        }
        // Channels with the conversational (threads) modality keep replies in
        // a second query, asked beside the first; a classic channel rejects
        // that query, and its roots page already carries each post's replies.
        let (roots, threaded) = futures::join!(roots, self.channel_posts_page(channel_id, team_id, "threadedPostsOnly=true"));
        let roots = roots?;
        let threaded = match threaded {
            Ok(page) => page,
            Err(e) if e.to_string().contains("undefined modality") => {
                log::info!("channel {channel_id} is a classic channel (no threads modality); using its roots page alone");
                self.note_classic_channel(channel_id);
                return Ok(roots);
            }
            Err(e) => return Err(e),
        };
        let mut merged = roots;
        for post in threaded.posts {
            match merged.posts.iter_mut().find(|p| p.id == post.id) {
                Some(existing) => *existing = post,
                None => merged.posts.push(post),
            }
        }
        Ok(merged)
    }

    /// Status and body of one posts query, for probing what a channel accepts.
    pub async fn channel_posts_raw(&self, channel_id: &str, team_id: &str, query: &str) -> Result<(u16, String)> {
        let token = self.tokens.token(consts::RES_CSA).await?;
        let url = format!(
            "{}/api/csa/{}/api/v1/containers/{}/posts?{}&pageSize=40&teamId={}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(channel_id),
            query,
            team_id
        );
        let resp = self.http.get(&url).bearer_auth(token).send().await.context("channel posts request failed")?;
        let status = resp.status().as_u16();
        let text = resp.text().await.context("reading channel posts")?;
        Ok((status, text))
    }

    async fn channel_posts_page(&self, channel_id: &str, team_id: &str, query: &str) -> Result<crate::api::models::PostsResponse> {
        self.channel_posts_page_sized(channel_id, team_id, query, 40).await
    }

    async fn channel_posts_page_sized(&self, channel_id: &str, team_id: &str, query: &str, page_size: u32) -> Result<crate::api::models::PostsResponse> {
        let token = self.tokens.token(consts::RES_CSA).await?;
        let url = format!(
            "{}/api/csa/{}/api/v1/containers/{}/posts?{}&pageSize={page_size}&teamId={}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(channel_id),
            query,
            team_id
        );
        trace_request("GET", &url);
        let resp = self.http.get(&url).bearer_auth(token).send().await.context("channel posts request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading channel posts")?;
        if !status.is_success() {
            bail!("channel posts returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).context("parsing channel posts")
    }

    /// Resolve a SharePoint sharing link (a recording card's Play link) to
    /// the drive item behind it: drive id, item id, name, size, download link.
    pub async fn share_link_item(&self, share_url: &str) -> Result<(String, String, crate::api::models::DriveItemInfo)> {
        use base64::Engine as _;
        let host = sharepoint_host(share_url)?;
        let token = self.sharepoint_token(&host).await?;
        let encoded = format!("u!{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(share_url.as_bytes()));
        let url = format!("{}/_api/v2.0/shares/{encoded}/driveItem?$select=id,name,size,parentReference,content.downloadUrl", self.read_origin(&host));
        // The encoded path contains the entire share link.
        trace_request("GET", "SharePoint recording drive item");
        let resp = self.http.get(&url).bearer_auth(token).header("Accept", "application/json").send().await.context("share item request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading share item")?;
        if !status.is_success() {
            bail!("share item returned {status}: {}", truncate(&text));
        }
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing share item")?;
        let drive_id = v.pointer("/parentReference/driveId").and_then(|d| d.as_str()).context("share item has no drive id")?.to_string();
        let item_id = v.get("id").and_then(|d| d.as_str()).context("share item has no id")?.to_string();
        Ok((
            drive_id,
            item_id,
            crate::api::models::DriveItemInfo {
                name: v.get("name").and_then(|n| n.as_str()).unwrap_or("recording.mp4").to_string(),
                size: v.get("size").and_then(|n| n.as_u64()).unwrap_or(0),
                download_url: v.get("@content.downloadUrl").and_then(|u| u.as_str()).context("share item has no download link")?.to_string(),
            },
        ))
    }

    /// A shared file by its link: what it is, and its bytes when it is no
    /// bigger than `cap` (else `None`). Errors never carry the download
    /// link, which is a credential while it lasts.
    pub async fn share_file(&self, share_url: &str, cap: u64) -> Result<(crate::api::models::DriveItemInfo, Option<Vec<u8>>)> {
        let (_, _, info) = self.share_link_item(share_url).await?;
        if info.size > cap {
            return Ok((info, None));
        }
        let bytes = self.fetch_download(&info.download_url, &info.name, info.size, cap).await?;
        Ok((info, Some(bytes)))
    }

    /// The bytes behind a pre-authenticated download link (the shares
    /// API's `@content.downloadUrl`, a credential while it lasts), read
    /// into one buffer made `size` long up front (the item's size, as the
    /// shares API gives it); more than `cap` bytes is refused. `name` names
    /// the file in errors, which never carry the link: a request's error
    /// is stripped of its URL, and a refusal names the file and the
    /// status.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn fetch_download(&self, url: &str, name: &str, size: u64, cap: u64) -> Result<Vec<u8>> {
        trace_request("GET", url);
        let mut resp = self.http.get(url).send().await.map_err(reqwest::Error::without_url).with_context(|| format!("downloading {name}"))?;
        let status = resp.status();
        if !status.is_success() {
            bail!("downloading {name} returned {status}");
        }
        let mut bytes = Vec::new();
        // A size the service misstates is only a guess at the buffer.
        let _ = bytes.try_reserve_exact(usize::try_from(size.min(cap)).unwrap_or(0));
        while let Some(chunk) = resp.chunk().await.map_err(reqwest::Error::without_url).with_context(|| format!("reading {name}"))? {
            if bytes.len() as u64 + chunk.len() as u64 > cap {
                bail!("{name} came to more than {cap} bytes, the most read here");
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    /// OneDrive's rendered thumbnail of a shared item (a video's poster, a
    /// document's first page), as JPEG bytes, or None if it has none.
    pub async fn share_item_thumbnail(&self, share_url: &str) -> Result<Option<Vec<u8>>> {
        use base64::Engine as _;
        let host = sharepoint_host(share_url)?;
        let token = self.sharepoint_token(&host).await?;
        let encoded = format!("u!{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(share_url.as_bytes()));
        let url = format!("https://{host}/_api/v2.0/shares/{encoded}/driveItem/thumbnails/0/large/content");
        trace_request("GET", &url);
        let resp = self.http.get(&url).bearer_auth(token).send().await.context("thumbnail request failed")?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("thumbnail returned {status}: {}", truncate(&text));
        }
        Ok(Some(resp.bytes().await.context("reading thumbnail")?.to_vec()))
    }

    /// A bearer token for a SharePoint host (`x-my.sharepoint.com`), as
    /// [`sharepoint_host`] finds one.
    async fn sharepoint_token(&self, host: &str) -> Result<String> {
        self.tokens.token(&format!("https://{host}/.default")).await
    }

    /// The recording's transcript tracks.
    pub async fn drive_item_transcripts(&self, host: &str, drive_id: &str, item_id: &str) -> Result<Vec<crate::api::models::TranscriptInfo>> {
        let token = self.sharepoint_token(host).await?;
        let url = format!("{}/_api/v2.1/drives/{drive_id}/items/{item_id}?select=media/transcripts&$expand=media/transcripts", self.read_origin(host));
        trace_request("GET", &url);
        let resp = self.http.get(&url).bearer_auth(token).header("Accept", "application/json").send().await.context("transcripts request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading transcripts")?;
        if !status.is_success() {
            bail!("transcripts returned {status}: {}", truncate(&text));
        }
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing transcripts")?;
        Ok(v
            .pointer("/media/transcripts")
            .and_then(|t| t.as_array())
            .into_iter()
            .flatten()
            .filter_map(|t| {
                Some(crate::api::models::TranscriptInfo {
                    id: t.get("id")?.as_str()?.to_string(),
                    display_name: t.get("displayName").and_then(|d| d.as_str()).unwrap_or("transcript").to_string(),
                    language: t.get("languageTag").and_then(|l| l.as_str()).map(str::to_string),
                })
            })
            .collect())
    }

    /// Read the first transcript track of this particular recording.
    pub async fn recording_transcript(&self, href: &str) -> Result<String> {
        let host = sharepoint_host(href)?;
        let (drive, item, _) = self.share_link_item(href).await?;
        let tracks = self.drive_item_transcripts(&host, &drive, &item).await?;
        let track = tracks.first().context("this recording has no transcript")?;
        self.transcript_vtt(&host, &drive, &item, &track.id).await
    }

    /// A transcript track as WebVTT text.
    pub async fn transcript_vtt(&self, host: &str, drive_id: &str, item_id: &str, transcript_id: &str) -> Result<String> {
        let token = self.sharepoint_token(host).await?;
        let url = format!(
            "{}/_api/v2.1/drives/{drive_id}/items/{item_id}/media/transcripts/{transcript_id}/streamContent?is=1&applymediaedits=false", self.read_origin(host)
        );
        trace_request("GET", &url);
        let resp = self.http.get(&url).bearer_auth(token).send().await.context("transcript request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading transcript")?;
        if !status.is_success() {
            bail!("transcript returned {status}: {}", truncate(&text));
        }
        Ok(text)
    }

    /// Download a pre-authorised URL to `path`, streaming; returns bytes
    /// written. Its errors never carry the URL, which is a credential
    /// while it lasts.
    #[cfg(not(target_arch = "wasm32"))]
    pub async fn download_to_file(&self, url: &str, path: &std::path::Path) -> Result<u64> {
        use tokio::io::AsyncWriteExt as _;
        trace_request("GET", url);
        let mut resp = self.http.get(url).send().await.map_err(reqwest::Error::without_url).context("download request failed")?;
        if !resp.status().is_success() {
            bail!("download returned {}", resp.status());
        }
        let total = resp.content_length();
        log::info!("download: {} bytes expected -> {}", total.unwrap_or(0), path.display());
        let mut file = tokio::fs::File::create(path).await.with_context(|| format!("creating {}", path.display()))?;
        let mut written = 0u64;
        let mut next_mark = 8 << 20;
        loop {
            let chunk = match resp.chunk().await.map_err(reqwest::Error::without_url) {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(e) => {
                    log::warn!("download: stream failed after {written} bytes: {e:#}");
                    return Err(e).context("reading download");
                }
            };
            file.write_all(&chunk).await.context("writing download")?;
            written += chunk.len() as u64;
            if written >= next_mark {
                log::info!("download: {} MB so far", written >> 20);
                next_mark += 32 << 20;
            }
        }
        // (A write's own failure, a full disk's say, comes with the next
        // call on the file: the last one's comes here.)
        file.flush().await.context("writing download")?;
        log::info!("download: done, {written} bytes");
        if let Some(total) = total {
            if written < total {
                bail!("download ended early: {written} of {total} bytes");
            }
        }
        Ok(written)
    }

    // ---- Emoji catalogs ----

    /// The Fluent emoji catalog the official picker shows: the public CDN's
    /// metadata for the asset version the web client's config names
    /// (`emoticonAssetVersion`), or a known version if the config can't be
    /// read.
    pub async fn emoji_catalog(&self) -> Result<EmojiCatalog> {
        const KNOWN_VERSION: &str = "ec4576179210cde40ce5494513213583";
        let config_url = "https://config.teams.microsoft.com/config/v1/MicrosoftTeams/1415_1.0.0.0?environment=prod&experience=react-web-client&buildType=production";
        let version = match self.fetch_public(config_url).await {
            Ok(body) => String::from_utf8_lossy(&body)
                .split("\"emoticonAssetVersion\":\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .filter(|v| v.len() == 32 && v.chars().all(|c| c.is_ascii_hexdigit()))
                .map(str::to_string)
                .unwrap_or_else(|| KNOWN_VERSION.to_string()),
            Err(e) => {
                log::warn!("teams config not read, using the known emoji asset version: {e:#}");
                KNOWN_VERSION.to_string()
            }
        };
        let url = format!(
            "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v1/metadata/{version}/en-us.json"
        );
        let body = self.fetch_public(&url).await?;
        serde_json::from_slice(&body).context("parsing the emoji catalog")
    }

    /// The tenant's custom emoji: names and the AMS document ids of their
    /// artwork.
    pub async fn custom_emoji(&self) -> Result<EmojiCatalog> {
        let token = self.tokens.token(consts::RES_CSA).await?;
        let url = format!("{}/api/csa/{}/api/v1/customemoji/metadata", self.api_base(), consts::REGION);
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .context("custom emoji request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading custom emoji metadata")?;
        if !status.is_success() {
            bail!("custom emoji metadata returned {status}: {}", truncate(&text));
        }
        serde_json::from_str(&text).context("parsing custom emoji metadata")
    }

    /// Make a custom emoji for the tenant, as the official client does
    /// (captured 2026-10-16): the picture goes up as an asyncgw object
    /// readable by the whole tenant (`pish/image`, bearer auth), then its
    /// metadata is posted with the name as its one shortcut. Returns the
    /// emoji's id (`<name>;<document id>`), which messages and reactions
    /// use. Validate before creating the tenant-readable object.
    pub async fn create_custom_emoji(&self, name: &str, bytes: Vec<u8>) -> Result<String> {
        self.write_guard("making a custom emoji", Change::Other)?;
        if let Some(why) = super::custom_emoji::name_problem(name) {
            bail!(why);
        }
        if !(1..=super::custom_emoji::MAX_BYTES).contains(&bytes.len()) {
            bail!(super::custom_emoji::SIZE_ERROR);
        }
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let tenant = self.tokens.tenant_id().await;
        let body = json!({
            "type": "pish/image",
            "permissions": { format!("*:tid:{tenant}"): ["read"] },
            "sharingMode": "Unknown",
        });
        let gateway = "https://us-prod.asyncgw.teams.microsoft.com";
        #[cfg(feature = "test-service")]
        let gateway = self.test_service.as_deref().unwrap_or(gateway);
        let url = format!("{gateway}/v1/objects/");
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&token)
            .header("x-ms-client-version", "1415/26080200620")
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .json(&body)
            .send()
            .await
            .context("emoji object create request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading emoji object response")?;
        if !status.is_success() {
            bail!("emoji object create returned {status}: {}", truncate(&text));
        }
        let document_id = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("id")?.as_str().map(str::to_string))
            .context("emoji object response carried no id")?;
        let url = format!("{gateway}/v1/objects/{document_id}/content/imgpsh");
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(&token)
            .header("x-ms-client-version", "1415/26080200620")
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .send()
            .await
            .context("emoji picture upload failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("emoji picture upload returned {status}: {}", truncate(&text));
        }
        let csa = self.tokens.token(consts::RES_CSA).await?;
        let url = format!("{}/api/csa/{}/api/v1/customemoji/metadata", self.api_base(), consts::REGION);
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(csa)
            .json(&json!({ "shortcuts": [name], "documentId": document_id }))
            .send()
            .await
            .context("custom emoji metadata request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading custom emoji metadata response")?;
        if !status.is_success() {
            bail!("custom emoji metadata returned {status}: {}", truncate(&text));
        }
        let id = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("id")?.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{name};{document_id}"));
        Ok(id)
    }

    /// A custom emoji's artwork (PNG, or GIF when animated): the
    /// `imgt2_anim` rendition of its document, as the web client draws.
    pub async fn fetch_custom_emoji_image(&self, document_id: &str) -> Result<Option<Vec<u8>>> {
        self.fetch_object_view(document_id, "imgt2_anim").await
    }

    /// Search the directory for people by name (substrate suggestions).
    pub async fn search_people(&self, query: &str) -> Result<Vec<crate::api::models::Person>> {
        use crate::api::models::{Person, SuggestionsResponse};
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let token = self.tokens.token(consts::RES_SUBSTRATE).await?;
        let body = json!({
            "EntityRequests": [{
                "Query": { "QueryString": query, "DisplayQueryString": query },
                "EntityType": "People",
                "Size": 12,
                "Fields": ["Id", "DisplayName", "EmailAddresses", "GivenName", "Surname"],
            }],
            "Scenario": { "Name": "teams.newchat" },
            "Cvid": uuid::Uuid::new_v4().to_string(),
            "AppName": "Microsoft Teams",
        });
        let resp = self
            .http
            .post("https://substrate.office.com/search/api/v1/suggestions")
            .bearer_auth(token)
            .header("Content-Type", "application/json")
            .json(&body)
            .send()
            .await
            .context("people search request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading people search body")?;
        if !status.is_success() {
            bail!("people search returned {status}: {}", truncate(&text));
        }
        let parsed: SuggestionsResponse =
            serde_json::from_str(&text).context("parsing people search response")?;
        let mut seen = std::collections::HashSet::new();
        let people = parsed
            .groups
            .into_iter()
            .flat_map(|g| g.suggestions)
            .filter_map(|s| {
                let raw_id = s.id?;
                let object_id = raw_id.split('@').next().unwrap_or(&raw_id).to_string();
                if object_id.is_empty() || !seen.insert(object_id.clone()) {
                    return None;
                }
                Some(Person {
                    object_id,
                    display_name: s.display_name.unwrap_or_else(|| "Unknown".into()),
                    email: s.email_addresses.into_iter().next(),
                })
            })
            .collect();
        Ok(people)
    }

    /// Fetch a user's profile picture bytes (JPEG), or `None` if they have none.
    pub async fn fetch_avatar(&self, user_id: &str) -> Result<Option<Vec<u8>>> {
        let token = self.tokens.token(consts::RES_MT).await?;
        let me = self.tokens.user_id().await;
        let url = format!(
            "{}/api/mt/{}/beta/users/{}/profilepicturev2/8:orgid:{}?displayname=&size=HR64x64",
            self.api_base(),
            consts::REGION,
            me,
            user_id,
        );
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .send()
            .await
            .context("avatar request failed")?;
        if !picture_answered(resp.status())? {
            return Ok(None);
        }
        let bytes = resp.bytes().await.context("reading avatar bytes")?;
        if bytes.is_empty() {
            return Ok(None);
        }
        Ok(Some(bytes.to_vec()))
    }

    /// Fetch calendar events between two RFC-3339 instants.
    pub async fn list_calendar(
        &self,
        start: &str,
        end: &str,
    ) -> Result<Vec<crate::api::models::CalendarEvent>> {
        let text = self.list_calendar_raw(start, end).await?;
        let parsed: crate::api::models::CalendarResponse =
            serde_json::from_str(&text).context("parsing calendar response")?;
        Ok(parsed.value)
    }

    /// Probe helper: GET `…/api/mt/{region}/v2.0/{path}` with the MT token,
    /// returning the status and body without interpreting either.
    pub async fn mt_get_raw(&self, path: &str) -> Result<(u16, String)> {
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!("{}/api/mt/{}/v2.0/{}", self.api_base(), consts::REGION, path);
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .header("Accept", "application/json")
            .send()
            .await
            .context("mt request failed")?;
        let status = resp.status().as_u16();
        let text = resp.text().await.context("reading mt body")?;
        Ok((status, text))
    }

    /// A raw POST to the middle tier (probes): `path` is relative to
    /// `/api/mt/<region>/`, version included.
    pub async fn mt_post_raw(&self, path: &str, body: &serde_json::Value) -> Result<(u16, String)> {
        self.write_guard("a raw middle-tier POST", Change::Other)?;
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!("{}/api/mt/{}/{}", self.api_base(), consts::REGION, path);
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(body)
            .send()
            .await
            .context("mt request failed")?;
        let status = resp.status().as_u16();
        let text = resp.text().await.context("reading mt body")?;
        Ok((status, text))
    }

    /// The calendar view's raw JSON (for probes and for fields we don't
    /// model yet).
    pub async fn list_calendar_raw(&self, start: &str, end: &str) -> Result<String> {
        let token = self.tokens.token(consts::RES_MT).await?;
        let url = format!(
            "{}/api/mt/{}/v2.0/me/calendars/default/calendarView\
             ?StartDate={}&EndDate={}&shouldDecryptData=true",
            self.api_base(),
            consts::REGION,
            urlencode(start),
            urlencode(end),
        );
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .header("Accept", "application/json")
            .send()
            .await
            .context("calendar request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading calendar body")?;
        if !status.is_success() {
            bail!("calendar request returned {status}: {}", truncate(&text));
        }
        Ok(text)
    }

    /// Send an HTML message to a conversation. Returns on 201.
    pub async fn send_message(&self, conv_id: &str, html: &str) -> Result<()> {
        self.post_message(conv_id, html, serde_json::json!({}), &[]).await.map(drop)
    }

    /// Follow or unfollow a channel thread, the two writes the official
    /// client makes: the thread's rcmetadata flag (`f` 1 to follow, 3 to
    /// stop) and a `follow` emotion on its root (1 on, 0 off).
    pub async fn set_thread_follow(&self, channel_id: &str, root_id: &str, follow: bool) -> Result<()> {
        self.write_guard("following a thread", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let me = self.tokens.user_id().await;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/8:orgid:{me}/conversations/{}/rcmetadata/{root_id}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(channel_id)
        );
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .bearer_auth(token)
            .json(&json!({ "f": if follow { 1 } else { 3 } }))
            .send()
            .await
            .context("thread follow request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("thread follow returned {status}: {}", truncate(&text));
        }
        self.set_message_property(channel_id, root_id, "emotions", json!({ "key": "follow", "value": if follow { 1 } else { 0 } })).await
    }

    /// We have read a thread up to `latest_reply_id`.
    pub async fn mark_thread_read(&self, channel_id: &str, root_id: &str, latest_reply_id: i64) -> Result<()> {
        self.write_guard("marking a thread read", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/rcmetadata/{root_id}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(channel_id)
        );
        trace_request("PUT", &url);
        let resp = self.http.put(&url).bearer_auth(token).json(&json!({ "ch": latest_reply_id })).send().await.context("thread read request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("thread read returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// A channel's threads with our follow state, the page the official
    /// client's Followed threads view asks each channel for.
    pub async fn followed_thread_page(&self, channel_id: &str, team_id: &str) -> Result<crate::api::models::PostsResponse> {
        // Classic channels have no threads to follow and refuse the query;
        // once one has said so it isn't asked again.
        if self.classic_channels.lock().map(|c| c.contains(channel_id)).unwrap_or(false) {
            return Ok(crate::api::models::PostsResponse::default());
        }
        match self.channel_posts_page_sized(channel_id, team_id, "threadedPostsOnly=true&includeRcMetadata=true", 20).await {
            Ok(page) => Ok(page),
            Err(e) if e.to_string().contains("undefined modality") => {
                self.note_classic_channel(channel_id);
                Ok(crate::api::models::PostsResponse::default())
            }
            Err(e) => Err(e),
        }
    }

    /// Add people to a group chat. `share_history_time` is what the official
    /// client's dialog sends: 0 for none, -1 for all of it, or a time in
    /// epoch ms to share from.
    pub async fn add_members(&self, conv_id: &str, object_ids: &[String], share_history_time: i64) -> Result<()> {
        self.write_guard("adding people to a chat", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!("{}/api/chatsvc/{}/v1/threads/{}/members", self.api_base(), consts::REGION, encode_conv_id(conv_id));
        let members: Vec<serde_json::Value> = object_ids
            .iter()
            .map(|id| json!({ "id": format!("8:orgid:{id}"), "role": "Admin", "shareHistoryTime": share_history_time }))
            .collect();
        let body = json!({ "members": members });
        trace_request("PUT", &url);
        let resp = self.http.put(&url).bearer_auth(token).json(&body).send().await.context("add members request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("add members returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// The sharing link of a meeting's notes page, if it has one: the
    /// meeting collab service lists the meeting's resources by its thread,
    /// calendar uid and organizer, the organizer as `<oid>@<tenant>` in
    /// our tenant (captured 2026-09-17).
    /// `occurrence`: `ical_uid` is one occurrence of a recurring meeting
    /// (see `notes::occurrence_ical_uid`), asked for as the web client asks
    /// (captured 2026-09-23: `isSeriesMeeting=true`, meeting type Recurring).
    pub async fn meeting_notes_link(&self, thread_id: &str, ical_uid: &str, organizer_id: &str, occurrence: bool) -> Result<Option<String>> {
        let token = self.tokens.token(consts::RES_COLLAB).await?;
        let tenant = self.tokens.tenant_id().await;
        let url = format!(
            "{}/api/mcps/us/contents/?threadId={}&iCalUid={}&organizerId={}&{}",
            self.collab_base(),
            urlencode(thread_id),
            urlencode(ical_uid),
            urlencode(&format!("{organizer_id}@{tenant}")),
            if occurrence { "isSeriesMeeting=true" } else { "messageId=0" }
        );
        trace_request("GET", &url);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .header("x-ms-caller-name", "CalendarMeetingDetails")
            .header("x-ms-meeting-type", if occurrence { "Recurring" } else { "Scheduled" })
            .send()
            .await
            .context("meeting contents request failed")?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("meeting contents returned {status}: {}", truncate(&text));
        }
        let parsed: serde_json::Value = serde_json::from_str(&text).context("parsing meeting contents")?;
        Ok(parsed
            .get("resources")
            .and_then(|r| r.as_array())
            .and_then(|r| r.iter().find(|x| x.get("type").and_then(|t| t.as_str()) == Some("notes")))
            .and_then(|n| n.get("location").and_then(|l| l.as_str()))
            .map(String::from))
    }

    /// The meeting's notes link: under today's occurrence first (a
    /// recurring meeting keeps its notes per occurrence, the chat naming
    /// only the series), then under the uid as given.
    pub async fn find_meeting_notes_link(&self, thread_id: &str, ical_uid: &str, organizer_id: &str) -> Result<Option<String>> {
        let today = chrono::Local::now().date_naive();
        let occurrence = crate::notes::occurrence_ical_uid(ical_uid, today);
        if occurrence != ical_uid {
            match self.meeting_notes_link(thread_id, &occurrence, organizer_id, true).await {
                Ok(Some(link)) => return Ok(Some(link)),
                Ok(None) => {}
                Err(e) => log::info!("notes of today's occurrence: {e:#}; asking for the series"),
            }
        }
        self.meeting_notes_link(thread_id, ical_uid, organizer_id, false).await
    }

    /// The container a Loop sharing link names: from the link's own
    /// `nav` ids when it carries them (what the web client does; Graph
    /// refuses a notes link in a colleague's OneDrive with 403 accessDenied
    /// though the container itself opens), else through Graph's shares.
    pub async fn loop_file(&self, link: &str) -> Result<LoopFile> {
        match LoopFile::from_link(link) {
            Some(file) => Ok(file),
            None => self.resolve_share(link).await,
        }
    }

    /// Resolve a sharing link to the drive item it points at, through
    /// Graph's shares (the link, base64url, as the share id).
    pub async fn resolve_share(&self, link: &str) -> Result<LoopFile> {
        use base64::Engine as _;
        let token = self.tokens.token(consts::RES_GRAPH).await?;
        let id = format!("u!{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(link));
        let url = format!("https://graph.microsoft.com/v1.0/shares/{id}?expand=driveitem(select=id,name,webDavUrl,parentReference)");
        trace_request("GET", &url);
        let resp = self.http.get(&url).bearer_auth(token).send().await.context("share request failed")?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("share lookup returned {status}: {}", truncate(&text));
        }
        let parsed: serde_json::Value = serde_json::from_str(&text).context("parsing the share")?;
        let item = parsed.get("driveItem").context("share without a drive item")?;
        let s = |p: &str| item.pointer(p).and_then(|v| v.as_str()).map(String::from);
        let web_dav = s("/webDavUrl").context("drive item without a webDavUrl")?;
        let host = web_dav.split('/').nth(2).context("webDavUrl without a host")?.to_string();
        Ok(LoopFile {
            host,
            drive_id: s("/parentReference/driveId").context("drive item without a drive id")?,
            item_id: s("/id").context("drive item without an id")?,
            name: s("/name").unwrap_or_default(),
            share_link: link.to_string(),
        })
    }

    /// A Fluid op-stream request as the web client's driver makes it: a
    /// POST whose multipart body carries the headers (the token, the method
    /// override, the sharing link the access comes through).
    async fn fluid_request(&self, file: &LoopFile, path: &str, accept: &str) -> Result<reqwest::Response> {
        self.fluid_request_with(file, path, accept, "GET", &[]).await
    }

    /// A Fluid op-stream request as the web client's driver makes it: a
    /// POST whose multipart body carries the headers (the token, the method
    /// override, the sharing link the access comes through, and `extra`
    /// lines such as the epoch).
    async fn fluid_request_with(&self, file: &LoopFile, path: &str, accept: &str, method: &str, extra: &[String]) -> Result<reqwest::Response> {
        let token = self.sharepoint_token(&file.host).await?;
        let boundary = uuid::Uuid::new_v4().to_string();
        let extra = extra.iter().map(|l| format!("{l}\r\n")).collect::<String>();
        let body = format!(
            "--{boundary}\r\nX-CLP-Compliant-App: true\r\n{extra}Authorization: Bearer {token}\r\nX-HTTP-Method-Override: {method}\r\nprefer: manualredirect\r\nsl: {}\r\n_post: 1\r\n\r\n--{boundary}--",
            file.share_link.split('?').next().unwrap_or(&file.share_link)
        );
        let url = format!("{}/_api/v2.1/drives/{}/items/{}/opStream/{path}", self.op_stream_base(&file.host), file.drive_id, file.item_id);
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .header("Accept", accept)
            .header("Content-Type", format!("multipart/form-data;boundary={boundary}"))
            .body(body)
            .send()
            .await
            .context("op stream request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("op stream {path} returned {status}: {}", truncate(&text));
        }
        Ok(resp)
    }

    /// Join the container's session for its live op stream (captured
    /// 2026-09-22): the socket host, the document and tenant the socket is
    /// told, and the token it takes (the session's own, or the storage
    /// token when the session gives none, as the web client's driver does),
    /// with the gate's leave to write the page or its refusal.
    pub async fn loop_join_session(&self, file: &LoopFile, epoch: Option<&str>) -> Result<LoopSession> {
        let mut extra = vec!["Content-Type: application/json".to_string(), "Prefer: FluidRemoveCheckAccess".to_string()];
        if let Some(epoch) = epoch {
            extra.insert(0, format!("x-fluid-epoch: {epoch}"));
        }
        let resp = self.fluid_request_with(file, "joinSession?ump=1", "application/json", "POST", &extra).await?;
        let text = resp.text().await.context("reading the session")?;
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing the session")?;
        let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
        let socket = s("deltaStreamSocketUrl").context("session without a socket url")?;
        // The socket's token: the session's own when it gives one, else a
        // token for ODSP's push channel (what the web client sends; the
        // storage token is refused).
        let token = match s("socketToken").filter(|t| !t.is_empty()) {
            Some(t) => t,
            None => self.tokens.token(consts::RES_PUSHCHANNEL).await?,
        };
        let socket_host = socket.trim_start_matches("https://").trim_end_matches("/fluid").trim_end_matches('/').to_string();
        Ok(LoopSession {
            socket_url: self.notes_socket_url(&socket_host),
            socket_host,
            document_id: s("id").context("session without a document id")?,
            tenant_id: s("runtimeTenantId").unwrap_or_default(),
            token,
            epoch: epoch.map(String::from),
            write: self.loop_write(),
        })
    }

    /// The latest snapshot of a Loop page's container, in ODSP's compact
    /// form (`notes::compact`).
    pub async fn loop_snapshot(&self, file: &LoopFile) -> Result<LoopSnapshot> {
        let resp = self.fluid_request(file, "snapshots/trees/latest?ump=1&mds=6291456", "application/json, application/ms-fluid; v=1.0").await?;
        let epoch = resp.headers().get("x-fluid-epoch").and_then(|v| v.to_str().ok()).map(String::from);
        Ok(LoopSnapshot { bytes: resp.bytes().await.context("reading the snapshot")?.to_vec(), epoch })
    }

    /// The container's ops after `since` (sequence numbers greater than
    /// it), each a sequenced message.
    pub async fn loop_ops(&self, file: &LoopFile, since: i64) -> Result<Vec<serde_json::Value>> {
        let path = format!("?ump=1&filter=sequenceNumber%20ge%20{}%20and%20sequenceNumber%20le%20{}", since + 1, since + 5000);
        let resp = self.fluid_request(file, &path, "application/json").await?;
        let text = resp.text().await.unwrap_or_default();
        let parsed: serde_json::Value = serde_json::from_str(&text).context("parsing the ops")?;
        Ok(parsed
            .get("value")
            .and_then(|v| v.as_array())
            .map(|v| {
                v.iter()
                    .map(|x| match x.get("op") {
                        Some(serde_json::Value::String(s)) => serde_json::from_str(s).unwrap_or(serde_json::Value::Null),
                        Some(o) => o.clone(),
                        None => x.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Create a group chat of these people (object ids, ourselves included),
    /// as the web client does to carry a call escalated from a 1:1 (captured
    /// 2026-09-17): every member an Admin, `threadType: chat`. Returns the
    /// thread id.
    pub async fn create_group_chat(&self, object_ids: &[String]) -> Result<String> {
        self.create_named_group_chat(object_ids, None).await
    }

    pub async fn create_named_group_chat(&self, object_ids: &[String], topic: Option<&str>) -> Result<String> {
        self.write_guard("making a group chat", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!("{}/api/chatsvc/{}/v1/threads", self.api_base(), consts::REGION);
        let members: Vec<serde_json::Value> = object_ids.iter().map(|id| json!({"id": format!("8:orgid:{id}"), "role": "Admin"})).collect();
        let mut body = json!({"members": members, "properties": {"threadType": "chat"}});
        if let Some(topic) = topic {
            body["properties"]["topic"] = json!(topic);
        }
        trace_request("POST", &url);
        let resp = self.http.post(&url).bearer_auth(token).json(&body).send().await.context("create group chat request failed")?;
        let status = resp.status();
        // The new thread's id: the service names it in the Location header
        // (`…/v1/threads/<id>`), with an empty body as often as one that
        // carries the thread resource.
        let location = resp.headers().get("location").and_then(|v| v.to_str().ok()).map(String::from);
        let text = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("create group chat returned {status}: {}", truncate(&text));
        }
        if let Some(id) = location.as_deref().and_then(|l| l.rsplit('/').next()).filter(|id| id.starts_with("19:")) {
            return Ok(id.to_string());
        }
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        parsed
            .pointer("/threadResource/id")
            .and_then(|v| v.as_str())
            .map(String::from)
            .with_context(|| format!("the new group chat came back without an id (location {location:?}, body {})", truncate(&text)))
    }

    /// Remove someone from a group chat (ourselves included: that is
    /// leaving it).
    pub async fn remove_member(&self, conv_id: &str, object_id: &str) -> Result<()> {
        self.write_guard("removing someone from a chat", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!(
            "{}/api/chatsvc/{}/v1/threads/{}/members/8:orgid:{object_id}",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id)
        );
        trace_request("DELETE", &url);
        let resp = self.http.delete(&url).bearer_auth(token).send().await.context("remove member request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("remove member returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Name a group chat (an empty name takes the name away, so it reads
    /// as its members again).
    pub async fn set_topic(&self, conv_id: &str, topic: &str) -> Result<()> {
        self.write_guard("naming a chat", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!("{}/api/chatsvc/{}/v1/threads/{}/properties?name=topic", self.api_base(), consts::REGION, encode_conv_id(conv_id));
        trace_request("PUT", &url);
        let resp = self.http.put(&url).bearer_auth(token).json(&json!({ "topic": topic })).send().await.context("topic request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("topic returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// GIFs for the picker: the Giphy message extension the official client
    /// runs through the middle tier, trending when `query` is empty.
    pub async fn search_gifs(&self, query: &str) -> Result<Vec<crate::api::models::Gif>> {
        let token = self.tokens.token(consts::RES_MT).await?;
        let skype_token = self.authorize_calling().await?.skype_token;
        let url = format!(
            "{}/api/mt/{}/beta/commands/com.microsoft.teamspace.inputextension.giphy/execute?version=1.0",
            self.api_base(),
            consts::REGION
        );
        let body = json!([
            { "name": "query", "value": query },
            { "name": "rating", "value": "y" },
            { "name": "limit", "value": "27" },
            { "name": "lang", "value": "en-us" }
        ]);
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("x-skypetoken", skype_token)
            .header("x-ms-client-type", "cdlworker")
            .header("x-ms-client-version", "1415/26081319314")
            .json(&body)
            .send()
            .await
            .context("gif search request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading gif search response")?;
        if !status.is_success() {
            bail!("gif search returned {status}: {}", truncate(&text));
        }
        let v: serde_json::Value = serde_json::from_str(&text).context("parsing gif search")?;
        let mut out = Vec::new();
        for grid in v.get("result").and_then(|r| r.as_array()).into_iter().flatten() {
            for item in grid.get("result").and_then(|r| r.as_array()).into_iter().flatten() {
                let fields: HashMap<String, String> = item
                    .get("fieldValues")
                    .and_then(|f| f.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|f| Some((f.get("fieldName")?.as_str()?.to_string(), f.get("fieldValue")?.as_str()?.to_string())))
                            .collect()
                    })
                    .unwrap_or_default();
                let num = |k: &str| fields.get(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
                let url = item.get("composeValue").and_then(|c| c.as_str()).or(fields.get("image").map(String::as_str)).unwrap_or("").to_string();
                if url.is_empty() {
                    continue;
                }
                // Giphy's WebP rendition sits beside the GIF: `giphy.webp`.
                let webp = match url.rsplit_once("/giphy.gif") {
                    Some((head, tail)) => format!("{head}/giphy.webp{tail}"),
                    None => url.clone(),
                };
                out.push(crate::api::models::Gif {
                    webp,
                    title: fields.get("title").cloned().unwrap_or_default(),
                    url,
                    width: num("width"),
                    height: num("height"),
                    preview: fields.get("previewImageFW").or(fields.get("previewImage")).cloned().unwrap_or_default(),
                    preview_width: num("previewImageFWWidth"),
                    preview_height: num("previewImageFWHeight"),
                });
            }
        }
        Ok(out)
    }

    /// Send a GIF: the read-only Giphy block the official client's composer
    /// inserts, between two empty paragraphs, with the usual properties.
    pub async fn send_gif(&self, conv_id: &str, gif: &crate::api::models::Gif) -> Result<()> {
        let label = format!("{} (GIF Image)", gif.title);
        let esc = |s: &str| s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
        let html = format!(
            "<p>&nbsp;</p><readonly aria-label=\"{label}\" contenteditable=\"false\" itemtype=\"http://schema.skype.com/Giphy\" title=\"{label}\"><img style=\"height:auto;margin-top:4px;max-width:100%;\" src=\"{src}\" width=\"{w}\" height=\"{h}\" alt=\"{label}\"></readonly><p>&nbsp;</p>",
            label = esc(&label),
            src = esc(&gif.url),
            w = gif.width,
            h = gif.height
        );
        let properties = json!({
            "importance": "", "subject": "", "title": "", "cards": "[]", "links": "[]", "mentions": "[]",
            "onbehalfof": null, "files": "[]", "policyViolation": null, "formatVariant": "TEAMS"
        });
        self.post_message(conv_id, &html, properties, &[]).await.map(drop)
    }

    /// Tell a conversation we're composing: the empty `Control/Typing`
    /// control message the official client posts (at most every 20 s while
    /// typing).
    pub async fn send_typing(&self, conv_id: &str) -> Result<()> {
        self.write_guard("sending a typing notice", Change::Message(conv_id))?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let body = json!({ "content": "", "contenttype": "Application/Message", "messagetype": "Control/Typing" });
        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
        );
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("typing notification request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("typing notification returned {status}: {}", truncate(&text));
        }
        Ok(())
    }

    /// Send a message with `properties` (`mentions` naming people, as
    /// `util::compose_html_mentions` builds it; `files` for files shared
    /// from OneDrive) that may reference uploaded images.
    ///
    /// Returns the id the service gave the message, where its answer has
    /// one ([`sent_message_id`]).
    pub async fn send_message_with(&self, conv_id: &str, html: &str, properties: serde_json::Value, ams_ids: &[String]) -> Result<Option<String>> {
        self.post_message(conv_id, html, properties, ams_ids).await.map(|(_, message)| message)
    }

    /// Send a message whose body references uploaded AMS objects (images):
    /// their ids ride along as `amsreferences`, as the official clients
    /// send them.
    pub async fn send_message_with_ams(&self, conv_id: &str, html: &str, ams_ids: &[String]) -> Result<()> {
        self.post_message(conv_id, html, serde_json::json!({}), ams_ids).await.map(drop)
    }

    /// Create an AMS object shared into `conv_id` and upload the image's
    /// bytes; the id slots into an AMSImage tag and `amsreferences`.
    pub async fn upload_image(&self, conv_id: &str, filename: &str, bytes: Vec<u8>) -> Result<String> {
        self.write_guard("uploading a picture", Change::Picture(conv_id))?;
        // AMS (asm.skype.com) authenticates with the Skype token, classic
        // style: `Authorization: skype_token <token>`.
        let token = self.authorize_calling().await?.skype_token;
        let body = serde_json::json!({
            "type": "pish/image",
            "filename": filename,
            "permissions": { conv_id: ["read"] },
            "sharingv2": true,
        });
        // AMS derives a "platform id" from the User-Agent and rejects
        // requests without a browser-shaped one.
        const AMS_UA: &str = BROWSER_UA;
        let url = "https://us-api.asm.skype.com/v1/objects";
        trace_request("POST", url);
        let resp = self
            .http
            .post(url)
            .header("Authorization", format!("skype_token {token}"))
            .header("x-ms-client-version", "1415/26080200620")
            .header(reqwest::header::USER_AGENT, AMS_UA)
            .json(&body)
            .send()
            .await
            .context("image object create request failed")?;
        let status = resp.status();
        let text = resp.text().await.context("reading image object response")?;
        if !status.is_success() {
            bail!("image object create returned {status}: {}", truncate(&text));
        }
        let id = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("id")?.as_str().map(str::to_string))
            .context("image object response carried no id")?;
        let url = format!("https://us-api.asm.skype.com/v1/objects/{id}/content/imgpsh");
        trace_request("PUT", &url);
        let resp = self
            .http
            .put(&url)
            .header("Authorization", format!("skype_token {token}"))
            .header("x-ms-client-version", "1415/26080200620")
            .header(reqwest::header::USER_AGENT, AMS_UA)
            .header("Content-Type", "application/octet-stream")
            .body(bytes)
            .send()
            .await
            .context("image upload request failed")?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("image upload returned {status}: {}", truncate(&text));
        }
        Ok(id)
    }

    /// Include the actual conversation, which a first send may have created.
    pub async fn post_message(&self, conv_id: &str, html: &str, properties: serde_json::Value, ams_ids: &[String]) -> Result<(String, Option<String>)> {
        self.post_message_to(conv_id, html, properties, ams_ids, None).await
    }

    /// [`Self::post_message`]; `made_chat` is the chat just made for this
    /// message, after which a second "no such chat" is the answer.
    async fn post_message_to(&self, conv_id: &str, html: &str, properties: serde_json::Value, ams_ids: &[String], made_chat: Option<String>) -> Result<(String, Option<String>)> {
        self.write_guard("sending a message", Change::Message(conv_id))?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let user_id = self.tokens.user_id().await;
        let display_name = self.tokens.display_name().await.unwrap_or_default();
        let from = format!("8:orgid:{user_id}");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let client_message_id = format!("{}", rand_i64());

        // A reply says which message it quotes (`util::quoted_messages`).
        let properties = crate::util::with_quoted_messages(properties, html);
        let mut body = json!({
            "id": "-1",
            "type": "Message",
            "conversationid": conv_id,
            "content": html,
            "messagetype": "RichText/Html",
            "contenttype": "Text",
            "clientmessageid": client_message_id,
            "imdisplayname": display_name,
            "from": from,
            "composetime": now,
            "originalarrivaltime": now,
            "properties": properties,
        });
        if !ams_ids.is_empty() {
            body["amsreferences"] = serde_json::json!(ams_ids);
        }

        let url = format!(
            "{}/api/chatsvc/{}/v1/users/ME/conversations/{}/messages",
            self.api_base(),
            consts::REGION,
            encode_conv_id(conv_id),
        );
        trace_request("POST", &url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(token)
            .header("behavioroverride", "redirectAs404")
            .json(&body)
            .send()
            .await
            .context("send message request failed")?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if status.is_success() {
            return Ok((conv_id.to_owned(), sent_message_id(&text)));
        }
        // A chat with one person that nobody has written in yet is not
        // there to post to: it is made as the web client makes one, and the
        // message posted again. (The web client makes the chat before its
        // first message, captured 2026-09-17 and 2026-10-06.)
        if status == reqwest::StatusCode::NOT_FOUND && made_chat.is_none() {
            if let Some(members) = one_on_one_members(conv_id) {
                log::info!("the chat {conv_id} is not made yet ({}): making it", truncate(&text));
                let made = self.create_one_on_one(&members).await?.unwrap_or_else(|| conv_id.to_string());
                if made != conv_id {
                    log::warn!("the chat made for {conv_id} is {made}");
                }
                return Box::pin(self.post_message_to(&made, html, properties, ams_ids, Some(made.clone()))).await;
            }
        }
        bail!("send message returned {status}: {}", truncate(&text));
    }

    /// Make the chat of two people (object ids, ours among them), as the
    /// web client does before the first message of a new one: both Admins
    /// of a chat with a fixed roster that is the one chat of the two.
    /// Returns the thread id the service names for it, if it names one.
    async fn create_one_on_one(&self, object_ids: &[String; 2]) -> Result<Option<String>> {
        self.write_guard("making a chat", Change::Other)?;
        let token = self.tokens.token(consts::RES_CHATSVC).await?;
        let url = format!("{}/api/chatsvc/{}/v1/threads", self.api_base(), consts::REGION);
        let members: Vec<serde_json::Value> = object_ids.iter().map(|id| json!({"id": format!("8:orgid:{id}"), "role": "Admin"})).collect();
        let body = json!({"members": members, "properties": {"threadType": "chat", "fixedRoster": true, "uniquerosterthread": true}});
        trace_request("POST", &url);
        let resp = self.http.post(&url).bearer_auth(token).header("behavioroverride", "redirectAs404").json(&body).send().await.context("chat creation request failed")?;
        let status = resp.status();
        let location = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()).map(str::to_string);
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            bail!("making the chat returned {status}: {}", truncate(&text));
        }
        Ok(location.as_deref().and_then(|l| l.rsplit('/').next()).filter(|id| id.starts_with("19:")).map(str::to_string))
    }
}

/// The id of a message just posted, from the service's answer to the post
/// (`{"OriginalArrivalTime": <ms>}`): a message's id is the time it
/// arrived, in milliseconds. Held against the id the transcript then gave
/// the message, in the notes chat, 2026-12-03.
fn sent_message_id(answer: &str) -> Option<String> {
    let arrived = serde_json::from_str::<serde_json::Value>(answer).ok()?.get("OriginalArrivalTime")?.clone();
    let id = match arrived {
        serde_json::Value::Number(ms) => ms.as_u64()?.to_string(),
        serde_json::Value::String(ms) => ms,
        _ => return None,
    };
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// The two people of a one-to-one chat's id (`19:<a>_<b>@unq.gbl.spaces`).
fn one_on_one_members(conv_id: &str) -> Option<[String; 2]> {
    let (a, b) = conv_id.strip_prefix("19:")?.strip_suffix("@unq.gbl.spaces")?.split_once('_')?;
    (!a.is_empty() && !b.is_empty()).then(|| [a.to_string(), b.to_string()])
}

/// Whether a picture's answer has it: `false` when the service says there
/// is none for us (nobody asks for it again), an error when it only could
/// not say just now.
fn picture_answered(status: reqwest::StatusCode) -> Result<bool> {
    use reqwest::StatusCode;
    if status.is_server_error() || matches!(status, StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT) {
        bail!("the picture was not answered: {status}");
    }
    Ok(status.is_success())
}

/// A service's answer for an error's words: whole where it is an answer
/// (they are read for what they say, `teams_model::failure`), stripped where
/// it is an HTML page, and cut where it is overly long.
fn truncate(s: &str) -> String {
    if looks_like_html(s) {
        return extract_html_refs(s).unwrap_or_else(|| "HTML error response".to_owned());
    }
    truncate_plain(s)
}

fn truncate_plain(s: &str) -> String {
    s.trim().chars().take(2000).collect()
}

/// Minimal percent-encoding for query values (encodes `:` and `+` in ISO times).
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


/// A random positive i64, used for the client message id.
fn rand_i64() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    // Mix in the address of a stack local for a little extra entropy per call.
    let salt = &nanos as *const _ as usize as u128;
    ((nanos ^ salt.rotate_left(17)) & (i64::MAX as u128)) as i64
}

/// The body of a conversation-folders write: the tree version it was
/// based on, the actions, and for a new section its name.
fn folder_request_body(version: u64, actions: Vec<serde_json::Value>, folder_name: Option<&str>) -> serde_json::Value {
    let mut body = serde_json::json!({
        "folderHierarchyVersion": version,
        "supportsAdditionalSystemGeneratedFolders": true,
        "supportsSliceItems": true,
        "actions": actions,
    });
    if let Some(name) = folder_name {
        body["folderName"] = serde_json::Value::from(name);
    }
    body
}

#[cfg(test)]
mod sent_message_tests {
    use super::sent_message_id;

    #[test]
    fn a_posts_answer_gives_the_messages_id() {
        assert_eq!(sent_message_id(r#"{"OriginalArrivalTime":1764771234567}"#).as_deref(), Some("1764771234567"));
        assert_eq!(sent_message_id(r#"{"OriginalArrivalTime":"1764771234567"}"#).as_deref(), Some("1764771234567"));
        for none in ["", "{}", r#"{"OriginalArrivalTime":"soon"}"#, r#"{"OriginalArrivalTime":-4}"#, r#"{"OriginalArrivalTime":null}"#, "created"] {
            assert_eq!(sent_message_id(none), None, "{none}");
        }
    }
}

#[cfg(test)]
mod folder_request_tests {
    use super::*;

    #[test]
    fn a_new_section_is_an_add_folder_action_with_the_name_alongside() {
        // The web client's request, from a capture of "New section".
        let expected: serde_json::Value = serde_json::from_str(
            r#"{"folderHierarchyVersion":1788284488066,"supportsAdditionalSystemGeneratedFolders":true,"supportsSliceItems":true,"folderName":"Propmatic","actions":[{"action":"AddFolder","itemId":"19:a@unq.gbl.spaces"}]}"#,
        )
        .unwrap();
        let actions = vec![serde_json::json!({ "action": "AddFolder", "itemId": "19:a@unq.gbl.spaces" })];
        assert_eq!(folder_request_body(1788284488066, actions, Some("Propmatic")), expected);
    }

    #[test]
    fn a_loop_link_names_its_drive_and_item_in_nav() {
        // nav: base64 of s=%2Fpersonal%2Fsomeone_example_com&d=b!drive&f=01ITEM&c=%2F&fluid=1
        let link = "https://example-my.sharepoint.com/:fl:/g/personal/someone_example_com/IQAbc?nav=cz0lMkZwZXJzb25hbCUyRnNvbWVvbmVfZXhhbXBsZV9jb20mZD1iIWRyaXZlJmY9MDFJVEVNJmM9JTJGJmZsdWlkPTE%3D";
        let file = LoopFile::from_link(link).expect("ids in the link");
        assert_eq!(file.host, "example-my.sharepoint.com");
        assert_eq!(file.drive_id, "b!drive");
        assert_eq!(file.item_id, "01ITEM");
        assert_eq!(file.share_link, link);
    }

    #[test]
    fn a_link_without_nav_ids_needs_the_share_lookup() {
        assert!(LoopFile::from_link("https://example-my.sharepoint.com/:fl:/g/personal/someone/IQAbc").is_none());
        // nav without d and f
        assert!(LoopFile::from_link("https://example-my.sharepoint.com/:fl:/g/personal/someone/IQAbc?nav=cz0lMkZwZXJzb25hbA").is_none());
    }
}

#[cfg(test)]
mod http_error_tests {
    use super::*;

    #[test]
    fn html_error_pages_are_stripped_to_status_and_edge_refs() {
        let html = "<!DOCTYPE html PUBLIC '-//W3C//DTD XHTML 1.0 Transitional//EN' 'http://www.w3.org/TR/xhtml1/DTD/xhtml1-transitional.dtd'>\n\
            <html><head><title>Service Unavailable</title></head><body>\n\
            <p>Our services aren't available right now</p>\n\
            <p>Ref A: 0123456789ABCDEF0123456789ABCDEF Ref B: FXEDGE0100001 Ref C: 2026-10-29T12:00:00Z</p>\n\
            </body></html>";
        assert!(looks_like_html(html));
        let err = HttpStatusError::from_response("updates request", reqwest::StatusCode::SERVICE_UNAVAILABLE, html);
        let text = err.to_string();
        assert_eq!(text, "updates request returned HTTP 503 Service Unavailable (Ref A: 0123456789ABCDEF0123456789ABCDEF, Ref B: FXEDGE0100001)");
        assert!(!text.contains('<') && !text.contains("DOCTYPE"));
        let wrapped: anyhow::Error = err.into();
        assert!(transient_chat_read(&wrapped));

        let plain_html = "<html><body><h1>502 Bad Gateway</h1></body></html>";
        let err = HttpStatusError::from_response("updates request", reqwest::StatusCode::BAD_GATEWAY, plain_html);
        assert_eq!(err.to_string(), "updates request returned HTTP 502 Bad Gateway");
        assert!(transient_chat_read(&err.into()));

        let forbidden = HttpStatusError::from_response("updates request", reqwest::StatusCode::FORBIDDEN, r#"{"errorCode":209}"#);
        assert_eq!(forbidden.to_string(), r#"updates request returned 403 Forbidden: {"errorCode":209}"#);
        assert!(!transient_chat_read(&forbidden.into()));

        assert_eq!(truncate(html), "Ref A: 0123456789ABCDEF0123456789ABCDEF, Ref B: FXEDGE0100001");
        assert_eq!(truncate(plain_html), "HTML error response");
    }
}

#[cfg(test)]
mod sharepoint_host_tests {
    use super::sharepoint_host;

    #[test]
    fn only_sharepoint_hosts_are_asked_for_a_token() {
        assert_eq!(sharepoint_host("https://larkspur.sharepoint.com/:x:/s/Site/IQB1?e=x").expect("site"), "larkspur.sharepoint.com");
        assert_eq!(sharepoint_host("https://x-my.sharepoint.com/personal/a/Documents/b.xlsx").expect("onedrive"), "x-my.sharepoint.com");
        for bad in ["http://x.sharepoint.com/a", "https://evil.example/x.sharepoint.com", "https://x.sharepoint.com.evil.example/a", "https://user@x.sharepoint.com/a", "https://x.sharepoint.com:8443/a", "x.sharepoint.com/a", r"https://fx.example\x.sharepoint.com/a"] {
            assert!(sharepoint_host(bad).is_err(), "{bad} was taken");
        }
    }
}
