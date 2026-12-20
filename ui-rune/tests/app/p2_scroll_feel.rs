//! The wheel and the trackpad on the lists, as the GPUI app's
//! (`src/ui/scroll.rs`, `src/ui/fling.rs`, after Chromium's): a wheel notch
//! glides 120 points on the ease-in-out curve over 200 ms (a queued
//! notch starts at arrival), notches during a glide retarget it
//! without a reversal, a swipe moves with the fingers and coasts on after
//! they lift, a hand on the scrollbar takes the list from a glide, the
//! wheel over a code block's sideways scroll glides its transcript, and
//! every list glides alike.

use rune::{GesturePhase, Runtime, WheelEvent};
use teams_rune::scrollbar::Surface;
use teams_rune::testing::{self, element, settle, tap};
use teams_rune::{Pane, Teams};

const FRAME: f64 = 1.0 / 60.0;
/// Points per line for synthetic wheel events without tick counts.
const LINE: f32 = 40.0;

fn frames(rt: &mut Runtime<Teams>, n: usize) {
    for _ in 0..n {
        rt.frame(FRAME);
    }
}

fn offset(rt: &Runtime<Teams>, surface: Surface) -> f32 {
    rt.state.scroll_pos(surface).map_or(-1.0, |p| p.offset[1])
}

fn sidebar() -> Runtime<Teams> {
    let mut rt = testing::runtime(testing::sidebar_of(300));
    settle(&mut rt);
    frames(&mut rt, 6);
    rt
}

/// The middle of `key`'s element, the pointer moved there.
fn over(rt: &mut Runtime<Teams>, key: &str) -> (f32, f32) {
    let [x, y, w, h] = element(rt, key).rect;
    let (x, y) = (x + w / 2.0 - 20.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.frame(FRAME);
    (x, y)
}

/// One wheel notch at (x, y): down the content for `down`.
fn notch(rt: &mut Runtime<Teams>, (x, y): (f32, f32), down: bool) {
    rt.wheel_event(WheelEvent::new(0.0, if down { -LINE } else { LINE }).at(x, y).precise(false));
}

/// The list's offset over the frames after a notch: the frame that takes
/// it first, then `n` more.
fn after_notch(rt: &mut Runtime<Teams>, surface: Surface, at: (f32, f32), down: bool, n: usize) -> Vec<f32> {
    notch(rt, at, down);
    let mut seen = Vec::new();
    for _ in 0..=n {
        rt.frame(FRAME);
        seen.push(offset(rt, surface));
    }
    seen
}

#[test]
fn a_queued_linux_notch_moves_the_transcript_on_the_first_frame() {
    let mut rt = testing::runtime(testing::showcase());
    settle(&mut rt);
    let (x, y) = over(&mut rt, "transcript");
    let list = Surface::Transcript(Pane::Main);
    let start = offset(&rt, list);
    assert!(start > 360.0, "room for three notches");
    // Rune supplies Linux notches in points, already scaled to 120.
    rt.wheel_event(WheelEvent::new(0.0, 120.0).at(x, y).notch(true).ticks(Some(1.0)));
    rt.frame(FRAME);
    let first = start - offset(&rt, list);
    frames(&mut rt, 14);
    let total = start - offset(&rt, list);
    assert!((1.0..4.0).contains(&first) && (total - 120.0).abs() < 0.5, "first frame {first}, total {total}");
}

#[test]
fn a_fresh_notch_moves_visible_pixels_even_when_it_did_not_wait_for_a_frame() {
    let mut rt = sidebar();
    let (x, y) = over(&mut rt, "sidebar");
    rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y).notch(true).ticks(Some(-1.0)));
    rt.frame(0.001);
    let first = offset(&rt, Surface::Sidebar);
    assert!((1.0..4.0).contains(&first), "first frame moved {first} points");
    frames(&mut rt, 13);
    assert_eq!(offset(&rt, Surface::Sidebar), 120.0);
}

