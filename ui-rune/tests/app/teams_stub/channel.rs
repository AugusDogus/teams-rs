//! An open channel's posts: both pages asked for at once, and polled less
//! often than a chat, whose poll is a delta.

use teams_rune::testing::INCIDENTS;

use super::*;

const POSTS: &str = "/api/csa/amer/api/v1/containers/";

fn is_posts(service: &Service, request: &super::super::notes_stub::Asked) -> bool {
    service.path_of(request).starts_with(POSTS)
}

#[tokio::test]
async fn a_channels_two_pages_are_asked_for_together() {
    let (service, client) = Service::start(Mode::Observer).await;
    let both = async {
        let mut open = Vec::new();
        // Neither is answered until both have come.
        for _ in 0..2 {
            let (mut stream, _) = timeout(WAIT, service.listener.accept()).await.expect("both pages due").expect("accept");
            let request = super::super::notes_stub::read_request(&mut stream).await.expect("a request");
            assert!(is_posts(&service, &request));
            open.push((stream, service.path_of(&request).to_owned()));
        }
        assert!(open.iter().any(|(_, p)| p.contains("modality=conversational")) && open.iter().any(|(_, p)| p.contains("threadedPostsOnly=true")));
        for (mut stream, path) in open {
            let id = if path.contains("threadedPostsOnly") { "2" } else { "1" };
            let body = json!({"posts": [{"id": id, "message": stub_message(1, "fx-clara", "Clara Whitmore", "A post")}]}).to_string();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            stream.write_all(response.as_bytes()).await.expect("answer");
        }
    };
    let (posts, ()) = tokio::join!(client.get_channel_posts(INCIDENTS, "fx-team"), both);
    let ids: Vec<String> = posts.expect("both pages").posts.into_iter().map(|p| p.id).collect();
    assert_eq!(ids, ["1", "2"], "the roots, then the threaded posts");
}

#[tokio::test]
async fn an_open_channel_is_polled_every_minute() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("ChannelPoll", testing::channel, client, Role::Observer { live_refused: None });
    let mut read_at = Vec::new();
    for tick in 0..=40 {
        rt.update(|s, _| {
            s.on_tick();
        });
        let seen = service.drive(&mut rt, &handle, |path, _| if path.starts_with(POSTS) { ("200 OK", r#"{"posts":[]}"#.to_owned()) } else { ("404 Not Found", String::new()) }).await;
        if seen.iter().any(|r| is_posts(&service, r)) {
            read_at.push(tick);
        }
    }
    assert_eq!(read_at, [0, 20, 40], "ticks are 3 s");
}

#[tokio::test]
async fn an_open_channel_is_read_again_when_pushes_come_back() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("ChannelReconnect", testing::channel, client, Role::Observer { live_refused: None });
    let posts = |path: &str| if path.starts_with(POSTS) { ("200 OK", r#"{"posts":[]}"#.to_owned()) } else { ("404 Not Found", String::new()) };
    // The start reads the channel itself, so only a later connection does.
    for pages in [0, 2] {
        let connected = TrouterEvent { conversation_id: String::new(), kind: PushKind::Connected { surl: "https://fx.example/callback".to_owned() } };
        rt.update_if(|s, _| s.on_pushes(vec![connected]));
        let seen = service.drive(&mut rt, &handle, |path, _| posts(path)).await;
        assert_eq!(seen.iter().filter(|r| is_posts(&service, r)).count(), pages);
    }
}

#[tokio::test]
async fn a_channel_that_failed_to_load_is_tried_again_as_soon_as_a_chat() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("ChannelFailed", testing::channel, client, Role::Observer { live_refused: None });
    let mut read_at = Vec::new();
    for tick in 0..=10 {
        rt.update(|s, _| {
            s.on_tick();
        });
        let seen = service.drive(&mut rt, &handle, |_, _| ("500 Internal Server Error", String::new())).await;
        if seen.iter().any(|r| is_posts(&service, r)) {
            read_at.push(tick);
        }
    }
    assert_eq!(read_at, [0, 5, 10]);
}

#[tokio::test]
async fn an_earlier_visits_late_posts_do_not_replace_newer_ones() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("ChannelLate", testing::channel, client, Role::Observer { live_refused: None });
    rt.update(|s, _| {
        s.on_tick();
    });
    let mut late = Vec::new();
    while late.len() < 2 {
        let (mut stream, _) = timeout(WAIT, service.listener.accept()).await.expect("the first visit's pages").expect("accept");
        let request = super::super::notes_stub::read_request(&mut stream).await.expect("a request");
        if is_posts(&service, &request) {
            late.push(stream);
        } else {
            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.expect("answer");
        }
    }
    rt.update(|s, _| {
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.open(Pane::Main, INCIDENTS, None);
        s.on_channel_posts(Pane::Main, INCIDENTS, Ok(posts(&["1", "2"])));
    });
    let roots = |rt: &rune::Runtime<Teams>| rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().expect("the channel").messages().len();
    assert_eq!(roots(&rt), 2);
    for mut stream in late {
        let body = json!({"posts": [{"id": "1", "message": stub_message(1, "fx-clara", "Clara Whitmore", "A post")}]}).to_string();
        let response = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        stream.write_all(response.as_bytes()).await.expect("answer");
    }
    service.drive(&mut rt, &handle, |_, _| ("404 Not Found", String::new())).await;
    assert_eq!(roots(&rt), 2);
}

fn posts(ids: &[&str]) -> teams_core::api::models::PostsResponse {
    let posts: Vec<Value> = ids.iter().map(|id| json!({"id": id, "message": stub_message(id.parse().expect("a number"), "fx-clara", "Clara Whitmore", "A post")})).collect();
    serde_json::from_value(json!({ "posts": posts })).expect("posts")
}
