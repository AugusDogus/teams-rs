//! The live write gate on a synthetic account, behind a mandatory loopback proxy.
//! No catalog, chat polling, realtime or profile setup runs in this fixture.

use super::*;

const MESSAGE: &str = "1793185380031";
const METADATA: &str = "/api/csa/amer/api/v1/customemoji/metadata";

async fn window() -> (rune::Runtime<Teams>, Service) {
    let (service, client) = Service::start(Mode::Live).await;
    const SIZE: (f32, f32) = (840.0, 760.0);
    let mut spec = rune::AppSpec::new("Local emoji", SIZE, testing::fixtures, |s, cx| {
        let _look = teams_rune::look::Look::install(&s.m.read().prefs, cx.system_dark());
        let mut floating = Vec::new();
        let chat = teams_rune::threads::chat_area(s, SIZE.0, &mut floating);
        rune::col().w_full().h_full().child(chat).children(floating).children(teams_rune::layers::view(s, [SIZE.0, SIZE.1], Vec::new(), cx))
    });
    spec.fonts = rune_theme_opencode::FONTS;
    // Drive the real animation clock without polling the account.
    spec.poll = Some(|s, now, tx| {
        s.ui.clock.polled(now);
        s.play_media(tx);
        false
    });
    let app = rune::App::new(spec);
    let handle = tokio::runtime::Handle::current();
    let online = Online::new(app.handle(), handle.clone(), client.into(), Role::Live);
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    let s = s.online(testing::fixture_me(), online);
    let mut rt = app.init(move || s).headless_runtime(SIZE, rune::Env::new(true, 1.0));
    rt.frame(0.0);
    service
        .drive(&mut rt, &handle, |path, req| {
            assert_eq!(req.method, "GET");
            assert!(path.contains("/profilepicturev2/"), "{path}");
            ("404 Not Found", String::new())
        })
        .await;
    (rt, service)
}

async fn preview(rt: &mut rune::Runtime<Teams>) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("peek.gif");
    let gif = testing::art::animated_gif("peek", 32, 32, 3, 80);
    std::fs::write(&file, &gif).unwrap();
    rt.update(|s, _| s.open_msg_menu(Pane::Main, MESSAGE, (400.0, 280.0), None));
    settle(rt);
    tap(rt, "msg-menu-preview");
    settle(rt);
    tap(rt, "local-emoji-folder");
    rt.resolve_file_dialog(Some(folder.path().to_owned())).unwrap();
    wait_for(rt, "local GIF", |rt| rt.find("local-emoji-0").is_some()).await;
    rt.update(|s, _| s.ui.focused = true);
    rt.frame(1.0 / 60.0);
    assert!(rt.next_wake().is_some_and(|wait| wait <= Duration::from_millis(81)));
    testing::at_rest(rt, 1.0);
    tap(rt, "local-emoji-0");
    settle(rt);
    assert!(rt.find("clear-local-preview").is_some());
    let group = element(rt, "local-preview");
    assert_eq!(group.rect[3], 22.0);
    assert!(group.rect[2] <= 100.0, "keep the preview compact in a narrow reply column: {:?}", group.rect);
    assert!(rt.find("upload-local-preview").is_none(), "no upload action in the transcript");
    // A later confirmation must use the original, even after deletion.
    gif
}

fn reopen_preview(rt: &mut rune::Runtime<Teams>) {
    tap(rt, "change-local-preview");
    settle(rt);
    let upload = element(rt, "upload-local-preview");
    assert!(upload.focusable && upload.path.contains("/reaction-picker/"));
    assert!(upload.rect[0] + upload.rect[2] <= element(rt, "local-emoji-refresh").rect[0]);
    assert_eq!(element(rt, "upload-local-art").rect[2..], [15.0, 15.0]);
}

async fn no_requests(service: &Service) {
    assert!(timeout(Duration::from_millis(100), service.listener.accept()).await.is_err(), "unexpected Teams or proxy request");
}

#[tokio::test]
async fn refreshing_keeps_the_old_grid_until_the_new_files_are_ready() {
    let (mut rt, service) = window().await;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("first.png");
    std::fs::write(&path, testing::art::emoji(32)).unwrap();
    rt.update(|s, _| s.open_msg_menu(Pane::Main, MESSAGE, (400.0, 590.0), None));
    settle(&mut rt);
    tap(&mut rt, "msg-menu-preview");
    settle(&mut rt);
    let panel = element(&rt, "reaction-picker").rect;
    tap(&mut rt, "local-emoji-folder");
    rt.resolve_file_dialog(Some(folder.path().to_owned())).unwrap();
    wait_for(&mut rt, "initial gallery", |rt| rt.find("local-emoji-0").is_some()).await;
    assert_eq!(element(&rt, "reaction-picker").rect, panel);
    std::fs::rename(path, folder.path().join("second.png")).unwrap();
    tap(&mut rt, "local-emoji-refresh");
    assert_eq!(element(&rt, "local-emoji-0").label.as_deref(), Some("first.png"));
    wait_for(&mut rt, "replaced gallery", |rt| element(rt, "local-emoji-0").label.as_deref() == Some("second.png")).await;
    assert_eq!(element(&rt, "reaction-picker").rect, panel);
    no_requests(&service).await;
}

