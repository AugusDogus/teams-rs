//! A WebView2 InPrivate window for interactive sign-in. As on macOS, the
//! browser stays open until the normal Teams session bootstrap succeeds.

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use tao::{
    dpi::LogicalSize,
    event::{Event, StartCause, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};
use wry::{NewWindowResponse, WebContext, WebViewBuilder, WebViewBuilderExtWindows};

use super::{cookies::Renewal, tokens::bootstrap_from_cookies, Session};

enum Verification {
    Ready(Session, Renewal),
    Retry,
    Failed(anyhow::Error),
}

pub fn interactive_login() -> Result<Session> {
    if !crate::store::persists() {
        bail!("sign-in requires the live copy");
    }
    let path = Session::cookie_path().context("could not locate the login directory")?;
    let profile = Session::login_browser_dir().context("could not locate the sign-in browser profile")?;
    std::fs::create_dir_all(&profile).context("creating the private WebView2 profile")?;
    let runtime = tokio::runtime::Runtime::new().context("starting sign-in verification")?;
    let mut events = EventLoopBuilder::<Verification>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("Sign in to Microsoft Teams")
        .with_inner_size(LogicalSize::new(520, 720))
        .build(&events)?;
    let mut context = WebContext::new(Some(profile));
    let browser = WebViewBuilder::new_with_web_context(&mut context)
        // Wry 0.58's default arguments disable SmartScreen. Leave Edge's
        // protections intact, including any organizational browser policy.
        .with_additional_browser_args("")
        .with_incognito(true)
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_devtools(false)
        .with_download_started_handler(|_, _| false)
        .with_navigation_handler(|url| url.starts_with("https://"))
        .with_url(crate::consts::ORIGIN)
        .build(&window)
        .context("opening sign-in failed. Install or repair Microsoft Edge WebView2 Runtime and try again")?;

    let proxy = events.create_proxy();
    let mut result = None;
    events.run_return(|event, _, flow| {
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            Event::UserEvent(Verification::Ready(session, renewal)) => {
                result = Some(Ok((session, renewal)));
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(Verification::Failed(error)) => {
                result = Some(Err(error));
                *flow = ControlFlow::Exit;
            }
            Event::UserEvent(Verification::Retry) => {
                *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(5));
            }
            Event::NewEvents(StartCause::Init | StartCause::ResumeTimeReached { .. }) => {
                *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(1));
                // Wait for Microsoft's redirects and "Stay signed in?" to finish.
                if !browser.url().is_ok_and(|url| url.starts_with("https://teams.cloud.microsoft/")) {
                    return;
                }
                let jar = match browser.cookies_for_url("https://login.microsoftonline.com/common/oauth2/v2.0/authorize") {
                    Ok(cookies) => login_jar(&cookies),
                    Err(_) => {
                        result = Some(Err(anyhow::anyhow!("WebView2 could not read the sign-in session. Repair WebView2 and try again")));
                        *flow = ControlFlow::Exit;
                        return;
                    }
                };
                let Some(jar) = jar else { return };
                *flow = ControlFlow::Wait;
                let proxy = proxy.clone();
                let path = path.clone();
                runtime.spawn(async move {
                    let verification = match crate::store::write_private_atomic(&path, jar.as_bytes()) {
                        Err(error) => Verification::Failed(anyhow::Error::new(error).context("saving the sign-in session")),
                        Ok(()) => match bootstrap_from_cookies().await {
                            Ok((session, renewal)) => Verification::Ready(session, renewal),
                            Err(_) => Verification::Retry,
                        },
                    };
                    let _ = proxy.send_event(verification);
                });
            }
            _ => {}
        }
    });
    drop(browser);
    let (session, renewal) = result.context("sign-in closed before verification finished. Reopen Teams to try again")??;
    renewal.persist();
    Ok(session)
}

fn login_jar(cookies: &[wry::cookie::Cookie<'_>]) -> Option<String> {
    use std::fmt::Write;

    let mut jar = String::from("# Netscape HTTP Cookie File\n");
    let mut signed_in = false;
    for cookie in cookies {
        let domain = cookie.domain().unwrap_or_default();
        let path = cookie.path().unwrap_or("/");
        let (name, value) = (cookie.name(), cookie.value());
        if !matches!(domain, "login.microsoftonline.com" | "microsoftonline.com")
            || [path, name, value].iter().any(|field| field.contains(['\r', '\n', '\t']))
        {
            continue;
        }
        let prefix = if cookie.http_only() == Some(true) { "#HttpOnly_" } else { "" };
        let secure = if cookie.secure() == Some(true) { "TRUE" } else { "FALSE" };
        let expires = cookie.expires_datetime().map_or(0, |date| date.unix_timestamp());
        // Scope the saved jar to the single host used by silent authorization.
        writeln!(jar, "{prefix}login.microsoftonline.com\tFALSE\t{path}\t{secure}\t{expires}\t{name}\t{value}").ok()?;
        signed_in |= matches!(name, "ESTSAUTH" | "ESTSAUTHPERSISTENT") && !value.is_empty();
    }
    signed_in.then_some(jar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use wry::cookie::Cookie;

    #[test]
    fn only_the_login_origin_can_supply_sign_in_state() {
        let cookie = |domain, value| Cookie::build(("ESTSAUTH", value)).domain(domain).secure(true).http_only(true).build();
        assert_eq!(login_jar(&[cookie("example.com", "fixture")]), None);
        assert_eq!(login_jar(&[cookie("login.microsoftonline.com", "x\ny")]), None);
        let jar = login_jar(&[cookie(".microsoftonline.com", "fixture")]).unwrap_or_default();
        assert!(jar.ends_with("#HttpOnly_login.microsoftonline.com\tFALSE\t/\tTRUE\t0\tESTSAUTH\tfixture\n"));
    }
}
