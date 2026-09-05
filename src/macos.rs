//! The native helper owns Cocoa event loops independently of GPUI.

use std::path::PathBuf;
use std::process::Command;

pub(crate) fn helper() -> Command {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("teams-macos")))
        .filter(|path| path.is_file());
    Command::new(bundled.unwrap_or_else(|| PathBuf::from(env!("TEAMS_MACOS_HELPER"))))
}
