//! The P1 parity gaps in the window's sync, over the synthetic fixtures:
//! the top bar's spinner while a chat loads, a failed load said in the
//! notice, empty previews backfilled from history, the live copy's
//! caches (and none from an observer), its prefetch of stale chats, the
//! sidebar's profiles and presence, and the faces the palette and the
//! members menu draw. Nothing reaches the network: an online window here
//! is given a runtime that is never driven, so what it asks for is only
//! queued, and the answers are fed in by hand.

use std::collections::HashMap;
use rune::Runtime;
use serde_json::json;
use teams_core::api::Mode;
use teams_core::api::models::{Message, MessagesPage, PostsResponse, Profile};
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENTS, element, fixture_me, fixtures, settle};
use teams_rune::{Cache, Pane, Role, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const TOMAS: &str = "19:fx-me_fx-tomas@unq.gbl.spaces";
/// Newer than every fixture message.
const NEW_ID: i64 = 1_793_300_000_000;

/// `state` online as `role`, with a runtime nothing drives.
fn online(state: Teams, role: Role) -> (Teams, tokio::runtime::Runtime) {
    testing::online_as(state, role)
}

/// The fixtures signed in with `id` open.
fn open(id: &str) -> Teams {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, id, None);
    s
}

fn message_json(id: i64, who: &str, text: &str) -> serde_json::Value {
    json!({
        "id": id.to_string(), "type": "Message", "messagetype": "RichText/Html",
        "from": format!("https://x/v1/users/ME/contacts/8:orgid:{who}"), "imdisplayname": "Sloane Avery",
        "content": format!("<p>{text}</p>"), "composetime": "2026-10-29T10:00:00.000Z"
    })
}

fn messages(values: Vec<serde_json::Value>) -> Vec<Message> {
    serde_json::from_value(json!(values)).unwrap_or_else(|e| panic!("messages: {e}"))
}

fn page(values: Vec<serde_json::Value>) -> MessagesPage {
    MessagesPage { messages: messages(values), sync_state: Some("https://x/sync".to_owned()), backward_link: None }
}

fn notice(rt: &Runtime<Teams>) -> Option<String> {
    rt.state.notice_text().map(str::to_owned)
}

#[test]
fn a_chat_load_the_reader_waits_on_shows_the_top_bars_spinner_past_the_delay() {
    let (s, _net) = online(open(MIRA), Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.load_messages(Pane::Main, false));
    rt.frame(0.1);
    assert!(rt.find("header-loading").is_none(), "a quick load shows nothing");
    rt.frame(0.2);
    rt.frame(1.0 / 60.0);
    let spinner = element(&rt, "header-loading");
    assert_eq!([spinner.rect[2], spinner.rect[3]], [14.0, 14.0], "the GPUI app's 14 pt glyph");
    let title = element(&rt, "chat-title").rect;
    assert!(spinner.rect[0] >= title[0] + title[2] + 9.5, "after the title: {:?} {title:?}", spinner.rect);
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Ok(page(vec![message_json(NEW_ID, "fx-mira", "Here it is")]))));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("header-loading").is_none(), "gone once the page lands");

    // A silent refresh shows none.
    rt.update(|s, _| s.load_messages(Pane::Main, true));
    rt.frame(0.4);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("header-loading").is_none());
    // Nor does an offline window, which asks for nothing.
    let mut rt = testing::runtime(open(MIRA));
    rt.update(|s, _| s.load_messages(Pane::Main, false));
    rt.frame(0.4);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("header-loading").is_none());
}

#[test]
fn a_chat_opened_in_a_window_at_rest_shows_its_spinner_when_slow() {
    // Nothing moves as the chat opens (its transcript lands at once), so
    // the window must wake for the spinner's delay.
    let (s, _net) = online(open(MIRA), Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    testing::tap(&mut rt, &format!("c-{TOMAS}"));
    testing::at_rest(&mut rt, 1.0);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(TOMAS));
    assert!(rt.find("header-loading").is_some(), "shown past the delay");
}

