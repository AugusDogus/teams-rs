/// Whether `TEAMS_RUNE_X11` (its value given) asks for the window on X11:
/// set to `1`.
fn x11_asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

fn main() {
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
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
            std::env::remove_var("WAYLAND_SOCKET");
        }
    }
    // First, before anything else runs: this copy shares the GPUI app's
    // cache, drafts and session, and writes none of them unless it becomes
    // the live copy (`mode::decide`, holding the live lock).
    #[cfg(unix)]
    if let Some(link) = std::env::args().nth(1).filter(|argument| teams_model::link::TeamsLink::parse(argument).is_some()) {
        if !std::env::var_os("TEAMS_OBSERVER").is_some_and(|value| value == "1")
            && teams_core::link_handoff::send(&link).is_ok()
        {
            return;
        }
        teams_core::link_handoff::open_at_launch(link);
    }
    teams_core::store::set_read_only(true);
    // Its own log, teams-rune.log beside the GPUI app's teams.log; a test
    // copy's (a headless snapshot, an observer beside the live app) is
    // teams-rune-test.log, so the log of the app the user runs holds only
    // what that app did.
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
    // TLS takes ring, as the GPUI app pins it (one already installed stays).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mode = match teams_rune::mode::decide() {
        Ok(mode) => mode,
        Err(error) => {
            log::error!("not starting: {error}");
            eprintln!("teams-rune: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = teams_rune::run(mode) {
        log::error!("teams-rune: {error}");
        eprintln!("teams-rune: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    #[test]
    fn only_teams_rune_x11_set_to_one_asks_for_x11() {
        assert!(super::x11_asked(Some(OsStr::new("1"))));
        for no in [None, Some(OsStr::new("")), Some(OsStr::new("0")), Some(OsStr::new("yes"))] {
            assert!(!super::x11_asked(no), "{no:?}");
        }
    }
}
