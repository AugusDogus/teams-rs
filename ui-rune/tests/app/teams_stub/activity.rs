//! The activity feeds: whole at the start, then only what changed.

use teams_rune::activity::FeedPage;

use super::*;

const FEED: &str = "/api/chatsvc/amer/v1/users/ME/conversations/48%3Anotifications/messages?view=msnp24Equivalent|supportsMessageProperties&pageSize=200&startTime=1";
const MENTIONS: &str = "/api/chatsvc/amer/v1/users/ME/conversations/48%3Amentions/messages?view=msnp24Equivalent|supportsMessageProperties&pageSize=200&startTime=1";
const FEED_DELTA: &str = "/feed?syncState=";
const MENTIONS_DELTA: &str = "/mentions?syncState=";

/// A mention of message `id` in the design review, made at `id`.
fn row(id: i64, read: bool) -> Value {
    let when = chrono::DateTime::from_timestamp_millis(id).expect("a time").to_rfc3339();
    json!({
        "id": id.to_string(),
        "properties": {
            "isread": read.to_string(),
            "activity": {
                "activityType": "mentionInChat", "activityTimestamp": when, "sourceThreadId": DESIGN_REVIEW,
                "sourceMessageId": id.to_string(), "sourceUserId": "8:orgid:fx-lena", "sourceUserImDisplayName": "Clara Whitmore",
                "messagePreview": "Can you check the spacing tokens?"
            }
        }
    })
}

fn page(service: &Service, delta: &str, cursor: &str, newest_first: Vec<Value>) -> (&'static str, String) {
    ("200 OK", json!({"messages": newest_first, "_metadata": {"syncState": format!("{}{delta}{cursor}", service.base)}}).to_string())
}

fn asked<'a>(service: &Service, seen: &'a [super::super::notes_stub::Asked]) -> Vec<&'a str> {
    let mut paths: Vec<&str> = seen.iter().map(|r| service.path_of(r)).filter(|p| !p.contains("profilepicture")).collect();
    paths.sort();
    paths
}

fn rows(rt: &rune::Runtime<Teams>) -> Vec<(String, bool)> {
    rt.state.m.read().activity.rows.iter().map(|a| (a.id.clone(), a.read)).collect()
}

const T: i64 = 1_793_250_000_000;

#[tokio::test]
async fn the_feeds_are_read_whole_once_and_then_only_as_they_change() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("Activity", testing::no_cache, client, Role::Observer { live_refused: None });

    rt.update(|s, _| s.load_activity());
    let whole = service
        .drive(&mut rt, &handle, |path, _| match path {
            FEED => page(&service, FEED_DELTA, "1", (0..200).map(|i| row(T - i, i > 1)).collect()),
            MENTIONS => page(&service, MENTIONS_DELTA, "1", vec![row(T, false)]),
            _ => ("404 Not Found", String::new()),
        })
        .await;
    assert_eq!(asked(&service, &whole), [MENTIONS, FEED]);
    assert_eq!(rows(&rt).len(), 200);

    // One read elsewhere, one deleted, one new: the page stays its size.
    rt.update(|s, _| s.load_activity());
    let mut deleted = row(T - 1, false);
    deleted["properties"]["deletetime"] = json!("1793250000001");
    let changed = service
        .drive(&mut rt, &handle, |path, _| match path {
            "/feed?syncState=1" => page(&service, FEED_DELTA, "2", vec![row(T + 5, false), row(T, true), deleted.clone()]),
            "/mentions?syncState=1" => page(&service, MENTIONS_DELTA, "2", vec![row(T, true)]),
            _ => ("404 Not Found", String::new()),
        })
        .await;
    assert_eq!(asked(&service, &changed), ["/feed?syncState=1", "/mentions?syncState=1"]);
    let now = rows(&rt);
    assert_eq!(now.len(), 200);
    assert_eq!(now[..3], [((T + 5).to_string(), false), (T.to_string(), true), ((T - 2).to_string(), true)]);
    assert!(rt.state.m.read().activity.mentions.values().all(|m| m.read));

    // Nothing new: the rows are left alone and nothing is drawn again.
    let (rev, writes) = (rt.state.m.read().activity.rev, rt.state.m.writes_by(teams_rune::host::Win::Main));
    rt.update(|s, _| s.load_activity());
    let empty = service
        .drive(&mut rt, &handle, |path, _| match path {
            "/feed?syncState=2" => page(&service, FEED_DELTA, "3", Vec::new()),
            "/mentions?syncState=2" => page(&service, MENTIONS_DELTA, "3", Vec::new()),
            other => panic!("unexpected request: {other}"),
        })
        .await;
    assert_eq!(empty.len(), 2);
    assert_eq!((rt.state.m.read().activity.rev, rt.state.m.writes_by(teams_rune::host::Win::Main)), (rev, writes));
}

