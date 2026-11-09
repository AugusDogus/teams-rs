//! The unread count on our launcher icon. On Linux, through the
//! `LauncherEntry` D-Bus signal (`com.canonical.Unity.LauncherEntry.Update`)
//! that KDE Plasma, GNOME's docks and Unity read: no service to register,
//! just a broadcast on the session bus naming our desktop entry. On macOS,
//! as the Dock tile's badge label, which AppKit takes on the main thread
//! only (so it is set there, not on the runtime: [`set_dock_count`]).

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;

    use anyhow::{Context, Result};
    use tokio::sync::OnceCell;
    use zbus::zvariant::Value;

    static BUS: OnceCell<zbus::Connection> = OnceCell::const_new();

    /// Show `count` on the launcher icon of the desktop entry `entry`
    /// (its file name without `.desktop`: `teams-client`); 0 hides the
    /// badge.
    pub async fn set_count(entry: &str, count: u64) -> Result<()> {
        let bus = BUS
            .get_or_try_init(|| async { zbus::Connection::session().await })
            .await
            .context("connecting to the session bus for the launcher badge")?;
        let mut props: HashMap<&str, Value<'_>> = HashMap::new();
        props.insert("count", Value::I64(count as i64));
        props.insert("count-visible", Value::Bool(count > 0));
        bus.emit_signal(
            None::<zbus::names::BusName<'_>>,
            signal_path(entry).as_str(),
            "com.canonical.Unity.LauncherEntry",
            "Update",
            &(format!("application://{entry}.desktop"), props),
        )
        .await
        .context("emitting the launcher badge signal")
    }

    /// The object path the signal goes out on, named for the entry (a
    /// D-Bus path element takes letters, digits and underscores only).
    pub(super) fn signal_path(entry: &str) -> String {
        let element: String = entry.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        format!("/com/canonical/unity/launcherentry/{element}")
    }
}

#[cfg(target_os = "linux")]
pub use linux::set_count;

#[cfg(not(target_os = "linux"))]
pub async fn set_count(_entry: &str, _count: u64) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(target_os = "macos")]
mod macos {
    use anyhow::{Context, Result};
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    /// Show `count` on the Dock icon; 0 hides the badge. Main thread only.
    pub fn set_dock_count(count: u64) -> Result<()> {
        let mtm = MainThreadMarker::new().context("setting the Dock badge off the main thread (AppKit allows it only there)")?;
        let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
        NSApplication::sharedApplication(mtm).dockTile().setBadgeLabel(label.as_deref());
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub use macos::set_dock_count;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn the_signal_goes_out_on_a_path_named_for_the_entry() {
        assert_eq!(super::linux::signal_path("teams-client"), "/com/canonical/unity/launcherentry/teams_client");
        assert_eq!(super::linux::signal_path("teams-rune"), "/com/canonical/unity/launcherentry/teams_rune");
    }
}