#[test]
fn a_notch_glides_120_points_on_chromiums_curve_over_200_ms() {
    let mut rt = sidebar();
    let at = over(&mut rt, "sidebar");
    let start = offset(&rt, Surface::Sidebar);
    assert_eq!(start, 0.0);
    let seen = after_notch(&mut rt, Surface::Sidebar, at, true, 18);
    let moved: Vec<f32> = seen.iter().map(|y| y - start).collect();
    assert_eq!(moved[0], 0.0, "at the start of the curve: {moved:?}");
    // The curve's own values a frame apart: 60 at half time, all 120 at
    // 200 ms, the ease slow at both ends.
    assert!((moved[6] - 60.0).abs() < 1.0, "half way at 100 ms: {moved:?}");
    assert!(moved[1] < 4.0 && moved[11] > 116.0, "eased in and out: {moved:?}");
    assert_eq!(moved[12], 120.0, "120 points, a notch as Chromium has it: {moved:?}");
    assert_eq!(moved[18], 120.0, "and it stays");
    assert!(moved.windows(2).all(|w| w[1] >= w[0]), "never back: {moved:?}");
}

#[test]
fn notches_in_a_glide_retarget_it_and_never_reverse() {
    let mut rt = sidebar();
    let at = over(&mut rt, "sidebar");
    let mut seen = Vec::new();
    // Three notches four frames apart (about Edge's 60 ms).
    for _ in 0..3 {
        notch(&mut rt, at, true);
        for _ in 0..4 {
            rt.frame(FRAME);
            seen.push(offset(&rt, Surface::Sidebar));
        }
    }
    for _ in 0..20 {
        rt.frame(FRAME);
        seen.push(offset(&rt, Surface::Sidebar));
    }
    assert!(seen.windows(2).all(|w| w[1] >= w[0]), "never back: {seen:?}");
    assert_eq!(seen.last().copied(), Some(360.0), "three notches, 360 points: {seen:?}");
    // The retargeted curve lands in under 300 ms from the first notch.
    let landed = seen.iter().position(|y| *y == 360.0).unwrap_or(usize::MAX);
    assert!(landed <= 18, "landed on frame {landed}: {seen:?}");
    // Up again: back the other way from where it is.
    let back = after_notch(&mut rt, Surface::Sidebar, at, false, 14);
    assert_eq!(back.last().copied(), Some(240.0), "{back:?}");
}

#[test]
fn reversing_near_the_top_keeps_the_return_notch() {
    let mut rt = sidebar();
    let (x, y) = over(&mut rt, "sidebar");
    let list = Surface::Sidebar;
    rt.wheel_event(WheelEvent::new(0.0, -2.0 * LINE).at(x, y).precise(false));
    frames(&mut rt, 14);
    assert_eq!(offset(&rt, list), 240.0);

    // Carry enough upward speed into the reversal to touch the top
    // before the curve turns back towards the new target.
    rt.wheel_event(WheelEvent::new(0.0, 2.0 * LINE).at(x, y).precise(false));
    frames(&mut rt, 8);
    let before = offset(&rt, list);
    assert!(before > 0.0 && before < 120.0);
    let back = after_notch(&mut rt, list, (x, y), true, 14);
    let turn = back.iter().position(|&y| y == 0.0).unwrap_or_else(|| panic!("never reached the edge: {back:?}"));
    assert!(back[turn + 1] > 0.0, "stalled at the edge: {back:?}");
    assert!(back[turn..].windows(2).all(|p| p[0] <= p[1]));
    assert_eq!(back[12], 120.0, "the reverse notch was lost or late: {back:?}");
}

#[test]
fn a_notch_at_the_end_does_nothing_and_the_glide_stops_at_the_end() {
    let mut rt = sidebar();
    let at = over(&mut rt, "sidebar");
    let up = after_notch(&mut rt, Surface::Sidebar, at, false, 14);
    assert!(up.iter().all(|y| *y == 0.0), "at the top already: {up:?}");
    let max = rt.state.scroll_pos(Surface::Sidebar).map_or(0.0, |p| p.max[1]);
    rt.update(move |_, tx| tx.scroll_to_y("sidebar", max - 50.0));
    frames(&mut rt, 2);
    let down = after_notch(&mut rt, Surface::Sidebar, at, true, 14);
    // (The rows measured on the way down move the end a little.)
    let end = rt.state.scroll_pos(Surface::Sidebar).map_or(0.0, |p| p.max[1]);
    assert!(end - down[0] < 120.0, "less than a notch left: {end} from {}", down[0]);
    assert!(down[1] > down[0] && down[1] < end, "it glides there, not at once: {down:?}");
    assert_eq!(down.last().copied(), Some(end), "it glides to the end and no further: {down:?}");
    assert!(down.windows(2).all(|w| w[1] >= w[0]), "{down:?}");
}

