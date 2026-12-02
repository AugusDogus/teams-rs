use std::sync::Arc;

use anyhow::Result;
use gpui::{
    px, size, AppContext as _, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use gpui_component::Root;
mod badge;
mod handoff;
mod idle;
mod mcp;
mod notify;
mod sheet;
mod theme;
mod ui;

// The backend's and the calls' modules under the names the app's code has
// always used (`crate::api`, `crate::call`, ...).
use teams_call::{call, player, transcribe};
use teams_core::{api, auth, logging, notes, openvsx, realtime, spell, store, util};

use crate::ui::icons::AppAssets;
use crate::ui::streamer::SmudgeHttp;

use crate::api::TeamsClient;
use crate::auth::{interactive_login, Session, TokenManager};
use crate::ui::AppRoot;

#[cfg(target_os = "macos")]
gpui::actions!(teams_client, [Quit]);

/// Which copy of the app this is, beside any other on this computer.
enum Instance {
    /// The one live copy: it writes the cache, drafts and session it
    /// shares with any other, and holds the live lock until it ends.
    Live { lock: store::LiveLock },
    /// A copy for testing beside the live one (`TEAMS_NO_PERSIST=1`): it
    /// writes none of them (`store::persists`), so it takes no lock: it
    /// saves no rotated refresh token, doesn't sign out, doesn't sign in,
    /// and logs to `teams-test.log`.
    Test,
}

/// One live copy of the app at a time. The wait covers a sign-out, which
/// starts the next copy before this one has quit.
fn this_instance() -> std::result::Result<Instance, store::LiveLockError> {
    if !store::persists() {
        return Ok(Instance::Test);
    }
    store::live_lock(std::time::Duration::from_secs(10)).map(|lock| Instance::Live { lock })
}

/// Why this copy isn't starting, for its log.
fn refusal_text(e: &store::LiveLockError) -> String {
    match e {
        store::LiveLockError::Held { .. } => format!(
            "not starting: {e}. Only one live copy of Teams may run, since two would write the same cache, drafts and session under each other; nothing was changed. Quit the other copy (or let it finish quitting) and start this one again; a copy for testing beside it runs with TEAMS_NO_PERSIST=1"
        ),
        store::LiveLockError::Io { .. } => format!("not starting: {e}. Without the live lock this copy can't know it is the only one writing the cache, drafts and session; nothing was changed. Check that the cache directory is writable, then start again"),
    }
}

/// Whether this copy posts desktop notifications: `TEAMS_NO_NOTIFY=1`
/// turns every one off (headless runs), a refused copy's included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Notices {
    Shown,
    Off,
}

impl Notices {
    fn from_env() -> Self {
        if std::env::var_os("TEAMS_NO_NOTIFY").is_some() {
            Notices::Off
        } else {
            Notices::Shown
        }
    }
}

/// The desktop notification's title when another copy holds the live lock.
const ALREADY_OPEN: &str = "Teams is already open in another copy";

/// How long a copy that isn't starting waits for the desktop to take its
/// notification: a missing or stuck notification service mustn't keep it
/// from exiting.
#[cfg(target_os = "linux")]
const NOTICE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The copy holding the live lock: the pid it wrote in the lock file and,
/// when `/proc` says, the binary that process runs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Holder {
    pid: u32,
    binary: Option<String>,
}

impl Holder {
    fn of(pid: u32) -> Self {
        let binary = std::fs::read_link(format!("/proc/{pid}/exe")).ok().and_then(|exe| binary_name(&exe));
        Holder { pid, binary }
    }
}

/// The name of the binary at `exe` (`teams-rune`, `teams`), as
/// `/proc/<pid>/exe` gives it: for a binary rebuilt while its process
/// runs, `<path> (deleted)`.
fn binary_name(exe: &std::path::Path) -> Option<String> {
    let name = exe.file_name()?.to_str()?;
    Some(name.strip_suffix(" (deleted)").unwrap_or(name).to_string())
}

/// What the desktop says under [`ALREADY_OPEN`]: which copy holds the
/// lock, that this one didn't start and changed nothing, and what to do.
fn already_open_body(holder: Option<&Holder>) -> String {
    let that = match holder {
        Some(Holder { pid, binary: Some(binary) }) => format!("That copy is {binary} (process {pid}). "),
        Some(Holder { pid, binary: None }) => format!("That copy is process {pid}. "),
        None => String::new(),
    };
    format!("{that}Only one copy of Teams runs at a time, so this one didn't start, and nothing was changed. Switch to that copy's window, or quit it and start Teams again.")
}

