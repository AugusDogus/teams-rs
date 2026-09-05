//! The scroll helpers driven against a real [`gpui::list`], laid out frame
//! by frame in gpui's headless test window: the transcript's situation, with
//! items of unknown height above the view that get measured as the scroll
//! reaches them.

use std::time::{Duration, Instant};

use gpui::{
    div, list, point, px, size, AppContext as _, Context, IntoElement, ListAlignment, ListState, Render, ScrollDelta,
    ScrollWheelEvent, Size, Styled, TestAppContext, TouchPhase, VisualTestContext, Window,
};

use super::scroll::SmoothScroll;
use super::scroll_target::ScrollTarget;

const VIEWPORT: (f32, f32) = (400., 600.);
/// Heights nothing like the 80 px hint, both ways.
fn height(ix: usize) -> f32 {
    [30., 130., 60., 90., 45., 110.][ix % 6]
}

struct Transcript(ListState);

impl Render for Transcript {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        list(self.0.clone(), |ix, _, _| div().h(px(height(ix))).w_full().into_any_element()).size_full()
    }
}

fn draw(cx: &mut VisualTestContext, state: &ListState) {
    let state = state.clone();
    cx.draw(point(px(0.), px(0.)), size(px(VIEWPORT.0), px(VIEWPORT.1)), move |_, cx| {
        cx.new(|_| Transcript(state.clone())).into_any_element()
    });
}

fn window() -> Size<gpui::Pixels> {
    size(px(VIEWPORT.0), px(VIEWPORT.1))
}

fn finger(dy: f32) -> ScrollWheelEvent {
    ScrollWheelEvent {
        position: point(px(10.), px(10.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
        touch_phase: TouchPhase::Moved,
        ..Default::default()
    }
}

fn lift() -> ScrollWheelEvent {
    ScrollWheelEvent { touch_phase: TouchPhase::Ended, ..finger(0.) }
}

fn frame() {
    std::thread::sleep(Duration::from_millis(16));
}

/// A fresh transcript of `items` messages, drawn once at its end. With
/// `hints`, every unmeasured item counts as 80 px (the app's typical
/// height) in the list's pixel range; without, as nothing at all.
fn transcript(cx: &mut VisualTestContext, items: usize, hints: bool) -> ListState {
    let state = ListState::new(0, ListAlignment::Bottom, px(600.));
    if hints {
        state.reset_with_uniform_height(items, px(80.));
    } else {
        state.reset(items);
    }
    draw(cx, &state);
    state
}

/// Swipe up 60 px a frame for `frames` frames and lift: 3750 px/s.
fn swipe_up(cx: &mut VisualTestContext, state: &ListState, smooth: &mut SmoothScroll, frames: usize) {
    let target = ScrollTarget::from(state);
    for _ in 0..frames {
        smooth.on_wheel(&target, &finger(60.), window(), false);
        smooth.tick(&target);
        draw(cx, state);
        frame();
    }
    smooth.on_wheel(&target, &lift(), window(), false);
}

/// Run the animation to its end, a draw per frame; how long it ran and how
/// many frames.
fn run_out(cx: &mut VisualTestContext, state: &ListState, smooth: &mut SmoothScroll) -> (Duration, usize) {
    let target = ScrollTarget::from(state);
    let start = Instant::now();
    let mut frames = 0;
    while smooth.tick(&target) {
        frames += 1;
        assert!(frames < 400, "never ends");
        draw(cx, state);
        frame();
    }
    (start.elapsed(), frames)
}

#[cfg(not(target_os = "macos"))]
fn fling_coasts_through_items_measured_on_the_way(cx: &mut TestAppContext, hints: bool) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 300, hints);
    let mut smooth = SmoothScroll::default();
    swipe_up(cx, &state, &mut smooth, 6);
    let from = state.logical_scroll_top();
    let (ran, frames) = run_out(cx, &state, &mut smooth);
    let to = state.logical_scroll_top();
    // Chromium's curve for 3750 px/s: 1.63 s over min(2657, 3 × 600) = 1800 px,
    // some twenty items of these heights.
    assert!(
        ran >= Duration::from_millis(1400),
        "fling stopped after {ran:?} ({frames} frames) at {to:?}, from {from:?}"
    );
    assert!(from.item_ix - to.item_ix >= 18, "moved {from:?} -> {to:?}");
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn a_fling_coasts_through_hinted_items(cx: &mut TestAppContext) {
    fling_coasts_through_items_measured_on_the_way(cx, true);
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn a_fling_coasts_through_items_with_no_hint_at_all(cx: &mut TestAppContext) {
    fling_coasts_through_items_measured_on_the_way(cx, false);
}

#[gpui::test]
fn the_first_layout_keeps_the_height_hints(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 300, true);
    // 300 × 80 less the viewport, give or take the items measured in view
    // and overdraw at their real heights.
    let max = f32::from(state.max_offset_for_scrollbar().y);
    assert!((max - (300. * 80. - 600.)).abs() < 1500., "range collapsed to {max}");
}

/// A slow, steady climb (a middle-click autoscroll) through unmeasured
/// items: the scrollbar's inputs should move steadily too, not jump as each
/// item's real height replaces the estimate. (Without hints this jumps by
/// 28 px a frame.)
#[gpui::test]
fn the_scroll_range_holds_steady_while_items_get_measured(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 300, true);
    let target = ScrollTarget::from(&state);
    let track = 600.;
    let mut last: Option<(f32, f32)> = None;
    let mut worst_jump = 0.0f32;
    for _ in 0..150 {
        target.scroll_by(px(10.));
        draw(cx, &state);
        let max = f32::from(target.max_offset().y);
        let progress = -f32::from(target.offset().y) / max;
        let thumb_h = track * 600. / (600. + max);
        if let Some((p, h)) = last {
            // Thumb top and height on a 600 px track; 10 px of content is
            // 0.25 px of thumb, anything visible is measurement noise.
            let jump = ((progress - p) * track).abs().max((thumb_h - h).abs());
            worst_jump = worst_jump.max(jump);
        }
        last = Some((progress, thumb_h));
    }
    assert!(worst_jump < 3.0, "thumb jumped {worst_jump:.1} px on a 600 px track");
}

