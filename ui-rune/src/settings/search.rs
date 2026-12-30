//! Jump to a setting without activating it. Index labels and shortcuts only,
//! never the contents of fields such as the draft feed token.
use rune::{Key, KeyEvent, Tx};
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
    if query.is_empty() { return Vec::new(); }
    let mut fuzzy = Vec::new();
    let mut add = |page, key, label: &'static str, aliases: &str| {
        let words = format!("{} {aliases}", label.to_lowercase());
        let hit = Hit { page, label, key, shortcut: None };
        let aliases = aliases.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        let score = anomaly_rune_ui::palette::rank(query, label, &aliases).map(|m| m.score);
        if query.split_whitespace().all(|word| words.contains(word)) {
            hits.push((score.unwrap_or_default(), hit));
        } else if let Some(score) = score {
            fuzzy.push((score, hit));
        }
    };
    for toggle in Toggle::ALL {
        let aliases = match toggle {
            Toggle::RecordCalls => "recording transcription speech model",
            Toggle::AnonymiseFiles => "anonymise attachments",
            Toggle::AlwaysActive => "idle presence",
            Toggle::Clock24 => "time format 12 hour 24 hour am pm",
            Toggle::Spellcheck => "spellcheck dictionary",
            _ => "",
        };
        add(toggle.page(), format!("row-{}", toggle.key()), toggle.title(), aliases);
    }
    for dial in [Dial::Contrast, Dial::GlassOpacity, Dial::PanelAnimation, Dial::MessageTextSize] {
        add(Appearance, format!("row-{}", dial.key()), dial.title(), "");
    }
    for (page, key, label, aliases) in [
        #[cfg(not(target_arch = "wasm32"))]
        (Apps, "row-upload-app", "Upload an app", "manage submit zip app catalog organization org review"),
        (About, "version-line", "About Teams", "version updates release nightly channel"),
        (General, "row-quick-reactions-list", "Quick reactions", "emoji hover bar custom pin reorder reactions"),
        (Appearance, "row-appearance", "Color scheme", "light dark system theme"),
        (Appearance, "row-accent", "Accent color", "colour"),
        (Appearance, "palettes", "Theme palettes", "colors colours"),
        (Appearance, "add-theme", "Add theme", "import palette open vsx"),
        (Appearance, "row-interface-zoom", "Interface zoom", "scale"),
        (Appearance, "row-message-spacing", "Message spacing", "compact roomy"),
        (Appearance, "row-glass-toggle", "Glass", "transparency"),
        (Appearance, "row-ui-font", "Interface font", "typography"),
        (Appearance, "row-mono-font", "Monospace font", "typography code"),
        (Calls, "row-record-to", "Record to", "cloud local fallback microsoft teams"),
        (Calls, "row-microphone", "Microphone", "audio input"),
        (Calls, "row-speaker", "Speaker", "audio output"),
        #[cfg(feature = "calls")]
        (Calls, "row-mic-test", "Test microphone and speaker", "mic test audio"),
        (Calls, "row-camera", "Camera", "video device"),
        (Calls, "row-background", "Camera background", "blur video"),
        (Calls, "row-camera-preview", "Preview camera", "video"),
        #[cfg(feature = "calls")]
        (Calls, "row-camera-keep", "Keep an object in view", "keep object foreground microphone mug blur background"),
        (Agents, "connected-agents", "Connected agents", "revoke remove"),
        #[cfg(target_arch = "wasm32")]
        (Agents, "draft-feed-status", "Sample drafts", "suggested drafts draft feed review"),
        #[cfg(not(target_arch = "wasm32"))]
        (Agents, "draft-feed-address", "Feed address", "suggested drafts draft feed url"),
        #[cfg(not(target_arch = "wasm32"))]
        (Agents, "draft-feed-token", "Feed token", "draft feed"),
        #[cfg(not(target_arch = "wasm32"))]
        (Agents, "draft-feed-status", "Feed status", "draft feed save"),
    ] {
        add(page, key.to_owned(), label, aliases);
    }
    let model = s.m.read();
    for command in Command::ALL {
        for (i, key) in model.prefs.keybindings.bindings(command).into_iter().enumerate() {
            if matches_shortcut(query, command, &key) {
                let score = anomaly_rune_ui::palette::rank(query, command.title(), &[key.label()]).map_or(0, |m| m.score);
                hits.push((score, Hit { page: Keybindings, label: command.title(), key: format!("keybind-{}-{i}", command as usize), shortcut: Some(key) }));
            }
        }
    }
    // Keep literal hits, including custom bindings and page aliases, ahead of fuzzy guesses.
    if hits.is_empty() && visible_pages(query).next().is_none() {
        hits = fuzzy;
    }
    hits.sort_by_key(|(score, hit)| (!hit.label.eq_ignore_ascii_case(query), std::cmp::Reverse(*score)));
    hits.into_iter().map(|(_, hit)| hit).collect()
}

impl Teams {
    pub(super) fn jump_to_setting(&mut self, page: SettingsPage, key: &str, tx: &mut Tx) {
        self.ui.settings.search.clear();
        self.ui.settings.search.flash_row(key, tx);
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

    pub(super) fn clear_settings_search(&mut self) {
        self.ui.settings.search.clear();
        self.ui.settings.search.query_mut().focused = true;
    }

    pub(super) fn settings_search_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let query = self.ui.settings.search.query().text.trim().to_lowercase();
        if query.is_empty() { return false; }
        match ev.key {
            Key::Escape => {
                self.clear_settings_search();
                return true;
            }
            Key::Enter | Key::Down | Key::Up => {}
            _ => return false,
        }
        let results = hits(self, &query);
        let selected = self.ui.settings.search.selected(results.len());
        if ev.key == Key::Enter {
            if let Some(hit) = selected.map(|index| &results[index]) {
                self.jump_to_setting(hit.page, &hit.key, tx);
            } else if let Some((page, _)) = visible_pages(&query).next() {
                self.jump_to_setting(page, "pane-title", tx);
            }
        } else if let Some(index) = selected {
            let index = if ev.key == Key::Down { (index + 1).min(results.len() - 1) } else { index.saturating_sub(1) };
            self.ui.settings.search.select(index);
            tx.scroll_into_view(format!("settings-hit-{index}"));
        }
        true
    }
}
