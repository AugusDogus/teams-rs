//! The app's two windows: the main one, and the meeting's own (the GPUI
//! app's `CallWindow`), which rune runs beside it with a state of its own
//! over the same model (`host.rs`). `run` adds the meeting window to the
//! app, its state made as the app starts and its window when a call first
//! opens in it; each window's poll draws what the other changed, told by a
//! wake (`Teams::heard_sibling`, `Teams::tell_sibling`).
//!
//! Closing the main window while a call is up keeps the app running, its
//! window hidden, until the call ends, as the GPUI app's main window stays
//! for its call: a call drawn in the main window moves to the meeting's.
//! Closing the meeting window leaves the call (or cancels its pre-join
//! screen), as the GPUI app's close button on it does. The notifier, the
//! push channel and the launcher badge are the main window's: the meeting
//! window asks it (`Teams::in_main`).

use std::cell::{Cell, RefCell};

use rune::{AppHandle, Tx};

use crate::host::Win;
use crate::state::Teams;

/// The app's windows, as the model knows them.
#[derive(Default)]
pub struct Windows {
    /// The main window's handle (none headless).
    pub main: Option<AppHandle<Teams>>,
    /// The meeting's window, when the app has one: the one `run` adds, or
    /// a test's second runtime.
    pub meeting: Option<WindowLink>,
    /// By [`Win`]: whether it has the keyboard focus.
    pub focused: [bool; Win::COUNT],
    /// The main window was closed while a call was up: the app goes on
    /// until the call ends, then quits.
    pub main_closed: bool,
}

/// The meeting window, from the main one.
#[derive(Default)]
pub struct WindowLink {
    /// Its handle (none in tests, which run it in a runtime of their own).
    pub handle: Option<AppHandle<Teams>>,
    /// Whether it was asked to show (and not hidden or closed since).
    pub shown: bool,
    /// Whether it was opened once: its window is made the first time it
    /// shows (its state was handed to it as the app started), and it is
    /// woken from then on.
    pub made: bool,
}

impl Windows {
    /// Window `win`'s handle, once it exists.
    pub fn handle(&self, win: Win) -> Option<&AppHandle<Teams>> {
        match win {
            Win::Main => self.main.as_ref(),
            Win::Meeting => self.meeting.as_ref().filter(|l| l.made).and_then(|l| l.handle.as_ref()),
        }
    }
}

/// What a window knows of the one beside it.
#[derive(Default)]
pub struct Sibling {
    /// The other window's changes as of this one's last poll.
    pub heard: u64,
    /// This window's writes as of the last it told the other of (or let
    /// go: a poll's that changed nothing drawn).
    pub told: Cell<u64>,
}

/// What `run` made, between it and the windows' states: rune builds each
/// window's state itself, on the UI thread, every window's as the event
/// loop starts (the meeting window's too, hidden until a call opens it),
/// the main window's first.
#[derive(Default)]
struct Made {
    /// The main window's handle and the meeting window's, for the main
    /// window's state (whatever a scene put there) to take as it sets up.
    handles: Option<(AppHandle<Teams>, AppHandle<Teams>)>,
    /// The meeting window's state, handed over as the main window sets up,
    /// for that window's init, which rune runs straight after.
    handoff: Option<Teams>,
}

thread_local! {
    static MADE: RefCell<Made> = RefCell::default();
}

/// `run`'s windows: the main one's handle and the meeting's.
pub fn made(main: AppHandle<Teams>, meeting: AppHandle<Teams>) {
    MADE.with(|made| made.borrow_mut().handles = Some((main, meeting)));
}

/// The meeting window's first state, as the main window handed it over
/// (`Teams::take_windows`); a window of its own over an empty model when
/// nothing was (a headless run of the meeting window alone, whose scene
/// puts what it draws).
pub fn first_meeting_state() -> Teams {
    MADE.with(|made| made.borrow_mut().handoff.take()).unwrap_or_else(|| crate::scenes::no_cache().into_meeting_window())
}

/// A handle on no running window: the meeting window's results for a
/// scene's or a test's state, which runs in a runtime driven by hand.
pub fn unattached() -> AppHandle<Teams> {
    rune::App::new(crate::meeting_spec()).handle()
}

impl Teams {
    /// A window's `AppSpec::setup`, with its wake: the call's video wakes
    /// it while the call is drawn there, and the main window takes the
    /// windows `run` made.
    pub fn window_setup(&mut self, wake: rune::Waker) {
        self.call_setup(wake);
        if self.m.win() == Win::Main {
            self.take_windows();
        }
    }

    /// The main window sets up: it takes the windows `run` made into its
    /// state, and hands the meeting window its state over the same model,
    /// for rune builds that one as the app starts, not as it first shows.
    /// A call a scene put in the meeting window opens it.
    pub fn take_windows(&mut self) {
        let Some((main, meeting)) = MADE.with(|made| made.borrow().handles.clone()) else { return };
        let state = self.meeting_sibling(meeting.clone());
        MADE.with(|made| made.borrow_mut().handoff = Some(state));
        {
            let mut m = self.m.write();
            m.windows.main = Some(main);
            if m.windows.meeting.as_ref().is_none_or(|l| l.handle.is_none()) {
                m.windows.meeting = Some(WindowLink { handle: Some(meeting), shown: false, made: false });
            }
        }
        if self.call_shown() && self.m.read().call.home == Win::Meeting {
            self.show_meeting_window();
        }
    }

    /// This window's state as the meeting window's: its own handle on the
    /// model.
    pub fn into_meeting_window(mut self) -> Teams {
        self.m = self.m.for_window(Win::Meeting);
        self
    }

