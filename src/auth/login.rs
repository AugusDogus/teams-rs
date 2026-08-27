//! Interactive sign-in via an embedded WebKitGTK window.
//!
//! We load the Teams web app, let the user authenticate normally (password,
//! MFA, conditional access all handled by Microsoft's own pages), and then read
//! the MSAL refresh token straight out of the page's `localStorage`. That single
//! refresh token is the master credential the rest of the app runs on.

use anyhow::{bail, Context, Result};
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use webkit2gtk::{
    CookieManagerExt, CookiePersistentStorage, UserContentInjectedFrames, UserContentManager,
    UserContentManagerExt, UserScript, UserScriptInjectionTime, WebContextExt, WebView, WebViewExt,
    WebsiteDataManagerExt,
};

use crate::auth::Session;

/// Injected into every Teams page. Polls `localStorage` for the MSAL refresh
/// token and, once found, publishes it via `document.title` (the simplest
/// channel to read back from the GTK side).
const INJECT_JS: &str = r#"
(function(){
  var done=false;
  function scan(){
    if(done) return;
    try{
      var rt=null, home=null, name=null;
      for(var i=0;i<localStorage.length;i++){
        var k=localStorage.key(i); var v=localStorage.getItem(k);
        if(!v) continue;
        if(v.indexOf('"credentialType":"RefreshToken"')>=0){
          try{
            var j=JSON.parse(v);
            if(j.secret && (!rt || j.familyId==='1')){ rt=j.secret; home=j.homeAccountId||home; }
          }catch(e){}
        }
        if(v.indexOf('"authorityType"')>=0 && v.indexOf('"localAccountId"')>=0){
          try{
            var a=JSON.parse(v);
            if(a.name) name=a.name;
            if(a.homeAccountId) home=a.homeAccountId;
          }catch(e){}
        }
      }
      if(rt && home){
        done=true;
        document.title='TEAMSAUTH:'+JSON.stringify({rt:rt,home:home,name:name});
      }
    }catch(e){}
  }
  setInterval(scan,1200); scan();
})();
"#;

const LOGIN_URL: &str = "https://teams.cloud.microsoft/";

#[derive(serde::Deserialize)]
struct Payload {
    rt: String,
    home: String,
    name: Option<String>,
}

fn parse_payload(raw: &str) -> Result<Session> {
    let p: Payload = serde_json::from_str(raw).context("decoding auth payload from page")?;
    // homeAccountId is "<objectId>.<tenantId>".
    let (user_id, tenant_id) = p
        .home
        .split_once('.')
        .map(|(u, t)| (u.to_string(), t.to_string()))
        .unwrap_or_else(|| (p.home.clone(), "common".to_string()));
    Ok(Session {
        refresh_token: p.rt,
        tenant_id,
        user_id,
        display_name: p.name,
    })
}

/// Open the login window and block until the user signs in (returning the
/// captured [`Session`]) or closes the window (returning an error).
/// Show the sign-in window. Returns `Some(session)` if a refresh token was
/// scraped directly, or `None` if only the auth cookies were captured (the
/// caller then mints the session from them via [`crate::auth::bootstrap_session`]).
pub fn interactive_login() -> Result<Option<Session>> {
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

    let result: Rc<RefCell<Option<Session>>> = Rc::new(RefCell::new(None));

    let ucm = UserContentManager::new();
    let script = UserScript::new(
        INJECT_JS,
        UserContentInjectedFrames::AllFrames,
        UserScriptInjectionTime::End,
        &[],
        &[],
    );
    ucm.add_script(&script);

    let webview = WebView::builder().user_content_manager(&ucm).build();

    // Persist auth cookies (ESTSAUTHPERSISTENT et al.) to a Netscape-format
    // file so token refresh can do the SPA's silent `authorize?prompt=none`
    // renewal instead of forcing a new interactive login every 24h. HttpOnly
    // cookies can't be read from JS, hence going through the cookie store.
    if let Some(cookie_path) = Session::cookie_path() {
        if let Some(parent) = cookie_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Some(cm) = webview
            .web_context()
            .and_then(|ctx| ctx.website_data_manager())
            .and_then(|dm| dm.cookie_manager())
        {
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

    {
        let result = result.clone();
        webview.connect_title_notify(move |wv| {
            let Some(title) = wv.title() else { return };
            let Some(payload) = title.as_str().strip_prefix("TEAMSAUTH:") else {
                return;
            };
            if result.borrow().is_some() {
                return;
            }
            match parse_payload(payload) {
                Ok(session) => {
                    *result.borrow_mut() = Some(session);
                    gtk::main_quit();
                }
                Err(e) => log::warn!("ignoring malformed auth payload: {e:#}"),
            }
        });
    }

    window.connect_delete_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });

    // Primary completion signal: once the long-lived auth cookie lands, sign-in
    // is done — close and let the caller mint the session from the cookies (the
    // same pattern the marketplace app uses: detect the auth cookie, close).
    // The localStorage scrape above is a fast-path bonus, not a requirement.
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

    // Fast path: the scraper caught a refresh token → full session already.
    if let Some(session) = result.borrow_mut().take() {
        return Ok(Some(session));
    }
    // Otherwise the cookies are what matter; the caller bootstraps from them.
    if *cookies_ready.borrow() || cookie_jar_has_auth() {
        return Ok(None);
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
