//! The long lists' overlay scrollbars and middle-click autoscroll, over a
//! sidebar of invented chats: the thumb rests hidden, shows while the
//! list is scrolled, is held 900 ms and fades over 350; under the pointer
//! it widens and stays; dragged it scrolls the list, and a press on the
//! bare track centres it there; content growing under a still list
//! doesn't show it. A middle drag scrolls at Chromium's speed and ends on
//! release; a middle click stays on until the next press, which it takes;
//! the panning cursors show meanwhile.

use rune::{Cursor, PointerButton, Runtime};
use teams_rune::scrollbar::{FADE, HOLD, Surface};
use teams_rune::testing::{self, element, settle};
use teams_rune::{Pane, Teams};

fn sidebar(n: usize) -> Runtime<Teams> {
    let mut rt = testing::runtime(testing::sidebar_of(n));
    settle(&mut rt);
    frames(&mut rt, 0.1);
    rt
}

/// `secs` of frames, sixty a second.
fn frames(rt: &mut Runtime<Teams>, secs: f64) {
    for _ in 0..(secs * 60.0).round() as usize {
        rt.frame(1.0 / 60.0);
    }
}

fn opacity(rt: &Runtime<Teams>) -> f32 {
    rt.state.ui.scrollbars.get(Surface::Sidebar).map_or(-1.0, |b| b.opacity.get())
}

/// The thumb's rect in the window.
fn thumb(rt: &Runtime<Teams>) -> [f32; 4] {
    let track = element(rt, "sidebar-bar").rect;
    let r = rt.state.ui.scrollbars.get(Surface::Sidebar).map(|b| b.thumb.get()).unwrap_or_default();
    [track[0] + r[0], track[1] + r[1], r[2], r[3]]
}

fn offset(rt: &Runtime<Teams>) -> f32 {
    rt.state.scroll_pos(Surface::Sidebar).map_or(-1.0, |p| p.offset[1])
}

fn max(rt: &Runtime<Teams>) -> f32 {
    rt.state.scroll_pos(Surface::Sidebar).map_or(-1.0, |p| p.max[1])
}

#[test]
fn the_thumb_rests_hidden_shows_while_the_list_scrolls_then_is_held_and_fades() {
    let mut rt = sidebar(300);
    assert!(rt.find("sidebar-bar").is_some(), "the list scrolls: its track is there");
    let (list, track) = (element(&rt, "sidebar").rect, element(&rt, "sidebar-bar").rect);
    assert!((track[0] + track[2] - (list[0] + list[2])).abs() < 1.0 && (track[1] - list[1]).abs() < 1.0 && (track[3] - list[3]).abs() < 1.0, "over the list's right edge, its height: {track:?} on {list:?}");
    assert_eq!(track[2], 11.0);
    assert_eq!(opacity(&rt), 0.0, "hidden at rest");
    let (x, y) = rt.find("sidebar").unwrap_or_default();
    rt.pointer_move(x - 40.0, y);
    rt.wheel(x - 40.0, y, -400.0);
    frames(&mut rt, 2.0 / 60.0);
    assert!(offset(&rt) > 300.0, "scrolled: {}", offset(&rt));
    assert_eq!(opacity(&rt), 1.0, "shown while scrolled");
    let [_, top, _, h] = thumb(&rt);
    let track = element(&rt, "sidebar-bar").rect;
    assert!(top > track[1] && h >= 28.0, "moved down its track: {top} in {track:?}");
    frames(&mut rt, HOLD - 0.15);
    assert_eq!(opacity(&rt), 1.0, "held");
    frames(&mut rt, 0.15 + FADE / 2.0);
    let midway = opacity(&rt);
    assert!(midway > 0.0 && midway < 1.0, "fading: {midway}");
    frames(&mut rt, FADE);
    assert_eq!(opacity(&rt), 0.0, "gone");
}

