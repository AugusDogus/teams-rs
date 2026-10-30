//! The tracer bullet, offline: the cached sidebar on the first frame, a
//! chat opened by a tap with its cached messages, the transcript landing at
//! the newest message on every switch, a long sidebar building only the
//! rows in view, and a cache on disk read where it is and never created.
//! Everything comes from the synthetic fixtures.

use std::path::PathBuf;

use rune::{ElementInfo, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, fixtures, no_cache};
use teams_rune::{Cache, History, Pane, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const ENGINEERING: &str = "19:fx-eng-general@thread.tacv2";
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";

/// A click in the middle of the element keyed `key`, and the frame after it.
fn tap(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

/// Scroll the row keyed `key` into view (built or not), and let it land.
fn reveal(rt: &mut Runtime<Teams>, key: &str) {
    let key = key.to_owned();
    rt.update(move |_, tx| tx.scroll_into_view(key));
    settle(rt);
}

/// Frames until nothing moves.
fn settle(rt: &mut Runtime<Teams>) {
    for _ in 0..300 {
        if !rt.frame(1.0 / 60.0) {
            return;
        }
    }
    panic!("never settled");
}

fn element(rt: &Runtime<Teams>, key: &str) -> ElementInfo {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no element keyed {key}"))
}

/// The keys of the elements built whose keys start with `prefix`.
fn keys(rt: &Runtime<Teams>, prefix: &str) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.key.filter(|k| k.starts_with(prefix))).collect()
}

fn open_id(rt: &Runtime<Teams>) -> Option<String> {
    rt.state.open_id(Pane::Main)
}

/// The open chat's newest message's row key.
fn newest_key(rt: &Runtime<Teams>) -> String {
    match rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().map(|c| &c.history) {
        Some(History::Known(messages)) => format!("m-{}", messages.last().map(|m| m.id.as_str()).unwrap_or("none")),
        _ => panic!("the open chat has no cached messages"),
    }
}

/// How far the transcript's content ends below its viewport's bottom: 0 at
/// the bottom.
fn below_bottom(rt: &Runtime<Teams>) -> f32 {
    let viewport = element(rt, "transcript").rect;
    let content = element(rt, "messages").rect;
    (content[1] + content[3]) - (viewport[1] + viewport[3])
}

/// The newest message's row shows whole in the viewport.
fn newest_in_view(rt: &Runtime<Teams>) -> bool {
    let viewport = element(rt, "transcript").rect;
    let row = element(rt, &newest_key(rt)).rect;
    row[1] >= viewport[1] - 0.5 && row[1] + row[3] <= viewport[1] + viewport[3] + 0.5
}

#[test]
fn the_first_frame_lists_the_cached_sidebar_with_nothing_open() {
    let rt = testing::runtime(fixtures());
    for key in ["h-fx-pinned", &format!("c-{DESIGN_REVIEW}"), "h-__recent", &format!("c-{MIRA}")] {
        assert!(rt.find(key).is_some(), "{key} is listed");
    }
    assert_eq!(open_id(&rt), None);
    assert!(keys(&rt, "m-").is_empty(), "no transcript");
    assert!(rt.elements().into_iter().any(|e| e.text.as_deref() == Some("Pick a chat to read it")));
}

#[test]
fn tapping_a_row_opens_its_chat_with_its_messages() {
    let mut rt = testing::runtime(fixtures());
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    assert_eq!(open_id(&rt).as_deref(), Some(DESIGN_REVIEW));
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Design review"));
    let rows = keys(&rt, "m-");
    assert!(!rows.is_empty(), "message rows are built");
    assert!(rows.contains(&newest_key(&rt)), "the newest is among them: {rows:?}");
    let newest = element(&rt, &newest_key(&rt));
    let texts: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&newest.path)).filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "I'll update the spacing tokens tonight."), "its text, from the HTML: {texts:?}");
    assert!(texts.iter().any(|t| t == "Lena Hoffmann"), "its sender: {texts:?}");
    assert!(newest_in_view(&rt), "and it shows");
}

