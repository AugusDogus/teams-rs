use std::sync::Arc;

use anyhow::Result;
use gpui::{
    px, size, AppContext as _, WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use gpui_component::Root;
use teams_client::ui::icons::AppAssets;
use teams_client::ui::streamer::SmudgeHttp;

use teams_client::api::TeamsClient;
use teams_client::auth::{interactive_login, Session, TokenManager};
use teams_client::ui::AppRoot;

fn main() -> Result<()> {
    teams_client::logging::init();

    // Two rustls crypto providers are in the dependency graph (our reqwest and
    // zed's reqwest_client), so rustls can't pick one automatically — pin ring.
    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("failed to install the rustls ring crypto provider");

    // 1. Obtain a session: resume a saved one, or sign in via the embedded
    //    WebKit login window and persist the captured refresh token.
    let boot_rt = tokio::runtime::Runtime::new()?;
    let session = match Session::load()? {
        Some(session) => session,
        None => {
            // No saved session — but if we still hold valid login cookies from a
            // prior sign-in, mint a session from them silently (no window).
            let from_cookies = boot_rt.block_on(teams_client::auth::bootstrap_session());
            let session = match from_cookies {
                Ok(session) => session,
                Err(_) => {
                    // Cookies gone/expired: sign in interactively. The scraper
                    // may catch a refresh token (Some); otherwise we capture the
                    // cookies (None) and mint the session from them.
                    match interactive_login()? {
                        Some(session) => session,
                        None => boot_rt
                            .block_on(teams_client::auth::bootstrap_session())
                            .map_err(|e| anyhow::anyhow!("cookie sign-in failed: {e:#}"))?,
                    }
                }
            };
            session.save()?;
            session
        }
    };
    let my_id = session.user_id.clone();
    let my_name = session.display_name.clone().unwrap_or_default();

    // 2. A tokio runtime drives all network I/O; GPUI awaits results via channels.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();
    // Keep the runtime (and its worker threads) alive for the process lifetime.
    std::mem::forget(runtime);

    let tokens = Arc::new(TokenManager::new(session));
    let client = Arc::new(TeamsClient::new(tokens));

    // 3. Launch the GPUI client.
    let app = gpui_platform::application().with_assets(AppAssets);
    ensure_desktop_entry();
    app.run(move |cx| {
        gpui_component::init(cx);
        // Who we are to the desktop: notifications carry this as their
        // desktop-entry hint, so the shell can attribute them (and their
        // clicks) to us.
        cx.set_app_identity("teams-client", "Microsoft Teams");
        teams_client::theme::init(cx);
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
            // Client-side decorations: no OS titlebar, so we draw the rounded
            // frame (via gpui-component Root) and our own window controls.
            titlebar: None,
            window_decorations: Some(gpui::WindowDecorations::Client),
            // Transparent so the client frame's shadow inset shows the desktop
            // (the floating rounded-window look), not an opaque black border.
            window_background: WindowBackgroundAppearance::Transparent,
            window_min_size: Some(size(px(720.), px(480.))),
            app_id: Some("teams-client".into()),
            ..Default::default()
        };

        cx.spawn(async move |cx| {
            cx.open_window(window_options, |window, cx| {
                // No OS titlebar, but the X11/Wayland title still labels the
                // window in taskbars, docks, and alt-tab.
                window.set_window_title("Microsoft Teams");
                let view = cx.new(|cx| {
                    AppRoot::new(
                        client.clone(),
                        handle.clone(),
                        my_id.clone(),
                        my_name.clone(),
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
        })
        .detach();
    });

    Ok(())
}

/// Install (or refresh) the launcher entry matching the windows' app id,
/// from the same template as `scripts/install-desktop.sh` (Microsoft Teams
/// name, `Icon=teams-client`), with `Exec` pointing at the running binary
/// so `cargo run` builds count too. Without an entry, docks and launchers
/// have no name or icon for us, and clicking a notification leaves GNOME's
/// "starting" spinner hanging. The scalable icon is (re)installed when
/// missing; the script also installs the fixed-size PNGs.
fn ensure_desktop_entry() {
    let Some(home) = std::env::var_os("HOME") else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    let share = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(&home).join(".local/share"));
    let entry = include_str!("../assets/branding/teams-client.desktop").replace("@EXEC@", &exe.display().to_string());
    let path = share.join("applications/teams-client.desktop");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(entry.as_str()) {
        if let Err(e) = std::fs::create_dir_all(share.join("applications")).and_then(|()| std::fs::write(&path, entry)) {
            log::warn!("couldn't install the desktop entry at {}: {e}", path.display());
        }
    }
    let Some(icon) = teams_client::notify::installed_icon_path() else { return };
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