#[test]
fn under_the_pointer_the_thumb_widens_and_stays_and_a_short_list_has_no_track() {
    let mut rt = sidebar(300);
    let track = element(&rt, "sidebar-bar").rect;
    rt.pointer_move(track[0] + 5.0, track[1] + 200.0);
    frames(&mut rt, 0.1);
    assert_eq!(thumb(&rt)[2], 8.0, "wider under the pointer");
    frames(&mut rt, HOLD + FADE + 0.5);
    assert_eq!(opacity(&rt), 1.0, "it stays while the pointer is on it");
    rt.pointer_move(track[0] - 100.0, track[1] + 200.0);
    frames(&mut rt, 0.1);
    assert_eq!(thumb(&rt)[2], 5.0);
    // A list that fits has nothing to drag: no track takes the presses.
    let rt = sidebar(3);
    assert!(rt.find("sidebar-bar").is_none());
}

#[test]
fn the_thumb_drags_the_list_and_a_press_on_the_bare_track_centres_it_there() {
    let mut rt = sidebar(300);
    let [x, top, w, h] = thumb(&rt);
    let track = element(&rt, "sidebar-bar").rect;
    let travel = track[3] - h;
    let (px, py) = (x + w / 2.0, top + h / 2.0);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    for step in 1..=10 {
        rt.pointer_move(px, py + 10.0 * step as f32);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(px, py + 100.0);
    frames(&mut rt, 0.1);
    let want = max(&rt) * 100.0 / travel;
    assert!((offset(&rt) - want).abs() < 2.0, "dragged a hundred points: {} for {want}", offset(&rt));
    assert!(rt.state.open_id(Pane::Main).is_none(), "the press was the bar's, no chat opened");
    // Near the track's foot: the thumb's middle there.
    let at = track[1] + track[3] - 40.0;
    rt.pointer_move(px, at);
    rt.pointer_down(px, at);
    rt.pointer_up(px, at);
    frames(&mut rt, 0.1);
    // (The rows measured on the way down move the end a little.)
    let want = (max(&rt) * (at - track[1] - h / 2.0) / travel).min(max(&rt));
    assert!((offset(&rt) - want).abs() < max(&rt) * 0.005, "centred at the press: {} for {want}", offset(&rt));
    let [_, top, _, h] = thumb(&rt);
    assert!((top + h / 2.0 - at).abs() < 2.0, "its middle under the pointer");
}

#[test]
fn content_growing_under_a_still_list_doesnt_show_the_thumb() {
    let mut rt = sidebar(300);
    let before = max(&rt);
    rt.update(|s, _| {
        let mut more = testing::sidebar_of(600);
        std::mem::swap(&mut s.m.write().sidebar, &mut more.m.write().sidebar);
    });
    frames(&mut rt, 0.2);
    assert!(max(&rt) > before, "the list grew");
    assert_eq!(opacity(&rt), 0.0, "not shown");
}

#[test]
fn a_middle_drag_scrolls_at_chromiums_speed_and_ends_on_release() {
    let mut rt = sidebar(300);
    let (x, y) = rt.find("sidebar").unwrap_or_default();
    let (x, y) = (x - 40.0, y - 100.0);
    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.autoscrolling().is_some(), "anchored at the press");
    assert!(matches!(rt.cursor(), Cursor::Image(_)), "the all-scroll cursor");
    for step in 1..=10 {
        rt.pointer_move(x, y + 10.0 * step as f32);
        rt.frame(1.0 / 60.0);
    }
    let start = offset(&rt);
    frames(&mut rt, 0.5);
    let moved = offset(&rt) - start;
    // 100 points out: about 1005 points a second.
    assert!((430.0..560.0).contains(&moved), "half a second at 100 points out: {moved}");
    assert!(matches!(rt.cursor(), Cursor::Image(_)), "the s-resize cursor");
    rt.button_up(x, y + 100.0, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.autoscrolling().is_none(), "a drag: over on release");
    let stopped = offset(&rt);
    frames(&mut rt, 0.3);
    assert_eq!(offset(&rt), stopped, "it stopped");
}

