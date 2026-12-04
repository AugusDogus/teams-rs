//! GPUI's adapter for the shared Teams shortcuts.

pub use teams_model::keymap::{Command, Group, Keymap, Shortcut};

pub fn key_press(keystroke: &gpui::Keystroke) -> teams_model::keymap::KeyPress<'_> {
    let modifiers = keystroke.modifiers;
    teams_model::keymap::KeyPress {
        key: &keystroke.key,
        ctrl: modifiers.control,
        platform: modifiers.platform,
        alt: modifiers.alt,
        shift: modifiers.shift,
    }
}
