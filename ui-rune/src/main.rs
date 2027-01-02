#![cfg_attr(all(windows, feature = "desktop-launch"), windows_subsystem = "windows")]

/// Whether `TEAMS_RUNE_X11` (its value given) asks for the window on X11:
/// set to `1`.
fn x11_asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| v == "1")
}

/// `--add-account <staging-dir>` runs an isolated sign-in window for adding
/// another account while the main Teams window stays open.
fn add_account_arg() -> Option<std::path::PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--add-account" {
            return args.next().map(std::path::PathBuf::from);
        }
    }
    None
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

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn configure_heap() {
    // glibc raises its mmap threshold after freeing large buffers. Vulkan
    // shader compilation then leaves tens of MiB in long-lived arenas.
    // Keep ordinary video buffers on the heap and map large scratch blocks
    // separately so freeing them returns their pages to the OS.
    let overrides = ["GLIBC_TUNABLES", "MALLOC_MMAP_THRESHOLD_", "MALLOC_MMAP_MAX_", "MALLOC_TOP_PAD_", "MALLOC_TRIM_THRESHOLD_"];
    if overrides.iter().any(|key| std::env::var_os(key).is_some()) {
        return;
    }
    // SAFETY: glibc takes two integers. Set the process-wide option during
    // single-threaded startup, before creating the runtime or GPU device.
    #[allow(unsafe_code, reason = "glibc allocation policy at startup")]
    if unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 16 * 1024 * 1024) } == 0 {
        eprintln!("Teams could not set the glibc allocation threshold. Keeping the system default.");
    }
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
    // The replacement must reach Rune's handover gate before checking the
    // live lock, which still belongs to the outgoing process at this point.
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    #[allow(unsafe_code, reason = "Single-threaded startup handoff")]
    // SAFETY: no threads have started, so Rune may remove its private
    // readiness descriptors from the environment before launching helpers.
    unsafe {
        rune::handoff::Handoff::new().init_scrubbing();
    }
    if std::env::var_os("TEAMS_VERIFY_FRAME").is_some()
        && (!teams_rune::mode::offline_launch() || std::env::var_os("TEAMS_NO_PERSIST").is_none())
    {
        startup_error("The native frame check requires an offline, non-persistent fixture.");
    }
    if let Err(error) = teams_rune::mode::prepare_profile() {
        startup_error(error);
    }
    if let Some(dir) = add_account_arg() {
        if let Err(error) = teams_rune::accounts::live::run_add_account_cli(&dir) {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    if teams_rune::updates::early() {
        return;
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    configure_heap();
    // Keep Rune's window backend and GPU selection on X11 when requested.
    if x11_asked(std::env::var_os("TEAMS_RUNE_X11").as_deref()) {
        // SAFETY: the first thing `main` does, before any other thread
        // (the log's, tokio's, the event loop's) exists to read the
        // environment as it changes.
        #[allow(unsafe_code, reason = "Single-threaded startup environment")]
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
            std::env::remove_var("WAYLAND_SOCKET");
            std::env::set_var("RUNE_UNIX_BACKEND", "x11");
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
    if teams_rune::mode::handed_to_running_copy() {
        return;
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
