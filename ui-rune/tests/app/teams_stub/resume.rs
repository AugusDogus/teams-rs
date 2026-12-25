//! A start with a cached sidebar asks `/updates` for what changed since it
//! was saved, and for the whole list only when the service won't have that.

use teams_model::SidebarSnapshot;
use teams_rune::Cache;

use super::*;

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const SAVED: &str = "fx-saved";

/// The fixtures' sidebar as the last run left it, `user`'s, at [`SAVED`].
fn last_run(user: &str) -> Teams {
    let Cache::Fixtures(mut files) = testing::fixtures().svc.cache else { panic!("fixtures on disk") };
    let mut sidebar: Value = serde_json::from_str(&files["sidebar.json"]).expect("the fixture sidebar");
    sidebar["sync"] = json!({"user": user, "token": SAVED});
    files.insert("sidebar.json".to_owned(), sidebar.to_string());
    Teams::from_cache(Cache::Fixtures(files), None)
}

fn chat(text: &str) -> Value {
    json!({
        "id": MIRA,
        "isRead": false,
        "isOneOnOne": true,
        "members": [{"mri": "8:orgid:fx-me"}, {"mri": "8:orgid:fx-mira"}],
        "lastMessage": {
            "id": "1793263090000",
            "content": format!("<p>{text}</p>"),
            "imDisplayName": "Sloane Avery",
            "composeTime": "2026-10-29T10:00:00.000Z",
            "messageType": "RichText/Html",
            "from": "8:orgid:fx-mira",
        },
    })
}

/// Answer `/updates` by its cursor with `updates`, and refuse the lookups
/// that follow a list. Returns the cursors asked with, in order.
async fn start(service: &Service, rt: &mut rune::Runtime<Teams>, updates: impl Fn(&str) -> (&'static str, String)) -> Vec<String> {
    rt.update(|s, _| s.load_updates(false));
    let handle = tokio::runtime::Handle::current();
    let mut cursors = Vec::new();
    service
        .drive(rt, &handle, |path, req| {
            if path != UPDATES {
                return ("404 Not Found", String::new());
            }
            let cursor = req.header("x-ms-synctoken").expect("a cursor").to_owned();
            let answer = updates(&cursor);
            cursors.push(cursor);
            answer
        })
        .await;
    cursors
}

fn cold_cursor() -> String {
    base64::engine::general_purpose::STANDARD.encode(r#"{"ColdBootTimeEpoch":0,"ChatServiceSyncToken":""}"#)
}

fn saved(rt: &rune::Runtime<Teams>) -> SidebarSnapshot {
    rt.state.svc.cache.load("sidebar.json").expect("sidebar.json")
}

#[tokio::test]
async fn a_start_asks_only_for_what_changed_since_the_cached_sidebar() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    let listed = rt.state.m.read().sidebar.recent.len();
    let cursors = start(&service, &mut rt, |_| ("200 OK", json!({"chats": [chat("While you were out")], "metadata": {"syncToken": "fx-now"}}).to_string())).await;
    assert_eq!(cursors, [SAVED], "one request, from the saved cursor");

    {
        let m = rt.state.m.read();
        let row = m.sidebar.find(MIRA).expect("still listed");
        assert_eq!((row.preview.as_str(), row.unread), ("While you were out", true));
        assert_eq!(m.sidebar.recent.len(), listed, "the rest as cached");
        assert!(m.sidebar.folder_order.is_empty(), "sections aren't reordered over an order that may be old");
        // As after a cold list, a poll can tell a missed message in any chat.
        let known = |c: &teams_model::ChatVm| c.last_id.as_ref().is_none_or(|id| id.parse::<i64>().is_err() || m.sync.newest_seen.contains_key(&c.id));
        assert!(m.sidebar.recent.iter().all(known));
        // The next poll is a delta; the whole list is still due, not at once.
        assert!(!m.sync.updates.next_is_cold());
        assert!(m.sync.updates.cold_due.is_some_and(|due| due <= std::time::Instant::now() + Duration::from_secs(60)));
    }
    let sync = saved(&rt).sync.expect("the next start's cursor");
    assert_eq!((sync.user.as_str(), sync.token.as_str()), ("fx-me", "fx-now"));

    // Its time come, the whole list is read.
    rt.update(|s, _| s.m.write().sync.updates.cold_due = Some(std::time::Instant::now()));
    let cursors = start(&service, &mut rt, |_| ("200 OK", json!({"chats": [chat("All of it")], "metadata": {"syncToken": "fx-cold"}}).to_string())).await;
    assert_eq!(cursors, [cold_cursor()]);
}

#[tokio::test]
async fn sections_changed_meanwhile_wait_for_the_whole_list() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    let (folders, recent) = { let m = rt.state.m.read(); (m.sidebar.folders.len(), m.sidebar.recent.len()) };
    let tree = json!({"conversationFolders": [{"id": "fx-new", "name": "New", "folderType": "UserCreated", "conversationFolderItems": []}], "conversationFolderOrder": ["fx-new"]});
    let cursors = start(&service, &mut rt, |_| ("200 OK", json!({"chats": [chat("One changed")], "conversationFolders": tree, "metadata": {"syncToken": "fx-now"}}).to_string())).await;
    assert_eq!(cursors, [SAVED]);
    let m = rt.state.m.read();
    assert_eq!((m.sidebar.folders.len(), m.sidebar.recent.len()), (folders, recent), "every chat kept");
    assert!(m.sync.updates.next_is_cold(), "and the whole list next");
}

