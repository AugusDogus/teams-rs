//! P1's motion over P2's hover lists, as the GPUI app has them: the
//! "Seen by" list and the list of who reacted pop in from their anchors,
//! and for a moment after one closes the next opens at once and without
//! its entrance (the hover intents' instant window); the composer's toast
//! rises in from below. All offline.

use std::path::PathBuf;

use rune::Runtime;
use teams_rune::testing::{self, DESIGN_REVIEW, element, fixture_me, fixtures, reacted, settle};
use teams_rune::{Pane, Teams};

/// Our newest message in the design review.
const MINE_IN_REVIEW: &str = "1793184720027";
/// The reacted fixture's first message.
const FIRST: &str = "1761577200000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn wait(rt: &mut Runtime<Teams>, seconds: f64) {
    for _ in 0..(seconds * 60.0).round() as usize {
        rt.frame(1.0 / 60.0);
    }
}

/// Frames until the element keyed `key` is there (at most `seconds`):
/// how long that took.
fn until_shown(rt: &mut Runtime<Teams>, key: &str, seconds: f64) -> Option<f64> {
    let frames = (seconds * 60.0).round() as usize;
    for n in 0..frames {
        if rt.find(key).is_some() {
            return Some(n as f64 / 60.0);
        }
        rt.frame(1.0 / 60.0);
    }
    None
}

/// The design review with our newest message Seen by two.
fn seen() -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    for (who, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder")] {
        s.m.write().sidebar.names.insert(who.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    let mut rt = shown(s);
    let at: i64 = MINE_IN_REVIEW.parse().unwrap_or_default();
    rt.update_if(move |s, _| s.on_receipts(Pane::Main, DESIGN_REVIEW, Ok(vec![("8:orgid:fx-sam".to_owned(), at), ("8:orgid:fx-lena".to_owned(), at)])));
    settle(&mut rt);
    rt
}

#[test]
fn seen_by_pops_in_and_opens_at_once_just_after_one_closed() {
    let mut rt = seen();
    let (x, y) = rt.find("receipt").unwrap_or_else(|| panic!("no Seen label"));
    rt.pointer_move(x, y);
    let first = until_shown(&mut rt, "seen-by", 1.0).unwrap_or_else(|| panic!("never opened"));
    assert!(first >= 0.3, "after the rest: {first}");
    rt.frame(1.0 / 60.0);
    let list = element(&rt, "seen-by");
    assert!(list.moving && list.opacity < 1.0, "it pops in: moving {} opacity {}", list.moving, list.opacity);
    // Off it: it closes after the grace, and the next opens at once.
    rt.pointer_move(5.0, 5.0);
    wait(&mut rt, 0.15);
    assert!(rt.find("seen-by").is_none(), "closed");
    rt.pointer_move(x, y);
    let again = until_shown(&mut rt, "seen-by", 1.0).unwrap_or_else(|| panic!("never opened again"));
    assert!(again < 0.1, "at once in the instant window: {again}");
    rt.frame(1.0 / 60.0);
    let list = element(&rt, "seen-by");
    assert!(!list.moving && (list.opacity - 1.0).abs() < 0.01, "without its entrance: moving {} opacity {}", list.moving, list.opacity);
    // Past the window the rest is back.
    rt.pointer_move(5.0, 5.0);
    wait(&mut rt, 0.7);
    assert!(rt.find("seen-by").is_none());
    rt.pointer_move(x, y);
    let later = until_shown(&mut rt, "seen-by", 1.0).unwrap_or_else(|| panic!("never opened later"));
    assert!(later >= 0.3, "after the rest again: {later}");
}

#[test]
fn who_reacted_pops_in_and_opens_at_once_just_after_one_closed() {
    let mut rt = shown(reacted());
    rt.update(|s, _| s.ui.reacts.people = Default::default());
    settle(&mut rt);
    let chip = element(&rt, &format!("rx-{FIRST}-like")).rect;
    let (x, y) = (chip[0] + chip[2] / 2.0, chip[1] + chip[3] / 2.0);
    rt.pointer_move(x, y);
    let first = until_shown(&mut rt, "reaction-people", 1.0).unwrap_or_else(|| panic!("never opened"));
    assert!(first >= 0.3, "after the rest: {first}");
    rt.frame(1.0 / 60.0);
    let list = element(&rt, "reaction-people");
    assert!(list.rect[1] > list.target[1] + 0.1 && list.opacity < 1.0, "it pops in from below: {:?} {:?} opacity {}", list.rect, list.target, list.opacity);
    rt.pointer_move(5.0, 5.0);
    wait(&mut rt, 0.15);
    assert!(rt.find("reaction-people").is_none(), "closed");
    rt.pointer_move(x, y);
    let again = until_shown(&mut rt, "reaction-people", 1.0).unwrap_or_else(|| panic!("never opened again"));
    assert!(again < 0.1, "at once in the instant window: {again}");
    // In place and whole from the start (rune keeps an anchored float
    // marked moving as it follows its anchor, so where it is drawn says it).
    rt.frame(1.0 / 60.0);
    let list = element(&rt, "reaction-people");
    assert!(list.rect == list.target && (list.opacity - 1.0).abs() < 0.01, "without its entrance: {:?} {:?} opacity {}", list.rect, list.target, list.opacity);
}

#[test]
fn the_composers_toast_rises_into_place() {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    let mut rt = shown(s);
    rt.drop_files(vec![PathBuf::from("/nonexistent/teams-rune-int/minutes.txt")], rt.find("composer-input"));
    rt.frame(1.0 / 60.0);
    // On the notice's pill (`chrome::notice_pill`), rising 12 pt with a
    // fade, as deadbolt's status pill.
    let toast = element(&rt, "toast");
    assert!(toast.moving && toast.opacity < 1.0, "it rises in: moving {} opacity {}", toast.moving, toast.opacity);
    assert!(toast.rect[1] > toast.target[1] + 0.1, "from below: {:?} {:?}", toast.rect, toast.target);
}

#[test]
fn the_pickers_arrive_as_the_kits_popovers_fading_and_scaling_from_their_button() {
    for (button, panel) in [("composer-emoji", "reaction-picker"), ("composer-gif", "gif-picker")] {
        let mut s = fixtures();
        s.m.write().me = fixture_me();
        s.open(Pane::Main, DESIGN_REVIEW, None);
        let mut rt = shown(s);
        testing::tap(&mut rt, button);
        let p = element(&rt, panel);
        assert!(p.moving && p.opacity < 1.0, "{panel}: it arrives: moving {} opacity {}", p.moving, p.opacity);
        settle(&mut rt);
        let p = element(&rt, panel);
        assert!((p.opacity - 1.0).abs() < 0.01 && p.rect == p.target, "{panel}: then in place, whole");
    }
}