#[test]
fn a_failed_load_the_reader_waits_on_says_so_and_a_silent_one_doesnt() {
    let (s, _net) = online(open(MIRA), Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.load_messages(Pane::Main, false));
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Err(anyhow::anyhow!("the service answered 503"))));
    assert_eq!(notice(&rt).as_deref(), Some("Failed to load messages: the service answered 503"));
    assert!(rt.state.m.read().panes[0].conv.as_ref().is_some_and(|c| !c.messages().is_empty()), "the cache still shows");

    // A meeting of another organisation that has ended: the GPUI app's words.
    rt.update(|s, _| {
        s.ui.menus.notice = None;
        s.load_messages(Pane::Main, false);
    });
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Err(anyhow::anyhow!("403 Forbidden: {{\"subCode\":\"AclCheckFailed\"}}"))));
    assert_eq!(
        notice(&rt).as_deref(),
        Some("This chat is no longer available to you: the meeting was another organization's and has ended. Messages from while you were in it are shown.")
    );

    // The poll's silent refresh fails quietly.
    rt.update(|s, _| {
        s.ui.menus.notice = None;
        s.load_messages(Pane::Main, true);
    });
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Err(anyhow::anyhow!("timed out"))));
    assert_eq!(notice(&rt), None);

    // A channel's posts.
    let mut s = testing::channel();
    s.m.write().me = fixture_me();
    let (s, _net) = online(s, Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.load_messages(Pane::Main, false));
    rt.update_if(|s, _| s.on_channel_posts(Pane::Main, INCIDENTS, Err(anyhow::anyhow!("the service answered 500"))));
    assert_eq!(notice(&rt).as_deref(), Some("Couldn't load posts: the service answered 500"));
    // The posts' silent refresh says so too, as the GPUI app's does.
    rt.update(|s, _| {
        s.ui.menus.notice = None;
        s.load_messages(Pane::Main, true);
    });
    rt.update_if(|s, _| s.on_channel_posts(Pane::Main, INCIDENTS, Err(anyhow::anyhow!("timed out"))));
    assert_eq!(notice(&rt).as_deref(), Some("Couldn't load posts: timed out"));
}

#[test]
fn an_uncached_transcript_shows_the_whole_load_error_after_the_notice_closes() {
    for channel in [false, true] {
        let (mut s, id) = if channel { (testing::channel(), INCIDENTS) } else { (open(MIRA), MIRA) };
        s.m.write().conv_mut(Pane::Main).expect("open conversation").history = teams_rune::History::NotCached;
        let mut rt = testing::runtime_sized(s, (640.0, 550.0));
        let why = "The service couldn't read this conversation after waiting for the next page";
        let error = anyhow::anyhow!("request timed out").context(why);
        rt.update(|s, _| {
            if channel {
                s.on_channel_posts(Pane::Main, id, Err(error));
            } else {
                s.on_page(Pane::Main, id, false, Err(error));
            }
            s.ui.menus.notice = None;
        });
        settle(&mut rt);
        let note = element(&rt, "transcript-note");
        let words = rt.elements().into_iter().find(|e| e.path.starts_with(&note.path) && e.text.is_some()).expect("error text");
        assert_eq!(words.text, Some(format!("This chat's messages didn't load: {why}: request timed out")));
        assert!(words.rect[0] >= note.rect[0] && words.rect[0] + words.rect[2] <= note.rect[0] + note.rect[2] + 1.0);
        assert_eq!(element(&rt, "messages-copy-error").role, "button");
        rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
        settle(&mut rt);
        assert!(element(&rt, "messages-error").text.is_some_and(|s| s.contains("hidden in streamer mode") && !s.contains(why)));
    }
}

