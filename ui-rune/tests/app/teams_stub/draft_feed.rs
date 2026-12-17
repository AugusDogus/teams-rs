//! Standalone chat with synthetic Teams and draft feed listeners.
use super::*;
use teams_core::draft_feed::Source;
use teams_model::suggested::Feed;

pub(super) struct Inbox {
    pub(super) listener: TcpListener,
    target: &'static str,
}

impl Inbox {
    pub(super) async fn respond(&self, method: &str, status: &str, body: &str) -> Value {
        let (mut stream, _) = timeout(WAIT, self.listener.accept()).await.expect("missing feed request").unwrap();
        let request = super::super::notes_stub::read_request(&mut stream).await.unwrap();
        assert_eq!(request.header("authorization"), Some("Bearer fixture"));
        assert_eq!(request.method, method);
        assert_eq!(request.target, if method == "GET" { "/drafts" } else { self.target });
        if status.starts_with("304") {
            assert_eq!(request.header("if-none-match"), Some("\"v1\""));
        }
        let response = format!("HTTP/1.1 {status}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        stream.write_all(response.as_bytes()).await.unwrap();
        if request.body.is_empty() { Value::Null } else { serde_json::from_str(&request.body).unwrap() }
    }

    pub(super) async fn report(&self, expected: Value) {
        assert_eq!(self.respond("POST", "204 No Content", "").await, expected);
    }
}

pub(super) async fn chat(target: &'static str) -> (Box<rune::Runtime<Teams>>, Service, Inbox, Source) {
    let (service, client) = Service::start(Mode::Live).await;
    let inbox = Inbox { listener: TcpListener::bind(("127.0.0.1", 0)).await.unwrap(), target };
    let source = Source { url: format!("http://{}/drafts", inbox.listener.local_addr().unwrap()), token: "fixture".into() };
    // Only the chat. No network polls, profile setup or real account.
    let size = (840.0, 760.0);
    let mut spec = rune::AppSpec::new("Draft feed", size, testing::fixtures, |s, cx| {
        let _look = teams_rune::look::Look::install(&s.m.read().prefs, cx.system_dark());
        let mut floating = Vec::new();
        let chat = teams_rune::threads::chat_area(s, 840.0, &mut floating);
        rune::col().w_full().h_full().child(chat).children(floating)
    });
    spec.fonts = rune_theme_opencode::FONTS;
    let app = rune::App::new(spec);
    let online = Online::new(app.handle(), tokio::runtime::Handle::current(), client.into(), Role::Live);
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.m.write().compose.suggested.source = Some(source.clone());
    let s = s.online(testing::fixture_me(), online);
    let mut rt = Box::new(app.init(move || s).headless_runtime(size, rune::Env::new(true, 1.0)));
    rt.frame(0.0);
    // Visible rows request their avatars at layout. Finish those reads
    // first so an unexpected write cannot hide among the fixture traffic.
    service
        .drive(&mut rt, &tokio::runtime::Handle::current(), |path, req| {
            assert_eq!(req.method, "GET");
            assert!(path.contains("/profilepicturev2/"), "{path}");
            ("404 Not Found", String::new())
        })
        .await;
    (rt, service, inbox, source)
}

#[tokio::test]
async fn editing_a_sent_draft_after_restart_reopens_feedback_for_the_same_message() {
    use teams_rune::composer::suggested::Suggested;
    const ID: &str = "1793184720027"; // Our message in the synthetic chat.
    const PANE: Pane = Pane::Main;
    let (mut rt, service, inbox, source) = chat("/drafts/design-review-next-steps").await;
    rt.update(|s, _| {
        // Hold refreshes so we can answer the writes individually.
        s.m.write().conv_mut(PANE).unwrap().net.fetch = teams_rune::Fetch::Busy;
        s.receive_draft_feed(Feed::parse(include_str!("../../fixtures/drafts/design-review.json")).unwrap());
        s.insert_suggestion(PANE, "design-review-next-steps");
        s.composer_mut(PANE).set_text("Friday morning works too.");
        assert!(s.send_now(PANE));
    });
    let handle = tokio::runtime::Handle::current();
    let send = service.drive(&mut rt, &handle, |path, req| {
        assert_eq!((req.method.as_str(), path), ("POST", MESSAGES));
        ("201 Created", r#"{"OriginalArrivalTime":1793184720027}"#.into())
    });
    let (requests, _) = tokio::join!(send, inbox.report(json!({"status":"done","sent_message_id":ID})));
    let sent: Vec<Value> = requests.iter().map(|req| serde_json::from_str::<Value>(&req.body).unwrap()).filter(|req| req["messagetype"] != "Control/Typing").collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["content"], "<p>Friday morning works too.</p>");
    rt.update(|s, _| {
        s.composer_mut(PANE).draft_feedback = None;
        let mut restored = Suggested::load(&s.svc.cache);
        restored.source = Some(source);
        s.m.write().compose.suggested = restored;
        s.start_edit(PANE, ID);
        s.send_now(PANE);
    });
    let path = format!("{MESSAGES}/{ID}");
    service.answer("PUT", &path, "200 OK", "{}").await;
    wait_for(&mut rt, "unchanged edit", |rt| rt.state.composer(PANE).sending.is_none()).await;
    assert!(rt.state.composer(PANE).draft_feedback.is_none());
    rt.update(|s, _| {
        s.start_edit(PANE, ID);
        s.composer_mut(PANE).set_text("Friday afternoon works.");
        s.send_now(PANE);
    });
    assert!(timeout(Duration::from_millis(40), inbox.listener.accept()).await.is_err());
    service.answer("PUT", &path, "400 Bad Request", "{}").await;
    wait_for(&mut rt, "failed edit", |rt| rt.state.composer(PANE).sending.is_none()).await;
    assert!(rt.state.composer(PANE).draft_feedback.is_none());
    assert!(timeout(Duration::from_millis(40), inbox.listener.accept()).await.is_err());
    rt.update(|s, _| {
        assert_eq!(s.composer(PANE).edit.text, "Friday afternoon works.");
        s.send_now(PANE);
    });
    service.answer("PUT", &path, "200 OK", "{}").await;
    wait_for(&mut rt, "edit", |rt| rt.state.composer(PANE).sending.is_none()).await;
    settle(&mut rt);
    assert!(rt.find("draft-feedback-text").is_some());
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Draft edited")));
    inbox.report(json!({"status":"done","sent_message_id":ID})).await;
    rt.update(|s, _| s.composer_mut(PANE).draft_feedback_text = rune::TextEdit::new("The plan changed."));
    settle(&mut rt);
    tap(&mut rt, "draft-feedback-send");
    inbox.report(json!({"status":"done","sent_message_id":ID,"feedback":"The plan changed."})).await;
    wait_for(&mut rt, "note sent", |rt| rt.find("draft-feedback-text").is_none()).await;
    assert!(timeout(Duration::from_millis(40), service.listener.accept()).await.is_err());
}