/// A swipe of `n` finger frames of `dy` points, one a frame, at (x, y),
/// the fingers lifting the frame after; the offsets over it and `after`
/// frames more.
fn swipe(rt: &mut Runtime<Teams>, (x, y): (f32, f32), dy: f32, n: usize, after: usize) -> Vec<f32> {
    let mut seen = Vec::new();
    for i in 0..n {
        let phase = if i == 0 { GesturePhase::Began } else { GesturePhase::Moved };
        rt.wheel_event(WheelEvent::new(0.0, dy).at(x, y).precise(true).phase(phase));
        rt.frame(FRAME);
        seen.push(offset(rt, Surface::Sidebar));
    }
    rt.wheel_event(WheelEvent::new(0.0, 0.0).at(x, y).precise(true).phase(GesturePhase::Ended));
    for _ in 0..=after {
        rt.frame(FRAME);
        seen.push(offset(rt, Surface::Sidebar));
    }
    seen
}

#[test]
fn a_swipe_moves_with_the_fingers_and_coasts_on_chromiums_fling_after_they_lift() {
    let mut rt = sidebar();
    let at = over(&mut rt, "sidebar");
    let seen = swipe(&mut rt, at, -10.0, 5, 40);
    assert_eq!(&seen[..5], &[10.0, 20.0, 30.0, 40.0, 50.0], "one to one under the fingers");
    if cfg!(target_os = "macos") {
        assert!(seen[5..].iter().all(|&y| y == 50.0), "only native momentum events move the list on macOS");
        return;
    }
    // 10 points a frame: 600 points a second at the lift, which coasts
    // v²/2a = 68 points further (a = 96 × 2.7559e-5 points a ms²) over
    // 600 / 2300 = 0.26 s, decelerating, less the steps of 0.1 or under
    // Chromium drops.
    let end = seen.last().copied().unwrap_or_default();
    assert!((end - 50.0 - 68.0).abs() < 1.5, "coasted 68 points past the lift: {seen:?}");
    let coast: Vec<f32> = seen[5..].windows(2).map(|w| w[1] - w[0]).collect();
    assert!(coast[0] > 0.0 && coast.windows(2).all(|w| w[1] <= w[0] + 0.01), "slowing down: {coast:?}");
    let stopped = seen.iter().rposition(|y| *y < end).unwrap_or(0);
    assert!((18..=22).contains(&stopped), "over about 0.26 s: frame {stopped} of {seen:?}");
}

#[test]
fn a_second_quick_swipe_boosts_the_fling() {
    let mut rt = sidebar();
    let at = over(&mut rt, "sidebar");
    let one = swipe(&mut rt, at, -10.0, 5, 3);
    let lift = one[4];
    // The fingers come down again on the coasting list and swipe the same way.
    let two = swipe(&mut rt, at, -10.0, 5, 60);
    let mid = one.last().copied().unwrap_or_default();
    let coast = two.last().copied().unwrap_or_default() - two[4];
    if cfg!(target_os = "macos") {
        assert_eq!((mid, two[4], coast), (lift, lift + 50.0, 0.0), "no synthetic boost over native momentum");
        return;
    }
    assert!(mid > lift, "it was coasting");
    // Boosted: 1200 points a second, 272 points of coast (four times the
    // single swipe's 68).
    assert!(coast > 200.0, "the second fling went further: {coast} after {two:?}");
}