#[test]
fn an_empty_preview_is_backfilled_from_the_newest_message_still_there() {
    let mut s = open(DESIGN_REVIEW);
    for c in s.m.write().sidebar.rows_of_mut(TOMAS) {
        c.preview.clear();
    }
    let (s, _net) = online(s, Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    let last = rt.state.m.read().sidebar.find(TOMAS).and_then(|c| c.last_id.clone());
    rt.update(|s, _| s.backfill_previews());
    assert_eq!(rt.state.m.read().sync.backfilled.get(TOMAS), Some(&last), "asked for at its last message");
    assert_eq!(rt.state.m.read().sync.backfilled.len(), 1, "only the empty one");
    // The newest still there (the one the sidebar named was deleted).
    let history = messages(vec![message_json(NEW_ID - 60_000, "fx-tomas", "Older"), message_json(NEW_ID, "fx-tomas", "The newest left")]);
    rt.update_if(|s, _| s.on_backfill(TOMAS, Ok(history)));
    rt.frame(1.0 / 60.0);
    let row = rt.state.m.read().sidebar.find(TOMAS).cloned().unwrap_or_else(|| panic!("listed"));
    assert_eq!((row.preview.as_str(), row.last_time.as_deref()), ("The newest left", Some("2026-10-29T10:00:00.000Z")));
    // An observer keeps no copy of what it read.
    assert!(rt.state.svc.cache.load::<serde_json::Value>(&Cache::messages_file(TOMAS)).is_none());
    // Asked again with nothing new: nothing more goes.
    rt.update(|s, _| {
        for c in s.m.write().sidebar.rows_of_mut(TOMAS) {
            c.preview.clear();
        }
        s.m.write().sync.backfilled.remove("none");
        s.backfill_previews();
    });
    assert_eq!(rt.state.m.read().sync.backfilled.len(), 1);
}

/// The fixtures judged as the live copy, offline: what it writes lands in
/// the fixtures in memory.
fn live(id: &str) -> Teams {
    let mut s = open(id);
    s.svc.offline_mode = Mode::Live;
    s
}

fn snapshot(s: &Teams) -> teams_model::SidebarSnapshot {
    s.svc.cache.load("sidebar.json").unwrap_or_else(|| panic!("no sidebar.json"))
}

#[test]
fn the_live_copy_writes_the_sidebar_messages_and_read_horizons_and_an_observer_none() {
    let mut rt = testing::runtime(live(MIRA));
    let before: Option<serde_json::Value> = rt.state.svc.cache.load(&Cache::messages_file(MIRA));
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Ok(page(vec![message_json(NEW_ID, "fx-mira", "Fresh")]))));
    let cached: Vec<teams_model::MessageVm> = rt.state.svc.cache.load(&Cache::messages_file(MIRA)).unwrap_or_default();
    assert_ne!(Some(serde_json::to_value(&cached).unwrap_or_default()), before);
    assert_eq!(cached.last().map(|m| m.id.as_str()), Some(NEW_ID.to_string().as_str()), "the page's newest is cached");
    assert!(cached.iter().all(|m| !m.pending));
    // The row followed it, and the sidebar is saved with the chat open.
    let snap = snapshot(&rt.state);
    assert_eq!(snap.selected.as_deref(), Some(MIRA));
    assert!(snap.recent.iter().any(|c| c.id == MIRA && c.preview == "Fresh"), "{:?}", snap.recent.iter().find(|c| c.id == MIRA).map(|c| &c.preview));

    // Another chat opened, and a section folded: both kept.
    let mut tx_rt = rt;
    tx_rt.update(|s, tx| s.select(Pane::Main, DESIGN_REVIEW, tx));
    assert_eq!(snapshot(&tx_rt.state).selected.as_deref(), Some(DESIGN_REVIEW));
    tx_rt.update(|s, _| s.toggle("fx-pinned", true));
    assert_eq!(snapshot(&tx_rt.state).expanded.get("fx-pinned"), Some(&false), "folded sections remembered");

    // How far the others read.
    tx_rt.update_if(|s, _| s.on_receipts(Pane::Main, DESIGN_REVIEW, Ok(vec![("8:orgid:fx-lena".to_owned(), NEW_ID)])));
    let horizons: HashMap<String, i64> = tx_rt.state.svc.cache.load("read-horizons.json").unwrap_or_default();
    assert_eq!(horizons.get(DESIGN_REVIEW), Some(&NEW_ID));

    // A channel's posts keep its replies beside them.
    let mut s = testing::channel();
    s.svc.offline_mode = Mode::Live;
    let mut rt = testing::runtime(s);
    let posts: PostsResponse = serde_json::from_value(json!({"posts": [{"id": NEW_ID.to_string(), "message": message_json(NEW_ID, "fx-lena", "A post"), "replies": {"messages": []}}]}))
        .unwrap_or_else(|e| panic!("posts: {e}"));
    rt.update_if(|s, _| s.on_channel_posts(Pane::Main, INCIDENTS, Ok(posts)));
    assert!(rt.state.svc.cache.load::<serde_json::Value>(&Cache::threads_file(INCIDENTS)).is_some_and(|t| t.is_object()));

    // An observer (the default) writes none of it.
    let mut rt = testing::runtime(open(MIRA));
    let files = |s: &Teams| ["sidebar.json", "read-horizons.json"].map(|f| s.svc.cache.load::<serde_json::Value>(f));
    let (sidebar, horizons) = { let [a, b] = files(&rt.state); (a, b) };
    let mira = rt.state.svc.cache.load::<serde_json::Value>(&Cache::messages_file(MIRA));
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Ok(page(vec![message_json(NEW_ID, "fx-mira", "Fresh")]))));
    rt.update(|s, tx| s.select(Pane::Main, DESIGN_REVIEW, tx));
    rt.update(|s, _| s.toggle("fx-pinned", true));
    rt.update_if(|s, _| s.on_receipts(Pane::Main, DESIGN_REVIEW, Ok(vec![("8:orgid:fx-lena".to_owned(), NEW_ID)])));
    let [sidebar2, horizons2] = files(&rt.state);
    assert_eq!((sidebar2, horizons2), (sidebar, horizons), "nothing written");
    assert_eq!(rt.state.svc.cache.load::<serde_json::Value>(&Cache::messages_file(MIRA)), mira);
}