#[test]
fn a_middle_click_stays_on_until_the_next_press_which_it_takes() {
    let mut rt = sidebar(300);
    let (x, y) = rt.find("sidebar").unwrap_or_default();
    let (x, y) = (x - 40.0, y - 100.0);
    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    rt.button_up(x, y, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.autoscrolling().is_some_and(|a| !a.held()), "sticky");
    assert!(matches!(rt.cursor(), Cursor::Image(_)), "its cursor over the window");
    rt.pointer_move(x, y + 60.0);
    frames(&mut rt, 0.5);
    assert!(offset(&rt) > 50.0, "it scrolls with the button up: {}", offset(&rt));
    // The next press ends it and opens nothing.
    rt.pointer_down(x, y + 60.0);
    rt.pointer_up(x, y + 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.autoscrolling().is_none());
    assert!(rt.state.open_id(Pane::Main).is_none(), "the press was the session's");
    let stopped = offset(&rt);
    frames(&mut rt, 0.3);
    assert_eq!(offset(&rt), stopped);
}

#[test]
fn a_primary_press_on_the_sidebar_still_opens_a_chat() {
    let mut rt = sidebar(300);
    testing::tap(&mut rt, &format!("c-{}", testing::chat_id(1)));
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).as_deref(), Some(testing::chat_id(1).as_str()));
}

#[test]
fn a_middle_drag_scrolls_the_calendars_grid_and_presses_nothing_on_it() {
    use teams_model::calendar::CalView;
    let mut rt = testing::runtime(testing::calendar::shown(CalView::WorkWeek));
    settle(&mut rt);
    frames(&mut rt, 0.1);
    let at = |rt: &Runtime<Teams>| rt.state.scroll_pos(Surface::CalendarGrid).map_or(-1.0, |p| p.offset[1]);
    let before = at(&rt);
    assert!(before >= 0.0, "its offset is watched");
    let [x, y, w, h] = element(&rt, "cal-body").rect;
    let (x, y) = (x + w / 2.0, y + h / 3.0);
    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    for step in 1..=6 {
        rt.pointer_move(x, y + 10.0 * step as f32);
        rt.frame(1.0 / 60.0);
    }
    frames(&mut rt, 0.2);
    rt.button_up(x, y + 60.0, PointerButton::Middle);
    frames(&mut rt, 0.1);
    assert!(at(&rt) > before + 40.0, "scrolled down: {} from {before}", at(&rt));
    assert!(rt.state.autoscrolling().is_none());
    assert!(rt.state.new_event_draft().is_none(), "no event made by the press");
    assert_eq!(rt.state.ui.layers.top(), None, "nothing opened");
}

#[test]
fn a_middle_drag_scrolls_the_settings_page() {
    let mut rt = testing::runtime_sized(testing::sidebar_of(3), (1100.0, 500.0));
    rt.update(|s, _| s.open_settings_at(teams_rune::SettingsPage::General));
    settle(&mut rt);
    frames(&mut rt, 0.1);
    let at = |rt: &Runtime<Teams>| rt.state.scroll_pos(Surface::Settings).map_or(-1.0, |p| p.offset[1]);
    assert_eq!(at(&rt), 0.0);
    let [x, y, w, h] = element(&rt, "settings-scroll").rect;
    let (x, y) = (x + w / 2.0, y + h / 3.0);
    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    for step in 1..=6 {
        rt.pointer_move(x, y + 10.0 * step as f32);
        rt.frame(1.0 / 60.0);
    }
    frames(&mut rt, 0.2);
    rt.button_up(x, y + 60.0, PointerButton::Middle);
    frames(&mut rt, 0.1);
    assert!(at(&rt) > 40.0, "scrolled down: {}", at(&rt));
}