#[tokio::test]
async fn a_start_with_nothing_new_still_warms_what_a_list_warms() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    rt.update(|s, _| s.load_updates(false));
    let handle = tokio::runtime::Handle::current();
    let mut cursors = Vec::new();
    let requests = service
        .drive(&mut rt, &handle, |path, req| {
            if path == UPDATES {
                cursors.push(req.header("x-ms-synctoken").expect("a cursor").to_owned());
                return ("200 OK", json!({"metadata": {"syncToken": "fx-now"}}).to_string());
            }
            if path.starts_with("/api/mt/amer/beta/users/fetch?") {
                return ("200 OK", r#"{"value":[]}"#.to_owned());
            }
            ("404 Not Found", String::new())
        })
        .await;
    assert_eq!(cursors, [SAVED]);
    assert!(requests.iter().any(|r| service.path_of(r).starts_with("/api/mt/amer/beta/users/fetch?")), "the people listed are looked up");
    assert!(!rt.state.m.read().sync.names_asked.is_empty(), "the people listed are remembered once answered");
}

#[tokio::test]
async fn a_cursor_the_service_refuses_gets_the_whole_list_without_a_notice() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    let cursors = start(&service, &mut rt, |cursor| match cursor {
        SAVED => ("400 Bad Request", r#"{"message":"sync token expired"}"#.to_owned()),
        _ => ("200 OK", json!({"chats": [chat("From the whole list")], "metadata": {"syncToken": "fx-cold"}}).to_string()),
    })
    .await;
    assert_eq!(cursors, [SAVED.to_owned(), cold_cursor()]);
    let m = rt.state.m.read();
    assert_eq!(m.sync.updates.token.as_deref(), Some("fx-cold"));
    assert_eq!(m.sidebar.find(MIRA).map(|c| c.preview.as_str()), Some("From the whole list"));
    drop(m);
    assert_eq!(rt.state.notice_text(), None);
}

#[tokio::test]
async fn an_outage_keeps_the_cursor_for_the_next_poll() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    let cursors = start(&service, &mut rt, |_| ("503 Service Unavailable", String::new())).await;
    assert_eq!(cursors, [SAVED; 3], "retried, and never swapped for the whole list");
    assert!(rt.state.notice_text().is_some(), "said, as any failed list is");
    rt.update(|s, _| s.persist_sidebar());
    assert_eq!(saved(&rt).sync.map(|s| s.token).as_deref(), Some(SAVED), "a quit now loses nothing");

    let cursors = start(&service, &mut rt, |_| ("200 OK", json!({"chats": [chat("Back online")], "metadata": {"syncToken": "fx-now"}}).to_string())).await;
    assert_eq!(cursors, [SAVED]);
    assert_eq!(rt.state.m.read().sidebar.find(MIRA).map(|c| c.preview.clone()).as_deref(), Some("Back online"));
}

