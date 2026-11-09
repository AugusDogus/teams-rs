//! Overlay scrollbars on the long lists, as the GPUI app's
//! (`src/ui/scrollbar.rs`, after Waku's and AppKit's overlay scrollers):
//! a thumb hidden at rest, revealed while the user scrolls, held 900 ms,
//! then faded over 350 ms; under the pointer its track shows it wider (8
//! points, from 5) and it can be dragged, and a press on the bare track
//! centres the thumb there and drags from its middle. Content that grows
//! or re-lays out under a still viewport (a chat opening, a message
//! arriving) moves the thumb without revealing it.
//!
//! Each surface's viewport reports where it is scrolled to
//! (`El::on_scroll_offset`, in the frame that draws it) into its [`Bar`]:
//! the thumb's rect and opacity are rune `Live` values, so scrolling never
//! runs the view; the poll keeps the hold and the fade on its clock, and
//! learns whether the list scrolls at all (the track is there, taking the
//! presses along the right edge, only when it does). A drag scrolls the
//! viewport through `Tx::scroll_to_y`.
//!
//! The watch also gives each list the GPUI app's wheel glide and trackpad
//! momentum (`smooth.rs`): its `on_wheel` takes the vertical deltas, and
//! what the viewport reports tells the glide's own steps from a move made
//! by someone else (which stops it) and from rows measured above the view
//! (which it rides).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use rune::{Drag, El, Live, Phase, ScrollPos, Tx, WheelEvent, el};

use crate::look::Look;
use crate::smooth::{Smooth, View};
use crate::state::{Pane, Teams};

/// The track's width, and the thumb's resting and hovered widths in it.
pub const TRACK_W: f32 = 11.0;
const THUMB_W: f32 = 5.0;
const THUMB_W_ACTIVE: f32 = 8.0;
const THUMB_MIN_H: f32 = 28.0;
const TRACK_INSET: f32 = 2.0;
/// How long the thumb stays after the last scroll, then how long it fades.
pub const HOLD: f64 = 0.9;
pub const FADE: f64 = 0.35;

/// A list whose offset is watched: for its overlay scrollbar, its
/// middle-click autoscroll and its wheel's glide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Sidebar,
    Activity,
    Transcript(Pane),
    TextViewer,
    SheetViewer,
    EmojiPicker,
    GifPicker,
    Settings,
    EventBody,
    EventTracking,
    RecordingTranscript,
    /// The calendar's time grid: no scrollbar, its offset watched for
    /// autoscroll.
    CalendarGrid,
    /// A new event's day beside its details: no scrollbar (the GPUI app's
    /// has none), its offset watched for the wheel's glide.
    EventPreview,
    /// A list with no overlay scrollbar (the GPUI app's has none), watched
    /// for the wheel's glide alone.
    Plain(Plain),
}

/// The lists with no overlay scrollbar, each by its viewport's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Plain {
    Files,
    Recap,
    Alerts,
    Unread,
    Recordings,
    CallPeople,
    CallNotes,
    Palette,
    Members,
    EventDetails,
    EventTimes,
    Org,
    Themes,
}

impl Plain {
    const ALL: [Plain; 13] = [
        Plain::Files,
        Plain::Recap,
        Plain::Alerts,
        Plain::Unread,
        Plain::Recordings,
        Plain::CallPeople,
        Plain::CallNotes,
        Plain::Palette,
        Plain::Members,
        Plain::EventDetails,
        Plain::EventTimes,
        Plain::Org,
        Plain::Themes,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Plain::Files => "files-scroll",
            Plain::Recap => "recap-scroll",
            Plain::Alerts => "activity-alerts",
            Plain::Unread => "activity-unread",
            Plain::Recordings => "recordings-grid",
            Plain::CallPeople => "call-people-scroll",
            Plain::CallNotes => "call-notes-page",
            Plain::Palette => "palette-results",
            Plain::Members => "members-scroll",
            Plain::EventDetails => "ev-details-scroll",
            Plain::EventTimes => "ev-time-scroll",
            Plain::Org => "org-modal-body",
            Plain::Themes => "vsx-results",
        }
    }
}

