//! Overlay scrollbar, ported from Waku's `src/ui/scrollbar.rs` (GPL-3.0, like
//! this project).
//!
//! Drawn as a single quad from geometry the scroll handle already tracks,
//! with the drag and click listeners registered during paint: one element,
//! no layout children, so it costs the surface nothing per frame.
//!
//! It follows AppKit's overlay scrollers: hidden at rest, revealed while the
//! *user* scrolls, held briefly, then faded out; revealed again, wider, while
//! the pointer is over its track. Content that grows or re-lays out under a
//! pinned viewport (a chat opening, a new message) moves the thumb without
//! revealing it: with the page not moving, a thumb jumping on its own reads
//! as a glitch.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    canvas, point, px, quad, size, App, BorderStyle, Bounds, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Styled, Window,
};

use super::scroll_target::ScrollTarget;
use crate::theme::Theme;

/// Track width, and the thumb's resting and hovered widths inside it.
const TRACK_WIDTH: f32 = 11.0;
const THUMB_WIDTH: f32 = 5.0;
const THUMB_WIDTH_ACTIVE: f32 = 8.0;
const THUMB_MIN_HEIGHT: f32 = 28.0;
const TRACK_INSET: f32 = 2.0;
/// How long the bar stays at full strength after the last scroll, and how
/// long it then takes to fade out. Tuned to feel like AppKit's overlay scrollers.
const HOLD: Duration = Duration::from_millis(900);
const FADE: Duration = Duration::from_millis(350);

/// Cross-frame scrollbar state. The owner holds one per scrollable surface.
#[derive(Debug, Default)]
pub struct ScrollbarState {
    /// While dragging: the pointer's offset inside the thumb, in pixels.
    grab_offset: Cell<Option<f32>>,
    hovered: Cell<bool>,
    /// When the content last moved under the user, which starts the
    /// hold-then-fade timer.
    last_scroll: Cell<Option<Instant>>,
    /// Offset and scroll range at the previous paint, to notice movement and
    /// to tell a user scroll from content that changed size.
    last_offset: Cell<Option<(Pixels, Pixels)>>,
    /// A hold-expiry wake is in flight; see `arm_fade_wake`.
    fade_wake_armed: Cell<bool>,
    /// The thumb stays faintly in view while there is more to scroll to,
    /// for a page whose length isn't otherwise apparent (settings).
    always_shown: bool,
}

impl ScrollbarState {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// One whose thumb never fades out entirely: see `always_shown`.
    pub fn always_shown() -> Rc<Self> {
        Rc::new(Self { always_shown: true, ..Self::default() })
    }

    /// How much of the bar shows at `now`, 0 to 1, from the last paint's
    /// scroll: what else comes and goes with scrolling follows it (the
    /// transcript's day pill).
    pub fn shown(&self, now: Instant) -> f32 {
        let since = self.last_scroll.get().map(|last| now.saturating_duration_since(last));
        opacity(since, self.hovered.get(), self.grab_offset.get().is_some())
    }

    /// Note the current scroll offset and range, starting the reveal timer
    /// when the offset moved while the range stayed put (a scroll). The first
    /// observation only seeds the baseline, so a transcript that opens
    /// already scrolled to its tail does not flash its scrollbar; a change of
    /// range (content growing or settling) doesn't count as scrolling.
    fn observe(&self, offset: Pixels, max_offset: Pixels, now: Instant) {
        match self.last_offset.replace(Some((offset, max_offset))) {
            Some((prev_offset, prev_max))
                if (offset - prev_offset).abs() > px(0.5) && (max_offset - prev_max).abs() <= px(0.5) =>
            {
                self.last_scroll.set(Some(now));
            }
            _ => {}
        }
    }
}

/// Overlay opacity: solid while hovered or dragging, otherwise held briefly
/// after a scroll and then faded out. Pure, so the timing is testable.
fn opacity(since_scroll: Option<Duration>, hovered: bool, grabbed: bool) -> f32 {
    if hovered || grabbed {
        return 1.0;
    }
    let Some(elapsed) = since_scroll else {
        return 0.0;
    };
    if elapsed < HOLD {
        return 1.0;
    }
    let fading = (elapsed - HOLD).as_secs_f32() / FADE.as_secs_f32();
    (1.0 - fading).clamp(0.0, 1.0)
}

