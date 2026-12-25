//! The real client, a synthetic identity and a loopback service. Drive each
//! request in order so a lost, repeated or misdirected write fails the test.
//! Rune drains the result on its own AppHandle queue. Never start Trouter.

mod activity;
mod apps;
mod channel;
mod draft_feed;
mod history;
mod local_emoji;
mod reactions;
#[cfg(feature = "calls")]
mod recordings;
mod resume;
mod transfers;

use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};
use teams_core::api::{Mode, Refused, TeamsClient};
use teams_core::realtime::{PushKind, TrouterEvent};
use teams_rune::testing::{self, DESIGN_REVIEW, element, settle, tap};
use teams_rune::{Older, Online, Pane, Role, Teams};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(5);
const MESSAGES: &str = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-design-review%40thread.v2/messages";
const UPDATES: &str = "/api/csa/amer/api/v3/teams/users/me/updates?isPrefetch=false&enableMembershipSummary=true&supportsAdditionalSystemGeneratedFolders=true&supportsSliceItems=true&enableEngageCommunities=true";

struct Service {
    listener: TcpListener,
    base: String,
}

impl Service {
    async fn start(mode: Mode) -> (Self, TeamsClient) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("loopback listener");
        let addr = listener.local_addr().expect("loopback address");
        let client = TeamsClient::test_service(addr.port(), mode).expect("synthetic client");
        (Self { listener, base: format!("http://{addr}") }, client)
    }

    async fn answer(&self, method: &str, path: &str, status: &str, body: &str) -> Value {
        self.answer_url(method, &format!("{}{path}", self.base), status, body).await
    }

    async fn interrupt_get(&self, path: &str, partial: bool) {
        let (mut stream, _) = timeout(WAIT, self.listener.accept()).await.expect("GET due").expect("accept GET");
        let request = super::notes_stub::read_request(&mut stream).await.expect("complete GET");
        assert_eq!(request.method, "GET");
        assert_eq!(self.path_of(&request), path);
        if partial {
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n{").await.expect("partial response");
        }
    }

    async fn answer_url(&self, method: &str, url: &str, status: &str, body: &str) -> Value {
        let (mut stream, request) = timeout(WAIT, async {
            let (mut stream, _) = self.listener.accept().await.expect("accept request");
            let request = super::notes_stub::read_request(&mut stream).await.expect("complete request");
            (stream, request)
        })
        .await
        .unwrap_or_else(|_| panic!("no {method} {url} received"));

        // The listener also acts as the proxy. Check the entire destination
        // before answering, including the port and encoded conversation id.
        assert_eq!(request.method, method, "received a request for {} while waiting for {url}", request.target);
        assert_eq!(request.target, url);
        assert_eq!(request.header("authorization"), Some("Bearer fx-token"));
        assert_eq!(request.header("behavioroverride"), Some("redirectAs404"));
        let response = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        stream.write_all(response.as_bytes()).await.expect("write service response");
        if request.body.is_empty() { Value::Null } else { serde_json::from_str(&request.body).expect("JSON request") }
    }

    fn path_of<'a>(&self, request: &'a super::notes_stub::Asked) -> &'a str {
        request.target.strip_prefix(&self.base).unwrap_or_else(|| {
            panic!("unexpected request outside {}: {} {}", self.base, request.method, request.target)
        })
    }

    /// Serve every loopback request `rt` triggers until no Tokio tasks remain
    /// and Rune's frame queue spawns no follow-up work. Returns every request
    /// received in arrival order.
    async fn drive(
        &self,
        rt: &mut rune::Runtime<Teams>,
        handle: &tokio::runtime::Handle,
        mut respond: impl FnMut(&str, &super::notes_stub::Asked) -> (&'static str, String),
    ) -> Vec<super::notes_stub::Asked> {
        const MAX_REQUESTS: usize = 32;
        let mut seen = Vec::new();
        let completed = timeout(WAIT, async {
            loop {
                tokio::task::yield_now().await;
                rt.frame(1.0 / 60.0);
                if handle.metrics().num_alive_tasks() == 0 {
                    rt.frame(1.0 / 60.0);
                    if handle.metrics().num_alive_tasks() == 0 {
                        break;
                    }
                }
                tokio::select! {
                    biased;
                    accepted = self.listener.accept() => {
                        let (mut stream, _) = accepted.expect("accept request");
                        let request = super::notes_stub::read_request(&mut stream).await.expect("complete request");
                        assert_eq!(request.header("authorization"), Some("Bearer fx-token"));
                        let path = self.path_of(&request);
                        // Chat service requests use redirectAs404. The media
                        // gateway, app catalog and custom emoji use ordinary HTTP.
                        let ordinary = path.starts_with("/api/mt/amer/beta/users/fetchShortProfile?")
                            || (path.ends_with("/threads") && !request.body.contains("fixedRoster"))
                            || path.starts_with("/api/csa/amer/api/v1/containers/")
                            || path.contains("/rcmetadata/")
                            || path.starts_with("/v1/objects/") || path.ends_with("/customemoji/metadata")
                            || path.starts_with("/v1.0/appCatalogs/") || path.starts_with("/v1.0/me/onlineMeetings") || path.starts_with("/_api/");
                        assert_eq!(request.header("behavioroverride"), (!ordinary && !path.starts_with("/ups/")).then_some("redirectAs404"));
                        let (status, body) = respond(path, &request);
                        let response = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        stream.write_all(response.as_bytes()).await.expect("write service response");
                        let _client_disconnected = stream.shutdown().await;
                        seen.push(request);
                        assert!(seen.len() <= MAX_REQUESTS, "request storm: {} requests served", seen.len());
                    }
                    _ = tokio::time::sleep(Duration::from_millis(1)) => {}
                }
            }
        })
        .await;
        assert!(completed.is_ok(), "timed out driving requests (served {} so far)", seen.len());
        seen
    }
}