/// A copy that isn't starting says why in its log and, when another copy
/// holds the live lock, through `notify` (a summary and a body) on the
/// desktop unless `notices` are off: started from a launcher, nothing else
/// shows. Returns why, for the exit.
fn refuse(e: &store::LiveLockError, notices: Notices, notify: impl FnOnce(&str, &str) -> Result<()>) -> String {
    let refusal = refusal_text(e);
    log::error!("{refusal}");
    if let store::LiveLockError::Held { holder, .. } = e {
        if notices == Notices::Off {
            log::info!("no desktop notification saying another copy is open: TEAMS_NO_NOTIFY is set; the line above says why this copy exits");
            return refusal;
        }
        let holder = holder.map(Holder::of);
        if let Err(err) = notify(ALREADY_OPEN, &already_open_body(holder.as_ref())) {
            log::warn!("the desktop notification saying another copy is open wasn't shown: {err:#}. This copy exits all the same, having changed nothing; the line above says why");
        }
    }
    refusal
}

/// The desktop notification's title when the app goes down on a panic.
const STOPPED: &str = "Teams stopped unexpectedly";

/// A panic, as its hook sees it.
struct Panicked<'a> {
    message: &'a str,
    /// `file:line`, when the panic says where.
    location: Option<String>,
    /// The thread's name; the app goes down with a panic on `main`.
    thread: Option<&'a str>,
}

impl Panicked<'_> {
    fn takes_the_app_down(&self) -> bool {
        self.thread == Some("main")
    }

    /// What the log says: the whole message, where, and what becomes of
    /// the app.
    fn log_line(&self) -> String {
        let at = self.location.as_deref().map(|at| format!(" at {at}")).unwrap_or_default();
        if self.takes_the_app_down() {
            format!("the app stopped: its main thread panicked{at}: {}", self.message)
        } else {
            format!("thread {} panicked{at}: {}. The app keeps running; what that thread was doing is lost", self.thread.unwrap_or("<unnamed>"), self.message)
        }
    }

    /// What the desktop says under [`STOPPED`]: the error's first line,
    /// what is safe, and what to do.
    fn notice_body(&self, log: &std::path::Path) -> String {
        let first = self.message.lines().find(|line| !line.trim().is_empty()).unwrap_or("no message").trim();
        format!("It hit an error it could not recover from and closed: {first}. Messages already sent are safe. Start Teams again; if it closes the same way, the full error is in {}.", log.display())
    }
}

/// A panic is written to the log, where there was nothing: a launcher
/// swallows stderr, so an app that panicked at startup looked like one
/// that never started. When it takes the app down the desktop says so
/// too, through `notify` (a summary and a body), unless `notices` are
/// off.
fn report_panic(panicked: &Panicked<'_>, log: &std::path::Path, notices: Notices, notify: impl FnOnce(&str, &str) -> Result<()>) {
    log::error!("{}", panicked.log_line());
    if !panicked.takes_the_app_down() || notices == Notices::Off {
        return;
    }
    if let Err(err) = notify(STOPPED, &panicked.notice_body(log)) {
        log::warn!("the desktop notification saying the app stopped wasn't shown: {err:#}. The line above says why it stopped");
    }
}

/// Every panic goes through [`report_panic`], and the log is written
/// out before the process can go.
fn install_panic_hook(notices: Notices) {
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload.downcast_ref::<&str>().copied().or_else(|| payload.downcast_ref::<String>().map(String::as_str)).unwrap_or("a panic with no message");
        let thread = std::thread::current();
        let panicked = Panicked { message, location: info.location().map(|at| format!("{}:{}", at.file(), at.line())), thread: thread.name() };
        #[cfg(target_os = "linux")]
        report_panic(&panicked, &crate::logging::path(), notices, |summary, body| crate::notify::post_without_window(summary, body, NOTICE_WAIT));
        #[cfg(not(target_os = "linux"))]
        report_panic(&panicked, &crate::logging::path(), notices, |_, _| Ok(()));
        // (Captured only when RUST_BACKTRACE asks for one.)
        let backtrace = std::backtrace::Backtrace::capture();
        if backtrace.status() == std::backtrace::BacktraceStatus::Captured {
            log::error!("the panic's backtrace:\n{backtrace}");
        }
        crate::logging::flush();
    }));
}

