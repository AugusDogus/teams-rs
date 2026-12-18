use super::*;

#[tokio::test]
async fn recordings_checks_unopened_meetings_without_marking_them_read() {
    check_recording(true).await;
    check_recording(false).await;
}

async fn check_recording(allowed: bool) {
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
        meeting.meeting_join_url = Some("https://teams.microsoft.com/l/meetup-join/19%3Ameeting_design/0".into());
        sidebar.recent = vec![meeting.clone(), meeting];
        sidebar.folders.clear();
    }
    let mut rt = app.init(move || s).headless_runtime(size, rune::Env::new(true, 1.0));
    rt.update(|s, _| s.show_view(teams_model::AppView::Recordings));
    let requests = service.drive(&mut rt, &handle, |path, req| {
        assert_eq!(req.method, "GET");
        if path.starts_with("/v1.0/me/onlineMeetings?") {
            assert_eq!(path, "/v1.0/me/onlineMeetings?$filter=JoinWebUrl%20eq%20%27https%3A%2F%2Fteams.microsoft.com%2Fl%2Fmeetup-join%2F19%253Ameeting_design%2F0%27");
            return ("200 OK", json!({"value":[{"id":"meeting"}]}).to_string());
        }
        if path == "/v1.0/me/onlineMeetings/meeting/attendanceReports" {
            if !allowed { return ("403 Forbidden", "{}".into()) }
            return ("200 OK", json!({"value":[
                {"id":"later","meetingStartDateTime":"2025-10-30T15:00:00Z","meetingEndDateTime":"2025-10-30T16:00:00Z"},
                {"id":"actual","meetingStartDateTime":"2025-10-29T15:00:00Z","meetingEndDateTime":"2025-10-29T16:00:00Z"}
            ]}).to_string());
        }
        if path == "/v1.0/me/onlineMeetings/meeting/attendanceReports/actual/attendanceRecords" {
            return ("200 OK", json!({"value":[{"identity":{"displayName":"Clara Whitmore"}},{"identity":null}]}).to_string());
        }
        if path.starts_with("/_api/v2.0/shares/") {
            assert!(!allowed);
            return ("200 OK", json!({"id":"file","parentReference":{"driveId":"drive"},"@content.downloadUrl":"https://fx.example/unused"}).to_string());
        }
        if path.starts_with("/_api/v2.1/drives/drive/items/file?") {
            return ("200 OK", json!({"media":{"transcripts":[{"id":"track"}]}}).to_string());
        }
        if path.starts_with("/_api/v2.1/drives/drive/items/file/media/transcripts/track/streamContent?") {
            return ("200 OK", "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<v Nora Ellison>Ready?</v>\n".into());
        }
        assert!(path.contains("/19%3Ameeting_design%40thread.v2/messages?"), "{path}");
        let mut card = stub_message(1761752000000, "fx-me", "Theo Hartley", "");
        card["messagetype"] = json!("RichText/Media_CallRecording");
        card["content"] = json!(format!(r#"<URIObject type="Video.2/CallRecording.1"><Title>Design sync</Title><a href="{RECORDING_URL}">Play</a><RecordingContent timestamp="2025-10-29T15:05:00Z" /></URIObject>"#));
        let mut interim = card.clone();
        interim["content"] = json!(r#"<URIObject type="Video.2/CallRecording.1" />"#);
        ("200 OK", json!({"messages": [card, interim]}).to_string())
    }).await;
    assert_eq!(requests.len(), if allowed { 4 } else { 6 });
    let label = element(&rt, &card_key(RECORDING_URL)).label.unwrap();
    let expected = if allowed { "Attendees: Clara Whitmore" } else { "Speakers: Nora Ellison" };
    assert!(label.contains(expected), "{label}");
    assert!(rt.state.ui.recaps.transcripts.is_empty());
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
