//! The windows' native side, as rune hands it over each time it makes a
//! window (`App::on_window`, rune 07c369b `app.rs` 458-463, with
//! `WindowHandle::with_raw_handle`, `window/handle.rs` 131-137): which
//! window the desktop's file picker opens over (`file_picker`).

use std::sync::{Mutex, MutexGuard, PoisonError};

use rune::raw_window_handle::RawWindowHandle;
use rune::WindowHandle;

use crate::host::Win;

static WINDOWS: Mutex<[Option<WindowHandle>; Win::COUNT]> = Mutex::new([None, None]);

fn windows() -> MutexGuard<'static, [Option<WindowHandle>; Win::COUNT]> {
    WINDOWS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Rune made window `win`'s native window (again, after a Wayland close
/// or a GPU release): its handle is kept. On the UI thread.
pub fn made(win: Win, handle: &WindowHandle) {
    windows()[win.ix()] = Some(handle.clone());
}

enum Raw {
    X11(u32),
    Other,
}

/// What the file picker names as its parent for window `win`, as rune's
/// picker names it (`file_dialog/portal_format.rs`: `x11:<hex xid>`);
/// empty for none (on Wayland, as rune's). On the UI thread.
pub fn portal_parent(win: Win) -> String {
    let handle = windows()[win.ix()].clone();
    let Some(handle) = handle else { return String::new() };
    let raw = handle.with_raw_handle(|h| match h.as_raw() {
        RawWindowHandle::Xlib(w) => Raw::X11(u32::try_from(w.window).unwrap_or(0)),
        RawWindowHandle::Xcb(w) => Raw::X11(w.window.get()),
        _ => Raw::Other,
    });
    match raw {
        Ok(Raw::X11(xid)) if xid != 0 => format!("x11:{xid:x}"),
        _ => String::new(),
    }
}
