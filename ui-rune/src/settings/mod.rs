//! Settings, as the GPUI app's page (`src/ui/settings.rs`): the window's
//! content gives way to a sidebar (search, the pages, Back) and a column
//! of cards for General, Appearance, Keybindings, Calls and Agents. Each
//! control changes the preference the GPUI app's does, with the effect it
//! has there where this copy has it; a theme changes at once (the look's
//! rev moves, and every row is drawn again in it).
//!
//! The live copy saves each change to prefs.json, as the GPUI app does,
//! the fields it doesn't know written back as they were read. An
//! observer's or an offline window's changes last as long as the window,
//! and the page says so; so do a live copy's over a prefs.json it couldn't
//! read, which is never written over.
//!
//! Like the GPUI app's page, it takes none of the window's shortcuts while
//! it shows: Back leaves it.

mod add_theme;
pub(crate) mod agents;
mod audio;
mod appearance;
mod camera;
mod keybindings;
mod search;
pub mod scenes;
mod view;

use rune::{KeyEvent, TextEdit, Tx};
use rune_kit::ComboboxState;
use teams_core::api::Mode;
use teams_model::AppView;
use teams_model::theme::ThemePreference;

pub use add_theme::{AddThemeDialog, ThemeSearch, view as add_theme_view};
pub use agents::{Agent, Agents};
pub use camera::{CameraHeld, SettingsCamera};
pub use view::page;

use crate::prefs::{Prefs, PrefsFile};
use crate::services::{Backend, Role};
use crate::state::{Pane, Teams};

/// A page of the settings' sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    General,
    Appearance,
    Keybindings,
    Calls,
    Agents,
}

impl SettingsPage {
    /// The pages in the sidebar's order, with the words the search field
    /// matches (the GPUI app's).
    const ALL: [(SettingsPage, &'static str, &'static str); 5] = [
        (SettingsPage::General, "General", "general meetings window notifications receipts streamer"),
        (SettingsPage::Appearance, "Appearance", "appearance theme dark light system accent color palette layout zoom message text size message spacing bubbles sidebar font typography contrast glass opacity motion animation emoji gif"),
        (SettingsPage::Keybindings, "Keybindings", "keybindings keyboard shortcuts"),
        (SettingsPage::Calls, "Calls", "calls meetings microphone speaker devices"),
        (SettingsPage::Agents, "Agents", "agents mcp server claude codex opencode"),
    ];

    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(p, ..)| *p == self).map_or("", |(_, label, _)| label)
    }

    fn icon(self) -> &'static rune::Icon {
        match self {
            SettingsPage::General => &crate::icons::SETTINGS,
            SettingsPage::Appearance => &crate::icons::APPEARANCE,
            SettingsPage::Keybindings => &crate::icons::KEYBOARD,
            SettingsPage::Calls => &crate::icons::PHONE,
            SettingsPage::Agents => &crate::icons::USERS,
        }
    }
}

/// The pages the search field's `query` (lowercase, trimmed) leaves in the
/// sidebar, in order.
pub fn visible_pages(query: &str) -> impl Iterator<Item = (SettingsPage, &'static str)> + '_ {
    SettingsPage::ALL.into_iter().filter(move |(_, _, words)| query.is_empty() || words.contains(query)).map(|(page, label, _)| (page, label))
}

/// The settings' own state.
#[derive(Default)]
pub struct SettingsUi {
    key_edit: Option<keybindings::Edit>,
    /// The page showing; `None` while the settings are closed.
    pub page: Option<SettingsPage>,
    /// The sidebar's search field.
    pub search: TextEdit,
    search_index: usize,
    shortcut_filter: TextEdit,
    /// The typography pickers.
    pub ui_font: ComboboxState,
    pub mono_font: ComboboxState,
    pub(super) zoom_open: bool,
    pub(super) accent_edit: Option<rune_kit::Hsv>,
    pub(super) accent_hex: TextEdit,
    /// The font families fontconfig lists, read when Appearance first
    /// shows.
    pub fonts: Option<Vec<String>>,
    /// The family lists this window last asked rune to draw in
    /// (`Teams::follow_fonts`).
    pub fonts_drawn: Option<(String, String)>,
    /// Who teams-client's MCP server has let in, read when Agents shows.
    pub agents: Agents,
    pub draft_feed_url: TextEdit,
    pub draft_feed_token: TextEdit,
    /// The Add theme dialog's Open VSX field, and what it found (kept
    /// between openings, as the GPUI app keeps them).
    pub theme_search: TextEdit,
    pub vsx: ThemeSearch,
    /// Calls' camera preview while it runs.
    pub camera: Option<SettingsCamera>,
    #[cfg(feature = "calls")]
    pub audio: audio::Audio,
}

/// A preference that is on or off, with the switch Settings draws for it
/// (keyed as the GPUI app's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    MeetingWindow,
    ReadReceipts,
    TeamsInSidebar,
    MessageBubbles,
    ReduceMotion,
    AnimateMedia,
    Notifications,
    MeetingReminders,
    NotificationSound,
    AlwaysActive,
    RichText,
    Spellcheck,
    ConfirmDelete,
    AnonymiseFiles,
    StreamerMode,
    RecordCalls,
    McpServer,
}