fn headless_online(
    title: &'static str,
    seed: fn() -> Teams,
    client: TeamsClient,
    role: Role,
) -> (rune::Runtime<Teams>, tokio::runtime::Handle) {
    let size = (640.0, 480.0);
    let app = rune::App::new(rune::AppSpec::new(title, size, seed, |_, _| rune::el()));
    let handle = tokio::runtime::Handle::current();
    let online = Online::new(app.handle(), handle.clone(), client.into(), role);
    let state = seed().online(testing::fixture_me(), online);
    let mut rt = app.init(move || state).headless_runtime(size, rune::Env::new(true, 1.0));
    rt.frame(0.0);
    (rt, handle)
}

fn count_requests(service: &Service, reqs: &[super::notes_stub::Asked], method: &str, path: &str) -> usize {
    reqs.iter().filter(|r| r.method == method && service.path_of(r) == path).count()
}

fn stub_message(id: i64, sender_id: &str, sender: &str, text: &str) -> Value {
    json!({
        "id": id.to_string(),
        "type": "Message",
        "messagetype": "RichText/Html",
        "from": format!("https://x/v1/users/ME/contacts/8:orgid:{sender_id}"),
        "imdisplayname": sender,
        "content": format!("<p>{text}</p>"),
        "composetime": "2026-10-29T10:00:00.000Z",
    })
}

#[tokio::test]
async fn the_proxy_intercepts_other_origins_and_redirects_are_not_followed() {
    let (service, client) = Service::start(Mode::Observer).await;
    let other = TcpListener::bind(("127.0.0.1", 0)).await.expect("second loopback listener");
    let url = format!("http://{}/delta", other.local_addr().expect("second address"));
    let (result, _) = tokio::join!(client.get_messages_delta(&url), service.answer_url("GET", &url, "307 Temporary Redirect\r\nLocation: /elsewhere", ""));
    let error = result.expect_err("the client must stop at the redirect");
    assert!(error.to_string().contains("307"), "{error:#}");
}

#[tokio::test]
async fn invitation_lookups_overlap_and_failure_releases_the_pending_answer() {
    let (service, client) = Service::start(Mode::Live).await;
    let (mut rt, _) = headless_online("Invitation", testing::fixtures, client, Role::Live);
    let id = "fx-ev-customer";
    rt.update(|s, _| {
        s.respond_to_event(id, "Accept");
        s.respond_to_event(id, "Decline");
    });
    // Hold both Outlook lookups at the mandatory loopback proxy. Neither
    // should depend on the other's response, and no tunnel ever opens.
    let mut held = Vec::new();
    for _ in 0..2 {
        let (mut stream, _) = timeout(WAIT, service.listener.accept()).await.expect("concurrent lookup").unwrap();
        let req = super::notes_stub::read_request(&mut stream).await.unwrap();
        assert_eq!((req.method.as_str(), req.target.as_str()), ("CONNECT", "outlook.office.com:443"));
        held.push(stream);
    }
    assert_eq!(rt.state.m.read().calendar.responding.get(id), Some(&"Accept"));
    for mut stream in held {
        stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n").await.unwrap();
    }
    wait_for(&mut rt, "RSVP failure", |rt| rt.state.m.read().calendar.responding.is_empty()).await;
    assert!(rt.state.notice_text().is_some_and(|text| text.starts_with("Answering an invitation failed")));
}

#[tokio::test]
async fn leaving_before_the_busy_update_lands_publishes_available_last() {
    let (service, client) = Service::start(Mode::Live).await;
    let (mut rt, handle) = headless_online("Call presence", || testing::calls::prejoin().0, client, Role::Live);
    rt.update(|s, _| {
        if let teams_rune::Backend::Online(online) = &mut s.svc.backend {
            online.push_endpoint = Some("fx-endpoint".into());
        }
        s.join_from_prejoin();
        s.end_call();
    });
    let mut updates = Vec::new();
    service.drive(&mut rt, &handle, |path, request| {
        match path {
            "/ups/noam/v1/me/endpoints/" => {
                assert_eq!(request.method, "PUT");
                let body: Value = serde_json::from_str(&request.body).expect("endpoint");
                assert_eq!(body["id"], "fx-endpoint");
                updates.push((body["availability"].clone(), body["activity"].clone()));
                ("200 OK", String::new())
            }
            "/ups/noam/v1/presence/getpresence/" => ("200 OK", "[]".into()),
            _ if path.contains("/profilepicture") => ("404 Not Found", String::new()),
            _ => panic!("unexpected request {path}"),
        }
    }).await;
    assert_eq!(updates, [(json!("Busy"), json!("InACall")), (json!("Available"), json!("Available"))]);
}

