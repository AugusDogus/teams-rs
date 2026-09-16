//! How long the session has gone without input, asked of the desktop over
//! D-Bus: Mutter's idle monitor on GNOME, the screensaver service's
//! session idle time on KDE. What the presence service hears as "active"
//! follows this, as the official desktop client's does its machine's idle
//! state; a client that can't ask reports on its windows' focus instead.

use std::time::Duration;

#[cfg(target_os = "linux")]
pub async fn session_idle() -> anyhow::Result<Duration> {
    use anyhow::Context as _;
    let bus = zbus::Connection::session().await.context("connecting to the session bus for the idle time")?;
    let mutter = bus
        .call_method(
            Some("org.gnome.Mutter.IdleMonitor"),
            "/org/gnome/Mutter/IdleMonitor/Core",
            Some("org.gnome.Mutter.IdleMonitor"),
            "GetIdletime",
            &(),
        )
        .await;
    if let Ok(reply) = mutter {
        let ms: u64 = reply.body().deserialize().context("reading Mutter's idle time")?;
        return Ok(Duration::from_millis(ms));
    }
    let reply = bus
        .call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "GetSessionIdleTime",
            &(),
        )
        .await
        .context("no idle monitor answered (Mutter's or the screensaver's)")?;
    let secs: u32 = reply.body().deserialize().context("reading the screensaver's idle time")?;
    Ok(Duration::from_secs(u64::from(secs)))
}

#[cfg(not(target_os = "linux"))]
pub async fn session_idle() -> anyhow::Result<Duration> {
    anyhow::bail!("no idle monitor on this platform")
}
