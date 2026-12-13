//! A hand on a gliding or coasting list wins, as the GPUI app's
//! `SmoothScroll` gives way to any move it didn't make (`scroll.rs`
//! `tick`): another chat opened mid-coast lands at its newest message and
//! stays there, jump to latest reaches the end, Page Down pages and stops
//! the glide, a jump to a message puts its row under the list's top, and
//! Alt+Down's row is revealed in a gliding sidebar.

use rune::{GesturePhase, Key, Mods, Runtime, WheelEvent};
use teams_rune::scrollbar::Surface;
use teams_rune::testing::{self, chat_id, element, settle, tap};
use teams_rune::{Cache, Pane, Teams};

const FRAME: f64 = 1.0 / 60.0;
const TRANSCRIPT: Surface = Surface::Transcript(Pane::Main);

fn frames(rt: &mut Runtime<Teams>, n: usize) {
    for _ in 0..n {
        rt.frame(FRAME);
    }
}

fn offset(rt: &Runtime<Teams>, surface: Surface) -> f32 {
    rt.state.scroll_pos(surface).map_or(-1.0, |p| p.offset[1])
}

fn max(rt: &Runtime<Teams>, surface: Surface) -> f32 {
    rt.state.scroll_pos(surface).map_or(-1.0, |p| p.max[1])
}

/// `n` messages of three lines each, as the cache keeps a chat's.
fn messages(n: usize) -> String {
    let all: Vec<serde_json::Value> = (0..n)
        .map(|i| {
            serde_json::json!({
                "id": format!("{}", 1_700_000_000_000u64 + i as u64), "sender": "Theo Hartley", "sender_id": "fx-me",
                "html": format!("<p>Message {i}</p><p>its second line</p><p>and its third</p>"),
                "time": "Oct 29, 9:20 AM", "iso": "2025-10-29T14:20:00.000Z", "from_me": true, "reactions": [], "images": [], "files": [],
            })
        })
        .collect();
    serde_json::Value::Array(all).to_string()
}

/// A sidebar of `n` chats, the first two cached: the first `first`
/// messages long, open, the second `second` long.
fn two_chats(n: usize, first: usize, second: usize) -> Runtime<Teams> {
    let mut s = testing::sidebar_of(n);
    if let Cache::Fixtures(files) = &mut s.svc.cache {
        files.insert(Cache::messages_file(&chat_id(0)), messages(first));
        files.insert(Cache::messages_file(&chat_id(1)), messages(second));
    }
    let mut rt = testing::runtime(s);
    rt.update(|s, tx| s.select(Pane::Main, &chat_id(0), tx));
    settle(&mut rt);
    rt
}

/// The middle of `key`'s element, the pointer there.
fn over(rt: &mut Runtime<Teams>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = element(rt, key).rect;
    let at = (x + w / 2.0 - 20.0, y + h / 2.0);
    rt.pointer_move(at.0, at.1);
    rt.frame(FRAME);
    at
}

/// A quick swipe at `at`, `dy` points a finger frame for four frames, the
/// fingers lifting after: the list coasts on.
fn flick(rt: &mut Runtime<Teams>, (x, y): (f32, f32), dy: f32) {
    // macOS supplies momentum itself. Use a wheel glide for the same
    // competing-motion test so frames continue after the input stops.
    if cfg!(target_os = "macos") {
        rt.wheel_event(WheelEvent::new(0.0, dy * 4.0).at(x, y));
        frames(rt, 5);
        return;
    }
    for i in 0..4 {
        let phase = if i == 0 { GesturePhase::Began } else { GesturePhase::Moved };
        rt.wheel_event(WheelEvent::new(0.0, dy).at(x, y).precise(true).phase(phase));
        rt.frame(FRAME);
    }
    rt.wheel_event(WheelEvent::new(0.0, 0.0).at(x, y).precise(true).phase(GesturePhase::Ended));
    frames(rt, 3);
}

/// Whether `surface`'s list is still moving on its own: two frames apart.
fn coasting(rt: &mut Runtime<Teams>, surface: Surface) -> bool {
    let before = offset(rt, surface);
    rt.frame(FRAME);
    offset(rt, surface) != before
}

#[test]
fn another_chat_opened_mid_coast_lands_at_its_newest_message_and_stays() {
    let mut rt = two_chats(3, 40, 160);
    let at = over(&mut rt, "transcript");
    let end = max(&rt, TRANSCRIPT);
    assert!(end > 1000.0 && (offset(&rt, TRANSCRIPT) - end).abs() < 0.5, "at the newest: {} of {end}", offset(&rt, TRANSCRIPT));
    // Up the chat, coasting on.
    flick(&mut rt, at, 30.0);
    assert!(coasting(&mut rt, TRANSCRIPT), "coasting");
    // The other chat, from the sidebar's keys, mid-coast.
    rt.update(|s, tx| s.select(Pane::Main, &chat_id(1), tx));
    for n in 0..60 {
        rt.frame(FRAME);
        let (y, end) = (offset(&rt, TRANSCRIPT), max(&rt, TRANSCRIPT));
        assert!(end > 4000.0, "the long chat: {end}");
        assert!((y - end).abs() < 0.5, "frame {n}: at its newest message, {y} of {end}");
    }
}

