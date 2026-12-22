//! Scenes of the settings (`--scene settings-<page>`, `add-theme`,
//! `settings-calls-preview`), over the synthetic fixtures signed in, each
//! page as a press on its tab opens it: an imported theme of invented
//! colours among the palettes, invented devices chosen, two invented
//! agents let in, a stand-in camera's synthetic picture. `--theme light`
//! draws them in the light appearance.

use std::sync::Arc;

use crate::call::link::FakeDialer;
use crate::services::Cache;
use crate::state::Teams;

use super::{SettingsPage, ThemeSearch};

/// teams-client's MCP store as the fixtures have it: two agents let in.
pub(crate) const MCP_AUTH: &str = r#"{"clients":[],"agents":[
    {"client_id":"fx-agent-1","client_name":"Larkspur Assistant","token_hash":"fx-hash-1","linked_at":"2026-10-02T09:15:00Z"},
    {"client_id":"fx-agent-2","client_name":"Design Notebook","token_hash":"fx-hash-2","linked_at":"2026-10-20T16:40:00Z"}]}"#;

/// The fixtures signed in, with what the settings show set as a user's
/// might be: an imported dark theme, a microphone chosen, the store of
/// agents beside the cache.
pub fn base() -> Teams {
    let mut s = crate::scenes::fixtures();
    s.m.write().me = crate::testing::fixture_me();
    if let Cache::Fixtures(files) = &mut s.svc.cache {
        files.insert(super::agents::FILE.to_owned(), MCP_AUTH.to_owned());
    }
    {
        let p = &mut s.m.write().prefs;
        p.imported_themes.push(teams_model::theme::ImportedTheme {
            id: "imported:fx-night".into(),
            name: "Midnight".into(),
            dark: true,
            colors: [("background", "#1e1e2e"), ("foreground", "#cdd6f4"), ("primary", "#89b4fa"), ("sidebar", "#181825")].into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        });
        p.mic_device = Some(crate::prefs::PreferredDevice { id: "fx-usb-mic".into(), name: "USB Microphone".into() });
        p.contrast = 115;
    }
    s
}

/// [`base`] on `page`.
pub fn page(s: &mut Teams, page: SettingsPage) {
    *s = base();
    s.open_settings_at(page);
}

/// Calls with the camera's preview on, through a stand-in camera giving
/// a synthetic picture, in a window judged as the live copy (which opens
/// the camera).
pub fn calls_preview(s: &mut Teams) {
    page(s, SettingsPage::Calls);
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let dialer = Arc::new(FakeDialer { devices: crate::call::scenes::fixture_devices(), ..FakeDialer::default() });
    s.m.write().call.dialer = Some(Box::new(dialer.clone()));
    s.list_call_devices();
    s.toggle_settings_camera();
    crate::call::scenes::feed_last_camera_preview(&dialer);
    s.settings_camera_poll();
}

pub fn background_gallery(s: &mut Teams) {
    page(s, SettingsPage::Calls);
    background_pictures(s);
    s.m.write().prefs.camera_background = teams_model::call::Background::Blur;
}

pub(crate) fn background_pictures(s: &mut Teams) {
    for (name, art) in [("Studio.png", "fx-studio"), ("Mountains.png", "fx-mountains")] {
        let picture = format!("/fixtures/backgrounds/{name}");
        s.m.write().prefs.camera_pictures.push(picture.clone().into());
        s.on_picture(&crate::media::Pic::Local(picture), Ok(Some(crate::fixture_art::landscape(art, 240, 135))));
    }
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
}

/// The Add theme dialog over Appearance, Open VSX having answered a
/// search with two invented extensions.
pub fn add_theme(s: &mut Teams) {
    page(s, SettingsPage::Appearance);
    s.open_add_theme();
    s.ui.settings.theme_search = rune::TextEdit::new("night");
    let ext = |name: &str, display: &str, downloads: u64| teams_core::openvsx::Extension {
        namespace: "northstar".into(),
        name: name.into(),
        display_name: display.into(),
        description: format!("{display} for light and dark workspaces."),
        downloads,
        download_url: format!("https://open-vsx.example.com/fixture/{name}.vsix"),
    };
    s.ui.settings.vsx = ThemeSearch::Ready(vec![ext("night-owl", "Night Owl", 1200), ext("dusk", "Dusk", 87)]);
}
