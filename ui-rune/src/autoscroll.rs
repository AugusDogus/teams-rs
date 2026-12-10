//! Middle-click autoscroll, as the GPUI app's (`src/ui/autoscroll.rs`,
//! Chromium's on Linux, after blink's `AutoscrollController`): a middle
//! press on a list anchors a session there; past 15 points from the
//! anchor the list moves at `|offset|^2.2 * 0.000008 * 5000` points a
//! second (about 30 at 20 points out, 1000 at 100), the way the pointer
//! is from the anchor. Held and dragged out of the dead zone, it ends on
//! release; released still inside it, it stays on (sticky) until the next
//! press of any button, which it takes. Chromium's cursors show it: the
//! all-scroll one in the dead zone, n-resize or s-resize while moving,
//! drawn from PNGs (rune has no such shapes; `Cursor::Image`), on a layer
//! over the window while the session runs.
//!
//! The list's offset comes from its scrollbar's watch (`scrollbar.rs`),
//! and the poll moves it each frame through `Tx::scroll_to_y`, a whole
//! point at a time with the fraction kept, and never by more than 1.25
//! typical frames' worth (a late frame delays, it doesn't jump). On lists
//! of selectable text (the transcript, the text viewer, an event's
//! invitation) the column inside the viewport is a [`text_column`]: rune
//! routes a primary press on selectable text to its nearest ancestor with
//! any primary handler (`runtime/input/hit.rs` `primary_target`), and the
//! viewport's drag handler, which takes the middle button, would end drag
//! selection there (`runtime/input/pointer.rs` `pointer_down`); the
//! column's press handler, which isn't a drag, is met first.
//!
//! A middle click on a message's link (`html_view::middle` says which the
//! pointer is over) opens it, as the GPUI app's `on_link` takes a middle
//! release: pressed on the link and released on it inside the dead zone,
//! it opens the link and leaves no session. (The GPUI app's list starts
//! its session on the press as well, so that click left it sticky after
//! the link opened, taking the next press; a browser's middle click on a
//! link starts none.)

use std::time::Duration;

use rune::{Cursor, CursorImage, Drag, El, Phase, PointerButton, PointerEvent, Tx, el};

use crate::scrollbar::Surface;
use crate::state::Teams;

/// Chromium's `kNoMiddleClickAutoscrollRadius`.
pub const DEAD_ZONE: f32 = 15.0;
/// A frame that would move the list this little or less moves it not at
/// all (Chromium's `kMinInertialScrollDelta`).
const MIN_FRAME_DELTA: f32 = 0.1;
/// blink's `kExponent` and `kMultiplier`, and `FixedVelocityCurve`'s
/// per-second scale.
const EXPONENT: f32 = 2.2;
const MULTIPLIER: f32 = 0.000008;
const PER_SECOND: f32 = 5000.0;
/// A tick moves by at most this many typical frames.
const MAX_STEP_FRAMES: f32 = 1.25;

const ALL_SCROLL: CursorImage = CursorImage::png(include_bytes!("../assets/cursors/all-scroll.png"), [16.0, 16.0]);
const N_RESIZE: CursorImage = CursorImage::png(include_bytes!("../assets/cursors/n-resize.png"), [16.0, 16.0]);
const S_RESIZE: CursorImage = CursorImage::png(include_bytes!("../assets/cursors/s-resize.png"), [16.0, 16.0]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// Pressed, the pointer not yet out of the dead zone.
    Initial,
    /// Pressed and moved out: ends on release.
    Holding,
    /// Released without moving: on until the next press.
    Toggled,
}

/// Which way the list is moving, as its cursor shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heading {
    Still,
    Up,
    Down,
}

/// A session running.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub surface: Surface,
    /// Where the press landed and where the pointer is, in window points.
    anchor: (f32, f32),
    pointer: (f32, f32),
    mode: Mode,
    /// The exact offset scrolled to and the whole point last handed to the
    /// list: while the list is still there, the fraction carries on.
    exact: Option<(f32, f32)>,
    /// The poll clock at the last tick, and the typical frame's length.
    last_tick: Option<f64>,
    period: Option<f32>,
    /// The message's link the press landed on, which a click opens.
    link: Option<String>,
}

impl Session {
    fn new(surface: Surface, at: (f32, f32)) -> Session {
        Session { surface, anchor: at, pointer: at, mode: Mode::Initial, exact: None, last_tick: None, period: None, link: None }
    }

    /// Points a second, positive moving the content up (the pointer under
    /// the anchor).
    fn velocity(&self) -> f32 {
        speed(self.pointer.1 - self.anchor.1)
    }

