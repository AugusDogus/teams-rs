//! The tracer bullet, offline: the cached sidebar on the first frame, and
//! a long sidebar building only the rows in view. Everything comes from the
//! synthetic fixtures.

use rune::Runtime;
use teams_rune::Teams;
use teams_rune::testing::{self, fixtures, no_cache};

const DESIGN_REVIEW: &str = "19:fx-design-review@thread.v2";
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

/// The keys of the elements built whose keys start with `prefix`.
fn keys(rt: &Runtime<Teams>, prefix: &str) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.key.filter(|k| k.starts_with(prefix))).collect()
}

#[test]
fn the_first_frame_lists_the_cached_sidebar() {
    let rt = testing::runtime(fixtures());
    for key in ["h-fx-pinned", &format!("c-{DESIGN_REVIEW}"), "h-__recent", &format!("c-{MIRA}")] {
        assert!(rt.find(key).is_some(), "{key} is listed");
    }
}

#[test]
fn an_800_chat_sidebar_builds_only_the_rows_in_view() {
    let rt = testing::runtime(testing::sidebar_of(800));
    assert_eq!(rt.state.m.sidebar.rows.len(), 802, "a section, 800 chats, Recent");
    let built = keys(&rt, "c-");
    assert!(built.len() > 5 && built.len() < 80, "{} rows built", built.len());
    assert!(rt.find(&format!("c-{}", testing::chat_id(0))).is_some());
    assert!(rt.find(&format!("c-{}", testing::chat_id(799))).is_none(), "the last isn't built");
}

#[test]
fn a_team_opens_to_its_channels() {
    let mut rt = testing::runtime(fixtures());
    assert!(rt.find(&format!("ch-{BUILDS}")).is_none(), "teams start closed");
    reveal(&mut rt, &format!("t-{ENGINEERING}"));
    tap(&mut rt, &format!("t-{ENGINEERING}"));
    settle(&mut rt);
    assert!(rt.find(&format!("ch-{BUILDS}")).is_some(), "its channels are listed");
}

#[test]
fn show_more_lists_the_next_page_of_recent() {
    let mut rt = testing::runtime(fixtures());
    let before = rt.state.m.sidebar.rows.len();
    // 24 recent chats: 20 shown, then "Show 4 more".
    reveal(&mut rt, "more");
    tap(&mut rt, "more");
    assert_eq!(rt.state.m.sidebar.rows.len(), before + 3, "four more chats in place of the button");
    assert!(rt.find("more").is_none());
}

#[test]
fn with_no_cache_the_sidebar_says_what_is_missing() {
    let rt = testing::runtime(no_cache());
    let note = rt.elements().into_iter().filter_map(|e| e.text).find(|t| t.contains("sidebar.json"));
    assert!(note.is_some(), "the sidebar names what it couldn't read");
    assert!(keys(&rt, "c-").is_empty());
}