impl Surface {
    const ALL: [Surface; 15] = [
        Surface::Sidebar,
        Surface::Activity,
        Surface::Transcript(Pane::Main),
        Surface::Transcript(Pane::Thread),
        Surface::Transcript(Pane::Meeting),
        Surface::TextViewer,
        Surface::SheetViewer,
        Surface::EmojiPicker,
        Surface::GifPicker,
        Surface::Settings,
        Surface::EventBody,
        Surface::EventTracking,
        Surface::RecordingTranscript,
        Surface::CalendarGrid,
        Surface::EventPreview,
    ];

    /// Its scroll viewport's key (path), as `Tx::scroll_to_y` takes it.
    pub fn key(self) -> String {
        match self {
            Surface::Sidebar => "sidebar".into(),
            Surface::Activity => "activity".into(),
            Surface::Transcript(pane) => pane.transcript_key(),
            Surface::TextViewer => "text-viewer-lines".into(),
            Surface::SheetViewer => "sheet-rows".into(),
            Surface::EmojiPicker => "emoji-grid".into(),
            Surface::GifPicker => "gif-grid".into(),
            Surface::Settings => "settings-scroll".into(),
            Surface::EventBody => "ev-dlg-body".into(),
            Surface::EventTracking => "ev-dlg-tracking".into(),
            Surface::RecordingTranscript => "rec-scroll".into(),
            Surface::CalendarGrid => crate::calendar::BODY.into(),
            Surface::EventPreview => crate::new_event::PREVIEW.into(),
            Surface::Plain(list) => list.key().into(),
        }
    }

    /// The track's key: the viewport's own, with `-bar` after it (the
    /// transcript's by its pane, its viewport's key being the same in each).
    pub fn track_key(self) -> String {
        format!("{}-bar", self.key().replace('/', "-"))
    }
}

/// What the viewport last reported, shared with its `on_scroll_offset`
/// (which can't reach the state) and read by the poll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    pos: Option<ScrollPos>,
    /// The viewport's height as the view last read its layout.
    height: f32,
    /// The thumb's width as the view last drew it.
    width: f32,
    /// The user moved it since the poll last looked: the offset changed
    /// while the range held.
    scrolled: bool,
    /// The offset the glide last asked for, until the viewport reports.
    asked: Option<f32>,
    /// How far the offset moved since the glide last looked with no hand
    /// moving it (rows above the view measured, its end followed).
    drift: f32,
    /// A hand other than the glide's moved it since the glide last looked
    /// (its thumb dragged, a key, a jump).
    moved: bool,
}

/// One surface's scrollbar.
pub struct Bar {
    seen: Rc<Cell<Seen>>,
    /// The thumb's rect in the track, and its opacity.
    pub thumb: Live<[f32; 4]>,
    pub opacity: Live<f32>,
    /// When the user last scrolled it, on the poll clock.
    last_scroll: Option<f64>,
    /// The pointer is over the track.
    pub hovered: bool,
    /// While the thumb is dragged: where in it the pointer holds it.
    pub grab: Option<f32>,
    /// The list scrolls: the track is there.
    pub scrollable: bool,
    /// Its wheel glide and trackpad momentum.
    smooth: Smooth,
    /// 1 while the list is scrolled more than a point off its top, else 0:
    /// the opacity of an edge under what sits over it ([`scrolled_edge`]).
    off_top: Live<f32>,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar { seen: Rc::default(), thumb: Live::new([0.0; 4]), opacity: Live::new(0.0), last_scroll: None, hovered: false, grab: None, scrollable: false, smooth: Smooth::default(), off_top: Live::new(0.0) }
    }
}

impl Bar {
    fn active(&self) -> bool {
        self.hovered || self.grab.is_some()
    }

    /// Where its viewport is scrolled to, as last drawn.
    pub fn pos(&self) -> Option<ScrollPos> {
        self.seen.get().pos
    }

    /// The thumb for what was last seen.
    fn geometry(&self) -> Option<Thumb> {
        let seen = self.seen.get();
        let pos = seen.pos?;
        geometry(seen.height, pos.max[1], pos.offset[1])
    }
}

