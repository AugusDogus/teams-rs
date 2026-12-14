#![cfg_attr(all(windows, feature = "desktop-launch"), windows_subsystem = "windows")]

/// Whether `TEAMS_RUNE_X11` (its value given) asks for the window on X11:
/// set to `1`.
fn x11_asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

fn inspect_fixture(args: &rune::tooling::Args) -> bool {
    args.headless() && args.scene.as_deref().is_some_and(|scene| !scene.is_empty())
}

fn startup_error(error: impl std::fmt::Display) -> ! {
    log::error!("teams: {error}");
    teams_core::logging::flush();
    eprintln!("teams: {error}");
    #[cfg(all(windows, feature = "desktop-launch"))]
    #[allow(unsafe_code, reason = "Win32 startup error dialog")]
    if !teams_rune::mode::offline_launch() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let text: Vec<u16> = error.to_string().encode_utf16().chain([0]).collect();
        // SAFETY: both strings are terminated and alive throughout the modal call.
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), windows_sys::w!("Teams"), MB_ICONERROR) };
    }
    std::process::exit(1);
}

fn main() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS};
        // SAFETY: no pointers. Keep the current directory and PATH out of
        // later DLL loads, including GPU and media initialization.
        #[allow(unsafe_code, reason = "Win32 DLL search policy")]
        if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) } == 0 {
            startup_error(std::io::Error::last_os_error());
        }
    }
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    if teams_rune::updates::early() {
        return;
    }
    // `TEAMS_RUNE_X11=1` opens the window on X11 (XWayland on a Wayland
    // desktop), where winit 0.30 delivers files dragged onto it, rather
    // than on Wayland, where it delivers none (plan §1.1, blocker B3).
    // winit takes Wayland whenever WAYLAND_DISPLAY or WAYLAND_SOCKET is
    // set and not empty (its `EventLoop::new`), and rune builds its event
    // loop with winit's defaults, so the two go before anything starts.
    if x11_asked(std::env::var_os("TEAMS_RUNE_X11").as_deref()) {
        // SAFETY: the first thing `main` does, before any other thread
        // (the log's, tokio's, the event loop's) exists to read the
        // environment as it changes.
        #[allow(unsafe_code, reason = "Single-threaded startup environment")]
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
            std::env::remove_var("WAYLAND_SOCKET");
        }
    }
    // Rune's tooling feature also enables input on a live window. Its
    // socket option is private, so check both ways Rune can request it.
    if (std::env::args_os().skip(1).any(|arg| arg == "--inspect-socket")
        || std::env::var_os("RUNE_INSPECT_SOCKET").is_some_and(|path| !path.is_empty()))
        && !inspect_fixture(&rune::tooling::Args::parse())
    {
        startup_error("Rune inspection requires a headless fixture. Use --scene NAME --realtime --inspect-socket stdin.");
    }
    // Hand links to the running copy before opening the cache. Only the
    // live lock holder can write the cache, drafts and session.
    #[cfg(windows)]
    if teams_rune::mode::handed_to_running_copy() {
        return;
    }
    #[cfg(unix)]
    if let Some(link) = std::env::args().nth(1).filter(|argument| {
        teams_model::link::TeamsLink::parse(argument).is_some()
            && std::env::var_os("TEAMS_NO_PERSIST").is_none() && std::env::var_os("TEAMS_RUNE_LIVE_ONLY").is_none()
            && !cfg!(feature = "canary") && !teams_rune::mode::offline_launch()
    }) {
        if !std::env::var_os("TEAMS_OBSERVER").is_some_and(|value| value == "1")
            && teams_core::link_handoff::send(&link).is_ok()
        {
            return;
        }
        teams_core::link_handoff::open_at_launch(link);
    }
    teams_core::store::set_read_only(true);
    // Keep headless snapshots and test observers out of the user's log.
    let test_copy = std::env::var_os("TEAMS_NO_PERSIST").is_some();
    teams_core::logging::init_at(if test_copy { "teams-rune-test.log" } else { "teams-rune.log" }, teams_rune::LOG_TARGETS);
    // A panic is written to the log before the process goes: a launcher
    // swallows stderr, and the crash of 2026-12-11 left a core dump of the
    // teardown and no word of what had panicked (rune, drawing a text
    // field outside its clip; read out of the core's memory).
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        teams_core::logging::flush();
        default_hook(info);
    }));
    // TLS uses ring unless a provider is already installed.
    let _already_installed = rustls::crypto::ring::default_provider().install_default();
    let mode = match teams_rune::mode::decide() {
        Ok(mode) => mode,
        Err(error) => startup_error(error),
    };
    if let Err(error) = teams_rune::run(mode) {
        startup_error(error);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    #[test]
    fn inspection_requires_a_fixture_and_an_offscreen_host() {
        let allowed = |extra: &[&str]| {
            let argv = ["--inspect-socket", "stdin"].into_iter().chain(extra.iter().copied()).map(str::to_owned).collect();
            super::inspect_fixture(&rune::tooling::Args::parse_from(argv))
        };
        assert!(!allowed(&[]));
        assert!(!allowed(&["--realtime"]));
        assert!(!allowed(&["--scene", "chat"]));
        assert!(!allowed(&["--scene", "", "--realtime"]));
        assert!(allowed(&["--scene", "chat", "--realtime"]));
        assert!(allowed(&["--scene", "compose", "--max-duration", "5"]));
    }

    #[test]
    fn only_teams_rune_x11_set_to_one_asks_for_x11() {
        assert!(super::x11_asked(Some(OsStr::new("1"))));
        for no in [None, Some(OsStr::new("")), Some(OsStr::new("0")), Some(OsStr::new("yes"))] {
            assert!(!super::x11_asked(no), "{no:?}");
        }
    }
}