/// A directory of its own under the system's temporary one, removed
/// when dropped.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("teams-rune-p1-{}-{name}", std::process::id()));
        let _cleanup = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn on_disk_the_live_copys_caches_are_written_whole() {
    crate::isolated::storage_test(save_caches);
}

fn save_caches() {
    let dir = TempDir::new("caches");
    let mut s = Teams::from_cache(Cache::disk(dir.0.clone()), None);
    s.m.write().me = fixture_me();
    s.svc.offline_mode = Mode::Live;
    s.open(Pane::Main, MIRA, Some("Sloane".to_owned()));
    s.on_page(Pane::Main, MIRA, false, Ok(page(vec![message_json(NEW_ID, "fx-mira", "On disk")])));
    s.persist_sidebar();
    let mut names: Vec<String> = std::fs::read_dir(&dir.0).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, [Cache::messages_file(MIRA), "sidebar.json".to_owned()], "each whole, nothing left beside them");
    let cached: Vec<teams_model::MessageVm> = serde_json::from_slice(&std::fs::read(dir.0.join(Cache::messages_file(MIRA))).unwrap_or_default()).unwrap_or_default();
    assert_eq!(cached.len(), 1);
}

#[test]
fn only_the_live_copy_fetches_stale_chats_ahead_and_it_keeps_what_it_fetched() {
    // An observer: nothing chosen, nothing read.
    let (s, _net) = online(open(DESIGN_REVIEW), Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.prefetch_stale_chats());
    assert!(rt.state.m.read().sync.cache_checked.is_empty(), "an observer fetches nothing ahead");

    // The live copy: the folders' and Recent's chats but the open one have
    // their caches looked at, once a session.
    let (s, _net) = online(open(DESIGN_REVIEW), Role::Live);
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.prefetch_stale_chats());
    let checked = rt.state.m.read().sync.cache_checked.clone();
    assert!(!checked.contains(DESIGN_REVIEW), "the open chat keeps its own");
    assert!(checked.contains(MIRA), "Recent's first: {checked:?}");
    // Sloane's chat is cached already: what the cache holds is learned.
    assert!(rt.state.m.read().sync.cache_last.contains_key(MIRA));
    // A fetch landing is kept as the chat's cache, and the sidebar's time
    // is what it now covers.
    rt.update_if(|s, _| s.on_prefetched(TOMAS, "the sidebar's time".to_owned(), Ok(messages(vec![message_json(NEW_ID, "fx-tomas", "Ahead")]))));
    let cached: Vec<teams_model::MessageVm> = rt.state.svc.cache.load(&Cache::messages_file(TOMAS)).unwrap_or_default();
    assert_eq!(cached.len(), 1);
    assert_eq!(rt.state.m.read().sync.cache_last.get(TOMAS).map(String::as_str), Some(cached[0].time.as_str()));
    // A chat opened meanwhile isn't written over.
    rt.update(|s, _| s.open(Pane::Main, TOMAS, None));
    let before: Option<serde_json::Value> = rt.state.svc.cache.load(&Cache::messages_file(TOMAS));
    rt.update_if(|s, _| s.on_prefetched(TOMAS, "later".to_owned(), Ok(messages(vec![message_json(NEW_ID + 1, "fx-tomas", "Later")]))));
    assert_eq!(rt.state.svc.cache.load::<serde_json::Value>(&Cache::messages_file(TOMAS)), before);
}

