//! Only the synthetic loopback catalog sees these packages.
use super::*;
use std::io::{Cursor, Write};
use teams_rune::SettingsPage;

const ID: &str = "736e6272-1105-4388-a2e7-535d2ce7925c";
const SUBMIT: &str = "/v1.0/appCatalogs/teamsApps?requiresReview=true";

fn package() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("manifest.json", zip::write::SimpleFileOptions::default()).unwrap();
    let manifest = json!({"manifestVersion":"1.17", "id":ID, "name":{"short":"Design notebook"}, "version":"1.0.0"});
    zip.write_all(manifest.to_string().as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn choosing_a_zip_stays_local_until_submit_and_sends_the_reviewed_bytes_once() {
    let (service, client) = Service::start(Mode::Live).await;
    let size = (760.0, 640.0);
    let mut spec = rune::AppSpec::new("Apps", size, testing::fixtures, |s, cx| {
        let t = teams_rune::look::Look::install(&s.m.read().prefs, cx.system_dark());
        teams_rune::settings::page(s, SettingsPage::Apps, cx.window_size().into(), &t).0
    });
    spec.fonts = rune_theme_opencode::FONTS;
    let app = rune::App::new(spec);
    let handle = tokio::runtime::Handle::current();
    let online = Online::new(app.handle(), handle.clone(), client.into(), Role::Live);
    let mut state = testing::fixtures().online(testing::fixture_me(), online);
    state.open_settings_at(SettingsPage::Apps);
    let mut rt = app.init(move || state).headless_runtime(size, rune::Env::new(true, 1.0));
    settle(&mut rt);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notebook.zip");
    let bytes = package();
    for data in [b"not a ZIP".as_slice(), &bytes] {
        std::fs::write(&file, data).unwrap();
        tap(&mut rt, "app-choose");
        rt.resolve_file_dialog(Some(file.clone())).unwrap();
        service.drive(&mut rt, &handle, |path, _| panic!("premature request to {path}")).await;
        settle(&mut rt);
        assert_eq!(rt.find("app-submit").is_some(), data == bytes);
        assert_eq!(rt.find("app-error").is_some(), data != bytes);
    }
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(rt.find("app-submit").is_none() && rt.find("app-name").is_none());
    rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
    settle(&mut rt);
    assert!(rt.find("app-name").is_some());
    std::fs::write(file, b"replacement").unwrap();
    tap(&mut rt, "app-submit");
    settle(&mut rt);
    assert!(testing::element(&rt, "app-submit").disabled);
    assert!(rt.find("busy-spinner").is_some());
    let sent = service.drive(&mut rt, &handle, |path, req| {
        assert_eq!(path, SUBMIT);
        assert_eq!(req.method, "POST");
        assert_eq!(req.header("content-type"), Some("application/zip"));
        assert_eq!(req.binary.as_ref(), Some(&bytes));
        ("201 Created", json!({"id":"catalog-id", "externalId":ID}).to_string())
    }).await;
    settle(&mut rt);
    assert_eq!(sent.len(), 1);
    assert!(rt.find("app-submitted").is_some());
}

#[tokio::test]
async fn submission_checks_the_write_gate_and_catalog_confirmation() {
    let id = uuid::Uuid::parse_str(ID).unwrap();
    let (_service, observer) = Service::start(Mode::Observer).await;
    let error = observer.submit_app_for_review(id, package()).await.unwrap_err();
    assert!(error.is::<Refused>());
    let (service, client) = Service::start(Mode::Live).await;
    for (status, body, why) in [
        ("403 Forbidden", "{}", "AppCatalog.Submit"),
        ("200 OK", r#"{"error":{"message":"Missing icon"}}"#, "Missing icon"),
        ("201 Created", r#"{"id":"wrong-app"}"#, "did not confirm"),
    ] {
        let response = async {
            let (mut stream, _) = timeout(WAIT, service.listener.accept()).await.unwrap().unwrap();
            let req = super::super::notes_stub::read_request(&mut stream).await.unwrap();
            assert_eq!(service.path_of(&req), SUBMIT);
            let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            stream.write_all(reply.as_bytes()).await.unwrap();
        };
        let (result, _) = tokio::join!(client.submit_app_for_review(id, package()), response);
        assert!(result.unwrap_err().to_string().contains(why));
    }
}

#[tokio::test]
async fn personal_bot_lookup_reads_installed_apps_in_observer_mode() {
    let (service, client) = Service::start(Mode::Observer).await;
    let body = json!([{
        "id": "fx-app", "name": "Larkspur Studio",
        "bots": [{"id": "fx-studio", "isNotificationOnly": true}]
    }]).to_string();
    let path = "/api/mt/amer/beta/users/apps/entitlements";
    let (result, request) = tokio::join!(client.installed_bots(), service.answer("GET", path, "200 OK", &body));
    assert!(request.is_null());
    let profiles = result.unwrap();
    assert_eq!(profiles["28:fx-studio"].name, "Larkspur Studio");
    assert!(profiles["28:fx-studio"].notification_only);
    let (result, _) = tokio::join!(client.installed_bots(), service.answer("GET", path, "403 Forbidden", "{}"));
    assert!(result.is_err());
}
