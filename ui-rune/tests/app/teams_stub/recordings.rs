use super::*;

#[tokio::test]
async fn recordings_checks_unopened_meetings_without_marking_them_read() {
    use teams_rune::rec_scenes::RECORDING_URL;
    use teams_rune::recordings::card_key;

    let (service, client) = Service::start(Mode::Observer).await;
    let size = (800.0, 620.0);
    let app = rune::App::new(rune::AppSpec::new("Recordings", size, testing::fixtures, |s, cx| {
        let _look = teams_rune::look::Look::install(&s.m.read().prefs, cx.system_dark());
        teams_rune::recordings::view(s, 800.0)
    }));
    let handle = tokio::runtime::Handle::current();
    let online = Online::new(app.handle(), handle.clone(), client.into(), Role::Observer { live_refused: None });
    let mut s = testing::fixtures().online(testing::fixture_me(), online);
    {
        let mut model = s.m.write();
        let sidebar = &mut model.sidebar;
        let mut meeting = sidebar.find(DESIGN_REVIEW).unwrap().clone();
        meeting.id = "19:meeting_design@thread.v2".into();
        meeting.unread = true;
        sidebar.recent = vec![meeting.clone(), meeting];
        sidebar.folders.clear();
    }
    let mut rt = app.init(move || s).headless_runtime(size, rune::Env::new(true, 1.0));
    rt.update(|s, _| s.show_view(teams_model::AppView::Recordings));
    let requests = service.drive(&mut rt, &handle, |path, req| {
        assert_eq!(req.method, "GET");
        assert!(path.contains("/19%3Ameeting_design%40thread.v2/messages?"), "{path}");
        let mut card = stub_message(1761752000000, "fx-me", "Theo Hartley", "");
        card["messagetype"] = json!("RichText/Media_CallRecording");
        card["content"] = json!(format!(r#"<URIObject type="Video.2/CallRecording.1"><Title>Design sync</Title><a href="{RECORDING_URL}">Play</a></URIObject>"#));
        let mut interim = card.clone();
        interim["content"] = json!(r#"<URIObject type="Video.2/CallRecording.1" />"#);
        ("200 OK", json!({"messages": [card, interim]}).to_string())
    }).await;
    assert_eq!(requests.len(), 1);
    assert!(rt.state.m.read().sidebar.recent[0].unread);
    assert!(rt.find(&card_key(RECORDING_URL)).is_some());
    assert!(rt.find("recordings-empty").is_none());

    // A failed refresh keeps the playable card and tells us the list
    // may be incomplete. Reopening retries even within the cooldown.
    rt.update(|s, _| {
        s.m.write().sidebar.recent[0].last_id = Some("1761752000001".into());
        s.recordings_shown();
    });
    let failed = service.drive(&mut rt, &handle, |_, req| {
        assert_eq!(req.method, "GET");
        ("403 Forbidden", "{}".into())
    }).await;
    assert_eq!(failed.len(), 1);
    assert!(rt.find(&card_key(RECORDING_URL)).is_some());
    assert!(rt.find("recordings-partial").is_some());
    rt.update(|s, _| s.recordings_shown());
    let retry = service.drive(&mut rt, &handle, |_, req| {
        assert_eq!(req.method, "GET");
        ("200 OK", json!({"messages": []}).to_string())
    }).await;
    assert_eq!(retry.len(), 1);
    assert!(rt.find("recordings-partial").is_none());
    assert!(rt.find("recordings-empty").is_some());
}
