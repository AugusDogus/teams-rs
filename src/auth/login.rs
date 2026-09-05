//! Interactive sign-in via an embedded WebKitGTK window.
//!
//! We load the Teams web app and let the user authenticate normally (password,
//! MFA, conditional access all handled by Microsoft's own pages). The window's
//! only job is to land Microsoft's long-lived login cookies in our cookie file:
//! once the auth cookie is there the window closes, and the caller mints the
//! session from the cookies with [`crate::auth::bootstrap_session`], the same
//! silent `authorize?prompt=none` the web client does and that token renewal
//! keeps using afterwards.
use anyhow::{bail, Result};
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use webkit2gtk::{
    CookieManagerExt, CookiePersistentStorage, WebContext, WebView, WebViewExt, WebsiteDataManager, WebsiteDataManagerExt,
};

use crate::auth::Session;

const LOGIN_URL: &str = "https://teams.cloud.microsoft/";

/// Show the sign-in window and block until the login cookies are captured
/// (the caller then mints the session from them) or the user closes the
/// window first (an error).
pub fn interactive_login() -> Result<()> {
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

    // Persist the auth cookies (ESTSAUTHPERSISTENT et al.) to a Netscape-format
    // file as they land. They are HttpOnly, so the cookie store is the only way
    // to them.
    if let Some(cookie_path) = Session::cookie_path() {
        if let Some(parent) = cookie_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Some(cm) = manager.cookie_manager() {
            cm.set_persistent_storage(
                &cookie_path.to_string_lossy(),
                CookiePersistentStorage::Text,
            );
        }
    }

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Sign in to Microsoft Teams");
    window.set_default_size(520, 720);
    window.add(&webview);

    window.connect_delete_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });

    // Sign-in is done once the long-lived auth cookie lands: close and let the
    // caller mint the session (the same pattern the marketplace app uses).
    let cookies_ready = Rc::new(RefCell::new(false));
    {
        let cookies_ready = cookies_ready.clone();
        glib::timeout_add_seconds_local(1, move || {
            if cookie_jar_has_auth() {
                *cookies_ready.borrow_mut() = true;
                gtk::main_quit();
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    webview.load_uri(LOGIN_URL);
    window.show_all();
    gtk::main();

    // Tear the window down so we can hand control to GPUI cleanly.
    unsafe {
        window.destroy();
    }

    if *cookies_ready.borrow() || cookie_jar_has_auth() {
        return Ok(());
    }
    bail!("login window was closed before sign-in completed")
}

/// True once the persisted cookie jar holds the long-lived auth cookie.
fn cookie_jar_has_auth() -> bool {
    Session::cookie_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| t.contains("ESTSAUTHPERSISTENT"))
        .unwrap_or(false)
}
