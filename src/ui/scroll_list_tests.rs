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

/// A fresh transcript of `items` messages, drawn once at its end.
fn transcript(cx: &mut VisualTestContext, items: usize) -> ListState {
    let state = ListState::new(0, ListAlignment::Bottom, px(600.));
    state.reset_with_uniform_height(items, px(80.));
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

#[gpui::test]
fn a_fling_coasts_through_items_that_get_measured_on_the_way(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 300);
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

#[gpui::test]
fn wheel_notches_keep_climbing_into_unmeasured_items(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 300);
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

#[gpui::test]
fn a_fling_stops_at_the_top_of_the_content(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    let state = transcript(cx, 12);
    let mut smooth = SmoothScroll::default();
    swipe_up(cx, &state, &mut smooth, 6);
    let (ran, _) = run_out(cx, &state, &mut smooth);
    let to = state.logical_scroll_top();
    assert_eq!((to.item_ix, to.offset_in_item), (0, px(0.)), "{to:?}");
    assert!(ran < Duration::from_millis(1000), "kept going at the top for {ran:?}");
}
