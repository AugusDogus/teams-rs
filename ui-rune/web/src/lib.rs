//! The site mounts the desktop client's window. Only the backend changes:
//! all conversations, calendars, calls and edits live in the fixture cache.
mod activity;
mod calendar;
mod camera;
mod conversations;
mod directory;
pub(crate) mod drive;
pub(crate) mod emoji;
mod files;
pub(crate) mod gifs;
mod messages;
mod playback;
mod sidebar;
pub(crate) mod workspace;
pub(crate) use files::Pick;

use std::collections::HashMap;
use std::path::PathBuf;

use crate::{History, Pane, SearchMode, SettingsPage, Teams, cal_scenes, call, panel_scenes, scenes};
use rune::{App, AppHandle};
use teams_model::{AppView, calendar::CalView, theme::ThemePreference};
use wasm_bindgen::prelude::*;

pub(crate) struct Browser {
    pub width: f32,
    pub expanded: bool,
    app: Option<AppHandle<Teams>>,
    event_number: u64,
    hidden: Vec<teams_model::ChatVm>,
    attachments: std::collections::VecDeque<(String, Vec<u8>)>,
    camera: rune::Pixels,
    pub slide: Option<rune::Pixels>,
    pub backgrounds: HashMap<PathBuf, Vec<u8>>,
    emoji: Option<Vec<u8>>,
    pub availability_until: Option<chrono::DateTime<chrono::Utc>>,
    pub location_until: Option<chrono::DateTime<chrono::Utc>>,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            width: 1280.0,
            expanded: false,
            app: None,
            event_number: 0,
            hidden: Vec::new(),
            attachments: Default::default(),
            slide: None,
            camera: rune::Pixels::from_rgba(1, 1, vec![0; 4]),
            backgrounds: HashMap::new(),
            emoji: None,
            availability_until: None,
            location_until: None,
        }
    }
}

pub fn compact(width: f32) -> bool {
    width < 640.0
}

// Match the native preview's point size until there's room for a full window.
pub fn scale(width: f32) -> f32 {
    (width / if compact(width) { 432.0 } else { 1280.0 }).clamp(0.76, 1.0)
}

pub fn boot() -> Teams {
    try_boot().unwrap_or_else(|message| wasm_bindgen::throw_str(&message))
}

fn try_boot() -> Result<Teams, String> {
    let mut s = cal_scenes::shown(CalView::Week);
    // As in the app's call fixtures, permit local changes. The backend
    // remains Offline and has no client, account, runtime or disk cache.
    s.svc.offline_mode = teams_core::api::Mode::Live;
    calendar::seed(&mut s);
    workspace::seed(&mut s)?;
    if let crate::Cache::Fixtures(files) = &mut s.svc.cache {
        files.insert(crate::settings::agents::FILE.into(), crate::settings::scenes::MCP_AUTH.into());
    }
    // Load examples once. Dock navigation never replaces a visitor's changes.
    s.receive_draft_feed(teams_model::suggested::Feed::parse(include_str!("feed.json")).map_err(|e| format!("Invalid demo draft feed: {e:?}"))?);
    s.m.write().compose.message_stash.entries = serde_json::from_str(include_str!("../../tests/fixtures/drafts/stash.json")).map_err(|e| format!("Invalid stash fixture: {e}"))?;
    let mut devices = call::scenes::fixture_devices();
    devices.cameras = vec![call::link::Device { id: "default".into(), name: "Browser camera".into() }];
    let mut roster = call::scenes::roster(&s, 6);
    for person in &mut roster {
        if let Some(id) = person.id.strip_prefix("8:orgid:")
            && let Some(name) = s.m.read().sidebar.names.get(id)
        {
            person.name.clone_from(name);
        }
    }
    let dialer = call::link::FakeDialer { devices, roster, ..Default::default() };
    s.m.write().call.dialer = Some(Box::new(std::sync::Arc::new(dialer)));
    s.m.write().prefs.recordings_layout = Some(crate::prefs::RecordingsLayout::Grid);
    s.m.write().prefs.own_bubbles = Some(false);
    s.m.write().prefs.teams_in_sidebar = Some(false);
    // Keep the composer readable over scrolled messages without backdrop blur.
    s.m.write().prefs.glass_opacity = 100;
    s.show_view(AppView::Chat);
    s.open(Pane::Main, scenes::DESIGN_REVIEW, None);
    Ok(s)
}

