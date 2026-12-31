//! Settings floats over the conversation. Anomaly handles navigation, rows,
//! and narrow layouts. Theme changes apply immediately to both layers.
//!
//! The live copy saves each change to prefs.json, as the GPUI app does,
//! the fields it doesn't know written back as they were read. An
//! observer's or an offline window's changes last as long as the window,
//! and the page says so; so do a live copy's over a prefs.json it couldn't
//! read, which is never written over.
//!
//! Like the GPUI app's page, it takes none of the window's shortcuts while
//! it shows. Escape dismisses one layer at a time.

mod about;
mod add_theme;
pub(crate) mod agents;
#[cfg(not(target_arch = "wasm32"))]
mod apps;
mod audio;
mod appearance;
mod camera;
mod controls;
mod keybindings;
mod reactions;
mod search;
pub mod scenes;
mod view;

use rune::{KeyEvent, TextEdit, Tx};
use rune_kit::ComboboxState;
use teams_model::AppView;
use teams_model::theme::ThemePreference;

pub use add_theme::{AddThemeDialog, ThemeSearch, view as add_theme_view};
pub use agents::{Agent, Agents};
pub use camera::{CameraHeld, SettingsCamera};
pub use controls::{Dial, Toggle};
pub use reactions::ghost as pin_drag_ghost;
pub use view::page;

use crate::prefs::PrefsFile;
use crate::state::{Pane, Teams};

/// A page of the settings' sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    General,
    Appearance,
    Keybindings,
    Calls,
    Agents,
    #[cfg(not(target_arch = "wasm32"))]
    Apps,
    About,
}

impl SettingsPage {
    /// The pages in the sidebar's order, with the words the search field
    /// matches (the GPUI app's).
    const ALL: &'static [(SettingsPage, &'static str, &'static str)] = &[
        (SettingsPage::General, "General", "general meetings window notifications receipts streamer"),
        (SettingsPage::Appearance, "Appearance", "appearance theme dark light system accent color palette layout zoom message text size message spacing bubbles sidebar font typography contrast glass opacity motion animation emoji gif"),
        (SettingsPage::Keybindings, "Keybindings", "keybindings keyboard shortcuts"),
        (SettingsPage::Calls, "Calls", "calls meetings microphone speaker devices camera background keep object foreground"),
        (SettingsPage::Agents, "Agents", "agents mcp server claude codex opencode"),
        #[cfg(not(target_arch = "wasm32"))]
        (SettingsPage::Apps, "Apps", "apps manage upload submit organization app catalog zip"),
        (SettingsPage::About, "About", "about version updates release"),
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
            #[cfg(not(target_arch = "wasm32"))]
            SettingsPage::Apps => &crate::icons::LAYOUT_GRID,
            SettingsPage::About => &crate::icons::INFO,
        }
    }
}