#[test]
fn holding_the_visible_thumb_stops_a_glide_before_dragging() {
    let mut rt = sidebar();
    let at = over(&mut rt, "sidebar");
    notch(&mut rt, at, true);
    frames(&mut rt, 4);
    let [x, y, w, h] = super::p3_scroll::thumb(&rt);
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    frames(&mut rt, 1);
    let held = offset(&rt, Surface::Sidebar);
    frames(&mut rt, 16);
    assert_eq!(offset(&rt, Surface::Sidebar), held, "the list stays under the held thumb");
    rt.pointer_up(x, y);
}

#[test]
fn the_scrollbar_takes_the_list_from_a_glide() {
    let mut rt = sidebar();
    let at = over(&mut rt, "sidebar");
    notch(&mut rt, at, true);
    frames(&mut rt, 4);
    let mid = offset(&rt, Surface::Sidebar);
    assert!(mid > 0.0 && mid < 30.0, "a glide under way: {mid}");
    let track = super::p3_scroll::track(&rt);
    let (x, y) = (track[0] + 5.0, track[1] + track[3] - 40.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    frames(&mut rt, 2);
    let pressed = offset(&rt, Surface::Sidebar);
    assert!(pressed > 1000.0, "the press on the track moved it: {pressed}");
    frames(&mut rt, 14);
    assert_eq!(offset(&rt, Surface::Sidebar), pressed, "the glide gave way");
}

/// Shows that `surface`'s list, keyed `key`, glides a notch: nothing in
/// the frame that takes it, then 120 points (or to its end) over 200 ms.
fn glides(rt: &mut Runtime<Teams>, surface: Surface, key: &str, down: bool) {
    let at = over(rt, key);
    let pos = rt.state.scroll_pos(surface).unwrap_or_else(|| panic!("{key}'s offset is watched"));
    let room = if down { pos.max[1] - pos.offset[1] } else { pos.offset[1] };
    assert!(room > 10.0, "{key} can move: {pos:?}");
    let want = room.min(120.0) * if down { 1.0 } else { -1.0 };
    let seen = after_notch(rt, surface, at, down, 16);
    let moved: Vec<f32> = seen.iter().map(|y| y - pos.offset[1]).collect();
    assert_eq!(moved[0], 0.0, "{key}: nothing at once: {moved:?}");
    assert!(moved[3].abs() > 0.5 && moved[3].abs() < want.abs() * 0.5, "{key}: under way, eased: {moved:?}");
    assert!((moved[16] - want).abs() < 0.5, "{key}: {want} points: {moved:?}");
}

#[test]
fn every_list_glides_alike() {
    let mut rt = sidebar();
    glides(&mut rt, Surface::Sidebar, "sidebar", true);

    let mut rt = testing::runtime(testing::showcase());
    settle(&mut rt);
    glides(&mut rt, Surface::Transcript(Pane::Main), "transcript", false);

    let mut rt = testing::runtime_sized(testing::sidebar_of(3), (1100.0, 500.0));
    rt.update(|s, _| s.open_settings_at(teams_rune::SettingsPage::General));
    settle(&mut rt);
    glides(&mut rt, Surface::Settings, "settings-scroll", true);

    let mut rt = testing::runtime(testing::calendar::shown(teams_model::calendar::CalView::WorkWeek));
    settle(&mut rt);
    glides(&mut rt, Surface::CalendarGrid, "cal-body", true);
    tap(&mut rt, "cal-new");
    settle(&mut rt);
    glides(&mut rt, Surface::EventPreview, teams_rune::new_event::PREVIEW, true);

    let mut s = teams_rune::viewers::scenes::shared();
    let text: String = (0..500).map(|i| format!("line {i}\n")).collect();
    let lines = std::rc::Rc::new(text.lines().map(str::to_owned).collect());
    s.m.write().previews.insert(teams_rune::viewers::scenes::PLAN_URL, teams_rune::viewers::FilePreview::Text { text: std::rc::Rc::from(text), lines, truncated: false });
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    tap(&mut rt, &format!("file-{}-0", teams_rune::viewers::scenes::SHARED_MSG));
    settle(&mut rt);
    glides(&mut rt, Surface::TextViewer, "text-viewer-lines", true);

    let mut rt = testing::runtime(teams_rune::viewers::scenes::shared());
    settle(&mut rt);
    tap(&mut rt, &format!("file-{}-1", teams_rune::viewers::scenes::SHARED_MSG));
    settle(&mut rt);
    glides(&mut rt, Surface::SheetViewer, "sheet-rows", true);
}

#[test]
fn the_wheel_over_a_code_block_glides_its_transcript() {
    let mut rt = testing::runtime(teams_rune::viewers::scenes::shared());
    settle(&mut rt);
    // The text file's card: its first lines in a sideways-scrolling code block.
    let card = format!("file-{}-0", teams_rune::viewers::scenes::SHARED_MSG);
    let code = rt.elements().into_iter().find(|e| e.path.contains(&card) && e.key.as_deref() == Some("f0")).map(|e| e.rect);
    let Some([x, y, w, h]) = code else { panic!("no code in the card") };
    let at = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(at.0, at.1);
    rt.frame(FRAME);
    let pos = rt.state.scroll_pos(Surface::Transcript(Pane::Main)).unwrap_or_else(|| panic!("watched"));
    assert!(pos.offset[1] > 40.0, "room above: {pos:?}");
    let want = pos.offset[1].min(120.0);
    let seen = after_notch(&mut rt, Surface::Transcript(Pane::Main), at, false, 16);
    let moved: Vec<f32> = seen.iter().map(|y| pos.offset[1] - y).collect();
    assert_eq!(moved[0], 0.0, "at the start of the curve: {moved:?}");
    assert!((moved[16] - want).abs() < 0.5, "glided {want}: {moved:?}");
}

/// The notes chat with `n` more messages, every other one many lines
/// long: rows whose measured heights are far from the list's estimate.
fn uneven_chat(n: usize) -> Teams {
    let mut s = testing::notes();
    for i in 0..n {
        let html = if i % 2 == 0 { format!("<p>Short {i}</p>") } else { (0..14).map(|k| format!("<p>Long {i} line {k}</p>")).collect() };
        let message = serde_json::json!({
            "id": format!("{}", 1_700_000_000_000u64 + i as u64), "sender": "Theo Hartley", "sender_id": "fx-me", "html": html,
            "time": "Oct 29, 9:20 AM", "iso": "2025-10-29T14:20:00.000Z", "from_me": true, "reactions": [], "images": [], "files": [],
        });
        if let Ok(m) = serde_json::from_value::<teams_model::MessageVm>(message)
            && let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut()
            && let teams_rune::History::Known(messages) = &mut conv.history
        {
            messages.push(m);
        }
    }
    s.m.write().panes[Pane::Main.ix()].rev += 1;
    s
}

#[test]
fn a_glide_up_the_transcript_rides_rows_measured_above_it_without_a_jump() {
    let mut rt = testing::runtime(uneven_chat(120));
    settle(&mut rt);
    let at = over(&mut rt, "transcript");
    // The newest message's row, followed down the screen as the list
    // glides up seven notches, one every six frames: it moves as the
    // offsets do, never by more than a frame of the glide.
    let row = format!("m-{}", 1_700_000_000_000u64 + 119);
    let y = |rt: &Runtime<Teams>| element(rt, &row).rect[1];
    let mut seen = vec![y(&rt)];
    for _ in 0..7 {
        notch(&mut rt, at, false);
        for _ in 0..6 {
            rt.frame(FRAME);
            seen.push(y(&rt));
        }
    }
    for _ in 0..20 {
        rt.frame(FRAME);
        seen.push(y(&rt));
    }
    let steps: Vec<f32> = seen.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.iter().all(|d| *d >= -0.01 && *d < 40.0), "down the screen in glide-sized steps: {steps:?}");
    let total = seen.last().copied().unwrap_or_default() - seen[0];
    assert!((total - 840.0).abs() < 1.0, "seven notches, 840 points: {total} over {steps:?}");
}

