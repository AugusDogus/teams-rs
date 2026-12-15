use rune::{El, Key, KeyEvent, Tx, icon, row};
use anomaly_rune_ui::{StatusPill, Tone};
use rune_kit::{Button, ButtonVariant, ControlSize, TextInput};
use teams_model::keymap::{Command, Group, Keymap, Shortcut};

use super::view::{section, setting_row_marked};
use crate::look::Look;
use crate::state::Teams;

#[derive(Clone)]
pub(super) struct Edit {
    command: Command,
    slot: Option<usize>,
    shortcut: Option<Shortcut>,
    modifiers: Vec<String>,
    held_key: Option<HeldKey>,
}

/// Physical identity is only used to pair a release with its press when
/// Shift changes the legend. Bindings always use the logical key.
#[derive(Clone, Copy)]
enum HeldKey {
    Physical(rune::PhysicalKeyCode),
    Logical,
}

impl Teams {
    pub(crate) fn release_shortcut_keys(&mut self) {
        if let Some(edit) = &mut self.ui.settings.key_edit {
            edit.modifiers.clear();
            edit.held_key = None;
        }
    }

    fn clear_shortcut_filter(&mut self) {
        self.ui.settings.shortcut_filter = rune::TextEdit::default();
        self.ui.settings.shortcut_filter.focused = true;
    }

    fn start_shortcut(&mut self, command: Command, slot: Option<usize>, tx: &mut Tx) {
        self.ui.settings.key_edit = Some(Edit { command, slot, shortcut: None, modifiers: Vec::new(), held_key: None });
        tx.focus("shortcut-capture", true);
        tx.scroll_into_view("shortcut-editor");
    }

    fn close_shortcut_editor(&mut self, tx: &mut Tx) {
        if let Some(edit) = self.ui.settings.key_edit.take() {
            let action = if edit.slot.is_some() { "change" } else { "add" };
            tx.focus(format!("keybind-{}-{}-{action}", edit.command as usize, edit.slot.unwrap_or(0)), tx.focus_visible());
        }
    }

    fn save_shortcut(&mut self, tx: &mut Tx) {
        let Some(Edit { command, slot, shortcut: Some(shortcut), .. }) = self.ui.settings.key_edit.as_ref() else { return };
        self.m.write().prefs.keybindings.set(*command, *slot, shortcut.clone());
        self.close_shortcut_editor(tx);
        self.prefs_changed();
    }

    pub(crate) fn edit_shortcut_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(edit) = self.ui.settings.key_edit.as_mut() else { return false };
        if tx.focused() == Some("shortcut-capture") {
            edit.modifiers = crate::keymap::key_press(event, "").modifier_caps();
        }
        let mods = event.mods;
        let bare = !(mods.shift || mods.alt || mods.ctrl || mods.logo || mods.cmd);
        if bare && event.key == Key::Escape {
            self.close_shortcut_editor(tx);
        } else if tx.focused() != Some("shortcut-capture") {
            return false;
        } else if bare && event.key == Key::Enter {
            self.save_shortcut(tx);
        } else if let Some(shortcut) = crate::keymap::record(event) {
            edit.shortcut = Some(shortcut);
            edit.held_key = Some(tx.physical_key().map_or(HeldKey::Logical, HeldKey::Physical));
            tx.scroll_into_view("shortcut-editor");
        } else if event.key == Key::Tab {
            return false;
        }
        true
    }
}

