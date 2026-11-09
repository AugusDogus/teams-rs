use std::sync::Arc;

use anyhow::Result;
use gpui::{
    px, size, AppContext as _, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use gpui_component::Root;
mod badge;
mod idle;
mod mcp;
mod notify;
mod sheet;
mod theme;
mod ui;

// The backend's and the calls' modules under the names the app's code has
// always used (`crate::api`, `crate::call`, ...).
use teams_call::{call, player, transcribe};
use teams_core::{api, auth, logging, notes, openvsx, realtime, store, util};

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
/// starts the next copy before this one has quit. Refused, why.
fn this_instance() -> std::result::Result<Instance, String> {
    if !store::persists() {
        return Ok(Instance::Test);
    }
    match store::live_lock(std::time::Duration::from_secs(10)) {
        Ok(lock) => Ok(Instance::Live { lock }),
        Err(e @ store::LiveLockError::Held { .. }) => Err(format!(
            "not starting: {e}. Only one live copy of Teams may run, since two would write the same cache, drafts and session under each other; nothing was changed. Quit the other copy (or let it finish quitting) and start this one again; a copy for testing beside it runs with TEAMS_NO_PERSIST=1"
        )),
        Err(e) => Err(format!("not starting: {e}. Without the live lock this copy can't know it is the only one writing the cache, drafts and session; nothing was changed. Check that the cache directory is writable, then start again")),
    }
}

/// What the live copy logs once it has the live lock: where the lock is
/// and which process holds it, so its log shows which copy is live.
fn holding_line(lock: &store::LiveLock) -> String {
    format!("the live copy: process {} holds the live lock at {}", std::process::id(), lock.path().display())
}

fn main() -> Result<()> {
    // Which copy this is comes before the log: only the live one rotates
    // teams.log, which the copy a refused one found running is writing.
    // The live lock is held until the process ends.
    let instance = match this_instance() {
        Ok(instance) => instance,
        Err(refusal) => {
            crate::logging::init_appending();
            log::error!("{refusal}");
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
    let client = Arc::new(TeamsClient::new(tokens));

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
            window_bounds: Some(WindowBounds::centered(size(px(1100.), px(760.)), cx)),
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
}