#[test]
fn reversing_a_wheel_burst_returns_to_the_newest_uneven_row() {
    let mut rt = testing::runtime_sized(uneven_chat(120), (1280.0, 820.0));
    settle(&mut rt);
    let (x, y) = over(&mut rt, "transcript");
    let distance = |rt: &Runtime<Teams>| {
        let pos = rt.state.scroll_pos(Surface::Transcript(Pane::Main)).unwrap_or_else(|| panic!("no transcript"));
        pos.max[1] - pos.offset[1]
    };
    assert!(distance(&rt) < 0.5);
    // Check newly measured rows and then repeat over the same rows.
    // X11 can deliver both edges of a synthetic click as notches.
    for ticks in [2, 2, 1] {
        let mut travel = Vec::new();
        for direction in [1.0, 1.0, 1.0, -1.0, -1.0, -1.0] {
            for _ in 0..ticks {
                rt.wheel_event(WheelEvent::new(0.0, direction * 120.0).at(x, y).notch(true).ticks(Some(direction)));
            }
            for _ in 0..3 {
                rt.frame(FRAME);
                travel.push(distance(&rt));
            }
        }
        assert!(travel[8] > 120.0, "no upward glide: {travel:?}");
        assert!(travel[17] < travel[8], "did not turn back: {travel:?}");
        frames(&mut rt, 10);
        assert!(distance(&rt) < 0.5, "still {} points from the end: {travel:?}", distance(&rt));
    }
}