fn profile(name: &str, title: &str, email: Option<&str>) -> Profile {
    Profile { name: name.into(), title: title.into(), department: "Fixture Department".into(), email: email.map(str::to_owned), organisation: email.map(|_| "Elsewhere Ltd".to_owned()), ..Default::default() }
}

#[test]
fn the_sidebars_people_are_resolved_once_and_their_directory_stands_in_on_their_card() {
    let mut s = open(DESIGN_REVIEW);
    s.m.write().sidebar.names.insert("fx-tomas".into(), "Oliver Sterling".into());
    let (s, _net) = online(s, Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.resolve_profiles());
    // Named already, but no directory profile: asked for too.
    assert!(rt.state.m.read().sync.names_asked.contains("fx-tomas"));
    assert!(rt.state.m.read().sync.names_asked.contains("fx-mira"));
    let answer: HashMap<String, Profile> =
        [("8:orgid:fx-tomas".to_owned(), profile("Oliver Sterling", "Site Reliability Lead", None)), ("8:orgid:fx-mira".to_owned(), profile("Sloane Avery", "", Some("mira@elsewhere.example")))].into();
    rt.update_if(|s, _| s.on_profiles(Ok(answer)));
    assert!(rt.state.m.read().cards.directory.contains_key("fx-tomas"));
    assert!(rt.state.m.read().cards.externals.contains_key("fx-mira") && !rt.state.m.read().cards.externals.contains_key("fx-tomas"), "only the other organisation's");
    // Once a session.
    let asked = rt.state.m.read().sync.names_asked.len();
    rt.update(|s, _| s.resolve_profiles());
    assert_eq!(rt.state.m.read().sync.names_asked.len(), asked);
    // Oliver's card before its answer: the directory's title.
    rt.update(|s, _| s.open_profile("fx-tomas", "Oliver Sterling", "chat-title"));
    settle(&mut rt);
    assert_eq!(element(&rt, "profile-title").text.as_deref(), Some("Site Reliability Lead"));
}

