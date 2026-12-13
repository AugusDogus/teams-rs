//! The real client, a synthetic identity and a loopback service. Drive each
//! request in order so a lost, repeated or misdirected write fails the test.
//! Rune drains the result on its own AppHandle queue. Never start Trouter.

use std::time::Duration;

use serde_json::{Value, json};
use teams_core::api::{Mode, Refused, TeamsClient};
use teams_rune::testing::{self, DESIGN_REVIEW, element, settle, tap};
use teams_rune::{Online, Pane, Role, Teams};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpListener;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(5);
const MESSAGES: &str = "/api/chatsvc/amer/v1/users/ME/conversations/19%3Afx-design-review%40thread.v2/messages";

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
    rt.update(|s, _| {
        s.start_forward(Pane::Main, message);
        s.toggle_forward_target(first, "Sloane Avery");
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
    let problem = element(&rt, "forward-problem-0");
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&problem.path) && e.text.as_deref().is_some_and(|t| t.contains("try later"))));

    tap(&mut rt, "forward-send");
    forward(first, "200 OK", "{}").await;
    wait_for(&mut rt, "successful retry", |rt| rt.state.ui.forward.is_none()).await;
}