/// Resolved scrollbar geometry, or `None` when the surface does not scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    /// Thumb rect within the track.
    thumb: Bounds<Pixels>,
    /// Travel available to the thumb along the track.
    travel: Pixels,
    /// Scrollable content beyond the viewport.
    max_offset: Pixels,
}

/// Compute the thumb rect for a track. Pure, so the mapping between scroll
/// offset and thumb position is unit-testable.
fn geometry(
    track: Bounds<Pixels>,
    viewport_height: Pixels,
    max_offset: Pixels,
    offset: Pixels,
    thumb_width: Pixels,
) -> Option<Geometry> {
    if viewport_height <= Pixels::ZERO || max_offset <= px(0.5) || track.size.height <= Pixels::ZERO {
        return None;
    }
    let content_height = viewport_height + max_offset;
    let track_height = track.size.height;
    let thumb_height = (track_height * (viewport_height / content_height))
        .max(px(THUMB_MIN_HEIGHT))
        .min(track_height);
    let travel = (track_height - thumb_height).max(Pixels::ZERO);
    let progress = (offset / max_offset).clamp(0.0, 1.0);
    // Whole pixels: a thumb creeping along at a fraction of a pixel a frame
    // (a slow autoscroll) would otherwise shimmer as its edges get
    // anti-aliased differently every frame.
    let thumb_top = px(f32::from(track.top() + travel * progress).round());
    let thumb_height = px(f32::from(thumb_height).round());
    Some(Geometry {
        thumb: Bounds::new(point(track.right() - thumb_width - px(TRACK_INSET), thumb_top), size(thumb_width, thumb_height)),
        travel,
        max_offset,
    })
}

/// How far down the content a thumb top of `thumb_top` corresponds to.
fn offset_for_thumb_top(track_top: Pixels, thumb_top: Pixels, geometry: &Geometry) -> Pixels {
    if geometry.travel <= Pixels::ZERO {
        return Pixels::ZERO;
    }
    let progress = ((thumb_top - track_top) / geometry.travel).clamp(0.0, 1.0);
    geometry.max_offset * progress
}

/// gpui stores the offset as a non-positive y; report a downward distance so
/// the geometry above reads the obvious way.
fn scrolled(handle: &ScrollTarget) -> Pixels {
    -handle.offset().y
}

fn scroll_to(handle: &ScrollTarget, offset: Pixels, max_offset: Pixels) {
    let x = handle.offset().x;
    handle.set_offset_from_scrollbar(point(x, -offset.clamp(Pixels::ZERO, max_offset)));
}

/// One in-flight wake for the end of the reveal hold. If the content keeps
/// moving, the paint that this wake triggers finds the hold extended and arms
/// the next wake: one timer alive at a time, one no-op frame per expiry.
fn arm_fade_wake(state: &Rc<ScrollbarState>, view: gpui::EntityId, delay: Duration, cx: &mut App) {
    if state.fade_wake_armed.replace(true) {
        return;
    }
    let state = state.clone();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(delay + Duration::from_millis(16)).await;
        state.fade_wake_armed.set(false);
        cx.update(|cx| cx.notify(view));
    })
    .detach();
}

