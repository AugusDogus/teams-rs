//! Rune-kit draws and animates the scrollbars and handles thumb drags.
//! The app watches the same viewports for wheel glide, trackpad momentum,
//! middle-click autoscroll and the transcript's date label. A bare track
//! press jumps to the pointer even when the Linux default is paging.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use rune::{Drag, El, Live, Phase, ScrollPos, Tx, WheelEvent, el};
use rune_kit::{ScrollBar, ScrollBarStyle};
use rune_kit::headless::scroll_bar::{offset_along, thumb_along, track_length};

use crate::look::Look;
use crate::smooth::{Smooth, View};
use crate::state::{Pane, Teams};

// Shared with the kit style below so track clicks match the rendered thumb.
const INSET: f32 = 2.0;
const MIN_THUMB: f32 = 24.0;
/// Keep the transcript date visible as long as the overlay thumb.
const HOLD: Duration = Duration::from_millis(750);

/// A list whose offset is watched: for its overlay scrollbar, its
/// middle-click autoscroll and its wheel's glide.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Sidebar,
    Activity,
    MembersPanel,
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
            Plain::Recordings => "recordings-scroll",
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
    const ALL: [Surface; 16] = [
        Surface::Sidebar,
        Surface::Activity,
        Surface::MembersPanel,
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
            Surface::MembersPanel => "members-panel-list".into(),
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
}

/// What the viewport last reported, shared with its `on_scroll_offset`
/// (which can't reach the state) and read by the poll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seen {
    pos: Option<ScrollPos>,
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
    /// The kit keeps its fade private. Pulse the date on the same scroll.
    pub(crate) day: Live<f32>,
    /// Its wheel glide and trackpad momentum.
    smooth: Smooth,
    /// 1 while the list is scrolled more than a point off its top, else 0:
    /// the opacity of an edge under what sits over it ([`scrolled_edge`]).
    off_top: Live<f32>,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar { seen: Rc::default(), day: Live::new(0.0), smooth: Smooth::default(), off_top: Live::new(0.0) }
    }
}

impl Bar {
    /// Where its viewport is scrolled to, as last drawn.
    pub fn pos(&self) -> Option<ScrollPos> {
        self.seen.get().pos
    }
}

/// Every surface's scrollbar.
pub struct Scrollbars {
    bars: HashMap<Surface, Bar>,
}

impl Default for Scrollbars {
    fn default() -> Scrollbars {
        let plain = Plain::ALL.into_iter().map(Surface::Plain);
        Scrollbars { bars: Surface::ALL.into_iter().chain(plain).map(|s| (s, Bar::default())).collect() }
    }
}

impl Scrollbars {
    pub fn get(&self, surface: Surface) -> Option<&Bar> {
        self.bars.get(&surface)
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
        let previous = seen.asked.replace(to);
        bar.seen.set(seen);
        if let Surface::Transcript(_) = surface && let Some(pos) = seen.pos {
            // The patched runtime carries row measurements through a relative
            // jump. Consecutive requests in the same frame accumulate there.
            if option_env!("TEAMS_RUNE_RELATIVE_ANCHORS").is_some() {
                let from = previous.unwrap_or(pos.offset[1]);
                tx.scroll_by_f64(surface.key(), None, Some(f64::from(to) - f64::from(from)));
                return;
            }
            // A step can mount taller rows or land after a page was prepended.
            // Keep the displacement relative to the last drawn row, even for
            // several wheel events before the next frame.
            let dy = to - pos.offset[1];
            let list = format!("{}/messages", surface.key());
            tx.read_anchor(list.clone(), move |_: &mut Teams, anchor, tx| {
                tx.live_only();
                if let Some((key, y)) = anchor {
                    tx.scroll_key_to(format!("{list}/{key}"), y - dy);
                } else {
                    tx.scroll_to_instant(surface.key(), 0.0, to);
                }
            });
        } else {
            tx.scroll_to_instant(surface.key(), 0.0, to);
        }
    }

    /// The lists whose glide or fling is under way.
    pub(crate) fn gliding(&self) -> Vec<Surface> {
        self.bars.iter().filter(|(_, b)| b.smooth.running()).map(|(s, _)| *s).collect()
    }

    /// Whether `surface` is currently in a wheel glide or fling.
    pub(crate) fn is_gliding(&self, surface: Surface) -> bool {
        self.bars.get(&surface).is_some_and(|b| b.smooth.running())
    }

    /// Pulse the floating day pill on a hand scroll that also triggers a view rebuild.
    pub(crate) fn pulse_day(&self, surface: Surface) {
        if let Some(bar) = self.bars.get(&surface) {
            bar.day.pulse(1.0, 0.0, HOLD);
        }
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
/// before the frame's handlers, and applies reveals and bottom requests
/// before offsets (`runtime/scroll/requests.rs`). If a step is pending,
/// put the new destination in the same offset queue after it.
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
        if let Surface::Transcript(pane) = surface {
            self.cancel_scroll_jump(pane);
        }
        let key = surface.key();
        if self.ui.scrollbars.give_way(surface) {
            tx.scroll_to_y(key, f32::MAX);
        } else {
            tx.scroll_to_bottom(key);
        }
    }

