//! What a transfer that fails, or half fails, leaves behind.

use super::*;

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_full_disk_is_not_a_finished_download() {
    let (service, client) = Service::start(Mode::Live).await;
    let url = format!("{}/clip", service.base);
    let serve = async {
        let (mut stream, _) = service.listener.accept().await.expect("accept");
        super::super::notes_stub::read_request(&mut stream).await.expect("request");
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello").await.expect("reply");
    };
    let (result, ()) = tokio::join!(client.download_to_file(&url, std::path::Path::new("/dev/full")), serve);
    assert!(result.is_err(), "a full disk read as success");
}

#[tokio::test]
async fn removing_a_colour_from_a_reply_keeps_what_it_quotes() {
    let (service, client) = Service::start(Mode::Live).await;
    let html = "<blockquote itemtype=\"http://schema.skype.com/Reply\" itemid=\"5\"><strong itemprop=\"mri\" itemid=\"8:orgid:fx\">Clara</strong></blockquote><p><span style=\"color:#f9f8fb\">yes</span></p>";
    let page = json!({"messages": [{"id": "9", "content": html, "properties": {}}]}).to_string();
    let get = format!("{MESSAGES}?view=msnp24Equivalent|supportsMessageProperties&pageSize=200&startTime=1");
    let serve = async {
        service.answer("GET", &get, "200 OK", &page).await;
        service.answer("PUT", &format!("{MESSAGES}/9"), "200 OK", "{}").await
    };
    let (result, sent) = tokio::join!(client.remove_forced_colors(DESIGN_REVIEW, "9"), serve);
    assert!(result.expect("edited"));
    let quoted = sent["properties"]["qtdMsgs"].as_str().unwrap_or_default();
    assert!(quoted.contains("8:orgid:fx"), "{sent}");
}

/// "None" is kept for the session, so only the service saying so is one.
#[tokio::test]
async fn a_busy_service_is_not_a_person_without_a_picture() {
    let (service, client) = Service::start(Mode::Live).await;
    let path = "/api/mt/amer/beta/users/fx-me/profilepicturev2/8:orgid:fx-clara?displayname=&size=HR64x64";
    for (status, none) in [("503 Service Unavailable", false), ("429 Too Many Requests", false), ("404 Not Found", true), ("403 Forbidden", true)] {
        let (picture, _) = tokio::join!(client.fetch_avatar("fx-clara"), service.answer("GET", path, status, ""));
        assert_eq!(matches!(picture, Ok(None)), none, "{status}: {picture:?}");
    }
}