/// An overlay vertical scrollbar pinned to the right edge of its parent.
///
/// The parent must be `relative()`; this element positions itself absolutely
/// and never participates in layout, so adding it cannot change content size.
pub fn vertical(handle: &ScrollTarget, state: &Rc<ScrollbarState>) -> impl IntoElement {
    let handle = handle.clone();
    let state = state.clone();
    canvas(
        |_, _, _| (),
        move |track: Bounds<Pixels>, _, window: &mut Window, cx: &mut App| {
            let theme = Theme::current(cx);
            let viewport_height = handle.viewport().size.height;
            let max_offset = handle.max_offset().y;
            let offset = scrolled(&handle);
            let now = Instant::now();
            state.observe(offset, max_offset, now);

            let hovered = state.hovered.get();
            let grabbed = state.grab_offset.get().is_some();
            let active = hovered || grabbed;
            let thumb_width = px(if active { THUMB_WIDTH_ACTIVE } else { THUMB_WIDTH });

            let Some(geometry) = geometry(track, viewport_height, max_offset, offset, thumb_width) else {
                // Not scrollable: drop any stale drag so a later resize cannot
                // resume one, and paint nothing.
                state.grab_offset.set(None);
                state.hovered.set(false);
                return;
            };

            let since_scroll = state.last_scroll.get().map(|last| now.saturating_duration_since(last));
            let opacity = opacity(since_scroll, hovered, grabbed).max(if state.always_shown { 0.6 } else { 0.0 });
            log::trace!(
                target: "teams_client::ui::scrollbar",
                "paint: track={:?} offset={:?} max={:?} viewport={:?} opacity={opacity:.2} thumb={:?}",
                track, offset, max_offset, viewport_height, geometry.thumb
            );
            if opacity > 0.0 {
                window.paint_quad(quad(
                    geometry.thumb,
                    thumb_width / 2.0,
                    if active { theme.text_tertiary } else { theme.text_ghost.opacity(0.55) }.opacity(opacity),
                    px(0.0),
                    gpui::transparent_black(),
                    BorderStyle::default(),
                ));
                if !active {
                    match since_scroll {
                        // The hold is constant-opacity: it needs no repaints,
                        // only a wake at the moment the fade should begin.
                        Some(elapsed) if elapsed < HOLD => {
                            arm_fade_wake(&state, window.current_view(), HOLD - elapsed, cx);
                        }
                        // The fade itself animates.
                        _ => window.request_animation_frame(),
                    }
                }
            }

            // Hover is tracked from move events rather than by an interactive
            // child: the bar has to be able to reveal itself while invisible,
            // and a hidden child could not be hovered.
            window.on_mouse_event({
                let state = state.clone();
                move |event: &MouseMoveEvent, phase, window, _| {
                    if phase != gpui::DispatchPhase::Bubble {
                        return;
                    }
                    let hovering = track.contains(&event.position);
                    if state.hovered.replace(hovering) != hovering {
                        window.refresh();
                    }
                }
            });

            window.on_mouse_event({
                let handle = handle.clone();
                let state = state.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !track.contains(&event.position)
                    {
                        return;
                    }
                    // The press is the bar's alone: the bar has no hitbox, so
                    // whatever it overlays still counts as hovered, and would
                    // otherwise take the press too (a GIF tile under the
                    // thumb sent its GIF).
                    cx.stop_propagation();
                    handle.drag_started();
                    if geometry.thumb.contains(&event.position) {
                        state.grab_offset.set(Some(f32::from(event.position.y - geometry.thumb.top())));
                    } else {
                        // A click on bare track centres the thumb there and
                        // begins dragging from its middle.
                        let half = geometry.thumb.size.height / 2.0;
                        state.grab_offset.set(Some(f32::from(half)));
                        scroll_to(&handle, offset_for_thumb_top(track.top(), event.position.y - half, &geometry), geometry.max_offset);
                    }
                    window.refresh();
                }
            });

            window.on_mouse_event({
                let handle = handle.clone();
                let state = state.clone();
                move |event: &MouseMoveEvent, phase, window, _| {
                    if phase != gpui::DispatchPhase::Bubble {
                        return;
                    }
                    let Some(grab) = state.grab_offset.get() else {
                        return;
                    };
                    // A release the bar never saw (its surface closed under
                    // the drag, or the button came up outside the window)
                    // ends the drag at the next movement instead of
                    // resuming it when the surface reappears.
                    if event.pressed_button != Some(MouseButton::Left) {
                        state.grab_offset.set(None);
                        handle.drag_ended();
                        window.refresh();
                        return;
                    }
                    scroll_to(&handle, offset_for_thumb_top(track.top(), event.position.y - px(grab), &geometry), geometry.max_offset);
                    window.refresh();
                }
            });

            window.on_mouse_event({
                let handle = handle.clone();
                let state = state.clone();
                move |_: &MouseUpEvent, phase, window, _| {
                    if phase != gpui::DispatchPhase::Bubble || state.grab_offset.get().is_none() {
                        return;
                    }
                    state.grab_offset.set(None);
                    handle.drag_ended();
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .h_full()
    .w(px(TRACK_WIDTH))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Bounds<Pixels> {
        Bounds::new(point(px(500.0), px(100.0)), size(px(11.0), px(400.0)))
    }

    #[test]
    fn the_bar_rests_hidden_and_reveals_on_scroll() {
        assert_eq!(opacity(None, false, false), 0.0);
        assert_eq!(opacity(Some(Duration::ZERO), false, false), 1.0);
        assert_eq!(opacity(Some(HOLD - Duration::from_millis(1)), false, false), 1.0);
        let midway = opacity(Some(HOLD + FADE / 2), false, false);
        assert!((0.4..0.6).contains(&midway), "expected a half fade, got {midway}");
        assert_eq!(opacity(Some(HOLD + FADE), false, false), 0.0);
    }

    #[test]
    fn hovering_or_dragging_pins_the_bar_visible() {
        assert_eq!(opacity(Some(HOLD + FADE * 10), true, false), 1.0);
        assert_eq!(opacity(Some(HOLD + FADE * 10), false, true), 1.0);
        assert_eq!(opacity(None, false, true), 1.0);
    }

    #[test]
    fn what_comes_with_scrolling_is_shown_as_the_bar_is() {
        let state = ScrollbarState::default();
        let start = Instant::now();
        assert_eq!(state.shown(start), 0.0, "at rest");
        state.observe(px(4_000.0), px(5_600.0), start);
        state.observe(px(3_880.0), px(5_600.0), start);
        assert_eq!(state.shown(start), 1.0, "as it scrolls");
        assert_eq!(state.shown(start + HOLD - Duration::from_millis(1)), 1.0, "held");
        assert_eq!(state.shown(start + HOLD + FADE), 0.0, "faded");
    }

    #[test]
    fn only_a_scroll_reveals_not_content_that_resizes() {
        let state = ScrollbarState::default();
        let start = Instant::now();
        // First observation seeds the baseline: a chat opening at its tail
        // must not flash.
        state.observe(px(4_000.0), px(4_000.0), start);
        assert_eq!(state.last_scroll.get(), None);
        // Content settling under a pinned bottom: offset and range move together.
        state.observe(px(5_600.0), px(5_600.0), start);
        assert_eq!(state.last_scroll.get(), None);
        // A real scroll: offset moves, range doesn't.
        state.observe(px(5_480.0), px(5_600.0), start);
        assert!(state.last_scroll.get().is_some());
        // Sub-pixel jitter from remeasurement does not count as movement.
        state.last_scroll.set(None);
        state.observe(px(5_480.2), px(5_600.0), start);
        assert_eq!(state.last_scroll.get(), None);
    }

    #[test]
    fn thumb_geometry_maps_offsets_both_ways() {
        assert!(geometry(track(), px(400.0), Pixels::ZERO, Pixels::ZERO, px(5.0)).is_none());
        let g = geometry(track(), px(400.0), px(1200.0), Pixels::ZERO, px(5.0)).unwrap();
        assert_eq!(g.thumb.size.height, px(100.0));
        assert_eq!(g.travel, px(300.0));
        let g = geometry(track(), px(400.0), px(1200.0), px(600.0), px(5.0)).unwrap();
        assert_eq!(g.thumb.top(), track().top() + px(150.0));
        assert_eq!(offset_for_thumb_top(track().top(), g.thumb.top(), &g), px(600.0));
        assert_eq!(offset_for_thumb_top(track().top(), track().top() - px(9_999.0), &g), Pixels::ZERO);
        assert_eq!(offset_for_thumb_top(track().top(), track().bottom() + px(9_999.0), &g), px(1200.0));
        let g = geometry(track(), px(400.0), px(100_000.0), Pixels::ZERO, px(5.0)).unwrap();
        assert_eq!(g.thumb.size.height, px(THUMB_MIN_HEIGHT));
    }
}