pub(super) fn view(s: &Teams, t: &Look) -> El {
    let model = s.m.read();
    let keymap = &model.prefs.keybindings;
    let filter = &s.ui.settings.shortcut_filter;
    let query = filter.text.trim().to_lowercase();
    let search = TextInput::new(filter).leading_icon(t.kit.glyph.search).width(None)
        .label("Search keybindings").placeholder("Search by command or shortcut")
        .on_edit(|s: &mut Teams| &mut s.ui.settings.shortcut_filter)
        .on_key(|s: &mut Teams, ev, _| {
            if ev.key != Key::Escape || s.ui.settings.shortcut_filter.text.is_empty() { return false; }
            s.clear_shortcut_filter();
            true
        }).build(&t.kit).key("shortcut-filter");
    let mut page = anomaly_rune_ui::settings::page(t.paint(), "keybindings", [search]).w_full();
    let mut empty = true;
    for group in Group::ALL {
        let mut rows = Vec::new();
        for command in Command::ALL.into_iter().filter(|command| command.group() == group) {
            let keys = keymap.bindings(command);
            for (i, key) in keys.iter().enumerate() {
                if !super::search::matches_shortcut(&query, command, key) { continue; }
                let id = format!("keybind-{}-{i}", command as usize);
                let custom = keymap.is_custom(command).then(|| StatusPill::new("Custom").tone(Tone::Muted).compact(true).build(t.paint()).key(format!("{id}-custom")));
                if let Some(edit) = s.ui.settings.key_edit.as_ref().filter(|edit| edit.command == command && edit.slot.unwrap_or(0) == i) {
                    let description = edit.description(keymap, key);
                    rows.push(setting_row_marked(s, t, &id, command.title(), custom, description, edit.controls(t)));
                    continue;
                }
                let caps = anomaly_rune_ui::keycaps(t.paint(), format!("{id}-caps"), anomaly_rune_ui::KeySize::Small, &key.caps());
                let change = Button::new(format!("Change shortcut for {}, {}", command.title(), key.label()))
                    .variant(ButtonVariant::Ghost).control_size(ControlSize::Regular)
                    .label_with(move |_, _| caps)
                    .help(format!("Change shortcut for {}", command.title()))
                    .on_press(move |s: &mut Teams, tx: &mut Tx| s.start_shortcut(command, Some(i), tx)).build(&t.kit).key(format!("{id}-change"));
                let remove = (keys.len() > 1).then(|| action("Remove").on_press(move |s: &mut Teams| {
                    s.m.write().prefs.keybindings.remove(command, i);
                    s.prefs_changed();
                }).build(t.paint()).key(format!("{id}-remove")));
                let add = (i == 0).then(|| action("Add").on_press(move |s: &mut Teams, tx: &mut Tx| s.start_shortcut(command, None, tx)).build(t.paint()).key(format!("{id}-add")));
                let reset = (i == 0 && keymap.is_custom(command)).then(|| action("Reset").on_press(move |s: &mut Teams| {
                    s.m.write().prefs.keybindings.reset(command);
                    s.prefs_changed();
                }).build(t.paint()).key(format!("{id}-reset")));
                // Another command on the same keys is said beside them, as
                // the GPUI app's row warns of it (its tip the same words).
                let conflicts = keymap.conflicts(command, key);
                let warning = (!conflicts.is_empty()).then(|| {
                    let names: Vec<&str> = conflicts.iter().take(3).map(|other| other.title()).collect();
                    format!("Also the shortcut for {}{}. One you set wins over a default.", names.join(", "), if conflicts.len() > 3 { ", and more" } else { "" })
                });
                let conflict = warning.as_ref().map(|tip| {
                    row().key(format!("{id}-conflict")).role("image").label(tip.clone()).help(tip.clone()).size(24.0, 24.0).center().child(icon(&crate::icons::TRIANGLE_ALERT, 14.0).color(t.warning))
                });
                let controls = row().gap(4.0).items_center().flex_wrap().children(conflict).child(change).children(add).children(remove).children(reset);
                let line = match warning {
                    Some(why) => (format!("{} {why}", command.description()), Tone::Warning),
                    None => (command.description().to_owned(), Tone::Muted),
                };
                rows.push(setting_row_marked(s, t, &id, command.title(), custom, line, controls));
            }
        }
        if !rows.is_empty() {
            empty = false;
            page = page.child(section(t, group.title(), rows));
        }
    }
    if empty {
        let clear = action("Clear search").key("shortcut-clear").on_press(Teams::clear_shortcut_filter).build(t.paint());
        page = page.child(anomaly_rune_ui::EmptyState::new("shortcuts-empty", t.kit.glyph.search, "No matching shortcuts").action(clear).build(t.paint()));
    }
    page
}