/// Every surface's scrollbar.
pub struct Scrollbars {
    bars: HashMap<Surface, Bar>,
    /// Moves held for the next frame's poll: asked for while a glide ran,
    /// whose step this frame rune would apply after them ([`Teams::reveal_in`]).
    held: Vec<HeldMove>,
}

/// A move of a list that rune applies before an offset asked for in the
/// same frame (a glide's step), held for the next frame.
#[derive(Clone, Debug, PartialEq)]
enum HeldMove {
    /// `Tx::scroll_into_view_in` (or `scroll_into_view`, no scope).
    Reveal { scope: Option<String>, key: String },
    /// `Tx::scroll_to_bottom`.
    End(String),
}

impl Default for Scrollbars {
    fn default() -> Scrollbars {
        let plain = Plain::ALL.into_iter().map(Surface::Plain);
        Scrollbars { bars: Surface::ALL.into_iter().chain(plain).map(|s| (s, Bar::default())).collect(), held: Vec::new() }
    }
}

impl Scrollbars {
    pub fn get(&self, surface: Surface) -> Option<&Bar> {
        self.bars.get(&surface)
    }

    fn get_mut(&mut self, surface: Surface) -> Option<&mut Bar> {
        self.bars.get_mut(&surface)
    }

    /// `surface`'s list as its glide sees it, and its glide: what the
    /// viewport reported since is taken in first (a move by another hand
    /// stops the glide; rows measured above the view carry it along). None
    /// before the viewport is laid out.
    pub(crate) fn smooth(&mut self, surface: Surface) -> Option<(View, &mut Smooth)> {
        let bar = self.bars.get_mut(&surface)?;
        let mut seen = bar.seen.get();
        let pos = seen.pos?;
        if seen.moved {
            bar.smooth.stop();
        } else if seen.drift != 0.0 {
            bar.smooth.shift(seen.drift);
        }
        (seen.moved, seen.drift) = (false, 0.0);
        bar.seen.set(seen);
        let view = View { offset: seen.asked.unwrap_or(pos.offset[1]), max: pos.max[1] };
        Some((view, &mut bar.smooth))
    }

    /// Move `surface`'s list to `to` for its glide.
    pub(crate) fn ask(&mut self, surface: Surface, to: f32, tx: &mut Tx) {
        let Some(bar) = self.bars.get(&surface) else { return };
        let mut seen = bar.seen.get();
        seen.asked = Some(to);
        bar.seen.set(seen);
        tx.scroll_to_instant(surface.key(), 0.0, to);
    }

    /// The lists whose glide or fling is under way.
    pub(crate) fn gliding(&self) -> Vec<Surface> {
        self.bars.iter().filter(|(_, b)| b.smooth.running()).map(|(s, _)| *s).collect()
    }

    /// Stop `surface`'s glide or fling: another hand moves the list.
    /// Whether one was under way.
    pub(crate) fn stop(&mut self, surface: Surface) -> bool {
        let Some(bar) = self.bars.get_mut(&surface) else { return false };
        let running = bar.smooth.running();
        bar.smooth.stop();
        running
    }

    /// Stop `surface`'s glide or fling for another hand's move: whether
    /// that move must go after a step of the glide's this frame (one was
    /// under way, or its step was asked for and not yet seen).
    fn give_way(&mut self, surface: Surface) -> bool {
        let running = self.stop(surface);
        running || self.bars.get(&surface).is_some_and(|b| b.seen.get().asked.is_some())
    }
}

/// Another hand moving a list whose offset is watched (a chat opened, a
/// jump, a key, a reveal) stops its glide or fling, as the GPUI app's
/// `SmoothScroll` gives way to any move it didn't make (`scroll.rs`
/// `tick`). rune runs the poll, which asks for a running glide's step,
/// before the frame's handlers, and applies a reveal or a move to the end
/// before any offset asked for (rune 07c369b `runtime/frame.rs` 428, 459,
/// 592 to 601): the step would win. So a move made while a glide ran goes
/// as an offset, which rune applies after the step, or is held for the
/// next frame's poll, which asks for no step once the glide stopped.
impl Teams {
    /// `surface`'s list to its end at once (a chat opened).
    pub(crate) fn list_to_end_now(&mut self, surface: Surface, tx: &mut Tx) {
        let key = surface.key();
        let after_step = self.ui.scrollbars.give_way(surface);
        tx.scroll_to_bottom_instant(key.clone());
        if after_step {
            // After the step; a `stick_bottom` list follows its end again.
            tx.scroll_to_instant(key, 0.0, f32::MAX);
        }
    }

