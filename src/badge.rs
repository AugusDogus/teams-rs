//! The unread count on our launcher icon, through the `LauncherEntry`
//! D-Bus signal (`com.canonical.Unity.LauncherEntry.Update`) that KDE
//! Plasma, GNOME's docks and Unity read: no service to register, just a
//! broadcast on the session bus naming our desktop entry.

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;

    use anyhow::{Context, Result};
    use tokio::sync::OnceCell;
    use zbus::zvariant::Value;

    static BUS: OnceCell<zbus::Connection> = OnceCell::const_new();

    /// Show `count` on the launcher icon; 0 hides the badge.
    pub async fn set_count(count: u64) -> Result<()> {
        let bus = BUS
            .get_or_try_init(|| async { zbus::Connection::session().await })
            .await
            .context("connecting to the session bus for the launcher badge")?;
        let mut props: HashMap<&str, Value<'_>> = HashMap::new();
        props.insert("count", Value::I64(count as i64));
        props.insert("count-visible", Value::Bool(count > 0));
        bus.emit_signal(
            None::<zbus::names::BusName<'_>>,
            "/com/canonical/unity/launcherentry/teams_client",
            "com.canonical.Unity.LauncherEntry",
            "Update",
            &("application://teams-client.desktop", props),
        )
        .await
        .context("emitting the launcher badge signal")
    }
}

#[cfg(target_os = "linux")]
pub use linux::set_count;

#[cfg(not(target_os = "linux"))]
pub async fn set_count(_count: u64) -> anyhow::Result<()> {
    Ok(())
}
