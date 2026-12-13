//! Our desktop entry (and the app icon it names), installed for the
//! running binary when none is there yet: docks and launchers take their
//! name and icon from it, and a notification's click ends the startup
//! sequence the shell starts for it only when its `desktop-entry` hint
//! names one.

use std::path::{Path, PathBuf};

/// An app's desktop entry.
pub struct DesktopEntry<'a> {
    /// Its file name under `applications/` (`teams-rune.desktop`).
    pub file_name: &'a str,
    /// Its text, with `@EXEC@` where the running binary's path goes.
    pub template: &'a str,
    /// Where the app's icon is installed (`store::installed_icon_path`),
    /// and the icon (an SVG), put there when missing.
    pub icon: Option<(PathBuf, &'a [u8])>,
}

/// Recognize the launch commands written by current and older installers.
fn installed_binary(entry: &str) -> Option<&Path> {
    let exec = entry.lines().find_map(|line| line.strip_prefix("Exec="))?;
    let exec = exec.strip_prefix("env TEAMS_RUNE_LIVE=1 ").unwrap_or(exec);
    Some(Path::new(exec.strip_suffix(" %U").unwrap_or(exec).trim_matches('"')))
}

#[test]
fn installed_path_survives_the_live_flag_and_url_argument() {
    let path = "/opt/Teams Rune/teams-rune";
    let template = include_str!("../../../assets/branding/teams-rune.desktop");
    for entry in [template.replace("@EXEC@", path), format!("Exec={path} %U"), format!("Exec=env TEAMS_RUNE_LIVE=1 {path} %U")] {
        assert_eq!(installed_binary(&entry), Some(Path::new(path)));
    }
    assert_eq!(installed_binary("[Desktop Entry]\nType=Application"), None);
}

/// Install `entry` in the XDG data dir's `applications`, for the running
/// binary (so a `cargo run` build counts too). Without an entry, docks and
/// launchers have no name or icon for us, and clicking a notification
/// leaves GNOME's "starting" spinner hanging. An entry whose binary still
/// exists is left as it is: a test run of another build must not move the
/// launcher off the build the user installed. The icon is (re)installed
/// when missing. A failure is logged; nothing else depends on it.
pub fn ensure(entry: &DesktopEntry<'_>) {
    let Some(home) = std::env::var_os("HOME") else { return };
    let Ok(exe) = std::env::current_exe() else { return };
    let share = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| Path::new(&home).join(".local/share"));
    let path = share.join("applications").join(entry.file_name);
    let installed = std::fs::read_to_string(&path).ok();
    let installed_binary_exists = installed.as_deref().and_then(installed_binary).is_some_and(Path::exists);
    let text = entry.template.replace("@EXEC@", &exe.display().to_string());
    if installed.as_deref() != Some(text.as_str()) && !installed_binary_exists {
        if let Err(e) = std::fs::create_dir_all(share.join("applications")).and_then(|()| std::fs::write(&path, text)) {
            log::warn!("couldn't install the desktop entry at {}: {e}", path.display());
        }
    }
    let Some((icon, svg)) = &entry.icon else { return };
    if !icon.exists() {
        if let Err(e) = icon.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(icon, svg)) {
            log::warn!("couldn't install the app icon at {}: {e}", icon.display());
        }
    }
}
