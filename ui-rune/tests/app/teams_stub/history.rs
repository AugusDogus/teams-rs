use super::*;

const TARGET: i64 = 1_761_000_000_000;

fn around(id: i64) -> String {
    format!("{MESSAGES}/epochTimeStamp/{id}?pageSize=42&direction=BIDIRECTIONAL&includeMetadata=true&locationType=Primary")
}

async fn chat(width: f32, dark: bool) -> (rune::Runtime<Teams>, Service) {
    let (service, client) = Service::start(Mode::Live).await;
    let size = (width, 600.0);
    let mut spec = rune::AppSpec::new("History", size, testing::fixtures, |s, cx| {
        let _look = teams_rune::look::Look::install(&s.m.read().prefs, cx.system_dark());
        let mut floating = Vec::new();
        let chat = teams_rune::threads::chat_area(s, cx.window_size().0, &mut floating);
        rune::col().w_full().h_full().child(chat).children(floating)
    });
    spec.poll = Some(|s, _, tx| s.advance_jumps(tx));
    spec.fonts = rune_theme_opencode::FONTS;
    let app = rune::App::new(spec);
    let handle = tokio::runtime::Handle::current();
    let online = Online::new(app.handle(), handle.clone(), client.into(), Role::Live);
    let mut state = testing::fixtures();
    state.open(Pane::Main, DESIGN_REVIEW, None);
    let state = state.online(testing::fixture_me(), online);
    let mut rt = app.init(move || state).headless_runtime(size, rune::Env::new(dark, 1.0));
    rt.frame(0.0);
    service.drive(&mut rt, &handle, |path, req| {
        assert!(req.method == "GET" && path.contains("/profilepicturev2/"), "{path}");
        ("404 Not Found", String::new())
    }).await;
    (rt, service)
}

fn message(id: i64) -> Value {
    stub_message(id, "fx-me", "Theo Hartley", "Earlier project notes")
}

#[tokio::test]
async fn jumps_directly_to_an_old_message_without_an_older_cursor() {
    for (width, dark) in [(840.0, true), (380.0, false)] {
        let (mut rt, service) = chat(width, dark).await;
        let target = TARGET.to_string();
        let recent = {
            let mut model = rt.state.m.write();
            let conv = model.conv_mut(Pane::Main).expect("chat");
            conv.net.sync = Some("latest".into());
            conv.messages().to_vec()
        };
        rt.update(|s, tx| s.open_message(DESIGN_REVIEW, Some(&target), None, tx));
        let requests = service.drive(&mut rt, &tokio::runtime::Handle::current(), |path, req| {
            assert_eq!(req.method, "GET");
            assert_eq!(path, around(TARGET));
            let mut reply = message(TARGET + 1);
            reply["content"] = json!(format!(
                r#"<blockquote itemtype="http://schema.skype.com/Reply" itemid="{TARGET}"><strong>Theo Hartley</strong><p itemprop="preview">Earlier project notes</p></blockquote><p>Thanks</p>"#
            ));
            ("200 OK", json!({"messages": [reply, message(TARGET), message(TARGET - 1)], "_metadata":{"syncState":"old"}}).to_string())
        }).await;
        assert_eq!(requests.len(), 1);
        settle(&mut rt);
        assert!(rt.state.flash_of(Pane::Main, &target).is_some());
        assert!(rt.find(&format!("m-{target}")).is_some());
        assert!(rt.state.notice_text().is_none());

        let key = format!("quoted-{}", TARGET + 1);
        rt.state.ui.transcript.flash[0] = None;
        if dark {
            tap(&mut rt, &key);
        } else {
            rt.update(|_, tx| tx.focus(key, true));
            settle(&mut rt);
            testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
        }
        settle(&mut rt);
        assert!(rt.state.flash_of(Pane::Main, &target).is_some(), "activate the quote");

        let gap = format!("history-gap-pane-main-{}", TARGET + 1);
        tap(&mut rt, &gap);
        let first = recent[0].id.parse().expect("fixture message id");
        let requests = service.drive(&mut rt, &tokio::runtime::Handle::current(), |path, _| {
            assert_eq!(path, around(TARGET + 1));
            ("200 OK", json!({"messages":[message(first), message(TARGET + 2), message(TARGET + 1)]}).to_string())
        }).await;
        assert_eq!(requests.len(), 1);
        settle(&mut rt);
        assert!(rt.find(&gap).is_none());
        let model = rt.state.m.read();
        let conv = model.panes[0].conv.as_ref().expect("chat");
        assert_eq!(conv.net.sync.as_deref(), Some("latest"));
        assert_eq!(conv.messages()[3].id, (TARGET + 2).to_string());
        assert!(conv.messages()[4..] == recent);
    }
}

