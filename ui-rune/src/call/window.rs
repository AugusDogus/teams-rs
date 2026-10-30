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

use std::sync::{Arc, Mutex};

use rune::{Cx, El, col};

use crate::host::Win;
use crate::look::Look;
use crate::state::{Pane, Teams};

/// A window's part in a call drawn in it.
#[derive(Default)]
pub struct Here {
    /// The call's tick is armed in this window.
    pub ticking: bool,
    /// The window has taken the call up (its tick, its video's wake, the
    /// chat's box).
    pub taken: bool,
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

    /// Say `text` where the user is looking once a call's window has gone,
    /// as the GPUI app says a call's failure: in the main window.
    pub(crate) fn notify_main(&mut self, text: String) {
        if self.m.win() == Win::Main {
            return self.notify(text);
        }
        self.in_main(move |s, _| s.notify(text));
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
    let t = Look::install(&s.m.read().prefs, cx.system_dark());
    if s.ui.shell.reduced_motion {
        cx.reduced_motion(true);
    }
    let size = cx.layout_size("meeting-root").unwrap_or([1000.0, 680.0]);
    let root = col().key("meeting-root").w_full().h_full().fill(t.canvas);
    if !s.call_drawn_here() {
        return root;
    }
    let foot = if s.m.read().call.call.is_some() { super::view::BAR_H + 12.0 } else { 12.0 };
    // Kit overlays the call builds, mounted over everything (`chrome`).
    let mut floating = Vec::new();
    let call = super::view::view(s, size, &mut floating);
    root.children(call)
        .children(crate::palette::view(s))
        .children(crate::layers::view(s, size))
        .children(crate::menus::field::view(s))
        .children(crate::notice::view(s, foot))
        .children(floating)
        .on_drop_files(|s: &mut Teams, files, _| s.drop_files(Pane::Meeting, files))
        .on_drop_hover(|s: &mut Teams, over, _| s.light_drop_zone(Pane::Meeting, over))
}