impl Teams {
    // In the browser there is no presence service to push the reset.
    pub(crate) fn poll_sample_presence(&mut self, tx: &mut rune::Tx) -> bool {
        let web = &mut self.ui.web;
        if web.availability_until.is_none() && web.location_until.is_none() {
            return false;
        }
        let now = chrono::Utc::now();
        let mut changed = false;
        if web.availability_until.take_if(|at| *at <= now).is_some() {
            self.m.write().people.mine = Some("Available".into());
            changed = true;
        }
        if web.location_until.take_if(|at| *at <= now).is_some() {
            self.m.write().people.my_location = None;
            changed = true;
        }
        if let Some(next) = web.availability_until.into_iter().chain(web.location_until).min() {
            tx.wake_after((next - now).to_std().unwrap_or_default());
        }
        changed
    }

    fn resize_demo(&mut self, width: f32) {
        if compact(width) != compact(self.ui.web.width) {
            self.ui.shell.dismiss_drawer();
            self.m.write().prefs.teams_in_sidebar = Some(compact(width));
            self.refresh_sidebar();
        }
        self.ui.web.width = width;
    }

    fn appearance(&mut self, theme: &str, dark: bool) {
        let prefs = &mut self.m.write().prefs;
        prefs.theme = if dark { ThemePreference::Dark } else { ThemePreference::Light };
        prefs.light_theme = Some(format!("builtin:{theme}:light"));
        prefs.dark_theme = Some(format!("builtin:{theme}:dark"));
    }

    fn navigate(&mut self, page: &str) {
        self.ui.shell.dismiss_drawer();
        if self.search_open() {
            self.close_search();
        }
        if self.ui.forward.is_some() {
            self.close_forward();
        }
        if self.call_shown() {
            self.end_call();
        }
        while let Some(layer) = self.ui.layers.top() {
            self.close_layer(layer);
            if self.ui.layers.top() == Some(layer) {
                return;
            }
        }
        self.ui.files = None;
        self.composer_mut(Pane::Main).stash_selection = None;
        // Chat, Stash and Suggested edit share one conversation. A previous
        // jump must not reselect Suggested edit after switching examples.
        self.ui.transcript.jumps[Pane::Main.ix()] = None;
        self.ui.transcript.flash[Pane::Main.ix()] = None;
        match page {
            "recording" => {
                self.close_recording();
                return self.show_view(AppView::Recordings);
            }
            "activity" => return self.show_view(AppView::Activity),
            "calendar-week" | "schedule" => {
                self.show_view(AppView::Calendar);
                if page == "schedule" {
                    self.open_new_event();
                }
                return;
            }
            _ => {}
        }
        self.show_view(AppView::Chat);
        match page {
            "call-6" | "share" => {
                self.start_call(call::scenes::MEETING_URL, Some("Stand-up".into()));
                self.join_from_prejoin();
                self.tick_call();
                if page == "share" {
                    self.toggle_share();
                }
            }
            "search-query" => {
                self.open_search();
                self.ui.palette.field = rune::TextEdit::new("queue");
                self.ui.palette.field.focused = true;
                self.run_people_search();
            }
            "thread" | "files" => {
                self.close_thread();
                self.open(Pane::Main, panel_scenes::INCIDENTS, None);
                if page == "files" {
                    self.toggle_channel_files();
                } else {
                    self.open_thread(panel_scenes::INCIDENT_POST);
                }
            }
            _ => {
                self.close_thread();
                let chat = match page {
                    "suggested-several" => workspace::STANDUP,
                    "planning" => conversations::PLANNING,
                    "notes" => conversations::NOTES,
                    "builds" => conversations::BUILDS,
                    "suggested-reaction" => "19:fx-release-train@thread.v2",
                    _ => scenes::DESIGN_REVIEW,
                };
                if self.open_id(Pane::Main).as_deref() != Some(chat) {
                    self.open(Pane::Main, chat, None);
                }
                match page {
                    "new-chat" => self.open_new_chat(),
                    "new-group" => self.open_palette(SearchMode::NewGroup),
                    "org" => self.open_org_modal("fx-lena", "Clara Whitmore", crate::profile::OrgTab::Organization),
                    "forward" => {
                        let row = self.m.read().panes[Pane::Main.ix()].conv.as_ref()
                            .and_then(|c| c.messages().iter().rev().find(|row| !row.from_me)).map(|row| row.id.clone());
                        if let Some(id) = row {
                            self.composer_mut(Pane::Main).edit.focused = false;
                            self.start_forward(Pane::Main, &id);
                        }
                    }
                    "gif" => {
                        self.composer_mut(Pane::Main).edit.focused = false;
                        self.open_gif_picker(Pane::Main, "composer-gif".into());
                    }
                    "commands" => self.open_search(),
                    "status" => self.open_palette(SearchMode::Status),
                    "members" => self.open_members_menu(Pane::Main),
                    "emoji" => {
                        // Returning to chat requests composer focus in this same frame.
                        // Only the picker's search field should request it.
                        self.composer_mut(Pane::Main).edit.focused = false;
                        self.open_composer_emoji(Pane::Main);
                    }
                    "appearance" => self.open_settings_at(SettingsPage::Appearance),
                    "shortcuts" => self.open_settings_at(SettingsPage::Keybindings),
                    "notifications" => self.open_settings_at(SettingsPage::General),
                    "devices" => self.open_settings_at(SettingsPage::Calls),
                    "agents" => self.open_settings_at(SettingsPage::Agents),
                    "suggested-several" => self.composer_mut(Pane::Main).suggestions_folded = false,
                    "suggested-edit" => {
                        let target = self.m.read().compose.suggested.feed.as_ref().and_then(|feed| feed.edits.first()).map(|e| e.message.clone());
                        if let Some(id) = target {
                            self.jump_to_message(Pane::Main, &id);
                        }
                    }
                    "stash-open" => self.composer_mut(Pane::Main).stash_selection = Some(0),
                    _ => {}
                }
            }
        }
    }