#[gpui::test]
fn wheel_notches_keep_climbing_into_unmeasured_items(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 300, true);
    let target = ScrollTarget::from(&state);
    let mut smooth = SmoothScroll::default();
    let notch = ScrollWheelEvent { delta: ScrollDelta::Lines(point(0., 3.)), ..finger(0.) };
    // Ten notches 60 ms apart: 1200 px, ending well above what the first
    // layout measured.
    let from = state.logical_scroll_top();
    for _ in 0..10 {
        smooth.on_wheel(&target, &notch, window(), false);
        for _ in 0..4 {
            smooth.tick(&target);
            draw(cx, &state);
            frame();
        }
    }
    run_out(cx, &state, &mut smooth);
    let to = state.logical_scroll_top();
    assert!(from.item_ix - to.item_ix >= 13, "moved {from:?} -> {to:?}");
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn a_fling_stops_at_the_top_of_the_content(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 12, true);
    let mut smooth = SmoothScroll::default();
    swipe_up(cx, &state, &mut smooth, 6);
    let (ran, _) = run_out(cx, &state, &mut smooth);
    let to = state.logical_scroll_top();
    assert_eq!((to.item_ix, to.offset_in_item), (0, px(0.)), "{to:?}");
    assert!(ran < Duration::from_millis(1000), "kept going at the top for {ran:?}");
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn native_momentum_does_not_start_a_second_fling(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 300, true);
    let target = ScrollTarget::from(&state);
    let mut smooth = SmoothScroll::default();
    swipe_up(cx, &state, &mut smooth, 6);
    assert!(!smooth.tick(&target), "macOS owns momentum after fingers lift");
    let before = target.offset().y;
    smooth.on_wheel(&target, &ScrollWheelEvent { touch_phase: TouchPhase::Ended, ..finger(12.) }, window(), false);
    assert_eq!(target.offset().y, before + px(12.), "the last native delta must be applied");
    assert!(!smooth.tick(&target));
}