#[tokio::test]
async fn a_whole_list_that_fails_is_asked_for_again() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    // A chat was hidden, which a delta wouldn't tell.
    rt.update(|s, _| s.m.write().sync.updates.cold_wanted = true);
    let cursors = start(&service, &mut rt, |_| ("503 Service Unavailable", String::new())).await;
    assert_eq!(cursors, [cold_cursor(), cold_cursor(), cold_cursor()]);
    let cursors = start(&service, &mut rt, |_| ("200 OK", json!({"chats": [chat("All of it")], "metadata": {"syncToken": "fx-cold"}}).to_string())).await;
    assert_eq!(cursors, [cold_cursor()]);
    assert!(!rt.state.m.read().sync.updates.next_is_cold());
}

#[tokio::test]
async fn another_accounts_cursor_and_a_list_owing_a_cold_refresh_are_not_resumed() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-someone-else"), client, Role::Live);
    let cursors = start(&service, &mut rt, |_| ("200 OK", json!({"chats": [chat("Mine")], "metadata": {"syncToken": "fx-cold"}}).to_string())).await;
    assert_eq!(cursors, [cold_cursor()]);
    assert!(saved(&rt).sync.is_some());

    rt.update(|s, _| {
        s.m.write().sync.updates.cold_wanted = true;
        s.persist_sidebar();
    });
    assert!(saved(&rt).sync.is_none());
}

#[tokio::test]
async fn a_cursor_the_service_keeps_failing_on_gives_way_to_the_whole_list() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    let answer = |cursor: &str| match cursor {
        SAVED => ("504 Gateway Timeout", String::new()),
        _ => ("200 OK", json!({"chats": [chat("All of it")], "metadata": {"syncToken": "fx-cold"}}).to_string()),
    };
    assert_eq!(start(&service, &mut rt, answer).await, [SAVED; 3]);
    // Not at once: an outage is short, mostly.
    assert!(!rt.state.m.read().sync.updates.next_is_cold());
    assert!(rt.state.m.read().sync.updates.cold_due.is_some(), "but soon");
    rt.update(|s, _| s.m.write().sync.updates.cold_due = Some(std::time::Instant::now()));
    assert_eq!(start(&service, &mut rt, answer).await, [cold_cursor()]);
}

#[tokio::test]
async fn a_running_cursor_the_service_refuses_gets_the_whole_list_next() {
    let (service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    let answer = |cursor: &str| match cursor {
        "fx-now" => ("400 Bad Request", r#"{"message":"sync token expired"}"#.to_owned()),
        SAVED => ("200 OK", json!({"chats": [chat("One")], "metadata": {"syncToken": "fx-now"}}).to_string()),
        _ => ("200 OK", json!({"chats": [chat("All of it")], "metadata": {"syncToken": "fx-cold"}}).to_string()),
    };
    assert_eq!(start(&service, &mut rt, answer).await, [SAVED]);
    // Asked too often, which says nothing of the cursor.
    assert_eq!(start(&service, &mut rt, |_| ("429 Too Many Requests", String::new())).await, ["fx-now"]);
    assert_eq!(start(&service, &mut rt, answer).await, ["fx-now"]);
    assert_eq!(start(&service, &mut rt, answer).await, [cold_cursor()]);
}

#[tokio::test]
async fn a_quit_while_the_whole_list_is_on_its_way_still_owes_it() {
    let (_service, client) = Service::start(Mode::Observer).await;
    let mut rt = testing::online_runtime(last_run("fx-me"), client, Role::Live);
    rt.update(|s, _| {
        s.m.write().sync.updates.cold_wanted = true;
        s.load_updates(true);
        s.persist_sidebar();
    });
    assert!(saved(&rt).sync.is_none());
}
