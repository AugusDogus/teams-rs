//! Window handles for Linux frame detection and the desktop unread badge.

use std::sync::{Mutex, MutexGuard, PoisonError};

use rune::WindowHandle;

use crate::host::Win;

static WINDOWS: Mutex<[Option<WindowHandle>; Win::COUNT]> = Mutex::new([None, None]);

fn windows() -> MutexGuard<'static, [Option<WindowHandle>; Win::COUNT]> {
    WINDOWS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn has_native_window(win: Win) -> bool {
    windows()[win.ix()].is_some()
}

pub fn made(win: Win, handle: &WindowHandle) {
    windows()[win.ix()] = Some(handle.clone());
}

#[cfg(any(windows, target_os = "macos"))]
pub fn badge(count: u64) {
    let handle = windows()[Win::Main.ix()].clone();
    if let Some(handle) = handle {
        handle.set_taskbar(rune::Taskbar::new().badge(count.min(u32::MAX as u64) as u32, format!("{count} unread")));
    }
}