impl Toggle {
    pub const ALL: [Toggle; 17] = [
        Toggle::MeetingWindow,
        Toggle::ReadReceipts,
        Toggle::TeamsInSidebar,
        Toggle::MessageBubbles,
        Toggle::ReduceMotion,
        Toggle::AnimateMedia,
        Toggle::Notifications,
        Toggle::MeetingReminders,
        Toggle::NotificationSound,
        Toggle::AlwaysActive,
        Toggle::RichText,
        Toggle::Spellcheck,
        Toggle::ConfirmDelete,
        Toggle::AnonymiseFiles,
        Toggle::StreamerMode,
        Toggle::RecordCalls,
        Toggle::McpServer,
    ];

    fn title(self) -> &'static str {
        match self {
            Toggle::Notifications => "Desktop notifications",
            Toggle::NotificationSound => "Notification sound",
            Toggle::AlwaysActive => "Keep Teams active on this computer",
            Toggle::ReadReceipts => "Read receipts",
            Toggle::RichText => "Rich text composer",
            Toggle::Spellcheck => "Check spelling",
            Toggle::ConfirmDelete => "Confirm before deleting a message",
            Toggle::MeetingReminders => "Meeting reminders",
            Toggle::MeetingWindow => "Open meetings in a separate window",
            Toggle::AnonymiseFiles => "Anonymize file names",
            Toggle::StreamerMode => "Streamer mode",
            Toggle::RecordCalls => "Record calls on this computer",
            Toggle::MessageBubbles => "Message bubbles",
            Toggle::TeamsInSidebar => "Teams in the sidebar",
            Toggle::ReduceMotion => "Reduce motion",
            Toggle::AnimateMedia => "Animated emoji and GIFs",
            Toggle::McpServer => "MCP server",
        }
    }

    /// The switch's key.
    pub fn key(self) -> &'static str {
        match self {
            Toggle::MeetingWindow => "meeting-window-toggle",
            Toggle::ReadReceipts => "read-receipts-toggle",
            Toggle::TeamsInSidebar => "teams-in-sidebar-toggle",
            Toggle::MessageBubbles => "own-bubbles-toggle",
            Toggle::ReduceMotion => "reduce-motion-toggle",
            Toggle::AnimateMedia => "animate-media-toggle",
            Toggle::Notifications => "notifications-toggle",
            Toggle::MeetingReminders => "meeting-reminders-toggle",
            Toggle::NotificationSound => "notification-sound-toggle",
            Toggle::AlwaysActive => "always-active-toggle",
            Toggle::RichText => "composer-rich-text-toggle",
            Toggle::Spellcheck => "spellcheck-toggle",
            Toggle::ConfirmDelete => "confirm-delete-toggle",
            Toggle::AnonymiseFiles => "anonymise-files-toggle",
            Toggle::StreamerMode => "streamer-mode-toggle",
            Toggle::RecordCalls => "record-calls-toggle",
            Toggle::McpServer => "mcp-server-toggle",
        }
    }

    /// The page it is on.
    pub fn page(self) -> SettingsPage {
        match self {
            Toggle::RecordCalls => SettingsPage::Calls,
            Toggle::McpServer => SettingsPage::Agents,
            Toggle::TeamsInSidebar | Toggle::MessageBubbles | Toggle::ReduceMotion | Toggle::AnimateMedia => SettingsPage::Appearance,
            _ => SettingsPage::General,
        }
    }

    pub fn get(self, p: &Prefs) -> bool {
        match self {
            Toggle::MeetingWindow => p.meeting_window,
            Toggle::ReadReceipts => p.read_receipts,
            Toggle::TeamsInSidebar => p.teams_in_sidebar.unwrap_or(false),
            Toggle::MessageBubbles => p.own_bubbles.unwrap_or(false),
            Toggle::ReduceMotion => p.reduce_motion,
            Toggle::AnimateMedia => p.animate_media,
            Toggle::Notifications => p.notifications,
            Toggle::MeetingReminders => p.meeting_reminders,
            Toggle::NotificationSound => p.notification_sound,
            Toggle::AlwaysActive => p.always_active,
            Toggle::RichText => p.composer_rich_text,
            Toggle::Spellcheck => p.spellcheck.unwrap_or(true),
            Toggle::ConfirmDelete => p.confirm_delete.unwrap_or(true),
            Toggle::AnonymiseFiles => p.anonymise_file_names,
            Toggle::StreamerMode => p.streamer_mode,
            Toggle::RecordCalls => p.record_calls,
            Toggle::McpServer => p.mcp_server,
        }
    }

    fn slot(self, p: &mut Prefs) -> &mut bool {
        match self {
            Toggle::MeetingWindow => &mut p.meeting_window,
            Toggle::ReadReceipts => &mut p.read_receipts,
            Toggle::TeamsInSidebar => p.teams_in_sidebar.get_or_insert(false),
            Toggle::MessageBubbles => p.own_bubbles.get_or_insert(false),
            Toggle::ReduceMotion => &mut p.reduce_motion,
            Toggle::AnimateMedia => &mut p.animate_media,
            Toggle::Notifications => &mut p.notifications,
            Toggle::MeetingReminders => &mut p.meeting_reminders,
            Toggle::NotificationSound => &mut p.notification_sound,
            Toggle::AlwaysActive => &mut p.always_active,
            Toggle::RichText => &mut p.composer_rich_text,
            Toggle::Spellcheck => p.spellcheck.get_or_insert(true),
            Toggle::ConfirmDelete => p.confirm_delete.get_or_insert(true),
            Toggle::AnonymiseFiles => &mut p.anonymise_file_names,
            Toggle::StreamerMode => &mut p.streamer_mode,
            Toggle::RecordCalls => &mut p.record_calls,
            Toggle::McpServer => &mut p.mcp_server,
        }
    }
}