    /// `surface`'s list gliding to its end (jump to latest, a send).
    pub(crate) fn list_to_end(&mut self, surface: Surface, tx: &mut Tx) {
        let key = surface.key();
        if self.ui.scrollbars.give_way(surface) {
            self.hold_move(HeldMove::End(key), tx);
        } else {
            tx.scroll_to_bottom(key);
        }
    }

    /// Row `key` revealed in `surface`'s list, within the element keyed
    /// `scope` when given (`Tx::scroll_into_view_in`).
    pub(crate) fn reveal_in(&mut self, surface: Surface, scope: Option<String>, key: String, tx: &mut Tx) {
        if self.ui.scrollbars.give_way(surface) {
            self.hold_move(HeldMove::Reveal { scope, key }, tx);
            return;
        }
        match scope {
            Some(scope) => tx.scroll_into_view_in(scope, key),
            None => tx.scroll_into_view(key),
        }
    }

    fn hold_move(&mut self, held: HeldMove, tx: &mut Tx) {
        self.ui.scrollbars.held.push(held);
        tx.wake_after(Duration::ZERO);
    }

    /// The moves held from the last frame, asked for now.
    fn ask_held(&mut self, tx: &mut Tx) {
        for held in std::mem::take(&mut self.ui.scrollbars.held) {
            match held {
                HeldMove::Reveal { scope: Some(scope), key } => tx.scroll_into_view_in(scope, key),
                HeldMove::Reveal { scope: None, key } => tx.scroll_into_view(key),
                HeldMove::End(key) => tx.scroll_to_bottom(key),
            }
        }
    }

    /// Page Up, Page Down, Home or End while a glide or fling runs: rune
    /// pages the list as the key comes, then applies the step the poll
    /// asked for, so the glide would take the list back and go on. The
    /// glide stops and the list moves as rune pages it (90% of its height a
    /// page, `runtime/input/keys.rs` `page_to`), from where the step puts
    /// it, as an offset after the step. Whether the key was taken.
    pub(crate) fn page_gliding(&mut self, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
        use rune::Key::{End, Home, PageDown, PageUp};
        if !matches!(ev.key, PageUp | PageDown | Home | End) || ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
            return false;
        }
        let Some(surface) = self.ui.scrollbars.gliding().into_iter().next() else { return false };
        let Some(seen) = self.ui.scrollbars.get(surface).map(|b| b.seen.get()) else { return false };
        let Some(pos) = seen.pos else { return false };
        let (at, max, page) = (seen.asked.unwrap_or(pos.offset[1]), pos.max[1].max(0.0), pos.viewport[1] * 0.9);
        let to = match ev.key {
            PageUp => at - page,
            PageDown => at + page,
            Home => 0.0,
            _ => max,
        };
        self.ui.scrollbars.stop(surface);
        tx.scroll_to_y(surface.key(), to.clamp(0.0, max));
        tx.instant();
        true
    }
}

/// The thumb in a track as tall as its viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Thumb {
    top: f32,
    height: f32,
    /// How far the thumb's top travels.
    travel: f32,
    max: f32,
}

/// The thumb for a viewport `height` points tall scrolled `offset` of
/// `max`; none when it doesn't scroll. Whole points, so a thumb creeping
/// at a fraction of a point a frame (a slow autoscroll) doesn't shimmer.
fn geometry(height: f32, max: f32, offset: f32) -> Option<Thumb> {
    if height <= 0.0 || max <= 0.5 {
        return None;
    }
    let thumb = (height * height / (height + max)).max(THUMB_MIN_H).min(height);
    let travel = (height - thumb).max(0.0);
    let progress = (offset / max).clamp(0.0, 1.0);
    Some(Thumb { top: (travel * progress).round(), height: thumb.round(), travel, max })
}

