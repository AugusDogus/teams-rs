//! WKWebView captures login cookies; the PKCE bootstrap returns the session.

use anyhow::{bail, Context, Result};

use super::Session;

pub fn interactive_login() -> Result<Session> {
    let path = Session::cookie_path().context("could not determine the login cookie path")?;
    let status = crate::macos::helper()
        .arg("login")
        .arg(path)
        .status()
        .context("could not start the macOS login helper; rebuild the app bundle")?;
    if !status.success() {
        bail!("sign-in did not complete ({status}); reopen the app to try again");
    }
    let runtime = tokio::runtime::Runtime::new()
        .context("creating the runtime for macOS cookie sign-in")?;
    runtime.block_on(super::bootstrap_session())
        .context("macOS login cookies could not mint a session; reopen the app to try again")
}