/// A preference set on a slider, with its range and step (the GPUI app's
/// `SliderState`s) and the default its reset arrow puts back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dial {
    Contrast,
    GlassOpacity,
    PanelAnimation,
    MessageTextSize,
}

impl Dial {
    pub fn key(self) -> &'static str {
        match self {
            Dial::Contrast => "contrast",
            Dial::GlassOpacity => "glass-opacity",
            Dial::PanelAnimation => "panel-animation",
            Dial::MessageTextSize => "message-text-size",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Dial::Contrast => "Contrast",
            Dial::GlassOpacity => "Glass opacity",
            Dial::PanelAnimation => "Panel animation",
            Dial::MessageTextSize => "Message text size",
        }
    }

    /// Its least and greatest values, its step and its default.
    pub fn range(self) -> (u16, u16, u16, u16) {
        match self {
            Dial::Contrast => (50, 200, 1, 100),
            Dial::GlassOpacity => (40, 100, 1, 80),
            Dial::PanelAnimation => (0, 500, 10, teams_model::motion::PANEL_MS),
            Dial::MessageTextSize => (12, 22, 1, crate::prefs::DEFAULT_MESSAGE_TEXT_SIZE),
        }
    }

    pub fn get(self, p: &Prefs) -> u16 {
        match self {
            Dial::Contrast => p.contrast,
            Dial::GlassOpacity => p.glass_opacity,
            Dial::PanelAnimation => p.panel_animation_ms.min(self.range().1),
            Dial::MessageTextSize => p.message_text_size.clamp(self.range().0, self.range().1),
        }
    }

    /// Its value as the slider's label shows it.
    pub fn label(self, value: u16) -> String {
        match self {
            Dial::PanelAnimation if value == 0 => "Off".into(),
            Dial::PanelAnimation => format!("{value} ms"),
            Dial::MessageTextSize => format!("{value} pt"),
            _ => format!("{value}%"),
        }
    }
}