/// The pages the search field's `query` (lowercase, trimmed) leaves in the
/// sidebar, in order.
pub fn visible_pages(query: &str) -> impl Iterator<Item = (SettingsPage, &'static str)> + '_ {
    SettingsPage::ALL.iter().copied().filter(move |(_, _, words)| query.is_empty() || words.contains(query)).map(|(page, label, _)| (page, label))
}

/// The settings' own state.
#[derive(Default)]
pub struct SettingsUi {
    #[cfg(not(target_arch = "wasm32"))]
    submission: apps::Submission,
    #[cfg(not(target_arch = "wasm32"))]
    choosing_app: bool,
    key_edit: Option<keybindings::Edit>,
    /// The page showing; `None` while the settings are closed.
    pub page: Option<SettingsPage>,
    /// The sidebar's search field.
    pub search: anomaly_rune_ui::SettingsSearchState,
    remove_theme: std::collections::HashMap<String, anomaly_rune_ui::ConfirmState>,
    remove: std::collections::HashMap<Agent, anomaly_rune_ui::ConfirmState>,
    pub(crate) toasts: anomaly_rune_ui::ToastHost,
    prefs_error: Option<u64>,
    version_copy: anomaly_rune_ui::CopyButtonState,
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    pub(crate) updater: Option<crate::updates::Status>,
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    pub(crate) update_focused: bool,
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    pub(crate) update_hovered: bool,
    address_copy: anomaly_rune_ui::CopyButtonState,
    shortcut_filter: TextEdit,
    /// The typography pickers.
    pub ui_font: ComboboxState,
    pub mono_font: ComboboxState,
    pub(super) zoom_open: bool,
    pub(super) recording_open: bool,
    pin_drag: Option<reactions::PinDrag>,
    pin_hover: Option<String>,
    pub(super) accent_edit: Option<rune_kit::Hsv>,
    pub(super) accent_hex: TextEdit,
    /// The font families fontconfig lists, read when Appearance first
    /// shows.
    pub fonts: Option<Vec<String>>,
    fonts_loading: bool,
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
    /// The words that search was for.
    pub vsx_asked: String,
    /// Calls' camera preview while it runs.
    pub camera: Option<SettingsCamera>,
    #[cfg(feature = "calls")]
    pub audio: audio::Audio,
}

impl SettingsUi {
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    pub(crate) fn submitting_app(&self) -> bool {
        matches!(self.submission, apps::Submission::Sending(_))
    }

    pub(crate) fn tick(&mut self, now: f64) -> bool {
        let mut changed = self.search.tick(now);
        changed |= self.address_copy.poll(now);
        changed |= self.version_copy.poll(now);
        #[cfg(feature = "calls")]
        {
            changed |= self.audio.error_copy.poll(now);
        }
        self.remove_theme.retain(|_, state| {
            changed |= state.tick(now);
            state.is_armed()
        });
        self.remove.retain(|_, state| {
            changed |= state.tick(now);
            state.is_armed()
        });
        changed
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
                "This copy is read-only. Changes apply until you close this window. Use the live app to save settings."
            }
            Unsaved::Offline => "This window is offline. Changes apply until you close it. Your saved settings stay unchanged.",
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
        self.ui.autoscroll = None;
        self.ui.cal.notice = None;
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
        ui.remove.clear();
        ui.remove_theme.clear();
        ui.shortcut_filter = TextEdit::default();
        ui.key_edit = None;
        ui.ui_font.close();
        ui.mono_font.close();
        ui.zoom_open = false;
        ui.recording_open = false;
        ui.pin_drag = None;
        ui.pin_hover = None;
        ui.accent_edit = None;
        if page != SettingsPage::Calls {
            ui.camera = None;
        }
        match page {
            SettingsPage::Appearance if ui.fonts.is_none() && !ui.fonts_loading => {
                if let crate::services::Backend::Online(online) = &self.svc.backend {
                    ui.fonts_loading = true;
                    let app = online.app.clone();
                    online.rt.spawn_blocking(move || {
                        let fonts = crate::fonts::installed_families();
                        app.update(move |s, _| {
                            s.ui.settings.fonts_loading = false;
                            s.ui.settings.fonts = Some(fonts);
                        });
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

    /// Return to the window content, the open chat's box taking the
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
        self.ui.autoscroll = None;
        let ui = &mut self.ui.settings;
        ui.page = None;
        #[cfg(not(target_arch = "wasm32"))]
        ui.submission.close();
        ui.toasts = Default::default();
        ui.prefs_error = None;
        ui.remove.clear();
        ui.remove_theme.clear();
        ui.shortcut_filter = TextEdit::default();
        ui.key_edit = None;
        ui.search.query_mut().focused = false;
        ui.theme_search.focused = false;
        ui.ui_font.close();
        ui.mono_font.close();
        ui.zoom_open = false;
        ui.recording_open = false;
        ui.pin_drag = None;
        ui.pin_hover = None;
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
            self.ui.settings.search.query_mut().focused = true;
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
            None => {
                self.close_settings();
                true
            }
        }
    }

    /// Where a changed setting is kept: saved by the live copy over a
    /// prefs.json it could read, else for the window's life.
    pub fn prefs_keep(&self) -> Keep {
        if !self.live_copy() {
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
                app.update(move |s, tx| s.prefs_saved(written, Some(tx)));
            });
            return;
        }
        let written = {
            let m = self.m.read();
            crate::prefs::write(&mut self.svc.cache, &m.prefs_file, &m.prefs)
        };
        self.prefs_saved(written, None);
    }

    fn prefs_saved(&mut self, written: Result<(), crate::prefs::WriteError>, tx: Option<&mut Tx>) {
        match written {
            Ok(()) => {
                self.m.write().prefs_file = PrefsFile::Read;
                let ui = &mut self.ui.settings;
                if let (Some(tx), Some(id)) = (tx, ui.prefs_error.take()) {
                    ui.toasts.dismiss(Some(id), tx);
                }
            }
            Err(e) => {
                log::warn!("prefs: not saved: {e}");
                if let Some(tx) = tx && self.settings_open() {
                    let toast = anomaly_rune_ui::Toast::danger("Setting wasn't saved")
                        .description("The change applies until you close Teams. Check disk space and permissions, then try again.")
                        .key("prefs-write").persistent();
                    let ui = &mut self.ui.settings;
                    ui.prefs_error = Some(ui.toasts.push(toast, tx));
                    return;
                }
                self.notify_private(format!("The setting applies in this window but wasn't saved: {e}."),
                    "The setting applies in this window but was not saved. Check disk space and permissions.");
            }
        }
    }

    /// Flip `toggle`, with the GPUI app's effect where this copy has it:
    /// read receipts back on mark the open chat read, always-active is
    /// told to the service at once (the live copy), the composer restyles,
    /// meeting reminders back on are asked for again.
    /// Only the live copy can change the MCP server. The kit
    /// switch's knob slides on the kit's control spring.
    pub fn flip(&mut self, toggle: Toggle, _tx: &mut Tx) {
        match toggle {
            Toggle::McpServer if self.prefs_keep() != Keep::Saved => {
                return self.notify(
                    "The live app controls the MCP server. The switch is unchanged. Turn the server on or off there.",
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
            Toggle::RecordCalls if on && self.m.read().prefs.local_recording() => self.record_calls_turned_on(),
            // The live copy's server starts or stops with it.
            Toggle::McpServer if on => self.start_mcp(),
            Toggle::McpServer => {
                self.ui.settings.remove.clear();
                self.stop_mcp();
            }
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
mod search_tests;
