//! A call in the meeting's own window, as the GPUI app's `CallWindow`
//! (`src/ui/app.rs`) and `open_call_window` (`calls.rs`) have it: with the
//! setting on ("Open meetings in a separate window"), the pre-join screen
//! and the call open in that window, the main window staying as it was;
//! the call's surface, its side panel (the meeting's chat, its people, its
//! notes) and the menus over them are drawn there. A call placed to us
//! rings in the main window and moves there once answered. The call
//! ending hides the window.
//!
//! The model names the window a call is drawn in (`CallModel::home`). That
//! window takes it up on its poll ([`Teams::sync_call_home`]): the call's
//! tick runs there, its video wakes that window, and the meeting chat's
//! box is that window's (its text kept in the drafts as the call moves).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rune::{Cx, El, col};
use rune_kit::shell::PaneState;
use teams_model::resize::SidePanel;

use crate::host::Win;
use crate::state::{Pane, Teams};

/// A video frame can carry a call tick. Other calls use the ordinary
/// timer queue, including the first tick before any video has arrived.
#[derive(Clone, Copy, PartialEq)]
pub enum Tick {
    Idle,
    Timer,
    Video { due: f64 },
}

/// A window's part in a call drawn in it.
pub struct Here {
    pub tick: Tick,
    /// The window has taken the call up (its tick, its video's wake, the
    /// chat's box).
    pub taken: bool,
    /// The side panel as this window's shell holds it (the inspector's
    /// `PaneState`: the edge's drag writes to it), in
    /// step with the model's `call.ui.side` and `panel_w`
    /// ([`Teams::sync_call_pane`]): each window has its own, as rune-kit
    /// reaches it through a `fn(&mut Teams) -> &mut PaneState`, which
    /// can't borrow through the shared model's guard.
    pub pane: PaneState,
    /// Pre-join focus and typeahead belong to the window showing the call.
    pub(super) pickers: [anomaly_rune_ui::PickerState; super::DevicePicker::ALL.len()],
    /// The model's (open, width) as the pane last took or gave them.
    seen: (bool, f32),
    /// The pane's edge was being dragged at the last sync.
    resizing: bool,
    /// Our strip over the pane's edge is being dragged (`side::edge`).
    pub(crate) edge_drag: bool,
    /// Where the strip of tiles under a share is scrolled to and how far
    /// it can go, (x, max), as its `on_scroll_offset` last said (it can't
    /// reach the state) or its wheel last moved it.
    pub strip: Rc<Cell<(f32, f32)>>,
    /// The meeting notes' editor in this window (`call::notes`).
    pub notes: crate::call::notes::NotesEditor,
    #[cfg(feature = "calls")]
    pub(crate) keep: super::keep::CameraKeep,
}

impl Default for Here {
    fn default() -> Here {
        let (min, max) = SidePanel::CallSide.bounds();
        let pane = PaneState::new(super::CALL_PANEL_W).range(min, max).collapsed();
        Here {
            tick: Tick::Idle, taken: false, pane, seen: (false, pane.width()), resizing: false, edge_drag: false,
            strip: Rc::default(), notes: Default::default(), pickers: Default::default(),
            #[cfg(feature = "calls")]
            keep: super::keep::CameraKeep::default(),
        }
    }
}

/// The wake of the window a call is drawn in, which the call's video
/// pumps and surfaces call: it follows the call from window to window.
#[derive(Clone, Default)]
pub struct CallWake(Arc<Mutex<Option<rune::Waker>>>);

impl CallWake {
    /// Wake `wake`'s window from now on.
    pub fn set(&self, wake: rune::Waker) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(wake);
        }
    }

    /// A waker that wakes whichever window the call is drawn in.
    pub fn waker(&self) -> rune::Waker {
        let slot = self.0.clone();
        Arc::new(move || {
            let wake = slot.lock().ok().and_then(|w| w.clone());
            if let Some(wake) = wake {
                wake();
            }
        })
    }
}