/// Where a changed setting is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Saved to prefs.json, as the GPUI app saves it: the live copy.
    Saved,
    /// For the window's life only, and why.
    ThisWindow(Unsaved),
}

/// Why a changed setting isn't saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsaved {
    /// The window is offline, on teams-client's cache.
    Offline,
    /// An observer beside teams-client, which writes none of its files.
    Observer,
    /// prefs.json couldn't be read at start, so it isn't written over.
    Unreadable,
}

impl Unsaved {
    /// What the page says of it.
    pub fn note(self) -> &'static str {
        match self {
            Unsaved::Observer => {
                "This copy is read-only beside teams-client: what you change here applies in this window until it closes, and prefs.json isn't written. Make lasting changes in teams-client."
            }
            Unsaved::Offline => "This window is offline, on teams-client's cache: what you change here applies until it closes, and prefs.json isn't written.",
            Unsaved::Unreadable => {
                "prefs.json couldn't be read when this window started, so it isn't written over: what you change here applies until the window closes."
            }
        }
    }
}

impl Teams {
    /// Settings, on General (Ctrl+, the palette's Open settings, the
    /// sidebar's gear).
    pub fn open_settings(&mut self) {
        self.open_settings_at(SettingsPage::General);
    }

    /// Settings on `page`. The chat isn't drawn under them: its box and
    /// the filter let the keyboard go, and its animations stop, nothing
    /// waking the window for frames nobody sees.
    pub fn open_settings_at(&mut self, page: SettingsPage) {
        self.ui.shell.filter.focused = false;
        for pane in Pane::ALL {
            let c = self.composer_mut(pane);
            c.edit.focused = false;
            c.picker = None;
            self.m.write().media.show_animations(crate::media::Region::Transcript(pane), Vec::new());
        }
        self.show_settings_page(page);
    }

    /// Show `page` (a press on its tab): what it lists is read as it
    /// shows, the fonts once, teams-client's agents each time. The camera
    /// preview stops with Calls.
    pub fn show_settings_page(&mut self, page: SettingsPage) {
        let ui = &mut self.ui.settings;
        ui.page = Some(page);
        ui.shortcut_filter = TextEdit::default();
        ui.key_edit = None;
        ui.ui_font.close();
        ui.mono_font.close();
        ui.zoom_open = false;
        ui.accent_edit = None;
        if page != SettingsPage::Calls {
            ui.camera = None;
        }
        match page {
            SettingsPage::Appearance if ui.fonts.is_none() => {
                if let crate::services::Backend::Online(online) = &self.svc.backend {
                    ui.fonts = Some(Vec::new());
                    let app = online.app.clone();
                    online.rt.spawn_blocking(move || {
                        let fonts = crate::fonts::installed_families();
                        app.update(move |s, _| s.ui.settings.fonts = Some(fonts));
                    });
                } else {
                    ui.fonts = Some(crate::fonts::installed_families());
                }
            }
            SettingsPage::Agents => {
                ui.agents = agents::read(&self.svc.cache);
                self.fill_draft_feed_settings();
            }
            SettingsPage::Calls => self.list_call_devices(),
            _ => {}
        }
    }

    /// Back: the window's content again, the open chat's box taking the
    /// keyboard on the chat view.
    pub fn close_settings(&mut self) {
        self.leave_settings();
        if self.ui.shell.view == AppView::Chat {
            self.return_keyboard();
        }
    }