    pub fn heading(&self) -> Heading {
        let v = self.velocity();
        if v > 0.0 {
            Heading::Down
        } else if v < 0.0 {
            Heading::Up
        } else {
            Heading::Still
        }
    }

    pub fn held(&self) -> bool {
        self.mode != Mode::Toggled
    }

    fn moved(&mut self, to: (f32, f32)) {
        self.pointer = to;
        if self.mode == Mode::Initial && self.velocity() != 0.0 {
            self.mode = Mode::Holding;
        }
    }

    /// The middle button came up: whether the session is over (a drag),
    /// else it stays on.
    fn released(&mut self) -> bool {
        match self.mode {
            Mode::Initial => {
                self.mode = Mode::Toggled;
                false
            }
            Mode::Holding => true,
            Mode::Toggled => false,
        }
    }
}

/// The signed speed, points a second, for a pointer `distance` points from
/// the anchor: Chromium's dead zone, then its curve.
pub fn speed(distance: f32) -> f32 {
    if distance.abs() <= DEAD_ZONE {
        return 0.0;
    }
    distance.abs().powf(EXPONENT) * MULTIPLIER * PER_SECOND * distance.signum()
}

/// Fold `dt` into the typical frame and give the step to take: `dt`
/// itself for an ordinary frame, at most 1.25 typical ones for a late one.
fn paced_step(period: &mut Option<f32>, dt: f32) -> f32 {
    let Some(p) = *period else {
        *period = Some(dt);
        return dt;
    };
    let step = dt.min(p * MAX_STEP_FRAMES);
    if dt <= p * MAX_STEP_FRAMES {
        *period = Some(p * 0.9 + dt * 0.1);
    }
    step
}

/// The cursor for `heading`.
fn cursor(heading: Heading) -> Cursor {
    Cursor::Image(match heading {
        Heading::Still => ALL_SCROLL,
        Heading::Up => N_RESIZE,
        Heading::Down => S_RESIZE,
    })
}

/// `viewport`, `surface`'s, taking a middle press to start a session at
/// it (a primary press passes as before: the handler leaves it). While
/// its session is held it has the session's cursor, the held button's
/// drag being its own.
pub fn on_middle(s: &Teams, surface: Surface, viewport: El) -> El {
    let origin = rune::memo::window_layout(&surface.key()).map(|[x, y, ..]| (x, y));
    let viewport = match s.ui.autoscroll.as_ref().filter(|a| a.surface == surface && a.held()) {
        Some(session) => viewport.cursor(cursor(session.heading())),
        None => viewport,
    };
    viewport.pointer_buttons([PointerButton::Middle]).on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
        if tx.button() != PointerButton::Middle {
            return;
        }
        let Some((x0, y0)) = origin else { return };
        let at = (x0 + d.start_x + d.dx, y0 + d.start_y + d.dy);
        match d.phase {
            Phase::Down => s.start_autoscroll(surface, at),
            Phase::Move => s.autoscroll_moved(at, tx),
            Phase::Up => s.autoscroll_released(at, tx),
        }
    })
}

/// `column`, the selectable text just inside a viewport that takes middle
/// presses ([`on_middle`]): a primary press on its text stops here (a press
/// handler that does nothing and runs no view), short of the viewport's
/// drag, so dragging over the text still selects it.
pub fn text_column(column: El) -> El {
    // (Not a control: the arrow over it, the I-beam over its text.)
    column.on_press_tx(|_: &mut Teams, tx: &mut Tx| tx.live_only()).cursor(rune::Cursor::Default)
}

/// The layer over the window while a session runs: its cursor, the
/// pointer feeding it, and the press that ends a sticky one.
pub fn overlay(s: &Teams) -> Option<El> {
    let session = s.ui.autoscroll.as_ref()?;
    Some(
        el().key("autoscroll-cursor")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .cursor(cursor(session.heading()))
            .on_pointer_move_local(|s: &mut Teams, p: PointerEvent, tx: &mut Tx| s.autoscroll_moved((p.window_x, p.window_y), tx))
            .pointer_buttons([PointerButton::Middle])
            .on_press(|s: &mut Teams| s.end_sticky_autoscroll())
            .on_secondary_press(|s: &mut Teams, _, _| s.end_sticky_autoscroll()),
    )
}

impl Teams {
    fn start_autoscroll(&mut self, surface: Surface, at: (f32, f32)) {
        let link = match surface {
            Surface::Transcript(pane) => self.link_under(pane, at),
            _ => None,
        };
        // It moves the list from here: a glide or fling on it stops.
        self.ui.scrollbars.stop(surface);
        self.ui.autoscroll = Some(Session { link, ..Session::new(surface, at) });
    }