#[tokio::test]
async fn a_feed_cursor_the_service_refuses_is_read_whole_and_an_outage_keeps_it() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("ActivityCursor", testing::no_cache, client, Role::Observer { live_refused: None });
    let feeds = |path: &str| match path {
        FEED => page(&service, FEED_DELTA, "1", vec![row(T, false)]),
        MENTIONS => page(&service, MENTIONS_DELTA, "1", Vec::new()),
        _ => ("404 Not Found", String::new()),
    };
    rt.update(|s, _| s.load_activity());
    service.drive(&mut rt, &handle, |path, _| feeds(path)).await;

    rt.update(|s, _| s.load_activity());
    let outage = service.drive(&mut rt, &handle, |_, _| ("503 Service Unavailable", String::new())).await;
    assert!(asked(&service, &outage).iter().all(|p| p.ends_with("syncState=1")));
    assert_eq!(rows(&rt), [(T.to_string(), false)], "kept");

    rt.update(|s, _| s.load_activity());
    let refused = service
        .drive(&mut rt, &handle, |path, _| match path {
            "/feed?syncState=1" => ("400 Bad Request", String::new()),
            FEED => page(&service, FEED_DELTA, "9", vec![row(T + 1, false)]),
            "/mentions?syncState=1" => page(&service, MENTIONS_DELTA, "2", Vec::new()),
            other => feeds(other),
        })
        .await;
    assert!(asked(&service, &refused).contains(&FEED));
    assert_eq!(rows(&rt), [((T + 1).to_string(), false)]);
}

#[tokio::test]
async fn followed_threads_are_read_as_they_change() {
    const THREADS: &str = "/api/chatsvc/amer/v1/users/ME/conversations/48%3Athreads/messages?view=msnp24Equivalent|supportsMessageProperties&pageSize=200&startTime=1";
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("Followed", testing::no_cache, client, Role::Observer { live_refused: None });
    let followed = |rt: &rune::Runtime<Teams>| rt.state.m.read().activity.followed.iter().map(|f| (f.feed_id.clone(), f.unread)).collect::<Vec<_>>();

    rt.update(|s, _| s.load_followed_threads());
    let whole = service.drive(&mut rt, &handle, |_, _| page(&service, "/threads?syncState=", "1", vec![row(T, false), row(T - 9, true)])).await;
    assert_eq!(asked(&service, &whole), [THREADS]);
    assert_eq!(followed(&rt), [(T.to_string(), true), ((T - 9).to_string(), false)]);

    rt.update(|s, _| s.load_followed_threads());
    let changed = service.drive(&mut rt, &handle, |_, _| page(&service, "/threads?syncState=", "2", vec![row(T, true)])).await;
    assert_eq!(asked(&service, &changed), ["/threads?syncState=1"]);
    assert_eq!(followed(&rt), [(T.to_string(), false), ((T - 9).to_string(), false)]);
}

#[tokio::test]
async fn overlapping_reads_of_the_followed_threads_wait_their_turn() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("FollowedTwice", testing::no_cache, client, Role::Observer { live_refused: None });
    rt.update(|s, _| {
        s.load_followed_threads();
        s.load_followed_threads();
    });
    let seen = service.drive(&mut rt, &handle, |path, _| page(&service, "/threads?syncState=", "1", if path.starts_with("/threads") { Vec::new() } else { vec![row(T, false)] })).await;
    let paths: Vec<&str> = seen.iter().map(|r| service.path_of(r)).collect();
    assert_eq!(paths.len(), 2);
    assert_eq!(paths[1], "/threads?syncState=1", "from the first one's cursor");
}

#[tokio::test]
async fn an_empty_activity_view_is_drawn_again_when_its_read_ends() {
    let (_service, client) = Service::start(Mode::Observer).await;
    let (mut rt, _) = headless_online("ActivityEmpty", testing::no_cache, client, Role::Observer { live_refused: None });
    rt.update(|s, _| s.apply_start(teams_rune::StartHooks { view: teams_model::AppView::Activity, reduced_motion: false }));
    let empty = || FeedPage::Changed(teams_core::api::models::MessagesPage { messages: Vec::new(), sync_state: None, backward_link: None });
    assert!(rt.update_if(move |s, _| s.on_feeds(Ok(empty()), Ok(empty()))), "no longer loading");
    assert!(rt.update_if(move |s, _| s.on_feeds(Err(anyhow::anyhow!("offline")), Ok(empty()))), "nor after a failure");
}

