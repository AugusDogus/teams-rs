//! Jump to a setting without activating it. Index labels and shortcuts only,
//! never the contents of fields such as the draft feed token.
use rune::{Key, KeyEvent, TextEdit, Tx};
use teams_model::keymap::{Command, Shortcut};

use super::{Dial, SettingsPage, Toggle, visible_pages};
use crate::scrollbar::Surface;
use crate::state::Teams;

pub(super) struct Hit {
    pub page: SettingsPage,
    pub label: &'static str,
    pub key: String,
    pub shortcut: Option<Shortcut>,
}

pub(super) fn matches_shortcut(query: &str, command: Command, key: &Shortcut) -> bool {
    if query.is_empty() { return true; }
    let words = format!("{} {} {} {}", command.title(), command.description(), key.label(), key.caps().join(" ")).to_lowercase();
    query.split_whitespace().all(|part| words.contains(part))
}

pub(super) fn hits(s: &Teams, query: &str) -> Vec<Hit> {
    use SettingsPage::*;
    let mut hits = Vec::new();
    if query.is_empty() { return hits; }
    let mut add = |page, key, label: &'static str, aliases: &str| {
        let words = format!("{} {aliases}", label.to_lowercase());
        if query.split_whitespace().all(|word| words.contains(word)) {
            hits.push(Hit { page, label, key, shortcut: None });
        }
    };
    for toggle in Toggle::ALL {
        let aliases = match toggle {
            Toggle::RecordCalls => "recording transcription speech model",
            Toggle::AnonymiseFiles => "anonymise attachments",
            Toggle::AlwaysActive => "idle presence",
            Toggle::Spellcheck => "spellcheck dictionary",
            _ => "",
        };
        add(toggle.page(), format!("row-{}", toggle.key()), toggle.title(), aliases);
    }
    for dial in [Dial::Contrast, Dial::GlassOpacity, Dial::PanelAnimation, Dial::MessageTextSize] {
        add(Appearance, format!("row-{}", dial.key()), dial.title(), "");
    }
    for (page, key, label, aliases) in [
        (Appearance, "row-appearance", "Color scheme", "light dark system theme"),
        (Appearance, "row-accent", "Accent color", "colour"),
        (Appearance, "palettes", "Theme palettes", "colors colours"),
        (Appearance, "add-theme", "Add theme", "import palette open vsx"),
        (Appearance, "row-interface-zoom", "Interface zoom", "scale"),
        (Appearance, "row-message-spacing", "Message spacing", "compact roomy"),
        (Appearance, "row-glass", "Glass", "transparency"),
        (Appearance, "row-ui-font", "Interface font", "typography"),
        (Appearance, "row-mono-font", "Monospace font", "typography code"),
        (Calls, "row-microphone", "Microphone", "audio input"),
        (Calls, "row-speaker", "Speaker", "audio output"),
        #[cfg(feature = "calls")]
        (Calls, "row-mic-test", "Test microphone and speaker", "mic test audio"),
        (Calls, "row-camera", "Camera", "video device"),
        (Calls, "row-background", "Camera background", "blur video"),
        (Calls, "row-camera-preview", "Preview camera", "video"),
        (Agents, "connected-agents", "Connected agents", "revoke remove"),
        (Agents, "draft-feed-address", "Feed address", "suggested drafts draft feed url"),
        (Agents, "draft-feed-token", "Feed token", "draft feed"),
        (Agents, "draft-feed-status", "Feed status", "draft feed save"),
    ] {
        add(page, key.to_owned(), label, aliases);
    }
    let model = s.m.read();
    for command in Command::ALL {
        for (i, key) in model.prefs.keybindings.bindings(command).into_iter().enumerate() {
            if matches_shortcut(query, command, &key) {
                hits.push(Hit { page: Keybindings, label: command.title(), key: format!("keybind-{}-{i}", command as usize), shortcut: Some(key) });
            }
        }
    }
    hits.sort_by_key(|hit| !hit.label.eq_ignore_ascii_case(query));
    hits
}

impl Teams {
    pub(super) fn jump_to_setting(&mut self, page: SettingsPage, key: &str, tx: &mut Tx) {
        self.ui.settings.search = TextEdit::default();
        self.ui.settings.search_index = 0;
        self.show_settings_page(page);
        self.ui.scrollbars.stop(Surface::Settings);
        tx.instant();
        tx.scroll_center_in_instant("settings-scroll", key);
        // Put the keyboard on the actual control where possible. A jump
        // must never toggle a switch or start recording a shortcut.
        if page == SettingsPage::Keybindings && key.starts_with("keybind-") {
            tx.focus(format!("{key}-change"), true);
        } else {
            tx.focus(key.strip_prefix("row-").filter(|id| id.ends_with("-toggle")).unwrap_or(key), true);
        }
    }

    pub(super) fn settings_search_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let query = self.ui.settings.search.text.trim().to_lowercase();
        if query.is_empty() { return false; }
        match ev.key {
            Key::Escape => {
                self.ui.settings.search = TextEdit::default();
                self.ui.settings.search.focused = true;
                self.ui.settings.search_index = 0;
                return true;
            }
            Key::Enter | Key::Down | Key::Up => {}
            _ => return false,
        }
        let results = hits(self, &query);
        let index = &mut self.ui.settings.search_index;
        let last = results.len().saturating_sub(1);
        *index = (*index).min(last);
        if ev.key == Key::Enter {
            if let Some(hit) = results.get(*index) {
                self.jump_to_setting(hit.page, &hit.key, tx);
            } else if let Some((page, _)) = visible_pages(&query).next() {
                self.jump_to_setting(page, "settings-title", tx);
            }
        } else if !results.is_empty() {
            *index = if ev.key == Key::Down { (*index + 1).min(last) } else { index.saturating_sub(1) };
            tx.scroll_into_view(format!("settings-hit-{index}"));
        }
        true
    }
}
