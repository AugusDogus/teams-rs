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
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _, Result};

use super::webkit::{Webkit, COOKIES_AS_TEXT, TOPLEVEL};
use super::{cookies::Renewal, tokens::bootstrap_from_cookies_at, Session, SessionLocation};

const LOGIN_URL: &CStr = c"https://teams.cloud.microsoft/";

/// How often the captured cookies are tried while the signed-in web app is
/// showing but they don't mint a session yet.
const VERIFY_EVERY: Duration = Duration::from_secs(5);

/// Show the sign-in window and block until the captured login cookies mint a
/// session (returned), or the user closes the window first (an error).
pub fn interactive_login() -> Result<Session> {
    interactive_login_to(&Session::default_location()?)
}

/// Show a fresh sign-in window and persist verified login cookies to `location`.
pub fn interactive_login_to(location: &SessionLocation) -> Result<Session> {
    let scratch = super::cookies::login_scratch()?;
    let cookie_path = scratch.path().join("cookies.txt");
    // WebKitGTK's DMABUF renderer crashes on some (nested/virtualized) Wayland
    // compositors with "Error 71 (Protocol error)". Forcing it off makes the
    // login window render reliably everywhere; it only costs a little GPU
    // acceleration for this one-time window. Respect an explicit user override.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    let gtk = Webkit::load()?;
    // SAFETY: GTK takes no arguments as null, and this thread is the one
    // that calls it from here on.
    if unsafe { (gtk.gtk_init_check)(null_mut(), null_mut()) } == 0 {
        bail!("failed to initialize GTK for the login window (is a display available?)");
    }

    // A fresh browser every time: the window's WebKit profile lives in a
    // directory of its own, emptied first, so nothing a previous sign-in left
    // (the web app's cached tokens above all) carries over. The default
    // context would otherwise scatter that state through our data directory.
    let profile = Some(location.browser.clone());
    if let Some(dir) = &profile {
        let _ = std::fs::remove_dir_all(dir);
    }
    let kept = |name: &str| profile.as_ref().map(|dir| c_path(&dir.join(name))).transpose();
    let (data, cache) = (kept("data")?, kept("cache")?);
    let cookies = c_path(&cookie_path)?;

    let mut attempt = Attempt {
        cookie_path,
        target_cookies: location.cookies.clone(),
        verifying: None,
        last_try: None,
        minted: None,
    };
    // SAFETY: each function gets the objects its C documentation asks for,
    // on GTK's thread. The strings outlive the calls, which copy them. The
    // window owns the page and outlives every use of it: its close button
    // only ends the loop, and it is destroyed after the timer is gone. The
    // timer's data outlives the timer, and only the timer uses it meanwhile.
    unsafe {
        let end = null::<c_char>();
        let manager = match (&data, &cache) {
            (Some(data), Some(cache)) => (gtk.webkit_website_data_manager_new)(
                c"base-data-directory".as_ptr(), data.as_ptr(), c"base-cache-directory".as_ptr(), cache.as_ptr(), end),
            _ => (gtk.webkit_website_data_manager_new)(end),
        };
        if manager.is_null() {
            bail!("WebKitGTK failed to create a website data manager");
        }
        let context = (gtk.webkit_web_context_new_with_website_data_manager)(manager);
        if context.is_null() {
            (gtk.g_object_unref)(manager);
            bail!("WebKitGTK failed to create a web context");
        }
        let page = (gtk.webkit_web_view_new_with_context)(context);
        if page.is_null() {
            (gtk.g_object_unref)(context);
            (gtk.g_object_unref)(manager);
            bail!("WebKitGTK failed to create a web view");
        }
        // The browser writes only to the pending sign-in's private directory.
        // Closing it before verification must leave the saved account intact.
        let store = (gtk.webkit_website_data_manager_get_cookie_manager)(manager);
        if store.is_null() {
            (gtk.gtk_widget_destroy)(page);
            (gtk.g_object_unref)(context);
            (gtk.g_object_unref)(manager);
            bail!("WebKitGTK failed to obtain the cookie manager");
        }
        (gtk.webkit_cookie_manager_set_persistent_storage)(store, cookies.as_ptr(), COOKIES_AS_TEXT);

        let window = (gtk.gtk_window_new)(TOPLEVEL);
        if window.is_null() {
            (gtk.gtk_widget_destroy)(page);
            (gtk.g_object_unref)(context);
            (gtk.g_object_unref)(manager);
            bail!("GTK failed to create the sign-in window");
        }
        (gtk.gtk_window_set_title)(window, c"Sign in to Microsoft Teams".as_ptr());
        (gtk.gtk_window_set_default_size)(window, 520, 720);
        (gtk.gtk_container_add)(window, page);
        (gtk.g_signal_connect_data)(window, c"delete-event".as_ptr(), closed, (&raw const gtk).cast(), null(), 0);

        let mut ticking = Ticking { gtk: &gtk, page, attempt: &mut attempt };
        let timer = (gtk.g_timeout_add)(500, tick, (&raw mut ticking).cast());
        (gtk.webkit_web_view_load_uri)(page, LOGIN_URL.as_ptr());
        (gtk.gtk_widget_show_all)(window);
        (gtk.gtk_main)();
        (gtk.g_source_remove)(timer);

        // Tear the window down before handing control to Rune. The GTK loop has
        // stopped, so the destroy has to be flushed to the display server by
        // hand: otherwise the compositor keeps showing the dead window's last
        // frame and soon reports it as not responding.
        log::debug!("tearing down the login window");
        (gtk.gtk_widget_hide)(window);
        (gtk.gtk_widget_destroy)(window);
        (gtk.g_object_unref)(context);
        (gtk.g_object_unref)(manager);
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if (gtk.gtk_events_pending)() != 0 {
                (gtk.gtk_main_iteration_do)(0);
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    log::debug!("login window torn down");

    // Cookies being tried as the window closed may have been good.
    let late = || attempt.verifying.as_ref()?.try_recv().ok()?.ok();
    match attempt.minted.or_else(late) {
        Some((session, renewal)) => {
            renewal.save()?;
            Ok(session)
        }
        None => bail!("login window was closed before sign-in completed"),
    }
}

fn c_path(path: &Path) -> Result<CString> {
    CString::new(path.to_string_lossy().as_ref()).with_context(|| format!("the sign-in browser can't use {}", path.display()))
}

type Minted = (Session, Renewal);

/// A sign-in under way.
struct Attempt {
    cookie_path: std::path::PathBuf,
    target_cookies: std::path::PathBuf,
    /// The cookies being tried off the GTK thread.
    verifying: Option<std::sync::mpsc::Receiver<Result<Minted>>>,
    last_try: Option<Instant>,
    minted: Option<Minted>,
}

impl Attempt {
    /// Once Microsoft has redirected back to the Teams app (`page`) with the
    /// auth cookie in the jar, try the cookies for real (off the GTK thread):
    /// the window closes when they mint a session, and keeps showing the
    /// signed-in web app meanwhile. Trying only after the redirect means the
    /// "Stay signed in?" prompt gets answered first. Whether it is done.
    fn poll(&mut self, page: &CStr) -> bool {
        if let Some(result) = self.verifying.as_ref().and_then(|verifying| verifying.try_recv().ok()) {
            self.verifying = None;
            match result {
                Ok(minted) => {
                    self.minted = Some(minted);
                    return true;
                }
                Err(e) => log::info!("login cookies don't mint a session yet: {e:#}"),
            }
        }
        let back_on_teams = page.to_bytes().starts_with(LOGIN_URL.to_bytes());
        let due = self.last_try.is_none_or(|t| t.elapsed() >= VERIFY_EVERY);
        if self.verifying.is_some() || !due || !back_on_teams {
            return false;
        }
        let Ok(jar) = std::fs::read_to_string(&self.cookie_path) else { return false };
        if !jar.contains("ESTSAUTHPERSISTENT") {
            return false;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.verifying = Some(rx);
        self.last_try = Some(Instant::now());
        let target_cookies = self.target_cookies.clone();
        std::thread::spawn(move || {
            let result = tokio::runtime::Runtime::new()
                .context("tokio runtime for the cookie bootstrap")
                .and_then(|rt| rt.block_on(bootstrap_from_cookies_at(target_cookies, Some(jar))));
            let _ = tx.send(result);
        });
        false
    }
}

/// What the timer looks at.
struct Ticking<'a> {
    gtk: &'a Webkit,
    page: super::webkit::Object,
    attempt: &'a mut Attempt,
}

unsafe extern "C" fn tick(data: *mut c_void) -> c_int {
    // SAFETY: the [`Ticking`] it was added with, which outlives the timer.
    let ticking = unsafe { &mut *data.cast::<Ticking>() };
    // SAFETY: a live page; its address is null or good until it changes,
    // which it can't before this returns.
    let at = unsafe { (ticking.gtk.webkit_web_view_get_uri)(ticking.page) };
    let at = if at.is_null() { c"" } else { unsafe { CStr::from_ptr(at) } };
    if ticking.attempt.poll(at) {
        // SAFETY: on GTK's thread, inside its loop.
        unsafe { (ticking.gtk.gtk_main_quit)() };
    }
    1
}

/// Closing the window just ends the loop; the teardown after it is the one
/// place the window is destroyed, on this path and the signed-in one.
unsafe extern "C" fn closed(_window: super::webkit::Object, _event: *mut c_void, gtk: *const c_void) -> c_int {
    log::debug!("login window closed by the user");
    // SAFETY: the [`Webkit`] it was connected with, on GTK's thread, inside
    // its loop.
    unsafe { ((*gtk.cast::<Webkit>()).gtk_main_quit)() };
    1
}