#[tokio::test]
async fn interrupted_chat_reads_retry_once_without_exposing_the_request_url() {
    let (service, client) = Service::start(Mode::Observer).await;
    let delta = format!("{MESSAGES}?syncState=fx-cursor");
    let url = format!("{}{delta}", service.base);
    let (page, _) = tokio::join!(client.get_messages_delta(&url), async {
        service.interrupt_get(&delta, false).await;
        service.answer("GET", &delta, "200 OK", r#"{"messages":[{"id":"3"}]}"#).await
    });
    assert_eq!(page.expect("reconnected").messages[0].id, "3");

    let (list, _) = tokio::join!(client.list_updates(Some("fx-sync")), async {
        service.interrupt_get(UPDATES, true).await;
        service.answer("GET", UPDATES, "200 OK", r#"{"metadata":{"syncToken":"fx-next"}}"#).await
    });
    assert_eq!(list.expect("recovered truncated body").metadata.sync_token.as_deref(), Some("fx-next"));

    let first = format!("{MESSAGES}?view=msnp24Equivalent|supportsMessageProperties&pageSize=50&startTime=1");
    let (mut rt, _) = headless_online("Interrupted", testing::fixtures, client, Role::Observer { live_refused: None });
    rt.update(|s, _| {
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.load_messages(Pane::Main, false);
    });
    service.interrupt_get(&first, true).await;
    service.interrupt_get(&first, false).await;
    wait_for(&mut rt, "stop after one retry", |rt| rt.state.notice_text().is_some()).await;
    assert_eq!(rt.state.notice_text(), Some("Connection interrupted. Messages may be out of date. Retrying automatically."));
}

#[tokio::test]
async fn transient_updates_5xx_html_retries_cleanly_surfaces_on_exhaustion_and_autoclears() {
    let html_503 = "<!DOCTYPE html PUBLIC '-//W3C//DTD XHTML 1.0 Transitional//EN'>\n\
        <html><head><title>Service Unavailable</title></head><body>\n\
        <p>Ref A: 0123456789ABCDEF Ref B: FXEDGE0100001 Ref C: 2026-10-29T12:00:00Z</p>\n\
        </body></html>";
    let html_504 = "<html><body><h1>504 Gateway Timeout</h1></body></html>";
    let avatar_me = "/api/mt/amer/beta/users/fx-me/profilepicturev2/8:orgid:fx-me?displayname=&size=HR64x64";
    let (service, client) = Service::start(Mode::Live).await;
    let handle = tokio::runtime::Handle::current();
    let mut rt = testing::online_runtime(testing::no_cache(), client, Role::Live);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    // Start from an established sync token so load_updates(true) issues background delta polls.
    rt.update(|s, _| {
        let mut m = s.m.write();
        m.sync.updates.token = Some("fx-sync-0".to_owned());
        m.sync.updates.cold_due = Some(std::time::Instant::now() + Duration::from_secs(60));
        m.status.refreshed(false);
    });

    // Transient 503 + 504 on a background poll retry silently and surface no toast.
    rt.update(|s, _| s.load_updates(true));
    let mut attempt = 0;
    let recovered = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", UPDATES) => {
                attempt += 1;
                match attempt {
                    1 => ("503 Service Unavailable", html_503.to_owned()),
                    2 => ("504 Gateway Timeout", html_504.to_owned()),
                    3 => ("200 OK", r#"{"chats":[],"teams":[],"metadata":{"syncToken":"fx-recovered"}}"#.to_owned()),
                    n => panic!("unexpected updates attempt {n}"),
                }
            }
            ("GET", p) if p == avatar_me => ("404 Not Found", String::new()),
            (method, other) => panic!("unexpected request: {method} {other}"),
        })
        .await;
    assert_eq!(count_requests(&service, &recovered, "GET", UPDATES), 3);
    assert_eq!(rt.state.m.read().sync.updates.token.as_deref(), Some("fx-recovered"));
    assert_eq!(rt.state.notice_text(), None, "transient 503/504 recovered on retry without a toast");

    // Exhausted 503 retries surface a clean toast without raw HTML (rendered and copied).
    rt.update(|s, _| s.load_updates(true));
    let exhausted = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", UPDATES) => ("503 Service Unavailable", html_503.to_owned()),
            ("GET", p) if p == avatar_me => ("404 Not Found", String::new()),
            (method, other) => panic!("unexpected request: {method} {other}"),
        })
        .await;
    assert_eq!(count_requests(&service, &exhausted, "GET", UPDATES), 3);
    settle(&mut rt);
    let notice = rt.state.notice_text().expect("updates failure toast").to_owned();
    assert_eq!(notice, "Failed to load chats: updates request returned HTTP 503 Service Unavailable (Ref A: 0123456789ABCDEF, Ref B: FXEDGE0100001)");
    assert!(!notice.contains("<!DOCTYPE") && !notice.contains("<html"));
    assert_eq!(element(&rt, "notice-text").text.as_deref(), Some("Failed to load chats"));
    assert_eq!(
        element(&rt, "notice-text-codes").text.as_deref(),
        Some("HTTP 503 Service Unavailable (Ref A: 0123456789ABCDEF, Ref B: FXEDGE0100001)")
    );
    assert!(rt.find("notice-text-rest").is_none(), "no multiline HTML body rendered in the toast");
    tap(&mut rt, "notice-copy");
    let copied = clipboard.text().unwrap_or_default();
    assert_eq!(copied.as_str(), notice);
    assert!(!copied.contains('<'));

    // A later successful poll auto-clears the chat-load failure toast.
    rt.update(|s, _| s.load_updates(true));
    let cleared = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", UPDATES) => ("200 OK", r#"{"chats":[],"teams":[],"metadata":{"syncToken":"fx-cleared"}}"#.to_owned()),
            ("GET", p) if p == avatar_me => ("404 Not Found", String::new()),
            (method, other) => panic!("unexpected request: {method} {other}"),
        })
        .await;
    assert_eq!(count_requests(&service, &cleared, "GET", UPDATES), 1);
    assert_eq!(rt.state.notice_text(), None, "successful updates poll clears the failure toast");

    // A later successful poll leaves an unrelated notice alone.
    rt.update(|s, _| s.notify("Link copied"));
    settle(&mut rt);
    rt.update(|s, _| s.load_updates(true));
    let steady = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", UPDATES) => ("200 OK", r#"{"chats":[],"teams":[],"metadata":{"syncToken":"fx-steady"}}"#.to_owned()),
            ("GET", p) if p == avatar_me => ("404 Not Found", String::new()),
            (method, other) => panic!("unexpected request: {method} {other}"),
        })
        .await;
    assert_eq!(count_requests(&service, &steady, "GET", UPDATES), 1);
    assert_eq!(rt.state.m.read().sync.updates.token.as_deref(), Some("fx-steady"));
    assert_eq!(rt.state.notice_text(), Some("Link copied"));
}