    /// The settings closed under something else that shows (a view's
    /// button, a shortcut's view), their fields letting the keyboard go
    /// and the camera preview stopping.
    pub fn leave_settings(&mut self) {
        let ui = &mut self.ui.settings;
        ui.page = None;
        ui.shortcut_filter = TextEdit::default();
        ui.key_edit = None;
        ui.search.focused = false;
        ui.theme_search.focused = false;
        ui.ui_font.close();
        ui.mono_font.close();
        ui.zoom_open = false;
        ui.accent_edit = None;
        ui.camera = None;
    }

    pub fn settings_open(&self) -> bool {
        self.ui.settings.page.is_some()
    }

    /// A key while the settings show, for the window (`shell::on_key`):
    /// none of its shortcuts, as on the GPUI app's page; Escape closes the
    /// topmost layer over the page, if any.
    pub fn settings_key(&mut self, ev: &KeyEvent) -> bool {
        // `/` goes to the search field, as the GPUI app's page and T3
        // Code's settings take it. It reaches here only when no field
        // took it as a letter, and not while a dialog is over the page.
        let bare = !(ev.mods.shift || ev.mods.alt || ev.mods.ctrl || ev.mods.logo || ev.mods.cmd);
        if bare && matches!(&ev.key, rune::Key::Text(t) if t == "/") && self.ui.layers.top().is_none() && self.ui.settings.key_edit.is_none() {
            self.ui.settings.search.focused = true;
            return true;
        }
        if ev.key != rune::Key::Escape {
            return false;
        }
        match self.ui.layers.top() {
            Some(layer) => {
                self.close_layer(layer);
                true
            }
            None => false,
        }
    }

    /// Where a changed setting is kept: saved by the live copy over a
    /// prefs.json it could read, else for the window's life.
    pub fn prefs_keep(&self) -> Keep {
        let live = match &self.svc.backend {
            Backend::Online(online) => online.role == Role::Live,
            // Judged as the offline window's writes are (tests of the
            // live copy judge as the live copy).
            Backend::Offline => self.svc.offline_mode == Mode::Live,
        };
        if !live {
            return Keep::ThisWindow(if self.svc.online() { Unsaved::Observer } else { Unsaved::Offline });
        }
        if matches!(self.m.read().prefs_file, PrefsFile::Unreadable(_)) {
            return Keep::ThisWindow(Unsaved::Unreadable);
        }
        Keep::Saved
    }

    /// A setting changed: saved where [`Teams::prefs_keep`] says so, else
    /// kept in the window. A save that fails says so in the notice; the
    /// setting stays in force here.
    pub fn prefs_changed(&mut self) {
        if self.prefs_keep() != Keep::Saved {
            return;
        }
        if let crate::services::Backend::Online(online) = &self.svc.backend && let Some(writer) = &online.writer {
            let app = online.app.clone();
            let mut cache = self.svc.cache.clone();
            let (file, prefs) = {
                let m = self.m.read();
                (m.prefs_file.clone(), m.prefs.clone())
            };
            writer.submit(move || {
                let written = crate::prefs::write(&mut cache, &file, &prefs);
                app.update(move |s, _| s.prefs_saved(written));
            });
            return;
        }
        let written = {
            let m = self.m.read();
            crate::prefs::write(&mut self.svc.cache, &m.prefs_file, &m.prefs)
        };
        self.prefs_saved(written);
    }

    fn prefs_saved(&mut self, written: Result<(), crate::prefs::WriteError>) {
        match written {
            Ok(()) => self.m.write().prefs_file = PrefsFile::Read,
            Err(e) => {
                log::warn!("prefs: not saved: {e}");
                self.notify(format!("The setting applies in this window but wasn't saved: {e}."));
            }
        }
    }

