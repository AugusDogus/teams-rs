use rune::{El, Key, KeyEvent, col, icon, row, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize};
use teams_model::keymap::{Command, Group, Shortcut};

use super::view::{section, setting_row_marked};
use crate::chrome::Dialog;
use crate::look::{self, Look};
use crate::state::Teams;

#[derive(Clone)]
pub(super) struct Edit {
    command: Command,
    slot: Option<usize>,
    shortcut: Option<Shortcut>,
}

impl Teams {
    fn start_shortcut(&mut self, command: Command, slot: Option<usize>) {
        self.ui.settings.key_edit = Some(Edit { command, slot, shortcut: None });
    }

    fn save_shortcut(&mut self) {
        let Some(Edit { command, slot, shortcut: Some(shortcut) }) = self.ui.settings.key_edit.take() else { return };
        self.m.write().prefs.keybindings.set(command, slot, shortcut);
        self.prefs_changed();
    }

    fn edit_shortcut_key(&mut self, event: &KeyEvent) -> bool {
        let Some(edit) = self.ui.settings.key_edit.as_mut() else { return false };
        let mods = event.mods;
        let bare = !(mods.shift || mods.alt || mods.ctrl || mods.logo || mods.cmd);
        if bare && event.key == Key::Escape {
            self.ui.settings.key_edit = None;
        } else if bare && event.key == Key::Enter {
            if edit.shortcut.is_some() {
                self.save_shortcut();
            }
        } else if let Some(shortcut) = crate::keymap::record(event) {
            edit.shortcut = Some(shortcut);
        }
        true
    }
}

pub(super) fn view(s: &Teams, t: &Look) -> El {
    let model = s.m.read();
    let keymap = &model.prefs.keybindings;
    col().w_full().gap(20.0).children(Group::ALL.into_iter().map(|group| {
        let mut rows = Vec::new();
        for command in Command::ALL.into_iter().filter(|command| command.group() == group) {
            let keys = keymap.bindings(command);
            for (i, key) in keys.iter().enumerate() {
                let id = format!("keybind-{}-{i}", command as usize);
                let kind = Button::new(key.label()).variant(ButtonVariant::Neutral).control_size(ControlSize::Regular)
                    .help(format!("Change shortcut for {}", command.title()))
                    .on_press(move |s: &mut Teams| s.start_shortcut(command, Some(i))).build(&t.kit).key(format!("{id}-change"));
                let remove = (keys.len() > 1).then(|| action("Remove").on_press(move |s: &mut Teams| {
                    s.m.write().prefs.keybindings.remove(command, i);
                    s.prefs_changed();
                }).build(&t.kit).key(format!("{id}-remove")));
                let add = (i == 0).then(|| action("Add").on_press(move |s: &mut Teams| s.start_shortcut(command, None)).build(&t.kit).key(format!("{id}-add")));
                let reset = (i == 0 && keymap.is_custom(command)).then(|| action("Reset").on_press(move |s: &mut Teams| {
                    s.m.write().prefs.keybindings.reset(command);
                    s.prefs_changed();
                }).build(&t.kit).key(format!("{id}-reset")));
                // Another command on the same keys is said beside them, as
                // the GPUI app's row warns of it (its tip the same words).
                let conflicts = keymap.conflicts(command, key);
                let conflict = (!conflicts.is_empty()).then(|| {
                    let names: Vec<&str> = conflicts.iter().take(3).map(|other| other.title()).collect();
                    let tip = format!("Also the shortcut for {}{}. One you set wins over a default.", names.join(", "), if conflicts.len() > 3 { ", and more" } else { "" });
                    row().key(format!("{id}-conflict")).role("image").label(tip.clone()).help(tip).size(24.0, 24.0).center().child(icon(&crate::icons::TRIANGLE_ALERT, 14.0).color(t.warning))
                });
                let controls = row().gap(4.0).items_center().children(conflict).child(kind).children(add).children(remove).children(reset);
                // A command off its defaults is marked, on each of its rows.
                let custom = keymap.is_custom(command).then(|| Badge::new("Custom").variant(BadgeVariant::Subtle).build(&t.kit).key(format!("{id}-custom")));
                rows.push(setting_row_marked(t, &id, command.title(), custom, command.description(), controls));
            }
        }
        section(t, group.title(), rows)
    }))
}

fn action(label: &str) -> Button {
    Button::new(label).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular)
}

pub(super) fn editor(s: &Teams, t: &Look) -> Option<El> {
    let edit = s.ui.settings.key_edit.as_ref()?;
    let key = edit.shortcut.as_ref().map_or_else(|| "Press a shortcut".to_owned(), Shortcut::label);
    let conflicts = edit.shortcut.as_ref().map(|shortcut| s.m.read().prefs.keybindings.conflicts(edit.command, shortcut)).unwrap_or_default();
    let conflict = (!conflicts.is_empty()).then(|| {
        let names: Vec<_> = conflicts.into_iter().map(Command::title).collect();
        text(format!("Also assigned to {}", names.join(", "))).font(look::SMALL).color(t.secondary).wrap()
    });
    let save = Button::new("Save").variant(ButtonVariant::Submit).control_size(ControlSize::Large).disabled(edit.shortcut.is_none())
        .on_press(|s: &mut Teams| s.save_shortcut()).build(&t.kit).key("save-shortcut");
    Some(Dialog::new("edit-shortcut", edit.command.title(), |s: &mut Teams| s.ui.settings.key_edit = None)
        .keys(Teams::edit_shortcut_key)
        .child(col().px(16.0).pb(16.0).gap(10.0).child(text(key).key("captured-shortcut").font(look::BODY).color(t.text)).children(conflict)
            .child(row().w_full().justify_end().child(save)))
        .build(t))
}