/// How far down the content a thumb whose top is at `top` puts it.
fn offset_for_top(top: f32, thumb: &Thumb) -> f32 {
    if thumb.travel <= 0.0 {
        return 0.0;
    }
    thumb.max * (top / thumb.travel).clamp(0.0, 1.0)
}

/// The thumb's opacity: solid while hovered or dragged, else held after a
/// scroll `since` seconds ago, then faded.
fn opacity(since: Option<f64>, active: bool) -> f32 {
    if active {
        return 1.0;
    }
    let Some(elapsed) = since else { return 0.0 };
    if elapsed < HOLD {
        return 1.0;
    }
    (1.0 - (elapsed - HOLD) / FADE).clamp(0.0, 1.0) as f32
}

/// The thumb's rect in its track.
fn rect(thumb: &Thumb, width: f32) -> [f32; 4] {
    [TRACK_W - width - TRACK_INSET, thumb.top, width, thumb.height]
}

/// `viewport`, `surface`'s scroll viewport, reporting where it is
/// scrolled to into its scrollbar, and gliding under the wheel and
/// coasting after a swipe as the GPUI app's lists do (`smooth.rs`).
pub fn watch(s: &Teams, surface: Surface, viewport: El) -> El {
    let Some(bar) = s.ui.scrollbars.get(surface) else { return viewport };
    let width = if bar.active() { THUMB_W_ACTIVE } else { THUMB_W };
    let height = rune::memo::layout(&surface.key()).map_or(0.0, |r| r[3]);
    let window_h = window_height();
    let (seen, thumb, opacity, off_top) = (bar.seen.clone(), bar.thumb.clone(), bar.opacity.clone(), bar.off_top.clone());
    // The view runs again for a resize or a hover: the thumb is put where
    // it belongs now, as the next scroll would.
    let mut now = seen.get();
    (now.height, now.width) = (height, width);
    seen.set(now);
    if let Some(g) = bar.geometry() {
        thumb.set(rect(&g, width));
    }
    viewport
        .on_wheel(move |s: &mut Teams, e: WheelEvent, tx: &mut Tx| s.smooth_wheel(surface, &e, window_h, tx))
        .on_scroll_offset(move |at: ScrollPos| {
            let (by_hand, ..) = rune::scroll_watch_state();
            let before = seen.get();
            let scrolled = before.pos.is_some_and(|p| (at.offset[1] - p.offset[1]).abs() > 0.5 && (at.max[1] - p.max[1]).abs() <= 0.5);
            seen.set(Seen { pos: Some(at), scrolled: before.scrolled || scrolled, ..glide_saw(before, at, by_hand) });
            if let Some(g) = geometry(before.height, at.max[1], at.offset[1]) {
                thumb.set(rect(&g, before.width));
            }
            if scrolled {
                opacity.set(1.0);
            }
            off_top.set(if at.offset[1] > 1.0 { 1.0 } else { 0.0 });
        })
}

/// A hairline in `color` across the foot of the strip it is put in, over
/// `surface`'s list, shown while the list is scrolled more than a point
/// off its top (the GPUI app's settings title strip, `settings.rs`'s
/// `content_scrolled`). A live value, so scrolling runs no view.
pub fn scrolled_edge(s: &Teams, surface: Surface, color: rune::Color) -> Option<El> {
    let bar = s.ui.scrollbars.get(surface)?;
    Some(el().key(format!("{}-edge", surface.track_key())).pin(Some(0.0), None, Some(0.0), Some(0.0)).h(1.0).fill(color).live_opacity(&bar.off_top).inert())
}

/// `scroller`, a sideways scroll view inside `within`'s list (a code
/// block's), passing the wheel's up and down to that list's glide: rune
/// gives a delta to the nearest scroll view's handlers only, so without
/// this the list would step under it.
pub fn glides(within: Option<Surface>, scroller: El) -> El {
    let Some(surface) = within else { return scroller };
    let window_h = window_height();
    scroller.on_wheel(move |s: &mut Teams, e: WheelEvent, tx: &mut Tx| s.smooth_wheel(surface, &e, window_h, tx))
}