fn action(label: &str) -> anomaly_rune_ui::Button {
    anomaly_rune_ui::Button::new(label).tone(anomaly_rune_ui::ButtonTone::GhostMuted).size(anomaly_rune_ui::ButtonSize::Small)
}

impl Edit {
    fn description(&self, keymap: &Keymap, current: &Shortcut) -> (String, Tone) {
        if let Some(shortcut) = &self.shortcut {
            let conflicts = keymap.conflicts(self.command, shortcut);
            if !conflicts.is_empty() {
                let names: Vec<_> = conflicts.into_iter().map(Command::title).collect();
                return (format!("Also assigned to {}", names.join(", ")), Tone::Warning);
            }
        }
        if self.slot.is_some() {
            (format!("Replace {}", current.label()), Tone::Muted)
        } else {
            ("Add another shortcut".to_owned(), Tone::Muted)
        }
    }

    fn controls(&self, t: &Look) -> El {
        let k = &t.kit;
        let capture = if self.shortcut.is_none() && self.modifiers.is_empty() {
            let hint = anomaly_rune_ui::keycaps::tray_placeholder(t.paint(), "shortcut-hint", anomaly_rune_ui::KeySize::Small, "Press shortcut");
            Button::new("Press shortcut").label_with(move |_, _| hint)
        } else {
            let mut legends = self.shortcut.as_ref().map(Shortcut::caps).unwrap_or_default();
            // Preview a different chord as soon as its first modifier lands.
            // Releasing it without a key restores the previous proposal.
            let new_chord = self.held_key.is_none() && self.modifiers.iter().any(|key| !legends.contains(key));
            if new_chord {
                legends.clone_from(&self.modifiers);
            }
            let keys = legends.iter().enumerate().map(|(i, legend)| {
                let main = !new_chord && i + 1 == legends.len();
                let down = if main { self.held_key.is_some() } else { self.modifiers.contains(legend) };
                anomaly_rune_ui::Held::new(if main { "key" } else { legend.as_str() }, legend, down)
            }).collect::<Vec<_>>();
            let label = legends.join(" ");
            let caps = anomaly_rune_ui::tray_held(t.paint(), "captured-shortcut", anomaly_rune_ui::KeySize::Small, &keys).label(label.clone());
            Button::new(format!("Shortcut for {}, {label}", self.command.title())).label_with(move |_, _| caps)
        };
        let capture = capture.variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
            .on_press(|_: &mut Teams, tx: &mut Tx| tx.focus("shortcut-capture", true))
            .build(k).key("shortcut-capture");
        let cancel = action("Cancel").on_press(Teams::close_shortcut_editor).build(t.paint()).focus_on_press().key("cancel-shortcut");
        let save = anomaly_rune_ui::Button::new("Save").tone(anomaly_rune_ui::ButtonTone::Primary).size(anomaly_rune_ui::ButtonSize::Small)
            .disabled(self.shortcut.is_none()).on_press(Teams::save_shortcut).build(t.paint()).focus_on_press().key("save-shortcut");
        let (command, slot) = (self.command, self.slot);
        row().key("shortcut-editor").gap(4.0).items_center().flex_wrap()
            .child(capture).child(cancel).child(save)
            .on_key_preview(Teams::edit_shortcut_key)
            .on_key_up(|s: &mut Teams, ev, tx| {
                let Some(edit) = &mut s.ui.settings.key_edit else { return false };
                edit.modifiers = crate::keymap::key_press(ev, "").modifier_caps();
                let other_key = matches!((edit.held_key, tx.physical_key()),
                    (Some(HeldKey::Physical(held)), Some(released)) if held != released);
                if !other_key && !matches!(ev.key, Key::Modifier { .. }) {
                    edit.held_key = None;
                }
                true
            })
            .on_focus_within_change(move |s: &mut Teams, within, _| {
                // A click on a different shortcut may already have opened its editor.
                if !within && s.ui.settings.key_edit.as_ref().is_some_and(|e| (e.command, e.slot) == (command, slot)) {
                    s.ui.settings.key_edit = None;
                }
            })
    }
}
