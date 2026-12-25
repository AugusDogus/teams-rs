use teams_core::api::{Mode, TeamsClient};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::download_whole;

#[tokio::test]
async fn a_video_cut_off_is_not_kept_as_the_whole_one() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("listener");
    let port = listener.local_addr().expect("address").port();
    let client = TeamsClient::test_service(port, Mode::Live).expect("client");
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("clip.mp4");
    let url = format!("http://127.0.0.1:{port}/clip");
    let answer = async |body: &[u8]| {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let mut request = [0u8; 4096];
        assert!(stream.read(&mut request).await.expect("request") > 0);
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n").await.expect("head");
        stream.write_all(body).await.expect("body");
    };
    let (cut, ()) = tokio::join!(download_whole(&client, &url, &path), answer(b"he"));
    assert!(cut.is_err());
    assert_eq!(std::fs::read_dir(dir.path()).expect("listing").count(), 0, "nothing of it is left");

    let (whole, ()) = tokio::join!(download_whole(&client, &url, &path), answer(b"hello"));
    whole.expect("downloaded");
    assert_eq!(std::fs::read(&path).expect("the video"), b"hello");
    assert_eq!(std::fs::read_dir(dir.path()).expect("listing").count(), 1);
}