#[tokio::test]
async fn an_observer_cannot_forward_but_can_read_a_page_and_its_delta() {
    let (service, client) = Service::start(Mode::Observer).await;
    let error = client.forward_messages(DESIGN_REVIEW, &["1".into()], &["48:notes".into()], "", &json!("[]")).await.expect_err("observer refusal");
    assert!(error.is::<Refused>());

    let first = format!("{MESSAGES}?view=msnp24Equivalent|supportsMessageProperties&pageSize=2&startTime=1");
    let delta = format!("{MESSAGES}?syncState=fx%2Bcursor");
    let page = json!({
        "messages": [{"id": "2"}, {"id": "1"}],
        "_metadata": {"syncState": format!("{}{delta}", service.base)},
    })
    .to_string();
    let (result, _) = tokio::join!(client.get_messages_page(DESIGN_REVIEW, 2), service.answer("GET", &first, "200 OK", &page));
    let page = result.expect("first page");
    assert_eq!(page.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
    let sync = page.sync_state.expect("delta address");
    let (result, _) = tokio::join!(client.get_messages_delta(&sync), service.answer("GET", &delta, "200 OK", r#"{"messages":[{"id":"3"}]}"#));
    assert_eq!(result.expect("next page").messages[0].id, "3");
}

#[tokio::test]
async fn a_first_message_creates_the_missing_chat_and_uses_the_returned_thread() {
    let (service, client) = Service::start(Mode::Live).await;
    let chat = "19:fx-me_fx-new@unq.gbl.spaces";
    let html = "<p>Hello</p>";
    let send = client.send_message_with(chat, html, json!({"subject":"test"}), &[]);
    let replies = async {
        let path = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-me_fx-new%40unq.gbl.spaces/messages";
        let first = service.answer("POST", path, "404 Not Found", "{}").await;
        assert_eq!(first["conversationid"], chat);
        let create = service.answer("POST", "/api/chatsvc/amer/v1/threads", "201 Created\r\nLocation: /threads/19:fx-new_fx-me@unq.gbl.spaces", "{}").await;
        assert_eq!(create["members"], json!([{"id":"8:orgid:fx-me","role":"Admin"},{"id":"8:orgid:fx-new","role":"Admin"}]));
        assert_eq!(create["properties"], json!({"threadType":"chat","fixedRoster":true,"uniquerosterthread":true}));
        let path = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-new_fx-me%40unq.gbl.spaces/messages";
        let sent = service.answer("POST", path, "201 Created", r#"{"OriginalArrivalTime":1764771234567}"#).await;
        assert_eq!(sent["conversationid"], "19:fx-new_fx-me@unq.gbl.spaces");
        for post in [first, sent] {
            assert_eq!(post["content"], html);
            assert_eq!(post["properties"]["subject"], "test");
        }
    };
    let (result, ()) = tokio::join!(send, replies);
    assert_eq!(result.expect("send").as_deref(), Some("1764771234567"));
}

async fn wait_for(rt: &mut rune::Runtime<Teams>, what: &str, done: impl Fn(&rune::Runtime<Teams>) -> bool) {
    timeout(WAIT, async {
        while !done(rt) {
            tokio::time::sleep(Duration::from_millis(1)).await;
            rt.frame(1.0 / 60.0);
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn sending_a_revised_draft_reports_the_original_id_after_switching_chats() {
    use teams_core::draft_feed::Source;
    use teams_model::suggested::Feed;

    const FINAL: &str = "Can we review the updated layout on Friday?";
    fn revised() -> Teams {
        let mut s = testing::fixtures();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        let mut feed = Feed::parse(include_str!("../fixtures/drafts/design-review.json")).expect("draft");
        s.receive_draft_feed(feed.clone());
        s.insert_suggestion(Pane::Main, &feed.drafts[0].id);
        s.stash_shortcut(Pane::Main);
        assert!(s.composer(Pane::Main).text().is_empty());
        for words in ["Can we review on Friday?", FINAL] {
            feed.drafts[0].text = words.into();
            s.receive_draft_feed(feed.clone());
        }
        assert!(s.paste_plain(Pane::Main, &rune::ClipboardContent::new(FINAL)));
        s
    }

    let (service, client) = Service::start(Mode::Live).await;
    let feed = TcpListener::bind(("127.0.0.1", 0)).await.expect("loopback feed");
    let url = format!("http://{}/drafts", feed.local_addr().unwrap());
    let (mut rt, _) = headless_online("Draft send", revised, client, Role::Live);
    rt.update(move |s, _| {
        s.m.write().compose.suggested.source = Some(Source { url, token: "fixture".into() });
        assert!(s.send_now(Pane::Main));
        s.open(Pane::Main, "48:notes", None);
    });
    let sent = service.answer("POST", MESSAGES, "201 Created", r#"{"OriginalArrivalTime":1764771234567}"#).await;
    assert_eq!(sent["content"], format!("<p>{FINAL}</p>"));
    wait_for(&mut rt, "delivery", |rt| !rt.state.composer(Pane::Main).has_sending()).await;
    let (mut stream, _) = timeout(WAIT, feed.accept()).await.expect("missing draft report").unwrap();
    let request = super::notes_stub::read_request(&mut stream).await.expect("report");
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/drafts/design-review-next-steps");
    assert_eq!(request.header("authorization"), Some("Bearer fixture"));
    assert_eq!(serde_json::from_str::<Value>(&request.body).unwrap(), json!({"status":"done","sent_message_id":"1764771234567"}));
    stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").await.unwrap();
    assert!(rt.state.composer(Pane::Main).draft_feedback.is_none(), "feedback belongs to the original chat");
}

#[tokio::test]
async fn a_direct_chat_page_for_a_previous_visit_cannot_replace_the_current_one() {
    let (service, client) = Service::start(Mode::Observer).await;
    let size = (640.0, 480.0);
    let app = rune::App::new(rune::AppSpec::new("Chat", size, testing::fixtures, |_, _| rune::el()));
    let handle = tokio::runtime::Handle::current();
    let online = Online::new(app.handle(), handle.clone(), client.into(), Role::Observer { live_refused: None });
    let state = testing::fixtures().online(testing::fixture_me(), online);
    let mut rt = app.init(move || state).headless_runtime(size, rune::Env::new(true, 1.0));
    rt.frame(0.0);
    let chat = "19:fx-me_fx-tomas@unq.gbl.spaces";
    rt.update(|s, _| {
        s.open(Pane::Main, chat, None);
        s.load_messages(Pane::Main, false);
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.open(Pane::Main, chat, None);
    });
    let path = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-me_fx-tomas%40unq.gbl.spaces/messages?view=msnp24Equivalent|supportsMessageProperties&pageSize=50&startTime=1";
    service.answer("GET", path, "200 OK", r#"{"messages":[{"id":"2","type":"Message","messagetype":"Text","content":"Stale"}]}"#).await;
    // This runtime drives only the outstanding request. Wait until its
    // reply has been posted to Rune, then drain the frame queue.
    timeout(WAIT, async {
        while handle.metrics().num_alive_tasks() > 0 {
            tokio::task::yield_now().await;
        }
    }).await.expect("the old request completed");
    rt.frame(1.0 / 60.0);
    let m = rt.state.m.read();
    let conv = m.panes[0].conv.as_ref().expect("open");
    assert_eq!(conv.id, chat);
    assert!(conv.messages().is_empty(), "a previous visit's result was applied");
}

#[tokio::test]
async fn forward_posts_once_per_chat_and_retries_only_the_failed_chat() {
    let (service, client) = Service::start(Mode::Live).await;
    let mut state = testing::fixtures();
    state.open(Pane::Main, DESIGN_REVIEW, None);
    // Run just the dialog, with no sidebar avatar requests, presence or
    // draft-feed poll. Its async replies go to this App's own frame queue.
    let size = (1100.0, 760.0);
    let mut spec = rune::AppSpec::new("Forward", size, testing::fixtures, |s, cx| {
        let look = teams_rune::look::Look::install(&s.m.read().prefs, cx.system_dark());
        rune::col().w_full().h_full().children(teams_rune::forward::view(s, &look, 760.0))
    });
    spec.fonts = rune_theme_opencode::FONTS;
    let app = rune::App::new(spec);
    let online = Online::new(app.handle(), tokio::runtime::Handle::current(), client.into(), Role::Live);
    let state = state.online(testing::fixture_me(), online);
    let mut rt = app.init(move || state).headless_runtime(size, rune::Env::new(true, 1.0));
    rt.frame(0.0);
    let message = "1793184720027";
    let first = "19:fx-me_fx-mira@unq.gbl.spaces";
    let second = "19:fx-release-train@thread.v2";
    let recipient = "Release planning and coordination for the next two milestones across all the teams";
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| {
        s.start_forward(Pane::Main, message);
        s.toggle_forward_target(first, recipient);
        s.toggle_forward_target(second, "Release train");
        s.composer_mut(Pane::Forward).set_text("See **this**");
    });
    settle(&mut rt);
    let forward = async |target: &str, status: &str, answer: &str| {
        let request = service.answer("POST", &format!("{MESSAGES}/forward"), status, answer).await;
        assert_eq!(request["targetThreadIds"], json!([target]));
        assert_eq!(request["messageIds"], json!([message]));
        assert_eq!(request["additionalMessage"]["conversationid"], target);
        assert_eq!(request["additionalMessage"]["content"], "<p>See <strong>this</strong></p>");
    };
    tap(&mut rt, "forward-send");
    forward(first, "503 Unavailable", "try later").await;
    forward(second, "200 OK", "{}").await;
    wait_for(&mut rt, "partial failure", |rt| rt.find("forward-problem").is_some()).await;
    assert!(rt.find(&format!("forward-pick-{first}")).is_some());
    assert!(rt.find(&format!("forward-pick-{second}")).is_none());
    assert_eq!(rt.state.composer(Pane::Forward).text(), "See **this**");
    assert_eq!(element(&rt, "forward-problem").role, "alert");
    let problem = element(&rt, "forward-problem-0");
    let reason = rt.elements().into_iter().find(|e| e.path.starts_with(&problem.path) && e.text.as_deref().is_some_and(|t| t.contains("try later"))).expect("failure reason");
    assert!(reason.rect[2] > 0.0 && reason.rect[0] + reason.rect[2] <= problem.rect[0] + problem.rect[2] + 0.5);
    tap(&mut rt, "forward-problem-copy");
    let copied = clipboard.text().expect("copied failure");
    assert!(copied.contains(recipient) && copied.contains("try later") && !copied.contains("Release train"));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    testing::settle(&mut rt);
    assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("try later"))));
    tap(&mut rt, "forward-problem-copy");
    let masked = clipboard.text().expect("masked failure");
    assert!(masked.contains("hidden in streamer mode") && !masked.contains(recipient) && !masked.contains("try later"));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
    testing::settle(&mut rt);

    tap(&mut rt, "forward-send");
    forward(first, "200 OK", "{}").await;
    wait_for(&mut rt, "successful retry", |rt| rt.state.ui.forward.is_none()).await;
}

#[tokio::test]
async fn burst_chat_sync_coalesces_requests_and_skips_redundant_work_on_overlapping_deltas() {
    let (service, client) = Service::start(Mode::Live).await;
    let (mut rt, handle) = headless_online("BurstSync", testing::fixtures, client, Role::Live);
    let chat = "19:fx-me_fx-tomas@unq.gbl.spaces";
    let base_msgs = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-me_fx-tomas%40unq.gbl.spaces/messages";
    let full_path = format!("{base_msgs}?view=msnp24Equivalent|supportsMessageProperties&pageSize=50&startTime=1");
    let delta_1_path = format!("{base_msgs}?syncState=fx-c1");
    let delta_2_path = format!("{base_msgs}?syncState=fx-c2");
    let delta_3_path = format!("{base_msgs}?syncState=fx-c3");
    let older_path = format!("{base_msgs}?older=fx-p1");
    let horizons_path = "/api/chatsvc/amer/v1/threads/19%3Afx-me_fx-tomas%40unq.gbl.spaces/consumptionhorizons";
    let read_mark_path = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-me_fx-tomas%40unq.gbl.spaces/properties?name=consumptionhorizon";

    // Phase 1: open chat and hit it with a burst of silent refreshes and update
    // pushes while the initial page is in flight. All asks coalesce into one
    // follow-up delta, which transiently fails without looping or dropping its cursor.
    rt.update(|s, _| {
        s.open(Pane::Main, chat, None);
        s.load_messages(Pane::Main, false);
        for _ in 0..3 {
            s.load_messages(Pane::Main, true);
        }
        s.on_pushes(vec![
            TrouterEvent { conversation_id: chat.into(), kind: PushKind::Update },
            TrouterEvent { conversation_id: chat.into(), kind: PushKind::Update },
        ]);
    });
    let phase1 = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", p) if p == full_path => (
                "200 OK",
                json!({
                    "messages": [
                        stub_message(1_793_250_000_200, "fx-tomas", "Tobias Lindgren", "Second"),
                        stub_message(1_793_250_000_100, "fx-tomas", "Tobias Lindgren", "First"),
                    ],
                    "_metadata": {
                        "syncState": format!("{}{delta_1_path}", service.base),
                        "backwardLink": format!("{}{older_path}", service.base),
                    },
                })
                .to_string(),
            ),
            ("GET", p) if p == delta_1_path => ("503 Service Unavailable", r#"{"message":"transient delta failure"}"#.to_owned()),
            ("GET", p) if p == horizons_path => (
                "200 OK",
                r#"{"consumptionhorizons":[{"id":"8:orgid:fx-tomas","consumptionhorizon":"1793250000100;1793250000100;1793250000100"}]}"#.to_owned(),
            ),
            ("PUT", p) if p == read_mark_path => ("200 OK", "{}".to_owned()),
            (method, other) => panic!("unexpected Phase 1 request: {method} {other}"),
        })
        .await;
    assert_eq!(phase1.len(), 4);
    assert_eq!(count_requests(&service, &phase1, "GET", &full_path), 1);
    assert_eq!(count_requests(&service, &phase1, "GET", &delta_1_path), 1);
    assert_eq!(count_requests(&service, &phase1, "GET", horizons_path), 1);
    assert_eq!(count_requests(&service, &phase1, "PUT", read_mark_path), 1);
    let mark = phase1.iter().find(|r| r.method == "PUT" && service.path_of(r) == read_mark_path).expect("read mark");
    let mark_body: Value = serde_json::from_str(&mark.body).expect("read mark JSON");
    assert!(mark_body["consumptionhorizon"].as_str().is_some_and(|v| v.starts_with("1793250000200;")));
    assert_eq!(rt.state.notice_text(), None, "silent delta failure stays quiet");

    // Phase 2: retry burst resumes the failed delta cursor (never a full page).
    // Stale below-floor and overlapping/empty deltas must not refetch receipts
    // or rewrite the read horizon, and must keep the older-page link intact.
    rt.update(|s, _| {
        for _ in 0..3 {
            s.load_messages(Pane::Main, true);
        }
    });
    let phase2 = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", p) if p == delta_1_path => (
                "200 OK",
                json!({
                    "messages": [
                        stub_message(1_793_250_000_200, "fx-tomas", "Tobias Lindgren", "Second (edited)"),
                        stub_message(1_793_250_000_050, "fx-tomas", "Tobias Lindgren", "Stale below floor"),
                    ],
                    "_metadata": {
                        "syncState": format!("{}{delta_2_path}", service.base),
                    },
                })
                .to_string(),
            ),
            ("GET", p) if p == delta_2_path => (
                "200 OK",
                json!({
                    "messages": [],
                    "_metadata": {
                        "syncState": format!("{}{delta_2_path}", service.base),
                    },
                })
                .to_string(),
            ),
            (method, other) => panic!("unexpected Phase 2 request: {method} {other}"),
        })
        .await;
    assert_eq!(phase2.len(), 2);
    assert_eq!(service.path_of(&phase2[0]), delta_1_path);
    assert_eq!(service.path_of(&phase2[1]), delta_2_path);
    {
        let m = rt.state.m.read();
        let conv = m.panes[0].conv.as_ref().expect("open");
        let ids: Vec<&str> = conv.messages().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["1793250000100", "1793250000200"]);
        assert!(conv.messages()[1].html.contains("Second (edited)"));
        assert_eq!(conv.net.failed, None);
        assert_eq!(conv.net.older, Older::Next(format!("{}{older_path}", service.base)));
    }

    // Phase 3: a genuinely newer delta refreshes receipts and read horizon once,
    // while burst older-history requests coalesce to one and keep the link on 503.
    rt.update(|s, _| {
        s.load_messages(Pane::Main, true);
        for _ in 0..4 {
            s.load_older(Pane::Main);
        }
    });
    let phase3 = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", p) if p == delta_2_path => (
                "200 OK",
                json!({
                    "messages": [
                        stub_message(1_793_250_000_300, "fx-tomas", "Tobias Lindgren", "Third"),
                        stub_message(1_793_250_000_200, "fx-tomas", "Tobias Lindgren", "Second (edited)"),
                    ],
                    "_metadata": {
                        "syncState": format!("{}{delta_3_path}", service.base),
                    },
                })
                .to_string(),
            ),
            ("GET", p) if p == horizons_path => (
                "200 OK",
                r#"{"consumptionhorizons":[{"id":"8:orgid:fx-tomas","consumptionhorizon":"1793250000200;1793250000200;1793250000200"}]}"#.to_owned(),
            ),
            ("PUT", p) if p == read_mark_path => ("200 OK", "{}".to_owned()),
            ("GET", p) if p == older_path => ("503 Service Unavailable", r#"{"message":"try older later"}"#.to_owned()),
            (method, other) => panic!("unexpected Phase 3 request: {method} {other}"),
        })
        .await;
    assert_eq!(phase3.len(), 4);
    assert_eq!(count_requests(&service, &phase3, "GET", &delta_2_path), 1);
    assert_eq!(count_requests(&service, &phase3, "GET", horizons_path), 1);
    assert_eq!(count_requests(&service, &phase3, "PUT", read_mark_path), 1);
    assert_eq!(count_requests(&service, &phase3, "GET", &older_path), 1);
    let mark = phase3.iter().find(|r| r.method == "PUT" && service.path_of(r) == read_mark_path).expect("updated read mark");
    let mark_body: Value = serde_json::from_str(&mark.body).expect("updated read mark JSON");
    assert!(mark_body["consumptionhorizon"].as_str().is_some_and(|v| v.starts_with("1793250000300;")));
    assert_eq!(
        rt.state.m.read().panes[0].conv.as_ref().expect("open").net.older,
        Older::Next(format!("{}{older_path}", service.base))
    );

    // Phase 4: retrying older history with overlapping messages deduplicates,
    // exhausts pagination, and ignores further load_older calls.
    rt.update(|s, _| {
        for _ in 0..3 {
            s.load_older(Pane::Main);
        }
    });
    let phase4 = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", p) if p == older_path => (
                "200 OK",
                json!({
                    "messages": [
                        stub_message(1_793_250_000_100, "fx-tomas", "Tobias Lindgren", "First"),
                        stub_message(1_793_250_000_050, "fx-tomas", "Tobias Lindgren", "Earlier"),
                    ],
                })
                .to_string(),
            ),
            (method, other) => panic!("unexpected Phase 4 request: {method} {other}"),
        })
        .await;
    assert_eq!(phase4.len(), 1);
    assert_eq!(service.path_of(&phase4[0]), older_path);
    {
        let m = rt.state.m.read();
        let conv = m.panes[0].conv.as_ref().expect("open");
        let ids: Vec<&str> = conv.messages().iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["1793250000050", "1793250000100", "1793250000200", "1793250000300"]);
        assert_eq!(conv.net.older, Older::None);
    }
    rt.update(|s, _| s.load_older(Pane::Main));
    assert_eq!(handle.metrics().num_alive_tasks(), 0, "exhausted history sends nothing");
}