#[tokio::test]
async fn preview_upload_is_scoped_to_the_matching_message_and_hidden_while_streaming() {
    let (mut rt, service) = window().await;
    preview(&mut rt).await;
    rt.update(|s, _| s.open_msg_menu(Pane::Main, "1793185320030", (400.0, 280.0), None));
    settle(&mut rt);
    tap(&mut rt, "msg-menu-preview");
    settle(&mut rt);
    assert!(rt.find("local-emoji-0").is_some());
    assert!(rt.find("upload-local-preview").is_none());
    rt.update(|s, _| s.close_layer(teams_rune::Layer::ReactionPicker));
    settle(&mut rt);
    reopen_preview(&mut rt);
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(rt.find("upload-local-preview").is_none());
    no_requests(&service).await;
}

#[tokio::test]
async fn preview_cancel_and_clear_generate_zero_requests_even_with_live_permissions() {
    let (mut rt, service) = window().await;
    let before = rt.state.message_in(Pane::Main, MESSAGE).unwrap().reactions;
    preview(&mut rt).await;
    reopen_preview(&mut rt);
    tap(&mut rt, "upload-local-preview");
    settle(&mut rt);
    assert!(rt.find("reaction-picker").is_none());
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|s| s.contains("admin to delete"))));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(rt.find("new-emoji-name").is_none() && rt.find("new-emoji-add").is_none());
    assert!(rt.find("upload-local-preview").is_none());
    assert!(rt.elements().iter().all(|e| !e.label.as_deref().unwrap_or_default().contains("peek")));
    tap(&mut rt, "new-emoji-cancel");
    settle(&mut rt);
    tap(&mut rt, "clear-local-preview");
    settle(&mut rt);
    assert_eq!(rt.state.message_in(Pane::Main, MESSAGE).unwrap().reactions, before);
    no_requests(&service).await;
}

#[tokio::test]
async fn only_explicit_confirmation_uploads_the_exact_preview_to_loopback() {
    let (mut rt, service) = window().await;
    let original = preview(&mut rt).await;
    reopen_preview(&mut rt);
    tap(&mut rt, "upload-local-preview");
    settle(&mut rt);
    no_requests(&service).await;
    assert_eq!(rt.state.ui.reacts.new_emoji_name.text, "peek");
    for invalid in ["", "   ", &"a".repeat(51)] {
        rt.update(|s, _| s.ui.reacts.new_emoji_name = rune::TextEdit::new(invalid));
        settle(&mut rt);
        assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.contains("hyphens"))));
        tap(&mut rt, "new-emoji-add");
        assert!(rt.state.ui.reacts.new_emoji.as_ref().is_some_and(|new| !new.busy));
    }
    tap(&mut rt, "new-emoji-name");
    testing::press(&mut rt, rune::Key::Command('a'), crate::PRIMARY);
    testing::press(&mut rt, rune::Key::Text("  Agent".into()), rune::Mods::default());
    assert_eq!(rt.state.ui.reacts.new_emoji_name.text, "agent");
    for _ in 0..3 {
        testing::press(&mut rt, rune::Key::Text(" ".into()), rune::Mods::default());
        assert_eq!(rt.state.ui.reacts.new_emoji_name.text, "agent ");
    }
    rt.paste("  ON   It  ");
    settle(&mut rt);
    assert_eq!(rt.state.ui.reacts.new_emoji_name.text, "agent-on-it");
    testing::press(&mut rt, rune::Key::Command('z'), crate::PRIMARY);
    assert_eq!(rt.state.ui.reacts.new_emoji_name.text, "agent ");
    testing::press(&mut rt, rune::Key::Command('a'), crate::PRIMARY);
    for c in "@Agent...ON".chars() {
        testing::press(&mut rt, rune::Key::Text(c.into()), rune::Mods::default());
    }
    rt.paste(" & 🎯 It!!");
    settle(&mut rt);
    assert_eq!(rt.state.ui.reacts.new_emoji_name.text, "agent-on-it");
    testing::press(&mut rt, rune::Key::Text("   ".into()), rune::Mods::default());
    testing::press(&mut rt, rune::Key::Tab, rune::Mods::default());
    assert_eq!(rt.state.ui.reacts.new_emoji_name.text, "agent-on-it");
    assert!(rt.elements().iter().all(|e| !e.text.as_deref().is_some_and(|t| t.contains("hyphens"))));
    assert!(rt.find("new-emoji-dialog").is_some());
    no_requests(&service).await;
    tap(&mut rt, "new-emoji-add");
    assert!(rt.state.ui.reacts.new_emoji.as_ref().is_some_and(|new| new.busy && new.error.is_none()));
    let mut sent = Vec::new();
    service
        .drive(&mut rt, &tokio::runtime::Handle::current(), |path, req| {
            sent.push((req.method.clone(), path.to_owned()));
            match (req.method.as_str(), path) {
                ("POST", "/v1/objects/") => ("201 Created", r#"{"id":"fx-emoji"}"#.to_owned()),
                ("PUT", "/v1/objects/fx-emoji/content/imgpsh") => {
                    assert_eq!(req.binary.as_deref(), Some(original.as_slice()));
                    ("200 OK", String::new())
                }
                ("POST", METADATA) => {
                    assert_eq!(serde_json::from_str::<Value>(&req.body).unwrap(), json!({"shortcuts":["agent-on-it"],"documentId":"fx-emoji"}));
                    ("200 OK", "{}".to_owned())
                }
                ("GET", METADATA) => ("503 Unavailable", "{}".to_owned()),
                _ => panic!("unexpected request to {path}"),
            }
        })
        .await;
    assert_eq!(sent.len(), 4);
    assert!(rt.state.ui.reacts.new_emoji.is_none(), "a failed catalog reload must not invite another upload");
    assert!(rt.find("clear-local-preview").is_none());
    assert!(rt.state.notice_text().is_some_and(|text| text.contains("Added") && text.contains("refresh")));
    no_requests(&service).await;
}