/// The desktop notification's title when the window draws on the
/// processor.
const SOFTWARE_RENDERING: &str = "Teams is running without the graphics card";

/// What the desktop says under [`SOFTWARE_RENDERING`]: what it means for
/// the app, and the one cause there is a remedy for.
fn software_rendering_body(device: &str) -> String {
    format!("It is drawing on the processor ({device}), so it will be slow and use more power. If the graphics driver was updated since the computer last started, restarting the computer brings the graphics card back.")
}

/// What the window draws with goes in the log. Drawing on the processor
/// (Mesa's llvmpipe, when the graphics driver can't be used) is said on
/// the desktop too, through `notify` (a summary and a body), unless
/// `notices` are off: the app works there, slowly, and nothing else says
/// why.
fn report_renderer(specs: Option<&gpui::GpuSpecs>, notices: Notices, notify: impl FnOnce(&str, &str) -> Result<()>) {
    let Some(specs) = specs else {
        log::warn!("renderer: the window doesn't say what it draws with, so drawing on the processor would go unnoticed");
        return;
    };
    // (A backend leaves the driver's name or its details empty.)
    let driver = [specs.driver_name.trim(), specs.driver_info.trim()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    if !specs.is_software_emulated {
        log::info!("renderer: {} ({driver})", specs.device_name);
        return;
    }
    log::warn!("renderer: {} ({driver}), on the processor and not the graphics card: the app will be slow. The graphics driver could not be used; if it was updated since the computer last started, restart the computer", specs.device_name);
    if notices == Notices::Off {
        return;
    }
    if let Err(err) = notify(SOFTWARE_RENDERING, &software_rendering_body(&specs.device_name)) {
        log::warn!("the desktop notification saying the app draws on the processor wasn't shown: {err:#}. The line above says so");
    }
}

/// [`report_renderer`] for the app's window, the notification posted
/// from a thread of its own so the window doesn't wait for the desktop.
pub(crate) fn report_window_renderer(specs: Option<gpui::GpuSpecs>) {
    #[cfg(target_os = "linux")]
    report_renderer(specs.as_ref(), Notices::from_env(), |summary, body| {
        let (summary, body) = (summary.to_string(), body.to_string());
        std::thread::Builder::new()
            .name("renderer-notice".into())
            .spawn(move || {
                if let Err(err) = crate::notify::post_without_window(&summary, &body, NOTICE_WAIT) {
                    log::warn!("the desktop notification saying the app draws on the processor wasn't shown: {err:#}");
                }
            })
            .map(|_| ())
            .map_err(anyhow::Error::from)
    });
    #[cfg(not(target_os = "linux"))]
    report_renderer(specs.as_ref(), Notices::from_env(), |_, _| Ok(()));
}

/// What the live copy logs once it has the live lock: where the lock is
/// and which process holds it, so its log shows which copy is live.
fn holding_line(lock: &store::LiveLock) -> String {
    format!("the live copy: process {} holds the live lock at {}", std::process::id(), lock.path().display())
}

fn main() -> Result<()> {
    // Started with a Teams link (the launcher entry's `%U`, a click on an
    // `msteams:` link elsewhere): the running copy opens it and this one
    // ends. With none running, this one starts and opens it itself.
    if let Some(link) = std::env::args().skip(1).find(|arg| teams_model::link::TeamsLink::parse(arg).is_some()) {
        match handoff::send(&link) {
            Ok(()) => return Ok(()),
            Err(handoff::NotHandedOver::NotTaken(why)) => {
                anyhow::bail!("the running copy of Teams did not take the link {link}: {why}. Nothing was opened; open the chat in the app, or try the link again.")
            }
            Err(handoff::NotHandedOver::NoSocket | handoff::NotHandedOver::NobodyListening) => handoff::open_at_launch(link),
        }
    }
    // Which copy this is comes before the log: only the live one rotates
    // teams.log, which the copy a refused one found running is writing.
    // The live lock is held until the process ends.
    let instance = match this_instance() {
        Ok(instance) => instance,
        Err(e) => {
            crate::logging::init_appending();
            // Started from a launcher, the log is out of sight, so on Linux
            // the desktop says why too. Elsewhere the log is all.
            let notices = Notices::from_env();
            #[cfg(target_os = "linux")]
            let refusal = refuse(&e, notices, |summary, body| crate::notify::post_without_window(summary, body, NOTICE_WAIT));
            #[cfg(not(target_os = "linux"))]
            let refusal = refuse(&e, notices, |_, _| Ok(()));
            anyhow::bail!(refusal)
        }
    };
    match &instance {
        Instance::Live { lock } => {
            crate::logging::init();
            log::info!("{}", holding_line(lock));
        }
        Instance::Test => crate::logging::init_at("teams-test.log", crate::logging::GPUI_TARGETS),
    }
    install_panic_hook(Notices::from_env());
    // The composer's dictionary, read while the rest starts.
    spell::start();

    // Two rustls crypto providers are in the dependency graph (our reqwest and
    // zed's reqwest_client), so rustls can't pick one automatically — pin ring.
    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("failed to install the rustls ring crypto provider");

    // 1. Obtain a session: resume a saved one, or mint one from the login
    //    cookies, signing in through the embedded WebKit window first when
    //    the cookies are missing or expired.
    let boot_rt = tokio::runtime::Runtime::new()?;
    let session = match Session::load()? {
        Some(session) => session,
        // Signing in empties the login profile and writes the cookies the
        // live copy shares, and the session it mints couldn't be saved.
        None if matches!(instance, Instance::Test) => {
            let message = "not starting: there is no saved session, and a test copy (TEAMS_NO_PERSIST=1) doesn't sign in, since that writes the session and login cookies it shares with the app you run; nothing was changed. Sign in with that app, then start this copy again";
            log::error!("{message}");
            anyhow::bail!(message)
        }
        None => {
            let session = match boot_rt.block_on(crate::auth::bootstrap_session()) {
                Ok(session) => session,
                Err(e) => {
                    log::info!("no session from saved cookies ({e:#}); signing in");
                    interactive_login()?
                }
            };
            session.save()?;
            session
        }
    };
    let my_id = session.user_id.clone();
    let my_name = session.display_name.clone().unwrap_or_default();
    let tenant_id = session.tenant_id.clone();

    // 2. A tokio runtime drives all network I/O; GPUI awaits results via channels.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();
    // Keep the runtime (and its worker threads) alive for the process lifetime.
    std::mem::forget(runtime);

    let tokens = Arc::new(match instance {
        Instance::Live { .. } => TokenManager::new(session),
        // Its rotated refresh tokens stay in memory: session.json is the
        // live copy's.
        Instance::Test => TokenManager::ephemeral(session),
    });
    let client = Arc::new(match instance {
        // A test copy asked to only watch (`TEAMS_OBSERVER=1`): every write
        // but the notes chat's is refused before any request, so a gesture
        // can be tried on real data.
        Instance::Test if std::env::var_os("TEAMS_OBSERVER").is_some() => TeamsClient::new_observer(tokens),
        _ => TeamsClient::new(tokens),
    });

    // 3. Launch the GPUI client.
    let app = gpui_platform::application().with_assets(AppAssets);
    #[cfg(target_os = "linux")]
    ensure_desktop_entry();
    app.run(move |cx| {
        gpui_component::init(cx);
        crate::ui::bind_composer_keys(cx);
        #[cfg(target_os = "macos")]
        {
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
            cx.set_menus([gpui::Menu::new("Microsoft Teams")
                .items([gpui::MenuItem::action("Quit Microsoft Teams", Quit)])]);
        }
        // Who we are to the desktop: notifications carry this as their
        // desktop-entry hint, so the shell can attribute them (and their
        // clicks) to us.
        cx.set_app_identity("teams-client", "Microsoft Teams");
        crate::theme::init(cx);
        // Remote images (inline Fluent emoji from the Teams CDN) render through
        // gpui's image element, which needs an HTTP client to fetch URIs.
        match reqwest_client::ReqwestClient::user_agent("teams-client") {
            Ok(http) => cx.set_http_client(Arc::new(SmudgeHttp::wrap(Arc::new(http)))),
            Err(e) => log::warn!(
                "no HTTP client for remote images; inline emoji will fall back to text: {e}"
            ),
        }

        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(window_size(), cx)),
            // AppKit supplies the titlebar, traffic lights, and window gestures
            // on macOS. Linux keeps the client-drawn frame and controls.
            titlebar: cfg!(target_os = "macos").then(Default::default),
            window_decorations: Some(if cfg!(target_os = "macos") {
                gpui::WindowDecorations::Server
            } else {
                gpui::WindowDecorations::Client
            }),
            window_background: if cfg!(target_os = "macos") {
                WindowBackgroundAppearance::Opaque
            } else {
                WindowBackgroundAppearance::Transparent
            },
            window_min_size: Some(size(px(720.), px(480.))),
            app_id: Some("teams-client".into()),
            ..Default::default()
        };

        cx.spawn(async move |cx| {
            cx.open_window(window_options, |window, cx| {
                window.set_window_title("Microsoft Teams");
                #[cfg(target_os = "macos")]
                {
                    let main_window = window.window_handle().window_id();
                    cx.on_window_closed(move |cx, closed| {
                        if closed == main_window {
                            cx.quit();
                        }
                    }).detach();
                }
                let view = cx.new(|cx| {
                    AppRoot::new(
                        client.clone(),
                        handle.clone(),
                        my_id.clone(),
                        my_name.clone(),
                        tenant_id.clone(),
                        window,
                        cx,
                    )
                });
                // Our own rounded client frame (`chrome::window_frame`) draws the
                // border + shadow, so disable Root's square window frame, and make
                // Root's full-window background transparent so our frame's shadow
                // inset shows the desktop instead of an opaque black border.
                cx.new(|cx| {
                    use gpui::Styled as _;
                    Root::new(view, window, cx)
                        .bordered(false)
                        .bg(gpui::transparent_black())
                })
            })
            .expect("failed to open the main window");
            // The login helper is a separate macOS app. Bring this app forward
            // after its main window exists, taking over from the closed helper.
            #[cfg(target_os = "macos")]
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    });
    // The model thread must not be mid-inference when the process exits.
    crate::call::background::Matting::shutdown();
    crate::call::background::keep_shutdown();

    Ok(())
}

/// Install the launcher entry matching the windows' app id, from the same
/// template as `scripts/install-desktop.sh` (Microsoft Teams name,
/// `Icon=teams-client`), with `Exec` pointing at the running binary so a
/// `cargo run` build counts too. Without an entry, docks and launchers
/// have no name or icon for us, and clicking a notification leaves GNOME's
/// "starting" spinner hanging. An entry whose binary still exists is left
/// as it is: a test run of another build must not move the launcher off
/// the build the user installed. The scalable icon is (re)installed when
/// missing; the script also installs the fixed-size PNGs.
#[cfg(target_os = "linux")]
fn ensure_desktop_entry() {
    let Some(home) = std::env::var_os("HOME") else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    let share = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(&home).join(".local/share"));
    let path = share.join("applications/teams-client.desktop");
    let installed = std::fs::read_to_string(&path).ok();
    let installed_binary_exists = installed
        .as_deref()
        .and_then(|entry| entry.lines().find_map(|line| line.strip_prefix("Exec=")))
        .map(|exec| exec.strip_suffix(" %U").unwrap_or(exec))
        .is_some_and(|binary| std::path::Path::new(binary).exists());
    let entry = include_str!("../assets/branding/teams-client.desktop").replace("@EXEC@", &exe.display().to_string());
    if installed.as_deref() != Some(entry.as_str()) && !installed_binary_exists {
        if let Err(e) = std::fs::create_dir_all(share.join("applications")).and_then(|()| std::fs::write(&path, entry)) {
            log::warn!("couldn't install the desktop entry at {}: {e}", path.display());
        }
    }
    let Some(icon) = crate::store::installed_icon_path() else { return };
    if !icon.exists() {
        if let Err(e) = icon
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&icon, include_bytes!("../assets/branding/teams.svg")))
        {
            log::warn!("couldn't install the app icon at {}: {e}", icon.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_copy_logs_the_lock_it_holds_and_its_pid() {
        let root = std::env::temp_dir().join(format!("teams-client-tests-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        store::set_dirs(root.join("cache"), root.join("data")).expect("only this test sets the store's directories");
        let lock = store::live_lock(std::time::Duration::ZERO).expect("only this test takes the live lock");
        let pid = std::process::id().to_string();
        assert_eq!(std::fs::read_to_string(lock.path()).ok().as_deref().map(str::trim), Some(pid.as_str()), "the lock file names this process");

        let line = holding_line(&lock);
        assert!(line.contains(&format!("process {pid} ")), "{line}");
        assert!(line.contains(&root.join("cache/live.lock").display().to_string()), "{line}");
        drop(lock);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_notice_names_the_copy_holding_the_lock_and_what_to_do() {
        assert_eq!(ALREADY_OPEN, "Teams is already open in another copy");
        let rune = Holder { pid: 4242, binary: Some("teams-rune".into()) };
        assert_eq!(
            already_open_body(Some(&rune)),
            "That copy is teams-rune (process 4242). Only one copy of Teams runs at a time, so this one didn't start, and nothing was changed. Switch to that copy's window, or quit it and start Teams again."
        );
        let unnamed = Holder { pid: 4242, binary: None };
        assert_eq!(
            already_open_body(Some(&unnamed)),
            "That copy is process 4242. Only one copy of Teams runs at a time, so this one didn't start, and nothing was changed. Switch to that copy's window, or quit it and start Teams again."
        );
        assert_eq!(
            already_open_body(None),
            "Only one copy of Teams runs at a time, so this one didn't start, and nothing was changed. Switch to that copy's window, or quit it and start Teams again."
        );
    }

    #[test]
    fn the_holder_is_named_by_its_binary_even_when_rebuilt_under_it() {
        let name = |exe: &str| binary_name(std::path::Path::new(exe));
        assert_eq!(name("/home/u/work/teams-rune/target/release/teams-rune").as_deref(), Some("teams-rune"));
        assert_eq!(name("/home/u/work/teams/target/release/teams (deleted)").as_deref(), Some("teams"));
        assert_eq!(name("/"), None);
    }

    #[test]
    fn a_copy_refused_the_lock_says_why_on_the_desktop_and_in_its_log() {
        let pid = std::process::id();
        let held = store::LiveLockError::Held { path: "/tmp/teams-invented/cache/live.lock".into(), waited: std::time::Duration::from_secs(10), holder: Some(pid) };
        let mut posted = Vec::new();
        let refusal = refuse(&held, Notices::Shown, |summary, body| {
            posted.push((summary.to_string(), body.to_string()));
            Ok(())
        });

        // The log line is the one it always was.
        assert_eq!(refusal, refusal_text(&held));
        assert!(refusal.starts_with(&format!("not starting: another live Teams instance (process {pid}) holds /tmp/teams-invented/cache/live.lock")), "{refusal}");
        // The holder here is this test binary, named as /proc names it
        // (with no /proc, by its pid alone).
        let this_binary = std::env::current_exe().ok().and_then(|exe| exe.file_name().and_then(|n| n.to_str()).map(str::to_string)).filter(|_| cfg!(target_os = "linux"));
        assert_eq!(this_binary.is_some(), cfg!(target_os = "linux"));
        let holder = Holder { pid, binary: this_binary };
        assert_eq!(posted, vec![(ALREADY_OPEN.to_string(), already_open_body(Some(&holder)))]);
        assert_eq!(Holder::of(pid), holder);
    }

    #[test]
    fn a_failed_notification_still_refuses_and_an_unlockable_cache_posts_nothing() {
        let held = store::LiveLockError::Held { path: "/tmp/teams-invented/cache/live.lock".into(), waited: std::time::Duration::from_secs(10), holder: None };
        let mut asked = 0;
        let refusal = refuse(&held, Notices::Shown, |_, _| {
            asked += 1;
            anyhow::bail!("no notification service on this bus")
        });
        assert_eq!(asked, 1);
        assert_eq!(refusal, refusal_text(&held));

        let io = store::LiveLockError::Io { path: "/tmp/teams-invented/cache/live.lock".into(), source: std::io::Error::from(std::io::ErrorKind::PermissionDenied) };
        let mut asked = 0;
        let refusal = refuse(&io, Notices::Shown, |_, _| {
            asked += 1;
            Ok(())
        });
        assert_eq!(asked, 0, "only another copy holding the lock is posted");
        assert!(refusal.starts_with("not starting: couldn't lock /tmp/teams-invented/cache/live.lock"), "{refusal}");
    }

    #[test]
    fn a_panic_on_the_main_thread_is_said_on_the_desktop() {
        let log = std::path::Path::new("/tmp/teams-invented/teams.log");
        let message = "wgpu error: Validation Error\n\nCaused by:\n  In Device::create_render_pipeline";
        let fatal = Panicked { message, location: Some("src/backend/wgpu_core.rs:1409".to_string()), thread: Some("main") };
        assert_eq!(fatal.log_line(), format!("the app stopped: its main thread panicked at src/backend/wgpu_core.rs:1409: {message}"));
        let mut posted = Vec::new();
        report_panic(&fatal, log, Notices::Shown, |summary, body| {
            posted.push((summary.to_string(), body.to_string()));
            Ok(())
        });
        // The first line of the error, what is safe, what to do, where
        // the rest is.
        assert_eq!(
            posted,
            vec![(
                STOPPED.to_string(),
                "It hit an error it could not recover from and closed: wgpu error: Validation Error. Messages already sent are safe. Start Teams again; if it closes the same way, the full error is in /tmp/teams-invented/teams.log.".to_string()
            )]
        );

        // A copy with notifications off, and a thread the app outlives,
        // post nothing.
        let mut asked = 0;
        report_panic(&fatal, log, Notices::Off, |_, _| {
            asked += 1;
            Ok(())
        });
        let worker = Panicked { message: "index out of bounds", location: None, thread: Some("tokio-runtime-worker") };
        report_panic(&worker, log, Notices::Shown, |_, _| {
            asked += 1;
            Ok(())
        });
        assert_eq!(asked, 0);
        assert_eq!(worker.log_line(), "thread tokio-runtime-worker panicked: index out of bounds. The app keeps running; what that thread was doing is lost");
    }

    #[test]
    fn drawing_on_the_processor_is_said_on_the_desktop() {
        let specs = |software| gpui::GpuSpecs { is_software_emulated: software, device_name: "llvmpipe (LLVM 21.1.0, 256 bits)".to_string(), driver_name: "OpenGL".to_string(), driver_info: "4.5 (Core Profile) Mesa".to_string() };
        let mut posted = Vec::new();
        report_renderer(Some(&specs(true)), Notices::Shown, |summary, body| {
            posted.push((summary.to_string(), body.to_string()));
            Ok(())
        });
        assert_eq!(
            posted,
            vec![(
                SOFTWARE_RENDERING.to_string(),
                "It is drawing on the processor (llvmpipe (LLVM 21.1.0, 256 bits)), so it will be slow and use more power. If the graphics driver was updated since the computer last started, restarting the computer brings the graphics card back.".to_string()
            )]
        );
        // A graphics card, a copy with notifications off and a window
        // that doesn't say post nothing.
        let mut asked = 0;
        let mut count = |_: &str, _: &str| {
            asked += 1;
            Ok(())
        };
        report_renderer(Some(&specs(false)), Notices::Shown, &mut count);
        report_renderer(Some(&specs(true)), Notices::Off, &mut count);
        report_renderer(None, Notices::Shown, &mut count);
        assert_eq!(asked, 0);
    }

    #[test]
    fn a_copy_with_notifications_off_refuses_in_its_log_alone() {
        let held = store::LiveLockError::Held { path: "/tmp/teams-invented/cache/live.lock".into(), waited: std::time::Duration::from_secs(10), holder: None };
        let mut asked = 0;
        let refusal = refuse(&held, Notices::Off, |_, _| {
            asked += 1;
            Ok(())
        });
        assert_eq!(asked, 0, "TEAMS_NO_NOTIFY=1 posts nothing to the desktop");
        assert_eq!(refusal, refusal_text(&held));
    }
}

/// The window's size at launch: 1100 by 760, or what `TEAMS_WINDOW_SIZE`
/// says ("1440x900"), for a screenshot at another size.
fn window_size() -> gpui::Size<gpui::Pixels> {
    let asked = std::env::var("TEAMS_WINDOW_SIZE").ok().and_then(|spec| {
        let (w, h) = spec.split_once('x')?;
        Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))
    });
    let (w, h) = asked.filter(|(w, h)| *w >= 640. && *h >= 480.).unwrap_or((1100., 760.));
    size(px(w), px(h))
}