    /// The pointer moved during a session: the view runs again only when
    /// the cursor changes.
    fn autoscroll_moved(&mut self, to: (f32, f32), tx: &mut Tx) {
        let Some(session) = self.ui.autoscroll.as_mut() else { return tx.live_only() };
        let before = session.heading();
        session.moved(to);
        if session.heading() == before {
            tx.live_only();
        }
        // The poll moves the list from here.
        tx.wake_after(Duration::ZERO);
    }

    /// The middle button came up at `at`: a drag is over, a click stays on,
    /// unless it was a click on a message's link, which opens it instead.
    fn autoscroll_released(&mut self, at: (f32, f32), tx: &mut Tx) {
        let Some(session) = self.ui.autoscroll.as_mut() else { return };
        let clicked = (session.mode == Mode::Initial).then(|| session.link.take()).flatten();
        let surface = session.surface;
        if session.released() {
            self.ui.autoscroll = None;
            return;
        }
        let Some(href) = clicked else { return };
        if let Surface::Transcript(pane) = surface
            && self.link_under(pane, at).as_deref() == Some(href.as_str())
        {
            self.ui.autoscroll = None;
            self.open_link(&href, tx);
        }
    }

    /// A press during a sticky session ends it (and is taken).
    fn end_sticky_autoscroll(&mut self) {
        if self.ui.autoscroll.as_ref().is_some_and(|a| !a.held()) {
            self.ui.autoscroll = None;
        }
    }

    /// The session's part of the poll at `t`: the list moved by the speed
    /// for the frame, the next frame asked for while it moves.
    pub fn autoscroll_poll(&mut self, t: f64, tx: &mut Tx) {
        let Some(session) = self.ui.autoscroll.as_ref() else { return };
        let surface = session.surface;
        let pos = self.scroll_pos(surface);
        let Some(session) = self.ui.autoscroll.as_mut() else { return };
        let dt = session.last_tick.map_or(0.0, |at| (t - at).clamp(0.0, 0.1) as f32);
        session.last_tick = Some(t);
        let v = session.velocity();
        if v == 0.0 {
            return;
        }
        tx.wake_after(Duration::ZERO);
        let Some(pos) = pos.filter(|_| dt > 0.0) else { return };
        let dt = paced_step(&mut session.period, dt);
        if (v * dt).abs() <= MIN_FRAME_DELTA {
            return;
        }
        let (offset, max) = (pos.offset[1], pos.max[1].max(0.0));
        let exact = match session.exact {
            Some((exact, applied)) if (applied - offset).abs() < 0.5 => exact,
            _ => offset,
        };
        let exact = (exact + v * dt).clamp(0.0, max);
        let applied = exact.round();
        session.exact = Some((exact, applied));
        if (applied - offset).abs() >= 0.5 {
            // Ahead of the glides' part of the poll: a wheel's glide begun
            // meanwhile gives way to the autoscroll.
            self.ui.scrollbars.stop(surface);
            tx.scroll_to_y(surface.key(), applied);
        }
    }

    /// Whether a session runs (tests).
    pub fn autoscrolling(&self) -> Option<&Session> {
        self.ui.autoscroll.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_follows_chromiums_curve() {
        assert_eq!(speed(0.0), 0.0);
        assert_eq!(speed(15.0), 0.0);
        assert_eq!(speed(-15.0), 0.0);
        assert!((speed(16.0) - 17.9).abs() < 0.5, "{}", speed(16.0));
        assert!((speed(100.0) - 1004.8).abs() < 1.0, "{}", speed(100.0));
        assert!((speed(200.0) - 4617.0).abs() < 5.0, "{}", speed(200.0));
        assert_eq!(speed(-100.0), -speed(100.0));
    }

    #[test]
    fn a_release_in_the_dead_zone_stays_on_and_a_drag_ends() {
        let mut a = Session::new(Surface::Sidebar, (100.0, 100.0));
        a.moved((104.0, 110.0));
        assert!(!a.released(), "still inside the dead zone: sticky");
        assert!(!a.held());
        let mut b = Session::new(Surface::Sidebar, (100.0, 100.0));
        b.moved((100.0, 160.0));
        b.moved((100.0, 100.0));
        assert!(b.released(), "out of the dead zone once while held: a drag, over on release");
    }

    #[test]
    fn a_late_frame_is_capped_instead_of_catching_up() {
        let mut period = None;
        let f = 1.0 / 60.0;
        for _ in 0..20 {
            assert!((paced_step(&mut period, f) - f).abs() < 1e-6);
        }
        let step = paced_step(&mut period, 2.0 * f);
        assert!((step - 1.25 * f).abs() < 1e-6, "{step}");
        assert!((period.unwrap_or_default() - f).abs() < 1e-4);
    }
}