impl Teams {
    /// The window's wake (`AppSpec::setup`): the call's video wakes this
    /// window while the call is drawn here, and a feed already running (a
    /// scene's, Settings' preview) goes on on its own thread.
    pub fn call_setup(&mut self, wake: rune::Waker) {
        self.ui.wake = Some(wake.clone());
        if let Some(camera) = self.ui.settings.camera.as_mut() {
            camera.go_threaded(wake.clone());
        }
        let me = self.m.win();
        let mut g = self.m.write();
        let m = &mut *g;
        if m.call.home == me {
            m.call.wake_to.set(wake);
        }
        if m.call.wake.is_some() {
            return;
        }
        let waker = m.call.wake_to.waker();
        if let Some(feed) = m.call.call.as_mut().and_then(|c| c.video.as_mut()) {
            feed.go_threaded(waker.clone());
        }
        if let Some(feed) = m.call.prejoin.as_mut().and_then(|p| p.video.as_mut()) {
            feed.go_threaded(waker.clone());
        }
        m.call.wake = Some(waker);
    }

    /// The call's surface (or its pre-join screen) is drawn in this window.
    pub fn call_drawn_here(&self) -> bool {
        self.call_shown() && self.m.read().call.home == self.m.win()
    }

    /// A pre-join screen opened, or a call placed to us was answered: in
    /// the meeting window when the setting says so and the app has one
    /// (the GPUI app's `open_call_window`), else in the main window.
    pub(crate) fn place_call(&mut self) {
        let separate = {
            let m = self.m.read();
            m.prefs.meeting_window && m.windows.meeting.is_some()
        };
        self.m.write().call.home = if separate { Win::Meeting } else { Win::Main };
        if separate {
            self.show_meeting_window();
        }
    }

    /// The call moves from this window to `to`: the meeting chat's text
    /// goes to the drafts for that window's box, and `to` shows.
    pub(crate) fn move_call(&mut self, to: Win) {
        log::info!("the call moves to the {to:?} window");
        if self.open_id(Pane::Meeting).is_some() {
            self.stash_composer(Pane::Meeting);
            let c = self.composer_mut(Pane::Meeting);
            c.set_text("");
            c.edit.focused = false;
        }
        self.ui.call_here.taken = false;
        self.m.write().call.home = to;
        match to {
            Win::Meeting => self.show_meeting_window(),
            Win::Main => {
                let main = {
                    let mut m = self.m.write();
                    m.windows.main_closed = false;
                    m.windows.main.clone()
                };
                if let Some(main) = main {
                    main.open();
                }
            }
        }
    }

    /// The poll's part: the window a call is drawn in takes it up (its
    /// tick armed here, its video waking this window, the meeting chat's
    /// draft in this window's box); a window it left lets it go, and one
    /// whose call was left from the other window closes its chat (its
    /// text and staged files to the chat's draft). Whether that changed
    /// what this window draws.
    pub fn sync_call_home(&mut self) -> bool {
        let here = self.call_drawn_here();
        if here == self.ui.call_here.taken {
            return false;
        }
        self.ui.call_here.taken = here;
        self.ui.call_here.pickers = Default::default();
        if here {
            if let Some(wake) = self.ui.wake.clone() {
                self.m.read().call.wake_to.set(wake);
            }
            if self.open_id(Pane::Meeting).is_some() {
                self.restore_composer(Pane::Meeting);
            }
            self.call_took_keyboard();
            self.start_call_tick();
        } else if !self.call_shown() {
            self.close_call_chat();
        }
        true
    }