#[test]
fn jump_to_latest_during_a_fling_lands_at_the_end() {
    let mut rt = two_chats(3, 160, 40);
    let at = over(&mut rt, "transcript");
    flick(&mut rt, at, 30.0);
    assert!(coasting(&mut rt, TRANSCRIPT), "coasting");
    assert!(rt.find("jump-to-latest").is_some(), "off the newest, the button shows");
    tap(&mut rt, "jump-to-latest");
    frames(&mut rt, 90);
    let (y, end) = (offset(&rt, TRANSCRIPT), max(&rt, TRANSCRIPT));
    assert!((y - end).abs() < 0.5, "at the end: {y} of {end}");
    frames(&mut rt, 10);
    assert!((offset(&rt, TRANSCRIPT) - max(&rt, TRANSCRIPT)).abs() < 0.5, "and it stays there");
}

#[test]
fn page_down_mid_glide_pages_and_stops_the_glide() {
    let mut rt = testing::runtime(testing::sidebar_of(300));
    settle(&mut rt);
    let at = over(&mut rt, "sidebar");
    // Four notches down: a glide of 480 points.
    for _ in 0..4 {
        rt.wheel_event(WheelEvent::new(0.0, -40.0).at(at.0, at.1).precise(false));
    }
    frames(&mut rt, 4);
    let mid = offset(&rt, Surface::Sidebar);
    assert!(mid > 0.0 && mid < 400.0, "a glide under way: {mid}");
    let page = rt.state.scroll_pos(Surface::Sidebar).map_or(0.0, |p| p.viewport[1]) * 0.9;
    testing::press(&mut rt, Key::PageDown, Mods::default());
    let paged = offset(&rt, Surface::Sidebar);
    // A page on from where this frame's step of the glide put it (the
    // glide had at most 240 points to go).
    assert!(paged >= mid + page - 0.5 && paged <= mid + page + 240.0, "a page on from where it was: {mid} to {paged}, a page {page}");
    frames(&mut rt, 20);
    assert_eq!(offset(&rt, Surface::Sidebar), paged, "the glide stopped");
}

#[test]
fn a_jump_to_a_message_mid_glide_puts_its_row_under_the_top() {
    let mut rt = two_chats(3, 160, 40);
    let at = over(&mut rt, "transcript");
    // Up a few notches, gliding.
    for _ in 0..4 {
        rt.wheel_event(WheelEvent::new(0.0, 40.0).at(at.0, at.1).precise(false));
    }
    frames(&mut rt, 3);
    assert!(coasting(&mut rt, TRANSCRIPT), "gliding");
    let target = format!("{}", 1_700_000_000_000u64 + 60);
    rt.update(move |s, _| s.jump_to_message(Pane::Main, &target));
    frames(&mut rt, 30);
    let viewport = element(&rt, "transcript").rect;
    let row = element(&rt, &format!("m-{}", 1_700_000_000_000u64 + 60)).rect;
    assert!((row[1] - viewport[1] - teams_rune::JUMP_CONTEXT).abs() < 1.0, "48 pt under the top: {row:?} in {viewport:?}");
}

#[test]
fn alt_down_reveals_the_next_chat_in_a_gliding_sidebar() {
    let mut rt = testing::runtime(testing::sidebar_of(300));
    rt.update(|s, tx| s.select(Pane::Main, &chat_id(0), tx));
    settle(&mut rt);
    let at = over(&mut rt, "sidebar");
    // Far down the list, gliding.
    for _ in 0..8 {
        rt.wheel_event(WheelEvent::new(0.0, -40.0).at(at.0, at.1).precise(false));
    }
    frames(&mut rt, 3);
    assert!(coasting(&mut rt, Surface::Sidebar), "gliding");
    testing::press(&mut rt, Key::Down, Mods { alt: true, ..Mods::default() });
    frames(&mut rt, 30);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(chat_id(1).as_str()));
    let list = element(&rt, "sidebar").rect;
    let row = element(&rt, &format!("c-{}", chat_id(1))).rect;
    assert!(row[1] >= list[1] - 0.5 && row[1] + row[3] <= list[1] + list[3] + 0.5, "the row in view: {row:?} in {list:?}");
}

#[test]
fn a_jump_to_a_message_far_up_a_long_chat_lands_it() {
    // Its row isn't mounted (the list is virtual): it is revealed within
    // the pane first, then placed.
    let mut rt = two_chats(3, 160, 40);
    let target = format!("{}", 1_700_000_000_000u64 + 20);
    rt.update(move |s, _| s.jump_to_message(Pane::Main, &target));
    frames(&mut rt, 10);
    let viewport = element(&rt, "transcript").rect;
    let row = element(&rt, &format!("m-{}", 1_700_000_000_000u64 + 20)).rect;
    assert!((row[1] - viewport[1] - teams_rune::JUMP_CONTEXT).abs() < 1.0, "48 pt under the top: {row:?} in {viewport:?}");
}
