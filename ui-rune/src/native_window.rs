//! The windows' native side, as rune hands it over each time it makes a
//! window (`App::on_window`, rune 07c369b `app.rs` 458-463, with
//! `WindowHandle::with_raw_handle`, `window/handle.rs` 131-137): which
//! window the desktop's file picker opens over (`file_picker`), and on
//! Wayland the surface a file drag comes over (`file_drop`). Each
//! window's `AppHandle` is kept beside it, for what a thread of ours hands
//! back to that window.

use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(target_os = "linux")]
use rune::raw_window_handle::RawWindowHandle;
use rune::{AppHandle, WindowHandle};

use crate::host::Win;
use crate::state::Teams;

/// What is known of one window.
#[derive(Default)]
struct Slot {
    app: Option<AppHandle<Teams>>,
    handle: Option<WindowHandle>,
    /// Its `wl_surface`'s protocol id on Wayland.
    surface: Option<u32>,
}

static WINDOWS: Mutex<[Slot; Win::COUNT]> = Mutex::new([Slot { app: None, handle: None, surface: None }, Slot { app: None, handle: None, surface: None }]);

fn windows() -> MutexGuard<'static, [Slot; Win::COUNT]> {
    WINDOWS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `run`'s windows: the main one's handle and the meeting's.
pub fn apps(main: AppHandle<Teams>, meeting: AppHandle<Teams>) {
    let mut w = windows();
    w[Win::Main.ix()].app = Some(main);
    w[Win::Meeting.ix()].app = Some(meeting);
}

/// Window `win`'s handle.
#[cfg(target_os = "linux")]
pub fn app(win: Win) -> Option<AppHandle<Teams>> {
    windows()[win.ix()].app.clone()
}

pub fn has_native_window(win: Win) -> bool {
    windows()[win.ix()].handle.is_some()
}

/// Rune made window `win`'s native window (again, after a Wayland close
/// or a GPU release): its handle is kept, and on Wayland its surface takes
/// file drags (`file_drop::watch`). On the UI thread.
pub fn made(win: Win, handle: &WindowHandle) {
    #[cfg(target_os = "linux")]
    let surface = {
        let raw = handle.with_raw_handle(|h| match h.as_raw() {
            RawWindowHandle::Wayland(w) => Raw::Wayland(w.surface.as_ptr() as usize),
            RawWindowHandle::Xlib(w) => Raw::X11(u32::try_from(w.window).unwrap_or(0)),
            RawWindowHandle::Xcb(w) => Raw::X11(w.window.get()),
            _ => Raw::Other,
        });
        match raw {
            Ok(Raw::Wayland(surface)) => crate::file_drop::watch(win, surface),
            Ok(_) => None,
            Err(e) => {
                log::warn!("the {win:?} window's native handle wasn't readable ({e}); files dragged onto it and its file picker's parent are lost");
                None
            }
        }
    };
    #[cfg(not(target_os = "linux"))]
    let surface = None;
    let mut w = windows();
    w[win.ix()].handle = Some(handle.clone());
    w[win.ix()].surface = surface;
}

/// The window whose surface has protocol id `surface`, if one of ours.
#[cfg(target_os = "linux")]
pub fn window_of(surface: u32) -> Option<Win> {
    let w = windows();
    [Win::Main, Win::Meeting].into_iter().find(|win| w[win.ix()].surface == Some(surface))
}

#[cfg(target_os = "linux")]
enum Raw {
    Wayland(usize),
    X11(u32),
    Other,
}

/// What the file picker names as its parent for window `win`, as rune's
/// picker names it (`file_dialog/portal_format.rs`: `x11:<hex xid>`), or
/// on Wayland the handle the compositor exported the window under
/// (`wayland:<handle>`, as ashpd names it for the GPUI app's picker);
/// empty for none. On the UI thread.
#[cfg(target_os = "linux")]
pub fn portal_parent(win: Win) -> String {
    let handle = windows()[win.ix()].handle.clone();
    let Some(handle) = handle else { return String::new() };
    let raw = handle.with_raw_handle(|h| match h.as_raw() {
        RawWindowHandle::Wayland(w) => Raw::Wayland(w.surface.as_ptr() as usize),
        RawWindowHandle::Xlib(w) => Raw::X11(u32::try_from(w.window).unwrap_or(0)),
        RawWindowHandle::Xcb(w) => Raw::X11(w.window.get()),
        _ => Raw::Other,
    });
    match raw {
        Ok(Raw::X11(xid)) if xid != 0 => format!("x11:{xid:x}"),
        #[cfg(target_os = "linux")]
        Ok(Raw::Wayland(_)) => crate::file_drop::exported(win).map(|h| format!("wayland:{h}")).unwrap_or_default(),
        _ => String::new(),
    }
}

#[cfg(any(windows, target_os = "macos"))]
pub fn badge(count: u64) {
    let handle = windows()[Win::Main.ix()].handle.clone();
    if let Some(handle) = handle {
        handle.set_taskbar(rune::Taskbar::new().badge(count.min(u32::MAX as u64) as u32, format!("{count} unread")));
    }
}