#[test]
fn presence_is_read_for_the_sidebars_people_not_just_the_rows_in_view() {
    let (s, _net) = online(open(DESIGN_REVIEW), Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt.update(|s, _| {
        s.m.write().people.fetch = teams_rune::Fetch::Idle;
        s.refresh_presence();
    });
    // Every 1:1 of Recent's first 80, whether its row is in view or not.
    let recent: Vec<String> = rt.state.m.read().sidebar.recent.iter().filter_map(|c| c.user_id.clone()).collect();
    assert!(recent.len() > 8);
    for id in &recent {
        assert!(rt.state.m.read().people.asked.contains(id), "{id} asked for");
    }
}

#[test]
fn the_sidebars_people_have_their_faces_asked_for_after_each_refresh() {
    let (s, _net) = online(open(DESIGN_REVIEW), Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    let payload: teams_core::api::models::UpdatesResponse =
        serde_json::from_value(json!({"chats": [], "teams": [], "metadata": {"syncToken": "t1"}})).unwrap_or_else(|e| panic!("{e}"));
    rt.update_if(|s, _| s.on_updates(false, Ok(payload)));
    // The last of Recent's people, far below the rows in view.
    let last = rt.state.m.read().sidebar.recent.iter().rev().find_map(|c| c.user_id.clone()).unwrap_or_default();
    assert!(rt.state.m.read().media.holds(&teams_rune::Pic::Avatar(last.clone())), "{last}'s face is on its way");
}

#[test]
fn an_empty_sidebar_says_why_only_offline() {
    let rt = testing::runtime(testing::no_cache());
    assert!(rt.find("sidebar-note").is_some(), "offline, with nothing cached");
    // Online, the list's place says the chats are on their way, from the
    // first frame; left empty it was a black column for as long as the
    // first list took (2026-12-09).
    let (s, _net) = online(testing::no_cache(), Role::Observer { live_refused: None });
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.load_updates(false));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("sidebar-note").is_none());
    assert_eq!(testing::element(&rt, "sidebar-first-load-note").text.as_deref(), Some("Loading your chats…"));
    assert!(rt.find("sidebar-first-loader").is_some());
    rt.frame(0.3);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("sidebar-loading").is_none(), "one loader, not the header's too");
    // It didn't come: said, and asked for again.
    rt.update_if(|s, _| s.on_updates(true, Err(anyhow::anyhow!("no network"))));
    rt.frame(1.0 / 60.0);
    assert_eq!(testing::element(&rt, "sidebar-first-load-note").text.as_deref(), Some("Your chats didn't load. Trying again shortly."));
    assert!(rt.find("sidebar-first-loader").is_none());
    // It came, with nobody in it: the list, and nothing said in its place.
    let empty: teams_core::api::models::UpdatesResponse =
        serde_json::from_value(json!({"chats": [], "teams": [], "metadata": {"syncToken": "t1", "isPartialData": false}})).unwrap_or_else(|e| panic!("{e}"));
    rt.update_if(|s, _| s.on_updates(true, Ok(empty)));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("sidebar-first-load").is_none(), "the note goes once a first list has landed");
}

#[test]
fn an_org_chart_asks_for_its_peoples_faces() {
    let mut rt = testing::runtime(open(DESIGN_REVIEW));
    let person = |id: &str| teams_core::api::OrgPerson { id: id.into(), name: id.into(), ..Default::default() };
    let org = teams_core::api::OrgChart { chain: vec![person("fx-boss")], directs: vec![person("fx-direct")], works_with: vec![person("fx-peer")], ..Default::default() };
    rt.update(|s, _| {
        s.m.write().cards.loading.insert("org:fx-lena".to_owned());
        s.on_org_chart("fx-lena", Ok(org));
    });
    for id in ["fx-boss", "fx-direct", "fx-peer"] {
        assert!(rt.state.m.read().media.holds(&teams_rune::Pic::Avatar(id.to_owned())), "{id}");
    }
}