    /// The side panel's pane and the model kept in step, in the poll and
    /// as a switch changes the panel: a change in the model (a switch, a
    /// call begun or ended, the other window) opens, closes or sizes the
    /// pane; the pane's edge dragged (`side::edge`, over the kit's grip)
    /// widens the panel in this window alone (`write_here`) and, the drag
    /// ended, the width is kept as a setting and the other window told; the drag stops at the narrowest,
    /// as the GPUI app's. Whether that changed what this window draws.
    pub fn sync_call_pane(&mut self) -> bool {
        let model = {
            let m = self.m.read();
            (m.call.ui.side.is_some(), m.call.ui.panel_w)
        };
        let here = &mut self.ui.call_here;
        let resizing = here.pane.is_resizing() || here.edge_drag;
        let ended = here.resizing && !resizing;
        here.resizing = resizing;
        if model != here.seen {
            here.pane.set_open(model.0);
            here.pane.set_width(model.1);
            here.seen = model;
            return true;
        }
        let pane = (here.pane.is_open(), here.pane.width());
        // The model's width as the pane holds widths: whole points, in
        // the panel's range.
        let held = {
            let mut p = here.pane;
            p.set_width(model.1);
            p.width()
        };
        if resizing {
            if pane.1 == held {
                return false;
            }
            here.seen.1 = pane.1;
            self.m.write_here().call.ui.panel_w = pane.1;
            return true;
        }
        if !ended && pane == (model.0, held) {
            return false;
        }
        // Dragged shut: the panel closes as its own close does. (The pane
        // opens only from the model, so an open pane the model closed is
        // closed again.)
        let side = self.m.read().call.ui.side;
        match (pane.0, side) {
            (false, Some(side)) => self.toggle_call_side(side),
            (true, None) => self.ui.call_here.pane.set_open(false),
            _ => {}
        }
        self.m.write().call.ui.panel_w = pane.1;
        self.call_side_drag_ended();
        let now = {
            let m = self.m.read();
            (m.call.ui.side.is_some(), m.call.ui.panel_w)
        };
        self.ui.call_here.seen = now;
        true
    }

    /// Say `text` where the user is looking once a call's window has gone,
    /// as the GPUI app says a call's failure: in the main window.
    pub(crate) fn notify_main(&mut self, text: String, masked: &'static str) {
        if self.m.win() == Win::Main {
            return self.notify_private(text, masked);
        }
        self.in_main(move |s, _| s.notify_private(text, masked));
    }

    /// The call (or its pre-join screen) went: the meeting window hides,
    /// and the next call is placed afresh.
    pub(crate) fn call_left_window(&mut self) {
        self.hide_meeting_window();
        self.m.write().call.home = Win::Main;
    }
}

/// The meeting window's keys: the call's (mute, camera, hang up, Enter on
/// the pre-join screen), then Escape for what is open over the call.
pub fn on_key(s: &mut Teams, ev: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if s.call_key(ev, tx) {
        return true;
    }
    ev.key == rune::Key::Escape && s.escape(tx)
}

/// The meeting window: the call's surface or its pre-join screen while
/// one is drawn here, with the menus, pickers, a text field's menu and
/// notices opened over it (a notice above the call's control bar);
/// nothing else. Files dropped anywhere on it stage on the meeting's chat
/// (the GPUI app's `CallWindow` drop).
pub fn root(s: &Teams, cx: &mut Cx<Teams>) -> El {
    s.tell_sibling();
    let t = crate::view::window_appearance(s, cx);
    let size = cx.layout_size("meeting-root").unwrap_or([1000.0, 680.0]);
    let root = col().key("meeting-root").w_full().h_full();
    let root = if crate::window_frame::backs_canvas(s, cx, &t) { root } else { root.fill(t.canvas) };
    if !s.call_drawn_here() {
        return root;
    }
    let foot = if s.m.read().call.call.is_some() { super::view::BAR_H + 12.0 } else { 12.0 };
    // Kit overlays the call builds, mounted over everything (`chrome`).
    let mut floating = Vec::new();
    let call = super::view::view(s, size, cx, &mut floating);
    let call_menus = if s.ui.layers.matting_setup.is_some() && s.call_popover().is_some() { std::mem::take(&mut floating) } else { Vec::new() };
    let interaction = root.children(call)
        .children(crate::palette::view(s))
        .children(crate::forward::view(s, &t, size[1]))
        .children(crate::layers::view(s, size, call_menus, cx))
        .children(crate::menus::field::view(s, size))
        .children(floating);
    let content = col().w_full().h_full()
        .child(col().key("interaction-scope").w_full().h_full().child(interaction))
        .children(crate::notice::view(s, foot))
        .on_drop_files(|s: &mut Teams, files, _| s.drop_files(Pane::Meeting, files))
        .on_drop_hover(|s: &mut Teams, over, _| s.light_drop_zone(Pane::Meeting, over));
    crate::window_frame::wrap(s, cx, &t, content)
}