    /// Row `key` revealed in `surface`'s list, within the element keyed
    /// `scope` when given (`Tx::scroll_into_view_in`).
    pub(crate) fn reveal_in(&mut self, surface: Surface, scope: Option<String>, key: String, tx: &mut Tx) {
        if self.ui.scrollbars.give_way(surface) {
            let path = match scope {
                Some(scope) if surface == Surface::Sidebar => format!("{scope}/sidebar-rows/{key}"),
                Some(scope) => format!("{scope}/{key}"),
                None => key,
            };
            tx.scroll_key_to(path, 0.0);
            return;
        }
        match scope {
            Some(scope) => tx.scroll_into_view_in(scope, key),
            None => tx.scroll_into_view(key),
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

/// Keep the scroll observer on the viewport so it also sees movement from
/// the kit scrollbar, keyboard navigation and programmatic jumps.
pub fn watch(s: &Teams, surface: Surface, viewport: El) -> El {
    let Some(bar) = s.ui.scrollbars.get(surface) else { return viewport };
    let (seen, off_top, day) = (bar.seen.clone(), bar.off_top.clone(), bar.day.clone());
    glides(Some(surface), viewport).chain_scroll_offset(move |at: ScrollPos| {
        let (by_hand, instant, _) = rune::scroll_watch_state();
        let before = seen.get();
        seen.set(Seen { pos: Some(at), ..glide_saw(surface, before, at, by_hand) });
        if matches!(surface, Surface::Transcript(_)) && by_hand && !instant {
            day.pulse(1.0, 0.0, HOLD);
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
    Some(el().key(format!("{}-bar-edge", surface.key())).pin(Some(0.0), None, Some(0.0), Some(0.0)).h(1.0).fill(color).live_opacity(&bar.off_top).inert())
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
fn glide_saw(surface: Surface, before: Seen, at: ScrollPos, by_hand: bool) -> Seen {
    let mut seen = Seen { asked: None, ..before };
    let Some(prev) = before.pos else { return seen };
    if let Surface::Transcript(_) = surface
        && let Some(asked) = before.asked
        && at.source == rune::ScrollSource::Programmatic
        && at.max[1] != prev.max[1]
    {
        // The anchor carried us by this much in addition to our step.
        // Content added below the anchor changes the maximum alone.
        seen.drift += at.offset[1] - asked;
        return seen;
    }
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

/// Add the styled bar to a watched viewport. The kit handles thumb drags.
/// The kit pages on Linux and passes clicks through while fading in, so
/// place a jump target behind the thumb using the kit's own geometry.
pub fn framed(s: &Teams, surface: Surface, frame: El, viewport: El) -> El {
    let style = ScrollBarStyle::from_kit(&Look::current().kit).track_inset(INSET).min_thumb(MIN_THUMB).hold(HOLD).thumb_only();
    let strip = style.strip();
    let hit = Live::new([0.0; 4]);
    let target = el().key("jump-track").absolute(0.0, 0.0).live_rect(&hit).a11y_hidden()
        .wheel_scrolls(surface.key())
        .on_drag(move |s: &mut Teams, d, tx| s.jump_track(surface, d, tx));
    let rect = hit.clone();
    let viewport = watch(s, surface, viewport).chain_scroll_offset(move |at| {
        let [w, h] = at.drawn;
        let (len, shows) = track_length(h, at.max[1], 0.0, INSET, 0.0, 0.0, MIN_THUMB);
        let left = if at.direction == rune::Direction::Rtl { 0.0 } else { w - strip };
        rect.set(if shows { [left, INSET, strip, len] } else { [0.0; 4] });
    });
    // The kit handles visible thumb presses. Stop an in-flight glide
    // before the first drag movement, including a press held still.
    let area = viewport.scroll_bar_styled(style).child(target).on_any_press(move |s: &mut Teams, button, p, tx| {
        tx.live_only();
        let [x, y, w, h] = hit.get();
        if button == rune::PointerButton::Primary && (x..x + w).contains(&p.x) && (y..y + h).contains(&p.y) {
            s.ui.scrollbars.stop(surface);
        }
    });
    // The bar is a sibling of the viewport. Route its wheel through the same glide.
    frame.child(glides(Some(surface), area))
}

impl Teams {
    fn jump_track(&mut self, surface: Surface, d: &mut Drag, tx: &mut Tx) {
        tx.live_only();
        let Some(mut pos) = self.scroll_pos(surface) else { return };
        pos.viewport = pos.drawn;
        let len = pos.viewport[1] - 2.0 * INSET;
        match d.phase {
            Phase::Down => {
                let thumb = thumb_along(pos, len, MIN_THUMB, 1, 0.0);
                // A press before the hover animation settles can catch
                // the thumb here too. Preserve its grab point in that case.
                if thumb.contains(d.y) {
                    d.data = d.y - thumb.offset;
                    return;
                }
                d.data = thumb.length / 2.0;
            }
            Phase::Move => {}
            Phase::Up => return,
        }
        let to = offset_along(pos, len, d.y - d.data, MIN_THUMB, 1, 0.0);
        tx.scroll_bar_to(surface.key(), pos.offset[0], to);
    }

    pub fn scrollbars_poll(&mut self, t: f64, tx: &mut Tx) {
        // Input can queue the first step before this poll, with no viewport
        // report in between. Keep its target so we only add the difference.
        // After the glide, discard any unreported step that moved nothing.
        for bar in self.ui.scrollbars.bars.values() {
            if bar.smooth.running() {
                continue;
            }
            let mut seen = bar.seen.get();
            seen.asked = None;
            bar.seen.set(seen);
        }
        self.smooth_poll(t, tx);
    }

    /// Where `surface`'s viewport is scrolled to, as last drawn.
    pub fn scroll_pos(&self, surface: Surface) -> Option<ScrollPos> {
        self.ui.scrollbars.get(surface).and_then(Bar::pos)
    }
}
