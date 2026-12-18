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

fn new_chats() -> Feed {
    Feed::parse(include_str!("../../fixtures/drafts/new-chats.json")).unwrap()
}

const NORA: &str = r#"{"mri":"8:orgid:fx-nora","displayName":"Nora Ellison","email":"n.ellison@larkspur.example","userPrincipalName":"Nora@larkspur.example"}"#;
const GROUP: &str = "19:fx-review@thread.v2";
const THREADS: &str = "/api/chatsvc/amer/v1/threads";

#[tokio::test]
async fn previewing_new_drafts_looks_up_people_once_without_opening_or_sending() {
    use teams_core::draft_feed::Fetched;
    let (mut rt, service, inbox, source) = chat("/drafts/intro").await;
    let handle = tokio::runtime::Handle::current();
    let body = || Fetched::Body { body: include_str!("../../fixtures/drafts/new-chats.json").into(), etag: None };
    for (index, response) in [body(), Fetched::Unchanged, body()].into_iter().enumerate() {
        rt.update(|s, tx| { s.on_draft_feed(&source, Ok(response), tx); });
        let requests = service.drive(&mut rt, &handle, |path, req| {
            assert!(path.contains("/fetchShortProfile?"), "{path}");
            assert_eq!(serde_json::from_str::<Value>(&req.body).unwrap(),
                json!(["felix@larkspur.example", "nora@larkspur.example", "theo@larkspur.example"]));
            ("200 OK", format!(r#"{{"value":[{NORA},{{"mri":"8:orgid:fx-felix","displayName":"Felix Calder","mail":"felix@larkspur.example"}},{{"mri":"8:orgid:fx-me","email":"theo@larkspur.example"}}]}}"#))
        }).await;
        assert_eq!(requests.len(), usize::from(index == 0));
        assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
        let model = rt.state.m.read();
        let preview = |id: &str| model.sidebar.rows.iter().find_map(|row| match row {
            teams_model::SideRow::Draft(d) if d.conversation == id => d.chat.as_ref(),
            _ => None,
        }).unwrap();
        let direct = preview("new-chat:intro");
        assert_eq!(direct.title, "Nora Ellison");
        assert_eq!(direct.user_id.as_deref(), Some("fx-nora"));
        let group = preview("new-chat:review");
        assert_eq!(group.title, "Review");
        assert_eq!(group.member_ids, ["fx-felix", "fx-nora"]);
    }
    // Even a successful preview cannot authorize opening an ambiguous target.
    rt.update(|s, tx| s.open_draft_chat("new-chat:intro", tx));
    let requests = service.drive(&mut rt, &handle, |path, req| {
        assert!(path.contains("/fetchShortProfile?"), "{path}");
        assert_eq!(serde_json::from_str::<Value>(&req.body).unwrap(), json!(["nora@larkspur.example"]));
        ("200 OK", format!(r#"{{"value":[{NORA},{}]}}"#, NORA.replace("fx-nora", "fx-guest")))
    }).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
    assert!(rt.state.notice_text().unwrap().contains("every recipient"));
    assert!(timeout(Duration::from_millis(40), inbox.listener.accept()).await.is_err());
}

#[tokio::test]
async fn a_first_direct_draft_reports_the_actual_thread_and_survives_a_restart() {
    let (mut rt, service, inbox, source) = chat("/drafts/intro").await;
    rt.update(|s, tx| {
        s.receive_draft_feed(new_chats());
        s.open_draft_chat("new-chat:intro", tx);
    });
    let handle = tokio::runtime::Handle::current();
    service.drive(&mut rt, &handle, |path, req| {
        if path.contains("/fetchShortProfile?") {
            assert_eq!(serde_json::from_str::<Value>(&req.body).unwrap(), json!(["nora@larkspur.example"]));
            return ("200 OK", format!(r#"{{"value":[{NORA}]}}"#));
        }
        assert_eq!(req.method, "GET", "{path}");
        ("404 Not Found", "LocationLookupFailed".into())
    }).await;
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("19:fx-me_fx-nora@unq.gbl.spaces"));
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    rt.update(move |s, _| {
        s.insert_suggestion(Pane::Main, "intro");
        let mut restored = teams_rune::composer::suggested::Suggested::load(&s.svc.cache);
        restored.source = Some(source);
        s.m.write().compose.suggested = restored;
        let mut feed = new_chats();
        feed.drafts[0].text = "Welcome, Nora!".into();
        s.receive_draft_feed(feed);
        assert_eq!(s.composer(Pane::Main).text(), "Welcome, Nora!");
        assert!(s.send_now(Pane::Main));
    });
    let mut posts = Vec::new();
    let send = service.drive(&mut rt, &handle, |path, req| {
        if req.method == "GET" || path.contains("/presence/") || path.contains("/users/fetch?") || path.contains("/users/fetchFederated?") {
            return ("200 OK", "{}".into());
        }
        if path == THREADS {
            return ("201 Created\r\nLocation: /threads/19:fx-nora_fx-me@unq.gbl.spaces", "{}".into());
        }
        let body: Value = serde_json::from_str(&req.body).unwrap();
        if body["messagetype"] == "Control/Typing" {
            return ("200 OK", "{}".into());
        }
        assert_eq!(body["content"], "<p>Welcome, Nora!</p>", "{path}");
        posts.push(body["conversationid"].clone());
        if posts.len() == 1 { ("404 Not Found", "{}".into()) }
        else { ("201 Created", r#"{"OriginalArrivalTime":1793184720027}"#.into()) }
    });
    let expected = json!({"status":"done","sent_message_id":"1793184720027","conversation":"19:fx-nora_fx-me@unq.gbl.spaces"});
    tokio::join!(send, inbox.report(expected));
    assert_eq!(posts, ["19:fx-me_fx-nora@unq.gbl.spaces", "19:fx-nora_fx-me@unq.gbl.spaces"]);
}

#[tokio::test]
async fn a_group_draft_requires_all_recipients_and_retries_in_the_same_group() {
    let (mut rt, service, inbox, _) = chat("/drafts/review").await;
    let handle = tokio::runtime::Handle::current();
    rt.update(|s, _| s.receive_draft_feed(new_chats()));
    for complete in [false, true] {
        rt.update(|s, tx| s.open_draft_chat("new-chat:review", tx));
        service.drive(&mut rt, &handle, |path, req| {
            if req.method == "GET" {
                return ("404 Not Found", String::new());
            }
            assert!(path.contains("/fetchShortProfile?"), "{path}");
            let extra = if complete { r#",{"mri":"8:orgid:fx-felix","mail":"felix@larkspur.example"},{"mri":"8:orgid:fx-me","email":"theo@larkspur.example"}"# } else { "" };
            ("200 OK", format!(r#"{{"value":[{NORA}{extra}]}}"#))
        }).await;
        if !complete {
            assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
            assert!(rt.state.notice_text().unwrap().contains("every recipient"));
        }
    }
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some("draft:fx-felix,fx-nora"));
    rt.update(|s, _| {
        s.insert_suggestion(Pane::Main, "review");
        assert!(s.send_now(Pane::Main));
    });
    let mut created = 0;
    service.drive(&mut rt, &handle, |path, req| {
        if path == THREADS {
            created += 1;
            let body: Value = serde_json::from_str(&req.body).unwrap();
            assert_eq!(body["properties"]["topic"], "Review");
            assert_eq!(body["members"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect::<Vec<_>>(),
                ["8:orgid:fx-me", "8:orgid:fx-felix", "8:orgid:fx-nora"]);
            return ("201 Created", json!({"threadResource":{"id":GROUP}}).to_string());
        }
        assert!(path.ends_with("19%3Afx-review%40thread.v2/messages"), "{path}");
        ("400 Bad Request", "{}".into())
    }).await;
    assert_eq!(created, 1);
    assert!(timeout(Duration::from_millis(40), inbox.listener.accept()).await.is_err());
    rt.update(|s, _| s.retry_failed_send(Pane::Main));
    let send = service.drive(&mut rt, &handle, |path, req| {
        if req.method == "GET" || path.contains("/presence/") || path.contains("/users/fetch?") || path.contains("/users/fetchFederated?") {
            return ("200 OK", "{}".into());
        }
        assert!(path.ends_with("19%3Afx-review%40thread.v2/messages"), "{path}");
        assert_eq!(serde_json::from_str::<Value>(&req.body).unwrap()["content"], "<p>Does Friday morning work?</p>");
        ("201 Created", r#"{"OriginalArrivalTime":1793184720028}"#.into())
    });
    tokio::join!(send, inbox.report(json!({"status":"done","sent_message_id":"1793184720028","conversation":GROUP})));
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(GROUP));
}

#[tokio::test]
async fn a_late_or_ambiguous_lookup_cannot_open_a_draft_or_replace_a_composer() {
    let (mut rt, service, inbox, _) = chat("/drafts/intro").await;
    let handle = tokio::runtime::Handle::current();
    for changed in [true, false] {
        rt.update(move |s, tx| {
            s.composer_mut(Pane::Main).set_text("My own text");
            s.receive_draft_feed(new_chats());
            s.open_draft_chat("new-chat:intro", tx);
            s.open_draft_chat("new-chat:intro", tx);
            if changed {
                let mut feed = new_chats();
                feed.drafts.remove(0);
                s.receive_draft_feed(feed);
            }
        });
        let requests = service.drive(&mut rt, &handle, |path, _| {
            assert!(path.contains("/fetchShortProfile?"));
            let extra = if changed { String::new() } else { format!(",{}", NORA.replace("fx-nora", "fx-guest")) };
            ("200 OK", format!(r#"{{"value":[{NORA}{extra}]}}"#))
        }).await;
        assert_eq!(requests.len(), 1);
        assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(DESIGN_REVIEW));
        assert_eq!(rt.state.composer(Pane::Main).text(), "My own text");
    }
    assert!(timeout(Duration::from_millis(40), inbox.listener.accept()).await.is_err());
}