#[tokio::test]
async fn a_missing_original_or_a_late_response_never_jumps_to_a_neighbor() {
    for reopen in [false, true] {
        let (mut rt, service) = chat(840.0, true).await;
        rt.update(|s, tx| s.open_message(DESIGN_REVIEW, Some(&TARGET.to_string()), None, tx));
        if reopen {
            rt.update(|s, _| {
                s.open(Pane::Main, "48:notes", None);
                s.open(Pane::Main, DESIGN_REVIEW, None);
            });
        }
        let requests = service.drive(&mut rt, &tokio::runtime::Handle::current(), |path, _| {
            assert_eq!(path, around(TARGET));
            let id = if reopen { TARGET } else { TARGET + 1 };
            ("200 OK", json!({"messages": [message(id)]}).to_string())
        }).await;
        assert_eq!(requests.len(), 1);
        settle(&mut rt);
        assert!(!rt.state.jumping(Pane::Main));
        assert!(rt.state.ui.transcript.flash[0].is_none());
        assert_eq!(rt.state.notice_text().is_none(), reopen);
        let model = rt.state.m.read();
        let conv = model.panes[0].conv.as_ref().expect("chat");
        assert!(conv.messages().iter().all(|m| m.id.parse::<i64>().expect("message id") > TARGET + 1));
    }
}

#[tokio::test]
async fn a_failed_lookup_falls_back_to_the_existing_history_cursor() {
    let (mut rt, service) = chat(840.0, true).await;
    let target = TARGET.to_string();
    rt.state.m.write().conv_mut(Pane::Main).expect("chat").net.older = Older::Next(format!("{}/older", service.base));
    rt.update(|s, tx| s.open_message(DESIGN_REVIEW, Some(&target), None, tx));
    let requests = service.drive(&mut rt, &tokio::runtime::Handle::current(), |path, _| {
        if path == around(TARGET) {
            return ("404 Not Found", String::new());
        }
        assert_eq!(path, "/older");
        ("200 OK", json!({"messages": [message(TARGET)]}).to_string())
    }).await;
    assert_eq!(requests.len(), 2);
    settle(&mut rt);
    assert!(rt.state.flash_of(Pane::Main, &target).is_some());
    assert!(rt.state.notice_text().is_none());
}

#[tokio::test]
async fn scrolling_while_a_lookup_is_pending_keeps_the_readers_position() {
    let (mut rt, service) = chat(840.0, true).await;
    let target = TARGET.to_string();
    rt.update(|s, tx| s.open_message(DESIGN_REVIEW, Some(&target), None, tx));
    assert!(rt.state.jumping(Pane::Main));
    let (x, y) = rt.find("transcript").expect("chat viewport");
    rt.pointer_move(x, y);
    rt.wheel_event(rune::WheelEvent::new(0.0, 40.0).at(x, y).precise(false));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.jumping(Pane::Main));
    service.drive(&mut rt, &tokio::runtime::Handle::current(), |path, _| {
        assert_eq!(path, around(TARGET));
        ("200 OK", json!({"messages": [message(TARGET)]}).to_string())
    }).await;
    assert!(rt.state.flash_of(Pane::Main, &target).is_none());
    assert!(rt.state.notice_text().is_none());
}

/// A folder of more than a page is listed whole.
#[tokio::test]
async fn a_long_folder_is_listed_to_its_end() {
    let (service, client) = Service::start(Mode::Live).await;
    let file = |name: &str| json!({ "id": name, "name": name, "file": {} });
    let pages = [
        json!({ "value": [file("a.txt")], "@odata.nextLink": "https://graph.microsoft.com/v1.0/drives/fx/items/root/children?$skiptoken=2" }),
        json!({ "value": [file("b.txt")] }),
    ];
    let serve = async {
        let mut asked = Vec::new();
        for page in &pages {
            let Ok(Ok((mut stream, _))) = timeout(Duration::from_secs(1), service.listener.accept()).await else { break };
            asked.push(super::super::notes_stub::read_request(&mut stream).await.expect("request").target);
            let body = page.to_string();
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.expect("reply");
        }
        asked
    };
    let (listed, asked) = tokio::join!(client.drive_children("fx", "root"), serve);
    assert_eq!(listed.expect("listed").iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
    assert!(asked[1].ends_with("/v1.0/drives/fx/items/root/children?$skiptoken=2"), "{asked:?}");
}