#[tokio::test]
async fn a_row_mark_all_could_not_mark_shows_unread_again() {
    let (service, client) = Service::start(Mode::Live).await;
    let (mut rt, handle) = headless_online("MarkAll", testing::no_cache, client, Role::Live);
    let feeds = |path: &str| match path {
        FEED => page(&service, FEED_DELTA, "1", vec![row(T, false), row(T - 9, false)]),
        MENTIONS => page(&service, MENTIONS_DELTA, "1", Vec::new()),
        _ => ("404 Not Found", String::new()),
    };
    rt.update(|s, _| s.load_activity());
    service.drive(&mut rt, &handle, |path, _| feeds(path)).await;

    rt.update(|s, _| s.mark_all_activity_read());
    assert!(rows(&rt).iter().all(|(_, read)| *read), "at once");
    let refused = T.to_string();
    service.drive(&mut rt, &handle, |path, _| if path.contains(&refused) { ("500 Internal Server Error", String::new()) } else { ("200 OK", "{}".into()) }).await;
    let unread = [(T.to_string(), false), ((T - 9).to_string(), true)];
    assert_eq!(rows(&rt), unread);

    rt.update(|s, _| s.load_activity());
    service.drive(&mut rt, &handle, |path, _| match path {
        FEED => page(&service, FEED_DELTA, "2", vec![row(T, false), row(T - 9, true)]),
        other => feeds(other),
    }).await;
    assert_eq!(rows(&rt), unread, "nor does the next read hide it");
}

#[tokio::test]
async fn an_unfollow_the_service_refuses_brings_the_thread_back() {
    use teams_rune::testing::{INCIDENTS, INCIDENT_POST};
    let (service, client) = Service::start(Mode::Live).await;
    let (mut rt, handle) = headless_online("Unfollow", testing::thread, client, Role::Live);
    let mut followed = row(T, false);
    followed["properties"]["activity"]["sourceThreadId"] = json!(INCIDENTS);
    followed["properties"]["activity"]["sourceReplyChainId"] = json!(INCIDENT_POST);
    let whole = |path: &str| path.starts_with("/api/chatsvc/amer/v1/users/ME/conversations/48%3Athreads/messages?");
    let threads = |path: &str| match path {
        "/threads?syncState=1" => page(&service, "/threads?syncState=", "2", Vec::new()),
        path if whole(path) => page(&service, "/threads?syncState=", "1", vec![followed.clone()]),
        _ => ("500 Internal Server Error", String::new()),
    };
    rt.update(|s, _| s.load_followed_threads());
    service.drive(&mut rt, &handle, |path, _| threads(path)).await;
    let listed = |rt: &rune::Runtime<Teams>| rt.state.m.read().activity.followed.iter().filter(|f| f.root_id == INCIDENT_POST).count();
    assert_eq!(listed(&rt), 1, "{:?}", rt.state.m.read().activity.followed);

    rt.update(|s, _| s.toggle_thread_follow());
    assert_eq!(listed(&rt), 0, "gone at once");
    service.drive(&mut rt, &handle, |path, _| threads(path)).await;
    assert!(rt.state.thread_followed());
    assert_eq!(listed(&rt), 1);
}

#[tokio::test]
async fn as_many_changes_as_a_page_holds_are_followed_by_the_whole_feed() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("ActivityFull", testing::no_cache, client, Role::Observer { live_refused: None });
    let feeds = |path: &str| match path {
        FEED => page(&service, FEED_DELTA, "1", vec![row(T, false)]),
        "/feed?syncState=1" => page(&service, FEED_DELTA, "2", (0..200).map(|i| row(T + 1 + i, false)).rev().collect()),
        MENTIONS => page(&service, MENTIONS_DELTA, "1", Vec::new()),
        "/mentions?syncState=1" => page(&service, MENTIONS_DELTA, "1", Vec::new()),
        _ => ("404 Not Found", String::new()),
    };
    for _ in 0..2 {
        rt.update(|s, _| s.load_activity());
        let seen = service.drive(&mut rt, &handle, |path, _| feeds(path)).await;
        assert!(asked(&service, &seen).contains(&FEED), "{:?}", asked(&service, &seen));
    }
}

#[tokio::test]
async fn the_feed_is_read_again_when_pushes_come_back() {
    let (service, client) = Service::start(Mode::Observer).await;
    let (mut rt, handle) = headless_online("ActivityReconnect", testing::no_cache, client, Role::Observer { live_refused: None });
    // The start reads the feed itself, so only a later connection does.
    for reads in [0, 1] {
        let connected = TrouterEvent { conversation_id: String::new(), kind: PushKind::Connected { surl: "https://fx.example/callback".to_owned() } };
        rt.update_if(|s, _| s.on_pushes(vec![connected]));
        let seen = service.drive(&mut rt, &handle, |path, _| if path == FEED { page(&service, FEED_DELTA, "1", Vec::new()) } else { ("404 Not Found", String::new()) }).await;
        assert_eq!(asked(&service, &seen).iter().filter(|p| **p == FEED).count(), reads);
    }
}
