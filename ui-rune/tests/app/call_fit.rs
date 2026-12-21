//! The stage's tiles fit its width, as the GPUI app's 49583c1 has them:
//! the grid narrows beside the side panel and in a narrow window, never
//! past its smallest tile; under a shared screen the strip narrows too,
//! stays centred while it fits and scrolls sideways once even its
//! smallest tiles can't.

use rune::{Runtime, WheelEvent};
use teams_model::call::{TILE_GAP, TileLayout};
use teams_rune::Teams;
use teams_rune::call::controls::CallSide;
use teams_rune::testing::calls;
use teams_rune::testing::{self, element, keys, settle};

fn shown(s: Teams, size: (f32, f32)) -> Runtime<Teams> {
    let mut rt = testing::runtime_sized(s, size);
    settle(&mut rt);
    rt
}

/// The tiles' rects, in order.
fn tiles(rt: &Runtime<Teams>) -> Vec<[f32; 4]> {
    keys(rt, "call-tile-").into_iter().filter(|k| !k.contains("-video-") && !k.contains("-ring-") && !k.contains("-muted-")).map(|k| element(rt, &k).rect).collect()
}

/// The stage's box inside its padding, left and right.
fn inside(rt: &Runtime<Teams>) -> (f32, f32) {
    let stage = element(rt, "call-stage").rect;
    (stage[0] + 24.0, stage[0] + stage[2] - 24.0)
}

/// `n` tiles' smallest row: `cols` across at 72.
fn smallest(n: usize, cols: usize) -> f32 {
    let c = n.min(cols) as f32;
    72.0 * c + TILE_GAP * (c - 1.0)
}

#[test]
fn narrow_call_panels_replace_the_grid_until_closed_or_widened() {
    let (s, _) = calls::call_of(6);
    let mut rt = shown(s, (432.0, 720.0));
    let initial = tiles(&rt);
    assert_eq!(initial.len(), 6);
    for (button, panel) in [
        ("call-people-count", "call-side-participants"),
        ("call-notes", "call-side-notes"),
        ("call-chat", "call-side-chat"),
    ] {
        testing::tap(&mut rt, button);
        settle(&mut rt);
        let surface = element(&rt, "call-surface").rect;
        let side = element(&rt, panel).rect;
        assert_eq!((side[0], side[2]), (surface[0], surface[2]), "{panel} fills the call");
        assert!(side[1] + side[3] <= element(&rt, "call-bar").rect[1] + 0.5);
        assert!(rt.find("call-stage").is_none());
        assert!(rt.find("inspector-grip").is_none());
        assert!(rt.find("call-side-resize").is_none());
    }
    let width = rt.state.m.read().prefs.call_panel_w;
    rt.set_viewport((1000.0, 720.0), 1.0);
    settle(&mut rt);
    assert_eq!(element(&rt, "call-side-chat").rect[2], width);
    assert_eq!(tiles(&rt).len(), 6);
    assert!(rt.find("inspector-grip").is_some());
    rt.set_viewport((432.0, 720.0), 1.0);
    settle(&mut rt);
    assert!(rt.find("call-stage").is_none());
    testing::tap(&mut rt, "call-chat-close");
    settle(&mut rt);
    assert_eq!(tiles(&rt), initial);
    assert_eq!(rt.state.m.read().prefs.call_panel_w, width);
}

#[test]
fn the_grid_narrows_to_fit_the_stage_beside_the_side_panel() {
    for (w, n, side) in [(700.0, 6, None), (900.0, 9, Some(CallSide::People)), (1100.0, 4, Some(CallSide::People)), (640.0, 4, Some(CallSide::People)), (1400.0, 9, Some(CallSide::People))] {
        let (mut s, _) = calls::call_of(n);
        if let Some(side) = side {
            s.toggle_call_side(side);
        }
        let rt = shown(s, (w, 760.0));
        let (left, right) = inside(&rt);
        let full = TileLayout::new(n, false, None);
        let tiles = tiles(&rt);
        assert_eq!(tiles.len(), n);
        assert!(smallest(n, full.cols) <= right - left, "{w} {n}: the case needs room for the smallest tiles");
        for t in &tiles {
            assert!(t[0] >= left - 0.5 && t[0] + t[2] <= right + 0.5, "{w} {n} {side:?}: a tile {t:?} out of the stage {left}..{right}");
            assert!(t[2] <= full.w + 0.5, "{w} {n}: never past the default {}", full.w);
        }
        // Narrowed only when the default can't fit; the default kept otherwise.
        let room = right - left;
        let default_row = full.w * full.cols as f32 + TILE_GAP * (full.cols as f32 - 1.0);
        if default_row > room {
            assert!(tiles[0][2] < full.w - 0.5, "{w} {n}: narrowed from {}", full.w);
        } else {
            assert!((tiles[0][2] - full.w).abs() < 0.5, "{w} {n}: the default where it fits");
        }
    }
}