    /// Flip `toggle`, with the GPUI app's effect where this copy has it:
    /// read receipts back on mark the open chat read, always-active is
    /// told to the service at once (the live copy), the composer restyles,
    /// meeting reminders back on are asked for again.
    /// Streamer mode isn't drawn by this copy, and the MCP server is
    /// teams-client's, so an observer's switch for it stays. The kit
    /// switch's knob slides on the kit's control spring.
    pub fn flip(&mut self, toggle: Toggle, _tx: &mut Tx) {
        match toggle {
            Toggle::McpServer if self.prefs_keep() != Keep::Saved => {
                return self.notify(
                    "The MCP server is teams-client's, and this copy serves nothing, so the switch was left as it was. Turn the server on or off in teams-client.",
                );
            }
            _ => {}
        }
        let on = {
            let mut m = self.m.write();
            let slot = toggle.slot(&mut m.prefs);
            *slot = !*slot;
            *slot
        };
        match toggle {
            Toggle::ReadReceipts if on => {
                // Read while they were off, the open chat's newest message
                // was marked here only: mark it now.
                if let Some(conv) = self.m.write().conv_mut(Pane::Main) {
                    conv.net.read_sent = None;
                }
                self.mark_open_read(Pane::Main);
            }
            Toggle::AlwaysActive => self.report_activity(true),
            Toggle::TeamsInSidebar => {
                self.ui.shell.reset_sidebar_scroll = true;
                self.refresh_sidebar();
            }
            Toggle::RichText => self.set_composer_rich_text(on),
            Toggle::MeetingReminders if on => self.reminders_turned_on(),
            Toggle::RecordCalls if on => self.record_calls_turned_on(),
            // The live copy's server starts or stops with it.
            Toggle::McpServer if on => self.start_mcp(),
            Toggle::McpServer => self.stop_mcp(),
            _ => {}
        }
        self.prefs_changed();
    }

    /// Set `dial` to `value`, applied at once (a theme's contrast or glass
    /// redraws everything in it); saved by [`Teams::prefs_changed`] when
    /// the slider lets go.
    pub fn set_dial(&mut self, dial: Dial, value: u16) {
        let p = &mut self.m.write().prefs;
        let (min, max, _, _) = dial.range();
        let value = value.clamp(min, max);
        match dial {
            Dial::Contrast => p.contrast = value,
            Dial::GlassOpacity => p.glass_opacity = value,
            Dial::PanelAnimation => p.panel_animation_ms = value,
            Dial::MessageTextSize => p.message_text_size = value,
        }
    }

    /// The reset arrow: `dial` back to its default, kept.
    pub fn reset_dial(&mut self, dial: Dial) {
        self.set_dial(dial, dial.range().3);
        self.prefs_changed();
    }

    /// The colour scheme: System, Light or Dark.
    pub fn set_theme_preference(&mut self, pref: ThemePreference) {
        self.m.write().prefs.theme = pref;
        self.prefs_changed();
    }

    /// The palette `dark` or light draws with (`None`: OpenCode's, this
    /// window's own, as `None` is Waku's own to the GPUI app).
    pub fn choose_palette(&mut self, dark: bool, id: Option<String>) {
        if dark {
            self.m.write().prefs.dark_theme = id;
        } else {
            self.m.write().prefs.light_theme = id;
        }
        self.prefs_changed();
    }

    /// Glass on or off, from what the window draws now (its theme's
    /// default until chosen), saved as this window's own choice.
    pub fn flip_glass(&mut self) {
        let on = !crate::look::Look::current().glass;
        self.m.write().prefs.glass = Some(on);
        self.prefs_changed();
    }

    /// The interface font (`None`: Inter), drawn at once
    /// (`Teams::follow_fonts`).
    pub fn set_ui_font(&mut self, family: Option<String>) {
        if self.m.read().prefs.ui_font != family {
            self.m.write().prefs.ui_font = family;
            self.prefs_changed();
        }
    }

    /// The code font (`None`: IBM Plex Mono), likewise.
    pub fn set_mono_font(&mut self, family: Option<String>) {
        if self.m.read().prefs.mono_font != family {
            self.m.write().prefs.mono_font = family;
            self.prefs_changed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_leaves_the_pages_its_words_name() {
        let shown = |q: &str| visible_pages(q).map(|(p, _)| p).collect::<Vec<_>>();
        assert_eq!(shown("").len(), 5);
        assert_eq!(shown("shortcuts"), [SettingsPage::Keybindings]);
        assert_eq!(shown("theme"), [SettingsPage::Appearance]);
        assert_eq!(shown("meetings"), [SettingsPage::General, SettingsPage::Calls]);
        assert_eq!(shown("mcp"), [SettingsPage::Agents]);
        assert!(shown("nothing like it").is_empty());
    }
}