    fn current_scene(&self) -> &'static str {
        if self.call_drawn_here() {
            return if self.m.read().call.call.as_ref().is_some_and(|c| c.sharing) { "share" } else { "call-6" };
        }
        if let Some(page) = self.ui.settings.page {
            return match page {
                SettingsPage::Appearance => "appearance",
                SettingsPage::Keybindings => "shortcuts",
                SettingsPage::Calls => "devices",
                SettingsPage::Agents => "agents",
                _ => "notifications",
            };
        }
        if self.search_open() {
            return match self.ui.palette.mode {
                SearchMode::NewGroup => "new-group",
                SearchMode::People => "new-chat",
                SearchMode::Status => "status",
                _ if self.ui.palette.field.text.is_empty() => "commands",
                _ => "search-query",
            };
        }
        if self.ui.shell.view == AppView::Recordings {
            return "recording";
        }
        if self.ui.shell.view == AppView::Activity {
            return "activity";
        }
        if self.ui.shell.view == AppView::Calendar {
            return if self.ui.layers.new_event_form.is_some() { "schedule" } else { "calendar-week" };
        }
        if self.ui.forward.is_some() { return "forward" }
        if self.ui.layers.org_modal.is_some() { return "org" }
        if self.ui.layers.gif_picker.is_some() { return "gif" }
        if self.ui.layers.members_menu.is_some() {
            return "members";
        }
        if self.ui.layers.reaction_picker.is_some() {
            return "emoji";
        }
        if self.ui.files.is_some() {
            return "files";
        }
        if self.thread_open() {
            return "thread";
        }
        if self.composer(Pane::Main).stash_selection.is_some() {
            return "stash-open";
        }
        let m = self.m.read();
        match m.open_id(Pane::Main) {
            Some(workspace::STANDUP) => return "suggested-several",
            Some(conversations::PLANNING) => return "planning",
            Some(conversations::NOTES) => return "notes",
            Some(conversations::BUILDS) => return "builds",
            Some("19:fx-release-train@thread.v2") => return "suggested-reaction",
            _ => {}
        }
        if m.open_id(Pane::Main) == Some(scenes::DESIGN_REVIEW)
            && let Some(edit) = m.compose.suggested.feed.as_ref().and_then(|feed| feed.edits.first())
            && (self.jumping(Pane::Main) || self.flash_of(Pane::Main, &edit.message).is_some())
        {
            return "suggested-edit";
        }
        "chat"
    }

    pub(crate) fn send_sample(&mut self, pane: Pane, pending: &str, conv: String, files: Vec<(Vec<u8>, String)>) {
        let id = chrono::Utc::now().timestamp_millis().to_string();
        if let Some(chat) = self.m.write().conv_mut(pane)
            && let History::Known(rows) = &mut chat.history
            && let Some(row) = rows.iter_mut().find(|row| row.id == pending)
        {
            row.id = id.clone();
            row.pending = false;
            for (index, file) in row.files.iter_mut().enumerate() {
                file.url = format!("attachment:{id}-{index}");
            }
            if teams_model::is_channel(&conv) {
                row.thread_root = Some(id.clone());
            }
        }
        for (index, (bytes, _)) in files.into_iter().enumerate() {
            self.keep_sample_file(format!("attachment:{id}-{index}"), bytes);
        }
        let target = self.sample_target(&conv, &id);
        self.on_sent(pane, pending, Ok(target.clone()));
        self.persist_sample(pane, &id);
        self.refresh_chat_preview(pane, &target);
    }

    pub(crate) fn edit_sample(&mut self, pane: Pane, id: &str, body: String) {
        if let Some(chat) = self.m.write().conv_mut(pane)
            && let History::Known(rows) = &mut chat.history
            && let Some(row) = rows.iter_mut().find(|row| row.id == id)
        {
            row.html = body;
        }
        self.m.write().panes[pane.ix()].rev += 1;
        self.persist_sample(pane, id);
        if let Some(conv) = self.open_id(pane) {
            self.refresh_chat_preview(pane, &conv);
        }
    }
}