#[test]
fn a_strip_that_fits_stays_centred_and_one_that_cant_scrolls_sideways() {
    // Nine under a share in the default window: narrowed from 160 to fit,
    // the row centred under the shared screen.
    let (mut s, call) = calls::call_of(9);
    calls::share_from(&mut s, &call);
    let rt = shown(s, (1100.0, 760.0));
    let (left, right) = inside(&rt);
    let row = tiles(&rt);
    assert_eq!(row.len(), 9);
    assert!(row[0][2] < 160.0 - 0.5, "narrowed from the strip's 160: {}", row[0][2]);
    assert!(row.iter().all(|t| (t[1] - row[0][1]).abs() < 0.5), "one row");
    let (first, last) = (row[0][0], row[8][0] + row[8][2]);
    assert!(first >= left - 0.5 && last <= right + 0.5, "the strip {first}..{last} in the stage {left}..{right}");
    assert!(((first + last) / 2.0 - (left + right) / 2.0).abs() < 1.0, "centred");

    // In a window too narrow for nine at 72, the strip keeps its
    // smallest tiles and scrolls: the last is out of sight until the
    // strip is scrolled to it, and the shared screen isn't zoomed.
    let (mut s, call) = calls::call_of(9);
    calls::share_from(&mut s, &call);
    let mut rt = shown(s, (760.0, 760.0));
    let (left, right) = inside(&rt);
    assert!(smallest(9, 9) > right - left, "the case needs a strip longer than the stage");
    let strip = element(&rt, "call-strip").rect;
    assert!((strip[0] - left).abs() < 0.5 && (strip[0] + strip[2] - right).abs() < 0.5, "the strip spans the stage: {strip:?}");
    let row = tiles(&rt);
    assert!(row.iter().all(|t| (t[2] - 72.0).abs() < 0.5), "at their smallest: {row:?}");
    assert!((row[0][0] - left).abs() < 0.5, "the row starts at the strip's start");
    let last_key = keys(&rt, "call-tile-").into_iter().rfind(|k| !k.contains("-video-") && !k.contains("-ring-") && !k.contains("-muted-")).unwrap_or_default();
    let hidden = element(&rt, &last_key);
    assert!(hidden.visible[2] < hidden.rect[2] - 0.5, "the last tile is cut off: {:?} of {:?}", hidden.visible, hidden.rect);
    let (x, y) = (strip[0] + strip[2] / 2.0, strip[1] + strip[3] / 2.0);
    rt.pointer_move(x, y);
    rt.wheel_event(WheelEvent::new(-400.0, 0.0).at(x, y));
    settle(&mut rt);
    let shown_now = element(&rt, &last_key);
    assert!(shown_now.rect[0] + shown_now.rect[2] <= right + 0.5, "scrolled to the last: {:?}", shown_now.rect);
    assert!((shown_now.visible[2] - shown_now.rect[2]).abs() < 0.5, "the last tile whole");
    assert!(tiles(&rt)[0][0] < left - 0.5, "the first gone left");
    testing::tap(&mut rt, "overflow-start");
    settle(&mut rt);
    assert!((tiles(&rt)[0][0] - left).abs() < 0.5);
    assert!(!rt.state.m.read().call.ui.share_view.zoomed(), "the share isn't zoomed by the strip's scroll");
}

#[test]
fn a_mouse_wheel_scrolls_a_strip_that_cant_fit_sideways() {
    // The GPUI app's strip scrolls on x alone, so a plain wheel's turn
    // moves it sideways, without Shift: down the wheel on to the last
    // tile, up back to the first.
    let (mut s, call) = calls::call_of(9);
    calls::share_from(&mut s, &call);
    let mut rt = shown(s, (760.0, 760.0));
    let (left, right) = inside(&rt);
    let strip = element(&rt, "call-strip").rect;
    let last_key = keys(&rt, "call-tile-").into_iter().rfind(|k| !k.contains("-video-") && !k.contains("-ring-") && !k.contains("-muted-")).unwrap_or_default();
    assert!(element(&rt, &last_key).visible[2] < element(&rt, &last_key).rect[2] - 0.5, "the last tile starts cut off");
    let (x, y) = (strip[0] + strip[2] / 2.0, strip[1] + strip[3] / 2.0);
    rt.pointer_move(x, y);
    // Two notches a frame: the second adds to the first.
    for _ in 0..4 {
        rt.wheel_event(WheelEvent::new(0.0, -40.0).at(x, y));
        rt.wheel_event(WheelEvent::new(0.0, -40.0).at(x, y));
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let last = element(&rt, &last_key);
    assert!(last.rect[0] + last.rect[2] <= right + 0.5 && (last.visible[2] - last.rect[2]).abs() < 0.5, "scrolled to the last, whole: {:?}", last.rect);
    assert!(tiles(&rt)[0][0] < left - 0.5, "the first gone left");
    assert!(!rt.state.m.read().call.ui.share_view.zoomed(), "the share isn't zoomed by the strip's wheel");
    for _ in 0..8 {
        rt.wheel_event(WheelEvent::new(0.0, 40.0).at(x, y));
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    assert!((tiles(&rt)[0][0] - left).abs() < 0.5, "back at the first: {:?}", tiles(&rt)[0]);
}
