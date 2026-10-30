//! The window's keyboard shortcuts in one map (deadbolt's `keys.rs`): what
//! the buttons' tooltips name (`.shortcut()`) and the search palette's key
//! column shows (rune-kit `Keybind`s), so the two never disagree with the
//! keys `shell::on_key` takes. Ctrl off macOS, as the official client's.

/// The primary modifier's name.
const PRIMARY: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Search,
    NewChat,
    Filter,
    Activity,
    Chat,
    Calendar,
    Settings,
    Sidebar,
}

/// Each shortcut's keys, as `Keybind` draws them.
pub const SHORTCUTS: &[(Act, &[&str])] = &[
    (Act::Search, &[PRIMARY, "K"]),
    (Act::NewChat, &[PRIMARY, "N"]),
    (Act::Filter, &[PRIMARY, "E"]),
    (Act::Activity, &[PRIMARY, "1"]),
    (Act::Chat, &[PRIMARY, "2"]),
    (Act::Calendar, &[PRIMARY, "4"]),
    (Act::Settings, &[PRIMARY, ","]),
    (Act::Sidebar, &[PRIMARY, "Shift", "B"]),
];

/// `act`'s keys.
pub fn keys(act: Act) -> &'static [&'static str] {
    SHORTCUTS.iter().find(|(a, _)| *a == act).map_or(&[], |(_, keys)| keys)
}

/// `act`'s keys as a tooltip names them ("Ctrl+N"): what a kit button's
/// `.shortcut()` takes.
pub fn label(act: Act) -> String {
    keys(act).join(if cfg!(target_os = "macos") { "" } else { "+" })
}

/// The keys of the shortcut a hint names ([`label`]'s words), for a
/// `Keybind` in its place.
pub fn keys_of(hint: &str) -> Option<&'static [&'static str]> {
    SHORTCUTS.iter().map(|(a, keys)| (*a, *keys)).find(|(a, _)| label(*a) == hint).map(|(_, keys)| keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_names_its_keys_and_a_time_none() {
        assert_eq!(label(Act::NewChat), if cfg!(target_os = "macos") { "⌘N" } else { "Ctrl+N" });
        assert_eq!(keys_of(&label(Act::Settings)), Some(keys(Act::Settings)));
        assert_eq!(keys_of("5m"), None);
    }
}