#[wasm_bindgen]
pub struct Demo(AppHandle<Teams>, camera::Camera);

#[wasm_bindgen]
impl Demo {
    pub fn navigate(&self, page: String) {
        self.0.update(move |s, tx| {
            tx.blur();
            s.navigate(&page);
        });
    }
    pub fn appearance(&self, theme: String, dark: bool) {
        self.0.update(move |s, _| s.appearance(&theme, dark));
    }
    pub fn resize(&self, width: f32, expanded: bool) {
        self.0.update(move |s, _| {
            s.ui.web.expanded = expanded;
            s.resize_demo(width);
        });
    }
    pub fn exit_video(&self) {
        self.0.update(|s, _| { s.return_to_recording(); });
    }
    pub fn close(&self) {
        self.1.stop();
        self.0.quit();
    }
}

#[wasm_bindgen]
pub fn mount(present: js_sys::Function, page: String, theme: String, dark: bool, width: f32, cpu_only: bool) -> Result<Demo, JsValue> {
    let mut initial = try_boot()?;
    let mut spec = crate::spec();
    spec.min_size = None;
    let mut shown = None;
    let mut last_camera = None;
    let app = crate::with_field_menu(App::new(spec));
    // Embedded canvases must choose a 2D context before Rune tries WebGPU.
    let app = if cpu_only { app.cpu_first(rune::CpuFirst::Only) } else { app };
    let handle = app.handle();
    let camera_pixels = rune::Pixels::from_rgba(1, 1, vec![0; 4]);
    let camera = camera::connect(handle.clone(), camera_pixels.clone());
    let demo = Demo(handle.clone(), camera.clone());
    let app = app
        .canvas_id("demo")
        .init(move || {
            let s = &mut initial;
            s.ui.web.app = Some(handle.clone());
            s.ui.web.camera = camera_pixels;
            let wake = std::sync::Arc::new(move || handle.update_if(|s, _| s.take_decoded_pictures()));
            s.m.write().media = crate::media::Media::new(wake, None, crate::media::Limits::DEFAULT);
            // Avatars and bundled emoji decode lazily on demand in fetch_picture.
            workspace::init_emoji_table(s);
            s.resize_demo(width);
            s.appearance(&theme, dark);
            s.navigate(&page);
            initial
        })
        .on_frame_drawn(move |runtime| {
            camera::sync(&runtime.state, &camera, &mut last_camera);
            let scene = runtime.state.current_scene();
            let full_video = runtime.state.meeting_player().is_some_and(|v| !v.inline());
            if shown != Some((scene, full_video)) {
                match present.call2(&JsValue::NULL, &scene.into(), &full_video.into()) {
                    Ok(_) => shown = Some((scene, full_video)),
                    Err(error) => log::error!("Could not present the demo scene: {error:?}"),
                }
            }
        });
    app.try_run()?;
    Ok(demo)
}