/// The window's height as laid out (either window's root), for how far a
/// fling may coast; the GPUI app's default window's before it is.
fn window_height() -> f32 {
    rune::memo::layout_size("root").or_else(|| rune::memo::layout_size("meeting-root")).map_or(760.0, |[_, h]| h)
}

/// What the glide learns from a viewport reporting `at` after `before`:
/// its own step landed (the offset it asked for), another hand moved the
/// list (`by_hand`, as rune says: the wheel, a key, a drag, a jump), or
/// the list moved with no hand on it (rows measured above the view, its
/// end followed), which the glide rides.
fn glide_saw(before: Seen, at: ScrollPos, by_hand: bool) -> Seen {
    let mut seen = Seen { asked: None, ..before };
    let Some(prev) = before.pos else { return seen };
    let moved = at.offset[1] - prev.offset[1];
    if moved.abs() <= 0.01 {
        return seen;
    }
    let ours = before.asked.is_some_and(|asked| (asked.clamp(0.0, at.max[1].max(0.0)) - at.offset[1]).abs() <= 0.5);
    if ours {
        return seen;
    }
    if by_hand {
        seen.moved = true;
    } else {
        seen.drift += moved;
    }
    seen
}

/// `surface`'s track over the right edge of the frame its viewport fills,
/// while the list scrolls: the thumb on it, the pointer over it showing
/// it, a drag of it scrolling.
pub fn track(s: &Teams, surface: Surface) -> Option<El> {
    let bar = s.ui.scrollbars.get(surface).filter(|b| b.scrollable)?;
    let t = Look::current();
    let active = bar.active();
    let width = if active { THUMB_W_ACTIVE } else { THUMB_W };
    // On the Kit's tokens (rune-kit has no scrollbar: gap G12): the thumb
    // its strong edge, under the pointer its faint ink over a track lit as
    // a hovered row is.
    let k = &t.kit;
    let color = if active { k.c.text_faint } else { k.c.border_strong };
    let key = surface.track_key();
    let thumb = el().key(format!("{key}-thumb")).radius(width / 2.0).fill(color).live_rect(&bar.thumb).live_opacity(&bar.opacity).inert();
    let track = el().key(key).pin(None, Some(0.0), Some(0.0), Some(0.0)).w(TRACK_W);
    let track = if active { track.fill(k.c.hover) } else { track };
    Some(
        track
            .child(thumb)
            .on_hover_change(move |s: &mut Teams, inside, _| s.scrollbar_hovered(surface, inside))
            .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.scrollbar_drag(surface, d, tx)),
    )
}

/// `viewport` in a frame (`frame`, sized as the viewport was in its
/// parent; the viewport fills it) with its scrollbar over its right edge.
pub fn framed(s: &Teams, surface: Surface, frame: El, viewport: El) -> El {
    frame.child(watch(s, surface, viewport)).children(track(s, surface))
}

impl Teams {
    fn scrollbar_hovered(&mut self, surface: Surface, inside: bool) {
        if let Some(bar) = self.ui.scrollbars.get_mut(surface) {
            bar.hovered = inside;
            if inside {
                bar.opacity.set(1.0);
            }
        }
    }

    /// A press on the track: on the thumb it is picked up where it was
    /// pressed; on the bare track the thumb is centred there and picked up
    /// by its middle. It follows the pointer until let go.
    fn scrollbar_drag(&mut self, surface: Surface, d: &mut Drag, tx: &mut Tx) {
        let Some(bar) = self.ui.scrollbars.get_mut(surface) else { return };
        let Some(thumb) = bar.geometry() else {
            bar.grab = None;
            return;
        };
        let y = d.start_y + d.dy;
        match d.phase {
            Phase::Down => {
                // The thumb takes the list from a glide or a fling.
                bar.smooth.stop();
                let on_thumb = y >= thumb.top && y <= thumb.top + thumb.height;
                let grab = if on_thumb { y - thumb.top } else { thumb.height / 2.0 };
                bar.grab = Some(grab);
                bar.opacity.set(1.0);
                if !on_thumb {
                    tx.scroll_to_y(surface.key(), offset_for_top(y - grab, &thumb));
                }
            }
            Phase::Move => {
                if let Some(grab) = bar.grab {
                    tx.scroll_to_y(surface.key(), offset_for_top(y - grab, &thumb));
                }
            }
            Phase::Up => bar.grab = None,
        }
    }

