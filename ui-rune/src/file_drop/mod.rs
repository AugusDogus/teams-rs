//! Files dragged onto a window from a file manager on Wayland, as the GPUI
//! app takes them there (gpui_linux's `wl_data_device` handling, which its
//! root's `on_drag_move` and `on_drop` hear: main `src/ui/app.rs`
//! 3335-3350): the chat under the pointer lights its drop zone while the
//! drag is over it (the main chat's, or the thread's or the call's chat
//! beside it when the pointer is over that one's transcript,
//! `pane_under`), and the files dropped stage on it.
//!
//! rune hears file drags through winit, whose 0.30 reports none on Wayland
//! (rune 07c369b `el/drop.rs` 54-55, `window/events.rs` 203-205, winit
//! 0.30.13 binds no data device there), so `on_drop_files` and
//! `on_drop_hover` hear nothing on the user's desktop. `wayland.rs` binds
//! a data device of the app's own on winit's display connection, in a
//! queue of its own on a thread of its own (rune's own
//! `platform/activation.rs` binds `xdg_activation_v1` on that connection
//! the same way), which the compositor hands the drag to as to any data
//! device of the client (smithay's `DataDeviceHandler::enter` and the
//! rest, which COSMIC's compositor is built on, send to every one). What
//! it hears comes to the window under the drag as [`Step`]s. On X11
//! (`TEAMS_RUNE_X11=1`) rune's own drop targets still take the drag.

#[cfg(target_os = "linux")]
pub mod wayland;

use std::path::PathBuf;

use crate::host::Win;
use crate::state::{Pane, Teams};

#[cfg(target_os = "linux")]
pub use wayland::{exported, read_all, watch};

/// What a window hears of a file drag over it, `at` in its points from
/// its top left.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// A drag of `files` came over the window.
    Entered { files: Vec<PathBuf>, at: (f32, f32) },
    Moved { at: (f32, f32) },
    /// It left the window, or was cancelled.
    Left,
    /// It was let go over the window.
    Dropped { at: (f32, f32) },
}

/// A drag over the window from the app's own data device: what it
/// carries, where it is and the chat whose drop zone it lights.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileDrag {
    pub files: Vec<PathBuf>,
    pub at: (f32, f32),
    pub lit: Option<Pane>,
}

/// A file drag's list (`text/uri-list`): each local file it names, in
/// order; comments, blank lines and other URIs left out, as the GPUI app
/// keeps only what is a file path.
#[cfg(unix)]
pub fn uri_list(text: &str) -> Vec<PathBuf> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(crate::file_picker::uri_path).collect()
}

/// Whether `at` is inside `rect` (`[x, y, w, h]`).
fn inside(rect: [f32; 4], (x, y): (f32, f32)) -> bool {
    x >= rect[0] && x < rect[0] + rect[2] && y >= rect[1] && y < rect[1] + rect[3]
}

impl Teams {
    /// Where pane `pane`'s transcript was laid out in this window, for a
    /// drag's hit test.
    pub fn note_pane_zone(&mut self, pane: Pane, rect: [f32; 4]) {
        self.ui.transcript.zones[pane.ix()] = Some(rect);
    }

    /// Whether `pane`'s transcript is drawn in this window (the GPUI app's
    /// `pane_shown`): a zone kept from when it last was doesn't count
    /// after it closes.
    fn pane_drawn(&self, pane: Pane) -> bool {
        match (self.m.win(), pane) {
            (Win::Meeting, p) => p == Pane::Meeting,
            (Win::Main, Pane::Main) => true,
            (Win::Main, Pane::Thread) => self.thread_open(),
            (Win::Main, Pane::Meeting) => self.call_chat_shown(),
            (Win::Main, Pane::Forward) => false,
        }
    }

    /// The chat a drag at `at` stages on (the GPUI app's `pane_under`):
    /// the thread's or the call's chat when it is drawn here and `at` is
    /// over its transcript, else the window's own (the meeting window's is
    /// the call's).
    pub fn pane_under(&self, at: (f32, f32)) -> Pane {
        if self.m.win() == Win::Meeting {
            return Pane::Meeting;
        }
        [Pane::Meeting, Pane::Thread]
            .into_iter()
            .find(|p| self.pane_drawn(*p) && self.ui.transcript.zones[p.ix()].is_some_and(|r| inside(r, at)))
            .unwrap_or(Pane::Main)
    }

    /// What the app's own data device heard of a drag over this window
    /// (`wayland.rs`): the chat under it lit while it is over the window,
    /// the light moving as it does, and on a drop its files staged there,
    /// as rune's `on_drop_hover` and `on_drop_files` do on X11. Whether
    /// what is drawn changed.
    pub fn file_drag(&mut self, step: Step) -> bool {
        match step {
            Step::Entered { files, at } => {
                let lit = self.ui.transcript.drag.take().and_then(|d| d.lit);
                self.ui.transcript.drag = Some(FileDrag { files, at, lit });
                self.relight(at)
            }
            Step::Moved { at } => match self.ui.transcript.drag.as_mut() {
                Some(drag) => {
                    drag.at = at;
                    self.relight(at)
                }
                None => false,
            },
            Step::Left => {
                let Some(drag) = self.ui.transcript.drag.take() else { return false };
                if let Some(pane) = drag.lit {
                    self.light_drop_zone(pane, false);
                }
                drag.lit.is_some()
            }
            Step::Dropped { at } => {
                let Some(drag) = self.ui.transcript.drag.take() else { return false };
                if let Some(pane) = drag.lit {
                    self.light_drop_zone(pane, false);
                }
                self.drop_files(self.pane_under(at), &drag.files);
                true
            }
        }
    }

    /// Light the drop zone of the chat under `at`, putting out the one lit
    /// before. Whether that changed.
    fn relight(&mut self, at: (f32, f32)) -> bool {
        let pane = self.pane_under(at);
        let lit = self.ui.transcript.drag.as_ref().and_then(|d| d.lit);
        if lit == Some(pane) {
            return false;
        }
        if let Some(old) = lit {
            self.light_drop_zone(old, false);
        }
        self.light_drop_zone(pane, true);
        if let Some(drag) = self.ui.transcript.drag.as_mut() {
            drag.lit = Some(pane);
        }
        true
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_drags_list_gives_its_local_files_in_order() {
        let list = "# from a file manager\r\nfile:///home/a/Holiday%20photo.png\r\nhttps://example.com/x\r\n\r\nfile:///tmp/notes.txt\r\n";
        assert_eq!(uri_list(list), vec![PathBuf::from("/home/a/Holiday photo.png"), PathBuf::from("/tmp/notes.txt")]);
        assert!(uri_list("just some text").is_empty(), "text dragged from elsewhere is no files");
    }
}