    /// The meeting window's state beside this, the main window's: a handle
    /// on the same model, a window's own state, services reaching the
    /// network as these do, its results coming back through `app` (the
    /// meeting window's), and a clock reading as this one's does.
    pub fn meeting_sibling(&self, app: AppHandle<Teams>) -> Teams {
        let ui = {
            let m = self.m.read();
            crate::state::WinUi::fresh(&m.prefs, &self.svc.cache)
        };
        let mut sibling = Teams { m: self.m.for_window(Win::Meeting), ui, svc: self.svc.sibling(app) };
        sibling.ui.clock = self.ui.clock.continued();
        // Motion reduced at start (`TEAMS_REDUCED_MOTION`) is reduced in
        // this window too.
        sibling.ui.shell.reduced_motion = self.ui.shell.reduced_motion;
        sibling
    }

    /// Show the meeting window.
    pub(crate) fn show_meeting_window(&mut self) {
        let mut m = self.m.write();
        let Some(link) = m.windows.meeting.as_mut() else { return };
        link.shown = true;
        if let Some(app) = &link.handle {
            link.made = true;
            app.open();
        }
    }

    /// The main window's poll: a meeting window that couldn't be made (no
    /// display, no GPU for it) leaves the call in the main window, brought
    /// back if it was closed, as the GPUI app's `open_call_window` falls
    /// back to a window the user sees. Whether it did.
    pub fn meeting_window_failed(&mut self) -> bool {
        if self.m.win() != Win::Main || !self.call_shown() || self.m.read().call.home != Win::Meeting {
            return false;
        }
        let error = self.m.read().windows.meeting.as_ref().filter(|l| l.made).and_then(|l| l.handle.as_ref()).and_then(|h| h.window_error());
        let Some(error) = error else { return false };
        log::warn!("meeting window: {error}; showing the call in the main window");
        let reopen = {
            let mut m = self.m.write();
            if let Some(link) = m.windows.meeting.as_mut() {
                link.shown = false;
            }
            m.call.home = Win::Main;
            // Closed during the call, the main window comes back to show it.
            std::mem::take(&mut m.windows.main_closed).then(|| m.windows.main.clone()).flatten()
        };
        if let Some(main) = reopen {
            main.open();
        }
        true
    }

    /// Hide the meeting window (the call it showed has gone).
    pub(crate) fn hide_meeting_window(&mut self) {
        let mut m = self.m.write();
        let Some(link) = m.windows.meeting.as_mut().filter(|l| l.shown) else { return };
        link.shown = false;
        if let Some(app) = &link.handle {
            app.hide();
        }
    }

    /// Run `f` in the main window, on its next turn: the meeting window
    /// asks it what is the main window's (nowhere in a test's meeting
    /// runtime, which has no main handle).
    pub fn in_main(&self, f: impl FnOnce(&mut Teams, &mut Tx) + Send + 'static) {
        if let Some(main) = self.m.read().windows.main.clone() {
            main.update(f);
        }
    }

    /// The poll's start: whether the other window changed what this one
    /// draws since it last looked.
    pub fn heard_sibling(&mut self) -> bool {
        let changes = self.m.changes_by(self.m.win().other());
        std::mem::replace(&mut self.ui.sibling.heard, changes) != changes
    }

    /// This window changed the model (in a handler, an update, a poll that
    /// changed what it draws): the other window is told, and woken to draw
    /// it. Called from the view, so a handler's change goes out with the
    /// frame that draws it, and from the poll, at its start for the
    /// updates run since (rune runs them before the frame, whose poll
    /// comes ahead of the view) and at its end for its own changes.
    pub fn tell_sibling(&self) {
        let me = self.m.win();
        let mine = self.m.writes_by(me);
        if self.ui.sibling.told.replace(mine) == mine {
            return;
        }
        self.m.announce();
        if let Some(other) = self.m.read().windows.handle(me.other()) {
            other.wake();
        }
    }

    /// The poll's end: what it changed goes to the other window, what it
    /// only looked at doesn't; and with the main window closed, the app
    /// quits once no call is up.
    pub fn after_poll(&mut self, changed: bool, tx: &mut Tx) {
        if changed {
            self.tell_sibling();
        } else {
            self.ui.sibling.told.set(self.m.writes_by(self.m.win()));
        }
        if self.m.read().windows.main_closed && !self.call_shown() {
            log::info!("the call has ended with the main window closed: quitting");
            tx.quit();
        }
    }
}

/// The main window's close button. With a call up the app goes on, its
/// window hidden (rune keeps it running), until the call ends; a call
/// drawn in the main window moves to the meeting's. Otherwise the app
/// quits, as it always has.
pub fn main_closed(s: &mut Teams, tx: &mut Tx) {
    if !s.call_shown() || s.m.read().windows.meeting.is_none() {
        return tx.quit();
    }
    #[cfg(not(target_arch = "wasm32"))]
    s.remember_window(tx, true);
    log::info!("main window closed during a call: running on until it ends");
    s.m.write().windows.main_closed = true;
    if s.m.read().call.home == Win::Main {
        s.move_call(Win::Meeting);
    }
}

/// The meeting window's close button, as the GPUI app's on the window it
/// gives a call (`CloseAction::EndCall`, `CancelPrejoin`): the call drawn
/// there is left, or its pre-join screen cancelled, and the window hides
/// with it (`call_left_window`).
pub fn meeting_closed(s: &mut Teams, _tx: &mut Tx) {
    if let Some(link) = s.m.write().windows.meeting.as_mut() {
        link.shown = false;
    }
    if !s.call_drawn_here() {
        return;
    }
    if s.m.read().call.call.is_some() {
        s.end_call();
    } else {
        s.cancel_prejoin();
    }
}
