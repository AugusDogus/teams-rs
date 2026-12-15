use std::borrow::Cow;

use rune::{Key, KeyEvent, Tx};
use teams_model::AppView;
use teams_model::keymap::{Command, KeyPress, Shortcut};

use crate::state::{Pane, Teams};

pub(crate) fn key_name(key: &Key) -> Option<Cow<'_, str>> {
    let name = match key {
        Key::Command(' ') => "space",
        Key::Command(c) => return Some(Cow::Owned(c.to_lowercase().to_string())),
        Key::Text(text) if text == " " => "space",
        Key::Text(text) if text.chars().count() == 1 => return Some(Cow::Owned(text.to_lowercase())),
        Key::Function(number) => return Some(Cow::Owned(format!("f{number}"))),
        Key::Enter => "enter",
        Key::Backspace => "backspace",
        Key::Delete => "delete",
        Key::Tab => "tab",
        Key::Escape => "escape",
        Key::Left => "left",
        Key::Right => "right",
        Key::Up => "up",
        Key::Down => "down",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::Insert => "insert",
        _ => return None,
    };
    Some(Cow::Borrowed(name))
}

pub(crate) fn key_press<'a>(ev: &KeyEvent, key: &'a str) -> KeyPress<'a> {
    let m = ev.mods;
    let mac = cfg!(target_os = "macos");
    KeyPress { key, ctrl: m.ctrl || (!mac && m.cmd), platform: m.logo || (mac && m.cmd), alt: m.alt, shift: m.shift }
}

pub(crate) fn record(ev: &KeyEvent) -> Option<Shortcut> {
    Shortcut::recorded(&key_press(ev, &key_name(&ev.key)?))
}

impl Teams {
    pub(crate) fn shortcut_label(&self, command: Command) -> Option<String> {
        self.m.read().prefs.keybindings.label(command)
    }

    pub(crate) fn shortcut_caps(&self, command: Command) -> Vec<String> {
        self.m.read().prefs.keybindings.hint(command)
    }

    pub(crate) fn shortcut_command(&self, ev: &KeyEvent) -> Option<Command> {
        let key = key_name(&ev.key)?;
        let key = key_press(ev, &key);
        let model = self.m.read();
        let bindings = &model.prefs.keybindings;
        bindings.command_for(&key, model.call.call.is_some()).or_else(|| {
            // Keep Rune's original sidebar shortcut as a fallback until it is reassigned.
            (ev.is_command('e') && !ev.mods.shift && !ev.mods.alt && !bindings.is_custom(Command::SidebarSearch))
                .then_some(Command::SidebarSearch)
        })
    }

    pub(crate) fn run_shortcut(&mut self, command: Command, pane: Option<Pane>, tx: &mut Tx) -> bool {
        match command {
            Command::SidebarSearch => {
                if self.ui.shell.collapsed() {
                    self.set_sidebar_collapsed(false, tx);
                } else {
                    tx.instant();
                }
                self.ui.shell.filter.focused = true;
                return true;
            }
            Command::SearchOpen => self.open_search(),
            Command::SettingsOpen => self.open_settings(),
            Command::ViewActivity => self.show_view(AppView::Activity),
            Command::ViewChat => self.show_view(AppView::Chat),
            Command::ViewCalendar => self.show_view(AppView::Calendar),
            Command::ChatNew => self.open_new_chat(),
            Command::ChatPrevious | Command::ChatNext => self.select_adjacent(command == Command::ChatNext, tx),
            Command::ComposerStash => {
                let pane = pane.or_else(|| Pane::ALL.into_iter().find(|pane| self.composer(*pane).edit.focused)).unwrap_or(Pane::Main);
                self.stash_shortcut(pane);
            }
            Command::CallMute => self.toggle_mute(),
            Command::CallCamera => self.toggle_camera(),
            Command::CallHangUp => self.end_call(),
        }
        tx.instant();
        true
    }
}
