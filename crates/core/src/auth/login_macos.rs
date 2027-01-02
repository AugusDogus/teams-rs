//! Keep WKWebView open until its login cookies successfully mint a session.

use std::{future::Future, process::Stdio};

use anyhow::{bail, Context, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

use super::{Session, SessionLocation};

pub fn interactive_login() -> Result<Session> {
    interactive_login_to(&Session::default_location()?)
}

pub fn interactive_login_to(location: &SessionLocation) -> Result<Session> {
    let scratch = super::cookies::login_scratch()?;
    let path = scratch.path().join("cookies.txt");
    let target_cookies = location.cookies.clone();
    let mut command = Command::from(crate::macos::helper());
    command.arg("login").arg(&path);
    let runtime =
        tokio::runtime::Runtime::new().context("creating the runtime for macOS cookie sign-in")?;
    let (session, renewal) = runtime.block_on(login_with_helper(command, || async {
        let jar = std::fs::read_to_string(&path).context("reading the pending sign-in")?;
        super::tokens::bootstrap_from_cookies_at(target_cookies.clone(), Some(jar)).await
    }))?;
    renewal.save()?;
    Ok(session)
}

async fn login_with_helper<T, F, Fut>(mut command: Command, mut bootstrap: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("could not start the macOS login helper; rebuild the app bundle")?;
    let result = async {
        let mut requests = child.stdout.take().context("macOS login helper has no output pipe")?;
        let mut replies = child.stdin.take().context("macOS login helper has no input pipe")?;
        loop {
            // V = cookies saved after returning to Teams; S = session ready;
            // R = retry. Only control bytes cross the pipes, never credentials.
            let request = requests.read_u8().await
                .context("sign-in window closed before completion; reopen the app to try again")?;
            if request != b'V' {
                bail!("invalid macOS login request; rebuild and reopen the app");
            }
            let session = tokio::select! {
                biased;
                status = child.wait() => {
                    bail!("sign-in window exited ({}) before verification completed; reopen the app to try again", status?);
                }
                result = bootstrap() => result,
            };
            match session {
                Ok(session) => {
                    replies.write_all(b"S").await.context("closing the verified macOS login window")?;
                    let status = child.wait().await.context("waiting for the macOS login window to close")?;
                    if !status.success() {
                        bail!("sign-in did not complete ({status}); reopen the app to try again");
                    }
                    return Ok(session);
                }
                Err(e) => {
                    log::info!("login cookies don't mint a session yet: {e:#}");
                    replies.write_all(b"R").await.context("retrying macOS cookie sign-in")?;
                }
            }
        }
    }.await;
    if result.is_err() {
        // Reap the helper on protocol/pipe errors too; kill_on_drop also covers
        // cancellation while a network request is pending.
        child
            .kill()
            .await
            .context("stopping the macOS login helper")?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").arg(script);
        command
    }

    #[tokio::test]
    async fn failed_bootstrap_retries_before_closing() {
        let command = helper(
            r#"
            printf V
            reply=$(dd bs=1 count=1 2>/dev/null)
            [ "$reply" = R ] || exit 2
            printf V
            reply=$(dd bs=1 count=1 2>/dev/null)
            [ "$reply" = S ] || exit 3
        "#,
        );
        let mut attempts = 0;
        let result = login_with_helper(command, || {
            attempts += 1;
            let result = if attempts == 1 {
                Err(anyhow::anyhow!("cookies not ready"))
            } else {
                Ok(Session {
                    refresh_token: "test-token".into(),
                    tenant_id: "test-tenant".into(),
                    user_id: "test-user".into(),
                    display_name: None,
                    email: None,
                    org_name: None,
                })
            };
            std::future::ready(result)
        })
        .await
        .unwrap();
        assert_eq!(attempts, 2);
        assert_eq!(result.user_id, "test-user");
    }

    #[tokio::test]
    async fn closing_window_cancels_pending_bootstrap() {
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            login_with_helper(
                helper("printf V; exit 1"),
                std::future::pending::<Result<Session>>,
            ),
        )
        .await
        .expect("closing login must not wait for the network");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn closing_before_cookies_does_not_attempt_bootstrap() {
        let mut attempts = 0;
        let result = login_with_helper(helper("exit 1"), || {
            attempts += 1;
                std::future::ready(Err::<Session, _>(anyhow::anyhow!("unexpected bootstrap")))
        })
        .await;
        assert!(result.is_err());
        assert_eq!(attempts, 0);
    }
}