#[test]
fn switching_chats_lands_at_the_newest_message_at_once() {
    let mut rt = testing::runtime(fixtures());
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    assert!(below_bottom(&rt).abs() < 0.5, "opens at the bottom: {}", below_bottom(&rt));

    // Read back up the first chat, away from its end.
    let (x, y) = rt.find("transcript").unwrap_or_else(|| panic!("no transcript"));
    for _ in 0..30 {
        rt.wheel(x, y, 200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    assert!(below_bottom(&rt) > 100.0, "scrolled up: {}", below_bottom(&rt));

    for chat in [MIRA, DESIGN_REVIEW] {
        tap(&mut rt, &format!("c-{chat}"));
        assert_eq!(open_id(&rt).as_deref(), Some(chat));
        assert!(below_bottom(&rt).abs() < 0.5, "{chat}: at the bottom on the first frame: {}", below_bottom(&rt));
        assert!(newest_in_view(&rt), "{chat}: the newest message shows");
        let moving: Vec<String> = rt
            .elements()
            .into_iter()
            .filter(|e| e.path.contains("/transcript") && (e.moving || e.in_growing_row))
            .map(|e| e.path)
            .collect();
        assert!(moving.is_empty(), "{chat}: nothing grows or moves in: {moving:?}");
        rt.frame(1.0 / 60.0);
        assert!(below_bottom(&rt).abs() < 0.5, "{chat}: and stays there: {}", below_bottom(&rt));
    }
}

#[test]
fn an_800_chat_sidebar_builds_only_the_rows_in_view() {
    let rt = testing::runtime(testing::sidebar_of(800));
    assert_eq!(rt.state.m.read().sidebar.rows.len(), 802, "a section, 800 chats, Recent");
    let built = keys(&rt, "c-");
    assert!(built.len() > 5 && built.len() < 80, "{} rows built", built.len());
    assert!(rt.find(&format!("c-{}", testing::chat_id(0))).is_some());
    assert!(rt.find(&format!("c-{}", testing::chat_id(799))).is_none(), "the last isn't built");
}

#[test]
fn a_team_opens_to_its_channels_and_a_channel_with_nothing_cached_says_so() {
    let mut rt = testing::runtime(fixtures());
    assert!(rt.find(&format!("ch-{BUILDS}")).is_none(), "teams start closed");
    reveal(&mut rt, &format!("t-{ENGINEERING}"));
    tap(&mut rt, &format!("t-{ENGINEERING}"));
    settle(&mut rt);
    reveal(&mut rt, &format!("ch-{BUILDS}"));
    tap(&mut rt, &format!("ch-{BUILDS}"));
    assert_eq!(open_id(&rt).as_deref(), Some(BUILDS));
    assert!(rt.find("transcript-note").is_some(), "nothing cached for it");
}

#[test]
fn show_more_lists_the_next_page_of_recent() {
    let mut rt = testing::runtime(fixtures());
    let before = rt.state.m.read().sidebar.rows.len();
    // 24 recent chats: 20 shown, then "Show 4 more".
    reveal(&mut rt, "more");
    tap(&mut rt, "more");
    assert_eq!(rt.state.m.read().sidebar.rows.len(), before + 3, "four more chats in place of the button");
    assert!(rt.find("more").is_none());
}

#[test]
fn with_no_cache_the_sidebar_says_what_is_missing() {
    let rt = testing::runtime(no_cache());
    let note = rt.elements().into_iter().filter_map(|e| e.text).find(|t| t.contains("sidebar.json"));
    assert!(note.is_some(), "the sidebar names what it couldn't read");
    assert!(keys(&rt, "c-").is_empty());
}

#[test]
fn a_cache_on_disk_is_read_where_it_is_and_a_missing_one_is_not_created() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let rt = testing::runtime(Teams::from_cache(Cache::Disk(fixtures), Some(DESIGN_REVIEW.to_owned())));
    assert!(rt.find(&format!("c-{MIRA}")).is_some(), "the sidebar is read from the directory");
    assert!(rt.find(&newest_key(&rt)).is_some(), "and the open chat's messages");

    let home = std::env::temp_dir().join(format!("teams-rune-no-cache-{}", std::process::id()));
    let rt = testing::runtime(Teams::from_cache(Cache::Disk(home.join(".cache/teams-client")), Some(MIRA.to_owned())));
    assert!(rt.find("transcript-note").is_some(), "nothing cached for the chat");
    assert!(!home.exists(), "{} was created", home.display());
}