    /// The scrollbars' part of the poll at `t`: a scroll the viewports saw
    /// starts the hold; the thumbs' opacity follows the hold and the fade,
    /// the poll asked back for the fade's frames; a list that starts or
    /// stops scrolling gets or loses its track (whether the view changed).
    pub fn scrollbars_poll(&mut self, t: f64, tx: &mut Tx) -> bool {
        // A step asked for in an earlier frame that moved nothing was never
        // reported: this frame's are the ones still to come.
        for bar in self.ui.scrollbars.bars.values() {
            let mut seen = bar.seen.get();
            seen.asked = None;
            bar.seen.set(seen);
        }
        self.ask_held(tx);
        self.smooth_poll(t, tx);
        let mut changed = false;
        for bar in self.ui.scrollbars.bars.values_mut() {
            let mut seen = bar.seen.get();
            if seen.scrolled {
                seen.scrolled = false;
                bar.seen.set(seen);
                bar.last_scroll = Some(t);
            }
            let scrollable = seen.height > 0.0 && seen.pos.is_some_and(|p| p.max[1] > 0.5);
            if scrollable != bar.scrollable {
                bar.scrollable = scrollable;
                if !scrollable {
                    (bar.hovered, bar.grab) = (false, None);
                }
                changed = true;
            }
            let since = bar.last_scroll.map(|at| t - at);
            bar.opacity.set(opacity(since, bar.active()));
            if bar.active() {
                continue;
            }
            match since {
                // The hold needs no frames, only a wake as the fade begins.
                Some(elapsed) if elapsed < HOLD => tx.wake_after(Duration::from_secs_f64(HOLD - elapsed)),
                Some(elapsed) if elapsed < HOLD + FADE => tx.wake_after(Duration::ZERO),
                _ => {}
            }
        }
        changed
    }

    /// Where `surface`'s viewport is scrolled to, as last drawn.
    pub fn scroll_pos(&self, surface: Surface) -> Option<ScrollPos> {
        self.ui.scrollbars.get(surface).and_then(Bar::pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_rests_hidden_and_shows_held_then_fades_after_a_scroll() {
        assert_eq!(opacity(None, false), 0.0);
        assert_eq!(opacity(Some(0.0), false), 1.0);
        assert_eq!(opacity(Some(HOLD - 0.001), false), 1.0);
        let midway = opacity(Some(HOLD + FADE / 2.0), false);
        assert!((0.4..0.6).contains(&midway), "{midway}");
        assert_eq!(opacity(Some(HOLD + FADE), false), 0.0);
        assert_eq!(opacity(Some(HOLD + FADE * 10.0), true), 1.0, "hovered or dragged: solid");
        assert_eq!(opacity(None, true), 1.0);
    }

    #[test]
    fn the_thumb_maps_offsets_both_ways() {
        assert!(geometry(400.0, 0.0, 0.0).is_none(), "nothing to scroll");
        let g = geometry(400.0, 1200.0, 0.0).unwrap_or_else(|| panic!("scrolls"));
        assert_eq!((g.height, g.travel), (100.0, 300.0));
        let g = geometry(400.0, 1200.0, 600.0).unwrap_or_else(|| panic!("scrolls"));
        assert_eq!(g.top, 150.0);
        assert_eq!(offset_for_top(g.top, &g), 600.0);
        assert_eq!(offset_for_top(-9_999.0, &g), 0.0);
        assert_eq!(offset_for_top(9_999.0, &g), 1200.0);
        let g = geometry(400.0, 100_000.0, 0.0).unwrap_or_else(|| panic!("scrolls"));
        assert_eq!(g.height, THUMB_MIN_H);
        assert_eq!(rect(&g, THUMB_W), [TRACK_W - THUMB_W - TRACK_INSET, 0.0, THUMB_W, THUMB_MIN_H]);
    }
}
