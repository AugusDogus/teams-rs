//! Interactive sign-in via an embedded WebKitGTK window.
//!
//! We load the Teams web app and let the user authenticate normally (password,
//! MFA, conditional access all handled by Microsoft's own pages). The window's
//! only job is to land Microsoft's long-lived login cookies in our cookie file.
//! Sign-in is complete when those cookies mint a session through
//! [`crate::auth::bootstrap_session`] (the silent `authorize?prompt=none` the
//! web client does, and that token renewal keeps using afterwards): the auth
//! cookie's mere presence is not enough, since Microsoft sets it before the
//! "Stay signed in?" step, when it doesn't yet carry a usable SSO session.
use anyhow::{bail, Context as _, Result};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use webkit2gtk::{
    CookieManagerExt, CookiePersistentStorage, WebContext, WebView, WebViewExt, WebsiteDataManager, WebsiteDataManagerExt,
};

use super::{cookies::Renewal, tokens::bootstrap_from_cookies, Session};

const LOGIN_URL: &str = "https://teams.cloud.microsoft/";

/// How often the captured cookies are tried while the signed-in web app is
/// showing but they don't mint a session yet.
const VERIFY_EVERY: Duration = Duration::from_secs(5);

/// Show the sign-in window and block until the captured login cookies mint a
/// session (returned), or the user closes the window first (an error).
pub fn interactive_login() -> Result<Session> {
    let scratch = super::cookies::login_scratch()?;
    let cookie_path = scratch.path().join("cookies.txt");
    // WebKitGTK's DMABUF renderer crashes on some (nested/virtualized) Wayland
    // compositors with "Error 71 (Protocol error)". Forcing it off makes the
    // login window render reliably everywhere; it only costs a little GPU
    // acceleration for this one-time window. Respect an explicit user override.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    if gtk::init().is_err() {
        bail!("failed to initialize GTK for the login window (is a display available?)");
    }

    // A fresh browser every time: the window's WebKit profile lives in a
    // directory of its own, emptied first, so nothing a previous sign-in left
    // (the web app's cached tokens above all) carries over. The default
    // context would otherwise scatter that state through our data directory.
    let profile = Session::login_browser_dir();
    if let Some(dir) = &profile {
        let _ = std::fs::remove_dir_all(dir);
    }
    let mut manager = WebsiteDataManager::builder();
    if let Some(dir) = &profile {
        manager = manager
            .base_data_directory(dir.join("data").to_string_lossy().as_ref())
            .base_cache_directory(dir.join("cache").to_string_lossy().as_ref());
    }
    let manager = manager.build();
    let context = WebContext::with_website_data_manager(&manager);
    let webview = WebView::builder().web_context(&context).build();

    // The browser writes only to the pending sign-in's private directory.
    // Closing it before verification must leave the saved account intact.
    let cm = manager.cookie_manager().context("opening the sign-in cookie store")?;
    cm.set_persistent_storage(&cookie_path.to_string_lossy(), CookiePersistentStorage::Text);
    drop(cm);

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Sign in to Microsoft Teams");
    window.set_default_size(520, 720);
    window.add(&webview);

    // Closing the window just ends the loop; the teardown below is the one
    // place the window is destroyed, on this path and the signed-in one.
    window.connect_delete_event(|_, _| {
        log::debug!("login window closed by the user");
        gtk::main_quit();
        glib::Propagation::Stop
    });

    // Once Microsoft has redirected back to the Teams app with the auth cookie
    // in the jar, try the cookies for real (off the GTK thread): the window
    // closes when they mint a session, and keeps showing the signed-in web app
    // meanwhile. Trying only after the redirect means the "Stay signed in?"
    // prompt gets answered first.
    let session: Rc<RefCell<Option<(Session, Renewal)>>> = Rc::new(RefCell::new(None));
    let (tx, rx) = std::sync::mpsc::channel::<Result<(Session, Renewal)>>();
    let verifying = Rc::new(Cell::new(false));
    let last_try = Rc::new(Cell::new(None::<Instant>));
    {
        let session = session.clone();
        let webview = webview.clone();
        glib::timeout_add_local(Duration::from_millis(500), move || {
            if let Ok(result) = rx.try_recv() {
                verifying.set(false);
                match result {
                    Ok(s) => {
                        *session.borrow_mut() = Some(s);
                        gtk::main_quit();
                        return glib::ControlFlow::Break;
                    }
                    Err(e) => log::info!("login cookies don't mint a session yet: {e:#}"),
                }
            }
            let back_on_teams = webview.uri().is_some_and(|u| u.starts_with(LOGIN_URL));
            let due = last_try.get().is_none_or(|t| t.elapsed() >= VERIFY_EVERY);
            if !verifying.get() && due && back_on_teams {
                let Ok(jar) = std::fs::read_to_string(&cookie_path) else { return glib::ControlFlow::Continue };
                if !jar.contains("ESTSAUTHPERSISTENT") {
                    return glib::ControlFlow::Continue;
                }
                verifying.set(true);
                last_try.set(Some(Instant::now()));
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let result = tokio::runtime::Runtime::new()
                        .context("tokio runtime for the cookie bootstrap")
                        .and_then(|rt| rt.block_on(bootstrap_from_cookies(Some(jar))));
                    let _ = tx.send(result);
                });
            }
            glib::ControlFlow::Continue
        });
    }

    webview.load_uri(LOGIN_URL);
    window.show_all();
    gtk::main();

    // Tear the window down before handing control to GPUI. The GTK loop has
    // stopped, so the destroy has to be flushed to the display server by
    // hand: otherwise the compositor keeps showing the dead window's last
    // frame and soon reports it as not responding.
    log::debug!("tearing down the login window");
    window.hide();
    unsafe {
        window.destroy();
    }
    drop(webview);
    drop(context);
    drop(manager);
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        if gtk::events_pending() {
            gtk::main_iteration_do(false);
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    log::debug!("login window torn down");

    let minted = session.borrow_mut().take();
    match minted {
        Some((session, renewal)) => {
            renewal.save()?;
            Ok(session)
        }
        None => bail!("login window was closed before sign-in completed"),
    }
}