#[test]
fn a_short_transcript_stays_filled_through_a_burst_of_notches() {
    let mut rt = testing::runtime_sized(uneven_chat(120), (720.0, 480.0));
    settle(&mut rt);
    let at = over(&mut rt, "transcript");
    let top = element(&rt, "transcript").rect[1];
    let bottom = element(&rt, "composer").rect[1];
    assert!(bottom > top);
    let mut reached = std::collections::HashSet::new();
    for frame in 0..60 {
        if frame < 36 && frame % 2 == 0 {
            notch(&mut rt, at, false);
        }
        rt.frame(FRAME);
        let mut filled = false;
        for row in rt.elements() {
            let Some(key) = row.key.filter(|key| key.starts_with("m-1700000000")) else { continue };
            let [_, y, _, h] = row.rect;
            if y < bottom && y + h > top {
                reached.insert(key);
                filled = true;
            }
        }
        assert!(filled, "no visible message at frame {frame}");
    }
    assert!(reached.len() > 6, "the glide should cross tall and short rows");
}

/// The settings title strip's edge as drawn: its rect and opacity, none
/// while it isn't drawn.
fn title_edge(rt: &Runtime<Teams>) -> Option<([f32; 4], f32)> {
    rt.elements().into_iter().find(|e| e.key.as_deref() == Some("header-rule")).map(|e| (e.rect, e.opacity)).filter(|(_, o)| *o > 0.0)
}

#[test]
fn the_settings_title_strip_is_edged_once_the_page_scrolls_off_its_top() {
    let mut rt = testing::runtime_sized(testing::sidebar_of(3), (1100.0, 500.0));
    rt.update(|s, _| s.open_settings_at(teams_rune::SettingsPage::General));
    settle(&mut rt);
    assert_eq!(title_edge(&rt), None, "at the top, no edge");
    rt.update(|_, tx| tx.scroll_to_y("settings-scroll", 10.0));
    frames(&mut rt, 2);
    assert_eq!(title_edge(&rt).map(|(_, opacity)| opacity), Some(0.5));
    rt.update(|_, tx| tx.scroll_to_y("settings-scroll", 18.0));
    frames(&mut rt, 2);
    let content = element(&rt, "pane-header").rect;
    let Some((r, opacity)) = title_edge(&rt) else { panic!("scrolled: the strip is edged") };
    assert_eq!(opacity, 1.0);
    assert_eq!((r[0], r[1], r[2], r[3]), (content[0], content[1] + content[3] - 1.0, content[2], 1.0), "a hairline across the foot of the title strip");
    rt.update(|_, tx| tx.scroll_to_y("settings-scroll", 0.5));
    frames(&mut rt, 2);
    assert_eq!(title_edge(&rt), None, "within a point of the top: gone, as the GPUI app's");
}