#[tokio::test]
async fn burst_sidebar_updates_coalesce_retry_with_sync_token_and_avoid_duplicate_lookups() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("UpdatesBurst", testing::no_cache, client, Role::Observer { live_refused: None });
    let mira = "19:fx-me_fx-mira@unq.gbl.spaces";
    let updates_path = UPDATES;
    let profiles_path = "/api/mt/amer/beta/users/fetch?isMailAddress=false&enableGuest=true&skypeTeamsInfo=true&canBeSmtpAddress=false&includeIBBarredUsers=true&includeDisabledAccounts=true";
    let avatar_me = "/api/mt/amer/beta/users/fx-me/profilepicturev2/8:orgid:fx-me?displayname=&size=HR64x64";
    let avatar_mira = "/api/mt/amer/beta/users/fx-me/profilepicturev2/8:orgid:fx-mira?displayname=&size=HR64x64";
    let notes_backfill = "/api/chatsvc/amer/v1/users/ME/conversations/48%3Anotes/messages?view=msnp24Equivalent|supportsMessageProperties&pageSize=50&startTime=1";
    let cold_token = base64::engine::general_purpose::STANDARD.encode(r#"{"ColdBootTimeEpoch":0,"ChatServiceSyncToken":""}"#);
    let mira_chat = |id: &str, text: &str| {
        json!({
            "id": mira,
            "isRead": true,
            "isOneOnOne": true,
            "members": [{"mri": "8:orgid:fx-me"}, {"mri": "8:orgid:fx-mira"}],
            "lastMessage": {
                "id": id,
                "content": format!("<p>{text}</p>"),
                "imDisplayName": "Sloane Avery",
                "composeTime": "2026-10-29T10:00:00.000Z",
                "messageType": "RichText/Html",
                "from": "8:orgid:fx-mira",
            },
        })
    };

    // Phase 1: cold /updates with 4 overlapping silent refreshes queued behind it.
    // Side lookups (profiles, avatars, notes preview backfill) fire once, and the
    // burst collapses to a single follow-up delta that hits a transient 503.
    rt.update(|s, _| {
        s.load_updates(false);
        for _ in 0..4 {
            s.load_updates(true);
        }
    });
    let phase1 = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", p) if p == updates_path => match req.header("x-ms-synctoken") {
                Some(t) if t == cold_token => (
                    "200 OK",
                    json!({
                        "chats": [mira_chat("1793250000001", "Hello")],
                        "teams": [],
                        "conversationFolders": {
                            "conversationFolders": [{
                                "id": "fx-fav",
                                "name": "Pinned",
                                "folderType": "Favorites",
                                "conversationFolderItems": [{"conversationId": "48:notes"}],
                            }],
                            "conversationFolderOrder": ["fx-fav"],
                        },
                        "metadata": {"syncToken": "fx-sync-1"},
                    })
                    .to_string(),
                ),
                Some("fx-sync-1") => ("503 Service Unavailable", r#"{"message":"delta busy"}"#.to_owned()),
                other => panic!("unexpected Phase 1 sync token: {other:?}"),
            },
            ("POST", p) if p == profiles_path => {
                let asked: Value = serde_json::from_str(&req.body).expect("profile request JSON");
                assert_eq!(asked, json!(["8:orgid:fx-mira"]));
                (
                    "200 OK",
                    json!({"value": [{"mri": "8:orgid:fx-mira", "displayName": "Sloane Avery", "jobTitle": "Staff Designer"}]}).to_string(),
                )
            }
            ("GET", p) if p == avatar_me || p == avatar_mira => ("404 Not Found", String::new()),
            ("GET", p) if p == notes_backfill => (
                "200 OK",
                json!({"messages": [stub_message(1_793_250_000_010, "fx-me", "Theo Hartley", "Pinned note")]}).to_string(),
            ),
            (method, other) => panic!("unexpected Phase 1 updates request: {method} {other}"),
        })
        .await;
    assert_eq!(phase1.len(), 8);
    let phase1_tokens: Vec<Option<&str>> = phase1
        .iter()
        .filter(|r| r.method == "GET" && service.path_of(r) == updates_path)
        .map(|r| r.header("x-ms-synctoken"))
        .collect();
    assert_eq!(phase1_tokens, vec![Some(cold_token.as_str()), Some("fx-sync-1"), Some("fx-sync-1"), Some("fx-sync-1")]);
    assert_eq!(count_requests(&service, &phase1, "POST", profiles_path), 1);
    assert_eq!(count_requests(&service, &phase1, "GET", avatar_me), 1);
    assert_eq!(count_requests(&service, &phase1, "GET", avatar_mira), 1);
    assert_eq!(count_requests(&service, &phase1, "GET", notes_backfill), 1);

    // Phase 2: retry burst preserves fx-sync-1 across the 503 failure, folds an
    // overlapping delta and a partial-data delta without duplicating chats or
    // re-running profile, avatar or backfill requests.
    rt.update(|s, _| {
        for _ in 0..3 {
            s.load_updates(true);
        }
    });
    let phase2 = service
        .drive(&mut rt, &handle, |path, req| match (req.method.as_str(), path) {
            ("GET", p) if p == updates_path => match req.header("x-ms-synctoken") {
                Some("fx-sync-1") => (
                    "200 OK",
                    json!({
                        "chats": [
                            mira_chat("1793250000001", "Hello"),
                            {"id": "48:notes", "isRead": true},
                        ],
                        "teams": [],
                        "metadata": {"syncToken": "fx-sync-2"},
                    })
                    .to_string(),
                ),
                Some("fx-sync-2") => (
                    "200 OK",
                    json!({
                        "chats": [mira_chat("1793250000002", "After partial")],
                        "teams": [],
                        "metadata": {"syncToken": "fx-sync-3", "isPartialData": true},
                    })
                    .to_string(),
                ),
                other => panic!("unexpected Phase 2 sync token: {other:?}"),
            },
            (method, other) => panic!("unexpected Phase 2 updates request: {method} {other}"),
        })
        .await;
    assert_eq!(phase2.len(), 2);
    assert_eq!(phase2[0].header("x-ms-synctoken"), Some("fx-sync-1"));
    assert_eq!(phase2[1].header("x-ms-synctoken"), Some("fx-sync-2"));
    {
        let m = rt.state.m.read();
        assert_eq!(m.sync.updates.token.as_deref(), Some("fx-sync-3"));
        assert_eq!(m.sidebar.recent.len(), 1);
        assert_eq!(m.sidebar.find(mira).map(|c| c.preview.as_str()), Some("After partial"));
        assert_eq!(m.sidebar.find("48:notes").map(|c| c.preview.as_str()), Some("You: Pinned note"));
    }
}
