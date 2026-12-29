//! Settings, offline on the synthetic fixtures: every page drawn from the
//! sidebar's gear, the search over the pages, a theme switch recolouring
//! the sidebar and the transcript in the same frame, the controls'
//! effects, what is written where (an observer's or an offline window's
//! changes never reach prefs.json; the live copy's do, the fields it
//! doesn't know kept; an unreadable file is never written over), streamer
//! mode drawn in the window and the MCP server held, the Add theme
//! dialog, and the window's shortcuts left alone while the page shows.

use rune::{Color, Key, Mods, Runtime};
use teams_core::api::Mode;
use teams_model::theme::{self as model, Rgba, ThemePreference};
use teams_rune::testing::{self, DESIGN_REVIEW, element, find_label, fixtures, keys, press, settle, tap, tap_label};
use teams_rune::{Cache, Keep, Layer, Pane, PrefsFile, SettingsPage, Teams, Toggle, Unsaved};

const CTRL: Mods = super::PRIMARY;
/// The design review's last message, from Clara.
const LENA_LAST: &str = "1793185380031";

#[test]
fn palette_arrows_move_focus_and_activation_changes_only_one_appearance() {
    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    settle(&mut rt);
    reveal(&mut rt, "swatch-ember-light");
    rt.update(|_, tx| tx.focus("swatch-ember-light", true));
    settle(&mut rt);
    let light = element(&rt, "swatch-ember-light");
    assert!(light.focused && light.focus_visible);
    assert_eq!(&light.rect[2..], &[96.0, 86.0]);
    press(&mut rt, Key::Right, Mods::default());
    settle(&mut rt);
    assert!(element(&rt, "swatch-ember-dark").focused);
    assert!(rt.state.m.read().prefs.dark_theme.is_none());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.dark_theme.as_deref(), Some("builtin:ember:dark"));
    assert!(rt.state.m.read().prefs.light_theme.is_none());
    let tree = rt.accessibility_tree();
    let checked = |label| tree.nodes.iter().find(|(_, n)| n.label() == Some(label)).and_then(|(_, n)| n.toggled());
    assert!(checked("Ember dark").is_some());
    assert_ne!(checked("Ember dark"), checked("Ember light"));
    press(&mut rt, Key::Left, Mods::default());
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.light_theme.as_deref(), Some("builtin:ember:light"));
    assert_eq!(rt.state.m.read().prefs.dark_theme.as_deref(), Some("builtin:ember:dark"));
}

#[test]
fn wide_controls_wrap_below_settings_text_and_return_beside_it() {
    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    for width in [1100.0, 480.0, 432.0, 1100.0] {
        rt.set_viewport((width, 760.0), 1.0);
        settle(&mut rt);
        for (key, control) in [("row-contrast", "contrast"), ("row-message-spacing", "message-spacing"), ("row-ui-font", "ui-font-value-trigger")] {
            let item = element(&rt, key);
            let child = |key: &str| {
                rt.elements().into_iter().find(|e| e.path == format!("{}/{key}", item.path))
                    .unwrap_or_else(|| panic!("missing {key} in {}", item.path)).rect
            };
            let [_, y, w, h] = child("copy");
            let [left, top, control_w, _] = element(&rt, control).rect;
            assert!(w >= 100.0, "{key} at {width} has only {w} pt for its description");
            assert!(left + control_w <= item.rect[0] + item.rect[2] + 0.5, "{key} control overflow at {width}");
            if width <= 480.0 {
                assert!(top >= y + h, "{key} should stack at {width}");
            } else if width == 1100.0 {
                assert!(top < y + h, "{key} should fit beside the text at {width}");
            }
        }
    }
}

#[test]
fn the_appearance_slider_steps_clamps_and_resets() {
    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("contrast", true));
    settle(&mut rt);
    for (key, value) in [(Key::Right, 101), (Key::Home, 50), (Key::End, 200)] {
        press(&mut rt, key, Mods::default());
        settle(&mut rt);
        assert_eq!(rt.state.m.read().prefs.contrast, value);
    }
    tap_shown(&mut rt, "contrast-reset");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.contrast, 100);

    reveal(&mut rt, "panel-animation");
    rt.update(|_, tx| tx.focus("panel-animation", true));
    settle(&mut rt);
    press(&mut rt, Key::Home, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.panel_animation_ms, 0);
    assert_eq!(teams_rune::look::Look::current().kit.motion.disclosure, rune::Spring::NONE);
    tap_shown(&mut rt, "panel-animation-reset");
    settle(&mut rt);
    assert!((teams_rune::look::Look::current().kit.motion.disclosure.duration - 0.2).abs() < f32::EPSILON);
}

#[test]
fn a_custom_accent_recolors_actions_and_can_restore_the_palette() {
    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    settle(&mut rt);
    let original = teams_rune::look::Look::current().accent;
    tap_shown(&mut rt, "accent-customize");
    reveal(&mut rt, "hex");
    tap(&mut rt, "hex");
    press(&mut rt, Key::Command('a'), CTRL);
    press(&mut rt, Key::Text("#zzzzzz".into()), Mods::default());
    tap_shown(&mut rt, "accent-apply");
    assert!(rt.state.m.read().prefs.accent_color.is_none());
    tap_shown(&mut rt, "hex");
    press(&mut rt, Key::Command('a'), CTRL);
    press(&mut rt, Key::Text("#000000".into()), Mods::default());
    assert_eq!(teams_rune::look::Look::current().accent, original, "the picker stages its color");
    tap_shown(&mut rt, "accent-apply");
    settle(&mut rt);
    let look = teams_rune::look::Look::current();
    assert_eq!(rt.state.m.read().prefs.accent_color.as_deref(), Some("#000000"));
    assert_ne!(look.accent, original);
    assert_eq!(look.accent, look.kit.c.bg_icon_button_contrast);
    assert!(testing::contrast(look.accent, look.canvas) >= 4.5);
    assert!(testing::contrast(look.accent, look.on_accent) >= 4.5);
    tap_shown(&mut rt, "accent-reset");
    settle(&mut rt);
    assert!(rt.state.m.read().prefs.accent_color.is_none());
    assert_eq!(teams_rune::look::Look::current().accent, original);
}

#[test]
fn message_text_size_updates_the_transcript_and_composer_without_zooming_chrome() {
    let mut rt = review(fixtures());
    let message = element(&rt, &format!("m-{LENA_LAST}")).path;
    let body_height = |rt: &Runtime<Teams>| {
        rt.elements().into_iter().find(|e| e.path.starts_with(&message) && e.key.as_deref() == Some("b0.0")).expect("message text").rect[3]
    };
    let height = body_height(&rt);
    let composer = element(&rt, "composer-input").rect[3];
    let sidebar = element(&rt, "sidebar-pane").rect[2];
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    settle(&mut rt);
    reveal(&mut rt, "message-text-size");
    rt.update(|_, tx| tx.focus("message-text-size", true));
    settle(&mut rt);
    press(&mut rt, Key::End, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.message_text_size, 22);
    assert!(body_height(&rt) > height);
    assert!(element(&rt, "composer-input").rect[3] > composer);
    assert_eq!(element(&rt, "sidebar-pane").rect[2], sidebar);
    assert_eq!(rt.zoom(), 1.0);
    tap_shown(&mut rt, "message-text-size-reset");
    settle(&mut rt);
    assert!((body_height(&rt) - height).abs() < 0.1);
}

#[test]
fn layout_controls_resize_the_window_and_change_message_spacing() {
    let mut rt = review(fixtures());
    let message = format!("m-{LENA_LAST}");
    let height = element(&rt, &message).rect[3];
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    settle(&mut rt);
    reveal(&mut rt, "message-spacing");
    tap_label(&mut rt, "radio", "Roomy");
    settle(&mut rt);
    assert!(element(&rt, &message).rect[3] > height);

    let width = element(&rt, "settings-layer").rect[2];
    tap_shown(&mut rt, "interface-zoom-trigger");
    settle(&mut rt);
    tap_label(&mut rt, "option", "150%");
    settle(&mut rt);
    assert_eq!(rt.zoom(), 1.5);
    assert!((element(&rt, "settings-layer").rect[2] * 1.5 - width).abs() < 1.0);

    rt.set_viewport((720.0, 480.0), 1.0);
    settle(&mut rt);
    tap_shown(&mut rt, "interface-zoom-trigger");
    settle(&mut rt);
    tap_label(&mut rt, "option", "100%");
    settle(&mut rt);
    assert_eq!(rt.zoom(), 1.0, "zoom can be restored at the minimum window size");
}

#[test]
fn changing_a_shortcut_replaces_its_default_in_the_composer() {
    use teams_model::keymap::Command;

    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Keybindings));
    settle(&mut rt);
    tap(&mut rt, &format!("keybind-{}-0-change", Command::SearchOpen as usize));
    settle(&mut rt);
    press(&mut rt, Key::Function(6), Mods::default());
    assert_eq!(element(&rt, "captured-shortcut").label.as_deref(), Some("F6"));
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.find("shortcut-capture").is_none());
    tap(&mut rt, "settings-close");
    settle(&mut rt);
    press(&mut rt, Key::Command('k'), CTRL);
    assert!(!rt.state.search_open());
    press(&mut rt, Key::Function(6), Mods::default());
    assert!(rt.state.search_open());
}

#[test]
fn shortcuts_are_previewed_and_confirmed_in_the_command_row() {
    use teams_model::keymap::Command;

    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Keybindings));
    settle(&mut rt);
    let command = Command::SidebarSearch;
    let row = format!("keybind-{}-0", command as usize);
    tap(&mut rt, &format!("{row}-change"));
    settle(&mut rt);
    let capture = element(&rt, "shortcut-capture");
    let path = element(&rt, &row).path;
    assert!(capture.focused && capture.path.starts_with(&path));
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&capture.path) && e.text.as_deref() == Some("Press shortcut")));
    let modifier = if cfg!(target_os = "macos") { rune::Modifier::SuperLeft } else { rune::Modifier::ControlLeft };
    rt.key(rune::KeyEvent { key: Key::Modifier { modifier, pressed: true }, mods: CTRL });
    settle(&mut rt);
    assert_eq!(element(&rt, "captured-shortcut").label.as_deref(), Some(super::shortcut("Ctrl", "⌘")));
    press(&mut rt, Key::Command('k'), CTRL);
    rt.key(rune::KeyEvent { key: Key::Modifier { modifier, pressed: false }, mods: Mods::default() });
    settle(&mut rt);
    assert_eq!(element(&rt, "captured-shortcut").label.as_deref(), Some(super::shortcut("Ctrl K", "⌘ K")));
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&path) && e.text.as_deref() == Some("Also assigned to Search people and messages")));
    // Trying another modifier previews it without discarding the proposed binding.
    let shift = rune::Modifier::ShiftLeft;
    rt.key(rune::KeyEvent { key: Key::Modifier { modifier: shift, pressed: true }, mods: Mods { shift: true, ..Mods::default() } });
    settle(&mut rt);
    assert_eq!(element(&rt, "captured-shortcut").label.as_deref(), Some(super::shortcut("Shift", "⇧")));
    rt.key(rune::KeyEvent { key: Key::Modifier { modifier: shift, pressed: false }, mods: Mods::default() });
    settle(&mut rt);
    assert_eq!(element(&rt, "captured-shortcut").label.as_deref(), Some(super::shortcut("Ctrl K", "⌘ K")));
    tap(&mut rt, "cancel-shortcut");
    settle(&mut rt);
    assert!(rt.find("shortcut-capture").is_none());
    assert!(!rt.state.m.read().prefs.keybindings.is_custom(command));

    tap(&mut rt, &format!("{row}-add"));
    settle(&mut rt);
    assert!(element(&rt, "shortcut-capture").focused);
    assert!(rt.find("captured-shortcut").is_none());
    press(&mut rt, Key::Function(6), Mods::default());
    tap(&mut rt, "save-shortcut");
    settle(&mut rt);
    let bindings = rt.state.m.read().prefs.keybindings.bindings(command);
    assert_eq!(bindings.iter().map(|key| key.label()).collect::<Vec<_>>(), [super::shortcut("Ctrl+/", "⌘/"), "F6"]);

    let second = format!("keybind-{}-1-change", command as usize);
    tap(&mut rt, &second);
    settle(&mut rt);
    rt.key_with(rune::KeyEvent { key: Key::Command('z'), mods: CTRL }, rune::PhysicalKeyCode::KeyY, Some('z'));
    settle(&mut rt);
    assert_eq!(element(&rt, "captured-shortcut").label.as_deref(), Some(super::shortcut("Ctrl Z", "⌘ Z")));
    press(&mut rt, Key::Tab, Mods::default());
    settle(&mut rt);
    assert!(element(&rt, "cancel-shortcut").focused);
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(element(&rt, &second).focused);
    assert_eq!(rt.state.m.read().prefs.keybindings.bindings(command)[1].label(), "F6");
}

#[test]
fn leaving_the_shortcut_row_stops_recording() {
    use teams_model::keymap::Command;

    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Keybindings));
    settle(&mut rt);
    tap(&mut rt, &format!("keybind-{}-0-change", Command::SidebarSearch as usize));
    settle(&mut rt);
    press(&mut rt, Key::Function(7), Mods::default());
    tap(&mut rt, "settings-search");
    settle(&mut rt);
    assert!(rt.find("shortcut-capture").is_none());
    press(&mut rt, Key::Text("calls".into()), Mods::default());
    assert_eq!(rt.state.ui.settings.search.query().text, "calls");
    assert!(!rt.state.m.read().prefs.keybindings.is_custom(Command::SidebarSearch));
}

/// The fixtures with the design review open, in a runtime.
fn review(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    settle(&mut rt);
    rt
}

fn texts(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    rt.elements().into_iter().filter(|e| e.key.as_deref() == Some(key)).filter_map(|e| e.text).collect()
}

/// rune's text measuring on this thread kept to its own families while
/// the guard lives, so a font a test chooses in the settings (which every
/// window on the thread draws in at once) moves no other test's measures.
fn own_fonts() -> rune::text::FamiliesGuard {
    rune::text::with_families("Inter, Noto Color Emoji", "IBM Plex Mono, Noto Color Emoji")
}

/// A font chosen in the settings draws at once, the interface's and the
/// code's alike, and none chosen goes back to OpenCode's.
#[test]
fn a_font_chosen_in_the_settings_draws_at_once() {
    let _fonts = own_fonts();
    let mut rt = review(testing::fixtures());
    let fonts = |rt: &Runtime<Teams>| (rt.font_families().0.to_owned(), rt.font_families().1.to_owned());
    let opencode = ("Inter, Noto Color Emoji".to_owned(), "IBM Plex Mono, Noto Color Emoji".to_owned());
    assert_eq!(fonts(&rt), opencode, "OpenCode's, none chosen");
    rt.update(|s, _| s.set_ui_font(Some("Fixture Sans".into())));
    rt.frame(1.0 / 60.0);
    assert_eq!(fonts(&rt).0, "\"Fixture Sans\", Inter, Noto Color Emoji", "the interface's, on the next frame");
    rt.update(|s, _| s.set_mono_font(Some("Fixture Mono".into())));
    rt.frame(1.0 / 60.0);
    assert_eq!(fonts(&rt).1, "\"Fixture Mono\", IBM Plex Mono, Noto Color Emoji", "the code's");
    rt.update(|s, _| {
        s.set_ui_font(None);
        s.set_mono_font(None);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(fonts(&rt), opencode, "back to OpenCode's");
}

/// `c` as drawn, back in sRGB.
fn srgb(c: Color) -> [f32; 4] {
    let e = rune::color::srgb_encode;
    [e(c.r), e(c.g), e(c.b), c.a]
}

fn same(drawn: Color, token: Rgba) -> bool {
    srgb(drawn).iter().zip([token.r, token.g, token.b, token.a]).all(|(a, b)| (a - b).abs() < 1e-4)
}

/// The colour Clara's name is drawn in over her last message.
fn lena_name(rt: &Runtime<Teams>) -> Color {
    let row = element(rt, &format!("m-{LENA_LAST}")).path;
    let name = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("hdr"));
    name.and_then(|e| e.text_color).unwrap_or_else(|| panic!("no name over m-{LENA_LAST}"))
}

/// A directory of its own under the system's temporary one, with the
/// fixtures' sidebar in it, removed when dropped.
struct Dir(std::path::PathBuf);

impl Dir {
    fn new(name: &str, prefs: Option<&[u8]>) -> Dir {
        let dir = std::env::temp_dir().join(format!("teams-rune-m11-{}-{name}", std::process::id()));
        let _cleanup = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for f in ["sidebar.json", "msg-19_fx_design_review_thread_v2.json"] {
            std::fs::copy(fixtures.join(f), dir.join(f)).unwrap_or_else(|e| panic!("{e}"));
        }
        if let Some(prefs) = prefs {
            std::fs::write(dir.join("prefs.json"), prefs).unwrap_or_else(|e| panic!("{e}"));
        }
        Dir(dir)
    }

    fn window(&self) -> Teams {
        Teams::from_cache(Cache::disk(self.0.clone()), None)
    }

    /// Every file's name, size and a hash of its bytes.
    fn snapshot(&self) -> Vec<(String, usize, u64)> {
        use std::hash::{Hash, Hasher};
        let mut files: Vec<(String, usize, u64)> = std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| {
                let bytes = std::fs::read(e.path()).unwrap_or_default();
                let mut h = std::hash::DefaultHasher::new();
                bytes.hash(&mut h);
                (e.file_name().to_string_lossy().into_owned(), bytes.len(), h.finish())
            })
            .collect();
        files.sort();
        files
    }

    fn prefs(&self) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(self.0.join("prefs.json")).unwrap_or_default()).unwrap_or(serde_json::Value::Null)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

/// A prefs.json as the GPUI app writes it (invented values), and a field
/// a newer app might add.
const GPUI_PREFS: &[u8] = br#"{"theme":"Dark","light_theme":null,"dark_theme":null,"imported_themes":[],"meeting_window":true,"read_receipts":true,"streamer_mode":false,"shown_calendars":["fx-cal"],"notifications":true,"meeting_reminders":true,"notification_sound":true,"always_active":false,"thread_panel_w":420.0,"sidebar_w":280.0,"call_panel_w":360.0,"anonymise_file_names":true,"composer_rich_text":true,"mcp_server":true,"record_calls":false,"video_volume":0.5,"contrast":100,"glass_opacity":80,"panel_animation_ms":200,"ui_font":null,"mono_font":null,"camera_background":{"kind":"blur"},"mic_device":null,"mutes":{},"notify_levels":{},"speaker_device":null,"from_a_newer_app":{"x":[1,2]}}"#;

/// A VS Code theme of invented colours.
const VSCODE_THEME: &str = r##"{"name": "Fixture Ember", "type": "dark", "colors": {"editor.background": "#2b1d16", "editor.foreground": "#f2e6dc", "button.background": "#e0703a", "sideBar.background": "#24170f"}}"##;

/// `key` scrolled into the page's view, there once nothing moves.
fn reveal(rt: &mut Runtime<Teams>, key: &str) {
    let k = key.to_owned();
    rt.update(move |_, tx| {
        tx.instant();
        tx.scroll_into_view(k);
    });
    settle(rt);
}

/// A tap on `key` once it is in view.
fn tap_shown(rt: &mut Runtime<Teams>, key: &str) {
    reveal(rt, key);
    tap(rt, key);
}

/// Tap a color scheme after scrolling the preview cards into view.
fn tap_scheme(rt: &mut Runtime<Teams>, scheme: &str) {
    reveal(rt, "scheme");
    tap_label(rt, "radio", scheme);
}

/// Drag `key`'s rail from its left edge to `fraction` of its width, and
/// let go.
fn drag_rail(rt: &mut Runtime<Teams>, key: &str, fraction: f32) {
    reveal(rt, key);
    let [x, y, w, h] = element(rt, key).rect;
    let (x0, y0) = (x + 1.0, y + h / 2.0);
    rt.pointer_move(x0, y0);
    rt.pointer_down(x0, y0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + w * fraction, y0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x + w * fraction, y0);
    rt.frame(1.0 / 60.0);
}

#[test]
fn the_draft_feed_status_dates_successful_answers_including_unchanged_lists() {
    use teams_core::draft_feed::{Failure, Fetched, Source};
    let source = Source { url: "https://example.com/drafts".into(), token: String::new() };
    let mut rt = review(fixtures());
    rt.update(|s, _| {
        s.m.write().compose.suggested.source = Some(source.clone());
        s.open_settings_at(SettingsPage::Agents);
    });
    let said = |rt: &Runtime<Teams>| {
        let status = element(rt, "draft-feed-status").path;
        rt.elements().into_iter().filter(|e| e.path.starts_with(&status)).filter_map(|e| e.text).collect::<String>()
    };
    let body = include_str!("../fixtures/drafts/design-review.json").to_owned();
    rt.update_if(|s, tx| s.on_draft_feed(&source, Ok(Fetched::Body { body, etag: Some("v1".into()) }), tx));
    settle(&mut rt);
    assert!(said(&rt).contains("Design Assistant lists 1 draft to use. It last answered at 10:20 AM."), "{}", said(&rt));
    rt.frame(60.0);
    rt.update_if(|s, tx| s.on_draft_feed(&source, Err(Failure::Status(503)), tx));
    settle(&mut rt);
    assert!(said(&rt).contains("503") && said(&rt).contains("Last successful check at 10:20 AM."), "{}", said(&rt));
    assert!(rt.find("draft-feed-copy").is_some());
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(!said(&rt).contains("503") && rt.find("draft-feed-copy").is_none());
    assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|text| text.contains(&source.url))));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
    rt.update_if(|s, tx| s.on_draft_feed(&source, Ok(Fetched::Unchanged), tx));
    settle(&mut rt);
    assert!(said(&rt).contains("Design Assistant lists 1 draft to use. It last answered at 10:21 AM."), "{}", said(&rt));
}

#[test]
fn every_page_draws_from_the_sidebars_gear_and_close_returns_to_the_chat() {
    // The fonts this test switches stay its own thread's measure's.
    let _fonts = own_fonts();
    let mut s = testing::fixtures();
    s.m.write().prefs.mic_device = Some(teams_rune::PreferredDevice { id: "fx-mic".into(), name: "Fixture Desk Microphone".into() });
    if let Cache::Fixtures(files) = &mut s.svc.cache {
        let store = r#"{"agents":[{"client_id":"fx-a","client_name":"Fixture Agent","token_hash":"fx","linked_at":"2026-10-02T09:15:00Z"}]}"#;
        files.insert("mcp-auth.json".into(), store.into());
    }
    let mut rt = review(s);
    tap(&mut rt, "open-settings");
    assert_eq!(rt.state.ui.settings.page, Some(SettingsPage::General));
    assert!(element(&rt, "sidebar-pane").inert && element(&rt, "settings-layer").rect == element(&rt, "root").rect, "the page over the window's content, which stays laid out under it, out of reach");
    assert!(!rt.state.composer(Pane::Main).edit.focused, "the hidden box lets the keyboard go");
    assert_eq!(texts(&rt, "pane-title"), ["Settings / General"]);
    assert_eq!(keys(&rt, "settings-tab-"), ["settings-tab-general", "settings-tab-appearance", "settings-tab-keybindings", "settings-tab-calls", "settings-tab-agents", "settings-tab-apps", "settings-tab-about"]);
    for toggle in Toggle::ALL.into_iter().filter(|t| t.page() == SettingsPage::General) {
        assert!(rt.find(toggle.key()).is_some(), "{toggle:?}'s switch");
    }
    assert!(rt.find("settings-session-note").is_some(), "offline, the page says nothing is saved");
    assert_eq!(element(&rt, "settings-session-note").role, "status");

    tap(&mut rt, "settings-tab-appearance");
    assert_eq!(texts(&rt, "pane-title"), ["Settings / Appearance"]);
    for key in ["scheme", "palette-opencode", "swatch-opencode-light", "swatch-opencode-dark", "add-theme", "glass-toggle", "contrast", "glass-opacity", "ui-font-value-trigger", "mono-font-value-trigger"] {
        assert!(rt.find(key).is_some(), "Appearance has {key}");
    }
    // Each scheme is selectable by its accessible name.
    for scheme in ["System", "Light", "Dark"] {
        assert!(find_label(&rt, "radio", scheme).is_some(), "the {scheme} preview");
    }
    let palettes = keys(&rt, "palette-");
    assert_eq!(palettes.len(), 1 + model::built_in_palettes().len(), "OpenCode's and T3 Code's: {palettes:?}");
    assert_eq!(palettes.first().map(String::as_str), Some("palette-opencode"), "OpenCode's first");
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("100%")), "contrast at its default");
    assert!(rt.find("contrast-reset").is_none(), "no reset at the default");
    // The interface font's picker lists what fontconfig has; a pick draws
    // at once.
    tap_shown(&mut rt, "ui-font-value-trigger");
    let fonts = keys(&rt, "ui-font-option-");
    assert!(fonts.len() >= 2, "Inter (the default) and the fonts installed: {fonts:?}");
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Inter (default)")), "the default named");
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    let installed = rt.state.ui.settings.fonts.clone().unwrap_or_default();
    assert_eq!(rt.state.m.read().prefs.ui_font.as_ref(), installed.first(), "the first font installed, picked");
    assert!(!rt.state.ui.settings.ui_font.is_open(), "the list closed");
    settle(&mut rt);
    let first = installed.first().map(|f| format!("\"{f}\", ")).unwrap_or_default();
    assert!(rt.font_families().0.starts_with(&first) && rt.font_families().0.ends_with("Inter, Noto Color Emoji"), "drawn in it now, in front of Inter: {:?}", rt.font_families());

    tap(&mut rt, "settings-tab-calls");
    assert!(rt.find("mic-select-trigger").is_some() && rt.find("speaker-select-trigger").is_some() && rt.find("record-calls-toggle").is_some());
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Fixture Desk Microphone")), "the microphone teams-client was told to use");
    assert!(rt.find("devices-note").is_some());

    tap(&mut rt, "settings-tab-apps");
    assert_eq!(texts(&rt, "pane-title"), ["Settings / Apps"]);
    assert!(element(&rt, "app-choose").disabled, "an offline copy cannot select a package");

    tap(&mut rt, "settings-tab-agents");
    assert!(rt.find("mcp-server-toggle").is_some() && rt.find("mcp-owner-note").is_some());
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Fixture Agent")), "the agent teams-client let in");
    assert!(rt.find("agent-remove-0").is_some());
    tap(&mut rt, "agent-remove-0");
    assert_eq!(element(&rt, "agent-remove-0").label.as_deref(), Some("Confirm remove?"));
    assert!(rt.state.notice_text().is_none());
    testing::at_rest(&mut rt, 4.1);
    assert_eq!(element(&rt, "agent-remove-0").label.as_deref(), Some("Remove"));
    tap(&mut rt, "agent-remove-0");
    settle(&mut rt);
    tap(&mut rt, "agent-remove-0");
    assert!(rt.state.notice_text().is_some_and(|n| n.starts_with("Removing an agent wasn't sent")), "{:?}", rt.state.notice_text());

    tap(&mut rt, "settings-close");
    assert!(!rt.state.settings_open() && rt.find("root").is_some() && rt.find(&format!("m-{LENA_LAST}")).is_some(), "the chat again");
    assert!(rt.state.composer(Pane::Main).edit.focused, "its box has the keyboard back");
}

#[test]
fn settings_navigation_stacks_without_losing_the_search_or_saved_width() {
    let mut rt = review(fixtures());
    tap(&mut rt, "open-settings");
    tap(&mut rt, "settings-search");
    press(&mut rt, Key::Text("mcp".into()), Mods::default());
    let width = element(&rt, "settings-sidebar").rect[2];
    rt.set_viewport((432.0, 600.0), 1.0);
    settle(&mut rt);
    let nav = element(&rt, "topbar").rect;
    let detail = element(&rt, "panel").rect;
    assert_eq!(nav[2], 432.0);
    let search = element(&rt, "settings-search").rect;
    assert!(search[2] >= 132.0 && search[0] + search[2] <= nav[2], "room for the hint at 432 pt: {search:?}");
    assert!(element(&rt, "settings-hit-0").rect[3] <= element(&rt, "nav").rect[3]);
    assert!(nav[3] > 0.0 && nav[3] <= 212.0 && detail[1] >= nav[1] + nav[3] && detail[3] > 300.0, "{nav:?} {detail:?}");
    assert!(rt.find("sidebar-resize").is_none());
    assert!(rt.state.ui.settings.search.query().focused);
    rt.set_viewport((1100.0, 760.0), 1.0);
    settle(&mut rt);
    assert_eq!(element(&rt, "settings-sidebar").rect[2], width);
    assert_eq!(rt.state.ui.settings.search.query().text, "mcp");
    assert!(rt.state.ui.settings.search.query().focused);
}

#[test]
fn the_search_field_leaves_the_pages_whose_words_it_names() {
    let mut rt = review(fixtures());
    tap(&mut rt, "open-settings");
    tap(&mut rt, "settings-search");
    press(&mut rt, Key::Text("mcp".into()), Mods::default());
    assert_eq!(keys(&rt, "settings-tab-"), ["settings-tab-agents"]);
    assert_eq!(texts(&rt, "pane-title"), ["Settings / General"], "the page showing stays");
}

#[test]
fn a_theme_switch_recolours_the_sidebar_and_the_transcript_in_the_same_frame() {
    // OpenCode's, no palette being chosen, in the palettes' terms.
    let (dark, light) = (teams_rune::look::theme_of(None, true, &[]), teams_rune::look::theme_of(None, false, &[]));
    let mut rt = review(fixtures());
    assert!(same(element(&rt, "sidebar-slot").fill, dark.sidebar) && same(lena_name(&rt), dark.text), "dark, as the system is");
    let dark_rev = teams_rune::look::Look::current().rev;

    // From the palette, over the chat: one frame and both are light.
    rt.update(|s, tx| {
        s.toggle_theme();
        tx.instant();
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.m.read().prefs.theme, ThemePreference::Light);
    assert!(teams_rune::look::Look::current().rev != dark_rev, "a new look");
    assert!(same(element(&rt, "sidebar-slot").fill, light.sidebar), "the sidebar");
    assert!(same(element(&rt, "main-pane").fill, light.canvas), "the pane, the main card's ground");
    assert!(same(element(&rt, "chat-title").text_color.unwrap_or_default(), light.text), "the title");
    assert!(same(lena_name(&rt), light.text), "the transcript's rows");

    // Closing Settings draws the newly selected theme on the first frame.
    tap(&mut rt, "open-settings");
    tap(&mut rt, "settings-tab-appearance");
    tap_label(&mut rt, "radio", "Dark");
    assert_eq!(rt.state.m.read().prefs.theme, ThemePreference::Dark);
    assert!(same(element(&rt, "settings-sidebar").fill, dark.sidebar), "the page itself, at once");
    tap(&mut rt, "settings-close");
    assert!(same(element(&rt, "sidebar-slot").fill, dark.sidebar) && same(lena_name(&rt), dark.text), "both dark on the first frame back");

    // A palette preview: the appearance it is for draws with it.
    tap(&mut rt, "open-settings");
    tap(&mut rt, "settings-tab-appearance");
    tap_shown(&mut rt, "swatch-ember-dark");
    assert_eq!(rt.state.m.read().prefs.dark_theme.as_deref(), Some("builtin:ember:dark"));
    tap(&mut rt, "settings-close");
    let ember = model::theme_among(Some("builtin:ember:dark"), true, &[]);
    assert!(same(element(&rt, "sidebar-slot").fill, ember.sidebar) && same(lena_name(&rt), ember.text), "Ember's sidebar and text");
}

#[test]
fn an_observers_changes_apply_in_the_window_and_never_reach_prefs_json() {
    // The fonts this test switches stay its own thread's measure's.
    let _fonts = own_fonts();
    let dir = Dir::new("observer", Some(GPUI_PREFS));
    let before = dir.snapshot();
    let theme_file = dir.0.with_extension("theme.json");
    std::fs::write(&theme_file, VSCODE_THEME).unwrap_or_else(|e| panic!("{e}"));
    let mut rt = review(dir.window());
    assert_eq!(rt.state.svc.offline_mode, Mode::Observer, "judged as an observer's writes are");
    assert_eq!(rt.state.prefs_keep(), Keep::ThisWindow(Unsaved::Offline));
    tap(&mut rt, "open-settings");
    for toggle in Toggle::ALL {
        rt.update(|s, _| s.show_settings_page(toggle.page()));
        rt.frame(1.0 / 60.0);
        tap_shown(&mut rt, toggle.key());
    }
    let p = rt.state.m.read().prefs.clone();
    assert!(!p.notifications && !p.composer_rich_text && !p.meeting_window && !p.anonymise_file_names && p.record_calls, "the switches flipped, in the window");
    assert!(p.reduce_motion && !p.animate_media && rt.state.m.read().media.reduced_motion());
    assert!(p.streamer_mode, "streamer mode too, drawn here at once");
    assert!(p.mcp_server, "but not the server, which is teams-client's");
    tap(&mut rt, "settings-tab-appearance");
    drag_rail(&mut rt, "contrast", 0.5);
    assert_eq!(rt.state.m.read().prefs.contrast, 125);
    tap_shown(&mut rt, "glass-toggle");
    assert_eq!(rt.state.m.read().prefs.glass, Some(false), "glass, on until turned off, off in the window");
    tap_scheme(&mut rt, "Light");
    tap_shown(&mut rt, "swatch-ocean-light");
    rt.update(|s, _| {
        s.set_ui_font(Some("Fixture Sans".into()));
        s.open_add_theme();
        s.on_theme_files_picked(Ok(Some(vec![theme_file.clone()])));
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.font_families().0, "\"Fixture Sans\", Inter, Noto Color Emoji", "the font chosen draws in the window at once");
    assert_eq!(rt.state.m.read().prefs.imported_themes.len(), 1, "the theme imported, in the window");
    let id = rt.state.m.read().prefs.imported_themes[0].id.clone();
    tap_shown(&mut rt, &format!("rm-{id}"));
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.imported_themes.len(), 1, "first press only arms removal");
    assert!(element(&rt, &format!("rm-{id}")).label.as_deref().is_some_and(|l| l.starts_with("Confirm removal")));
    tap_shown(&mut rt, &format!("rm-{id}"));
    assert!(rt.state.m.read().prefs.imported_themes.is_empty(), "and removed");
    tap(&mut rt, "settings-close");
    rt.update(|s, _| s.toggle_theme());
    settle(&mut rt);
    assert_eq!(dir.snapshot(), before, "every file as it was, and none beside them");
    let _cleanup = std::fs::remove_file(&theme_file);
}

#[test]
fn the_live_copy_saves_each_change_keeping_the_fields_it_doesnt_know() {
    crate::isolated::storage_test(save_changes);
}

fn save_changes() {
    let dir = Dir::new("live", Some(GPUI_PREFS));
    let mut s = dir.window();
    s.svc.offline_mode = Mode::Live;
    let mut rt = review(s);
    assert_eq!(rt.state.prefs_keep(), Keep::Saved);
    tap(&mut rt, "open-settings");
    assert!(rt.find("settings-session-note").is_none(), "nothing to say: changes are saved");
    tap(&mut rt, Toggle::Notifications.key());
    let mut want: serde_json::Value = serde_json::from_slice(GPUI_PREFS).unwrap_or_default();
    want["notifications"] = false.into();
    assert_eq!(dir.prefs(), want, "one field changed, the rest as they were, a newer app's among them");

    tap(&mut rt, "settings-tab-appearance");
    reveal(&mut rt, "contrast");
    let [x, y, w, h] = element(&rt, "contrast").rect;
    rt.pointer_move(x + 1.0, y + h / 2.0);
    rt.pointer_down(x + 1.0, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x + w, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.m.read().prefs.contrast, 200, "applied as it drags");
    assert_eq!(dir.prefs()["contrast"], 100, "kept only when it lets go");
    rt.pointer_up(x + w, y + h / 2.0);
    rt.frame(1.0 / 60.0);
    want["contrast"] = 200.into();
    assert_eq!(dir.prefs(), want);
    tap_shown(&mut rt, "contrast-reset");
    want["contrast"] = 100.into();
    assert_eq!(dir.prefs(), want, "the reset arrow puts the default back, kept");
    tap_scheme(&mut rt, "System");
    want["theme"] = "System".into();
    assert_eq!(dir.prefs(), want);
    // The live copy keeps the server's switch for teams-client's next start.
    tap(&mut rt, "settings-tab-agents");
    tap(&mut rt, Toggle::McpServer.key());
    want["mcp_server"] = false.into();
    assert_eq!(dir.prefs(), want);
    let names: Vec<String> = dir.snapshot().into_iter().map(|(n, ..)| n).collect();
    assert_eq!(names, ["msg-19_fx_design_review_thread_v2.json", "prefs.json", "sidebar.json"], "written whole, nothing left beside it");
}

/// prefs.json is the GPUI app's too: every theme field it wrote (the
/// appearance, both choices, an imported theme, contrast, glass opacity,
/// both fonts, the panel motion) is written back as it was by each change
/// the live copy saves, glass is this window's own field written only
/// once chosen, and choosing OpenCode's theme saves no choice, which the
/// GPUI app reads as its own palette.
#[test]
fn the_live_copy_writes_every_theme_field_back_as_the_gpui_app_wrote_it() {
    crate::isolated::storage_test(save_theme);
}

fn save_theme() {
    // The fonts this test switches stay its own thread's measure's.
    let _fonts = own_fonts();
    let mut file: serde_json::Value = serde_json::from_slice(GPUI_PREFS).unwrap_or_default();
    file["theme"] = "Dark".into();
    file["light_theme"] = "builtin:ocean:light".into();
    file["dark_theme"] = "imported:fx-night".into();
    file["imported_themes"] = serde_json::json!([{"id": "imported:fx-night", "name": "Fixture Night", "dark": true, "colors": {"background": "#1e1e2e", "foreground": "#cdd6f4", "primary": "#cba6f7", "card": "#24273a"}}]);
    file["contrast"] = 120.into();
    file["glass_opacity"] = 69.into();
    file["ui_font"] = "Fixture Sans".into();
    file["mono_font"] = "Fixture Mono".into();
    file["panel_animation_ms"] = 150.into();
    let dir = Dir::new("live-theme", Some(&serde_json::to_vec(&file).unwrap_or_default()));
    let mut s = dir.window();
    s.svc.offline_mode = Mode::Live;
    let mut rt = review(s);
    assert!(teams_rune::look::Look::current().glass, "the imported palette starts on glass");
    tap(&mut rt, "open-settings");
    tap(&mut rt, Toggle::Notifications.key());
    let mut want = file.clone();
    want["notifications"] = false.into();
    assert_eq!(dir.prefs(), want, "a change elsewhere: every theme field as it was, and no glass written");

    tap(&mut rt, "settings-tab-appearance");
    tap_shown(&mut rt, "glass-toggle");
    want["glass"] = false.into();
    assert_eq!(dir.prefs(), want, "glass, chosen, is the one field added");
    assert!(!teams_rune::look::Look::current().glass);

    tap_shown(&mut rt, "swatch-opencode-dark");
    want["dark_theme"] = serde_json::Value::Null;
    assert_eq!(dir.prefs(), want, "OpenCode's theme is no choice; the imported theme stays listed");
    assert_eq!(teams_model::theme::theme_among(None, true, &[]), teams_model::theme::Theme::dark(), "which the GPUI app draws as its own");
}

#[test]
fn a_prefs_json_that_doesnt_read_is_never_written_over_even_live() {
    crate::isolated::storage_test(preserve_broken_file);
}

fn preserve_broken_file() {
    let broken = br#"{"theme":"Dark","contrast":"#;
    let dir = Dir::new("unreadable", Some(broken));
    let mut s = dir.window();
    s.svc.offline_mode = Mode::Live;
    assert!(matches!(s.m.read().prefs_file, PrefsFile::Unreadable(_)));
    let mut rt = review(s);
    assert_eq!(rt.state.prefs_keep(), Keep::ThisWindow(Unsaved::Unreadable));
    tap(&mut rt, "open-settings");
    assert!(rt.find("settings-session-note").is_some());
    tap(&mut rt, Toggle::Notifications.key());
    assert!(!rt.state.m.read().prefs.notifications, "it applies here");
    assert_eq!(std::fs::read(dir.0.join("prefs.json")).ok().as_deref(), Some(&broken[..]), "the file is as it was");

    // With none at all, the live copy's first change makes it.
    let dir = Dir::new("missing", None);
    let mut s = dir.window();
    s.svc.offline_mode = Mode::Live;
    assert_eq!(s.m.read().prefs_file, PrefsFile::Missing);
    let mut rt = review(s);
    tap(&mut rt, "open-settings");
    tap(&mut rt, "settings-tab-calls");
    assert!(!dir.0.join("prefs.json").exists(), "nothing written until something changes");
    // (Under the devices and the camera's card since the parity pass.)
    tap_shown(&mut rt, Toggle::RecordCalls.key());
    assert_eq!(dir.prefs()["record_calls"], true);
    assert_eq!(rt.state.m.read().prefs_file, PrefsFile::Read);
}

#[test]
fn streamer_mode_applies_here_and_the_mcp_server_stays_as_it_was_with_a_notice() {
    let mut rt = review(fixtures());
    tap(&mut rt, "open-settings");
    tap_shown(&mut rt, Toggle::StreamerMode.key());
    assert!(rt.state.m.read().prefs.streamer_mode, "streamer mode is drawn in this copy, so the switch turns it on");
    assert!(teams_rune::look::Look::current().streamer, "the window's look draws it from the next frame");
    tap(&mut rt, "settings-tab-agents");
    tap(&mut rt, Toggle::McpServer.key());
    assert!(rt.state.m.read().prefs.mcp_server, "the server is teams-client's");
    assert!(rt.state.notice_text().is_some_and(|n| n.starts_with("The live app controls the MCP server")));
    settle(&mut rt);
    assert_eq!(rt.elements().iter().filter(|e| e.key.as_deref() == Some("notice-row")).count(), 1);
    tap(&mut rt, "notice-close");
    assert!(rt.state.notice_text().is_none() && rt.state.settings_open());
}

#[test]
fn the_composer_and_read_receipt_switches_take_effect_here() {
    let mut rt = review(fixtures());
    tap(&mut rt, "open-settings");
    tap_shown(&mut rt, Toggle::RichText.key());
    assert!(!rt.state.composer_rich(), "the composer is plain");
    tap_shown(&mut rt, Toggle::ReadReceipts.key());
    assert!(!rt.state.m.read().prefs.read_receipts);
    tap_shown(&mut rt, Toggle::ReadReceipts.key());
    let sent = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.net.read_sent);
    assert_eq!(sent, Some(1_793_185_380_031), "back on, the open chat is marked read to its newest");
}

#[test]
fn the_add_theme_dialog_imports_a_file_lists_open_vsx_and_closes_on_escape() {
    let file = std::env::temp_dir().join(format!("teams-rune-m11-{}-ember.json", std::process::id()));
    std::fs::write(&file, VSCODE_THEME).unwrap_or_else(|e| panic!("{e}"));
    let mut rt = review(fixtures());
    tap(&mut rt, "open-settings");
    tap(&mut rt, "settings-tab-appearance");
    tap(&mut rt, "add-theme");
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::AddThemeDialog));
    assert!(rt.find("add-theme-dialog").is_some() && rt.find("import-theme").is_some() && rt.find("vsx-field").is_some());
    // The dialog takes the keyboard (its first control) a frame after it
    // opens, as a kit dialog does: the field is pressed after that.
    settle(&mut rt);

    // Offline, Open VSX isn't asked; an answer that came lists its themes.
    tap(&mut rt, "vsx-field");
    press(&mut rt, Key::Text("ember".into()), Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("vsx-error").is_some(), "offline, it says so");
    let ext = teams_core::openvsx::Extension {
        namespace: "fixture".into(),
        name: "ember".into(),
        display_name: "Fixture Ember".into(),
        description: String::new(),
        downloads: 3,
        download_url: "https://open-vsx.example.com/fixture/ember.vsix".into(),
    };
    rt.update(|s, _| {
        s.on_theme_search("ember", Ok(vec![ext]));
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("vsx-fixture/ember").is_some() && rt.find("vsx-add-fixture/ember").is_some());

    // A file picked: its theme taken for the dark appearance, the dialog
    // gone, the window drawn in it at once.
    rt.update(|s, tx| {
        s.on_theme_files_picked(Ok(Some(vec![file.clone()])));
        tx.instant();
    });
    rt.frame(1.0 / 60.0);
    let imported = rt.state.m.read().prefs.imported_themes.first().cloned().unwrap_or_else(|| panic!("imported"));
    assert_eq!(imported.name, "Fixture Ember");
    assert_eq!(rt.state.m.read().prefs.dark_theme.as_ref(), Some(&imported.id));
    assert!(rt.state.ui.layers.add_theme_dialog.is_none(), "the dialog closed");
    let drawn = model::Theme::from_palette(&imported.colors, true);
    assert!(same(element(&rt, "settings-sidebar").fill, drawn.sidebar), "drawn in the imported theme");
    assert!(rt.find(&format!("palette-{}", imported.id)).is_some(), "its card among the palettes");

    // One that doesn't read says why in the dialog; Escape closes it.
    tap(&mut rt, "add-theme");
    rt.update(|s, _| s.on_theme_files_picked(Ok(Some(vec![std::env::temp_dir().join("teams-rune-m11-no-such-theme.json")]))));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("add-theme-message").is_some());
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.state.ui.layers.add_theme_dialog.is_none() && rt.state.settings_open(), "the dialog closed, the page stays");
    let _cleanup = std::fs::remove_file(&file);
}

#[test]
fn the_windows_shortcuts_dont_reach_past_the_page() {
    let mut rt = review(fixtures());
    tap(&mut rt, "open-settings");
    for c in ['k', '2', '4', 'n', 'e'] {
        press(&mut rt, Key::Command(c), CTRL);
    }
    assert!(rt.state.settings_open() && !rt.state.search_open() && rt.state.ui.shell.view == teams_model::AppView::Chat, "nothing but the page");
    press(&mut rt, Key::Escape, Mods::default());
    assert!(!rt.state.settings_open(), "Escape dismisses Settings");
}

#[test]
fn search_reveals_settings_and_filters_live_shortcuts() {
    use teams_model::keymap::Command;
    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::General));
    settle(&mut rt);
    tap(&mut rt, "settings-search");
    press(&mut rt, Key::Text("monospace".into()), Mods::default());
    settle(&mut rt);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.settings.page, Some(SettingsPage::Appearance));
    let [_, y, _, h] = element(&rt, "row-mono-font").rect;
    let [_, top, _, height] = element(&rt, "settings-scroll").rect;
    assert!(y >= top && y + h <= top + height + 1.0, "{y} {h} in {top} {height}");
    assert!(rt.state.ui.settings.search.query().text.is_empty());
    tap(&mut rt, "settings-search");
    let keys = rt.state.m.read().prefs.keybindings.bindings(Command::SearchOpen)[0].label();
    press(&mut rt, Key::Text(keys), Mods::default());
    settle(&mut rt);
    tap(&mut rt, "settings-hit-0");
    settle(&mut rt);
    assert_eq!(rt.state.ui.settings.page, Some(SettingsPage::Keybindings));
    let change = format!("keybind-{}-0-change", Command::SearchOpen as usize);
    tap_shown(&mut rt, &change);
    settle(&mut rt);
    press(&mut rt, Key::Function(6), Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    tap_shown(&mut rt, "shortcut-filter");
    press(&mut rt, Key::Text("f6".into()), Mods::default());
    settle(&mut rt);
    assert!(rt.find(&change).is_some());
    assert!(rt.find(&format!("keybind-{}-0-change", Command::SidebarSearch as usize)).is_none());
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find(&format!("keybind-{}-0-change", Command::SidebarSearch as usize)).is_some());
    press(&mut rt, Key::Text("zzzzzz".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(element(&rt, "shortcuts-empty").role, "status");
    tap_shown(&mut rt, "shortcut-clear");
    settle(&mut rt);
    assert!(rt.find(&change).is_some(), "Clear restores the list");
    press(&mut rt, Key::Text("f6".into()), Mods::default());
    settle(&mut rt);
    assert!(rt.find(&change).is_some());
    assert!(rt.find(&format!("keybind-{}-0-change", Command::SidebarSearch as usize)).is_none(), "typing resumes in the filter");
}

#[test]
fn settings_search_walks_results_without_changing_the_setting() {
    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::Appearance));
    settle(&mut rt);
    let original = rt.state.m.read().prefs.notifications;
    tap(&mut rt, "settings-search");
    press(&mut rt, Key::Text("notification".into()), Mods::default());
    settle(&mut rt);
    assert_eq!(element(&rt, "settings-hit-0").label.as_deref(), Some("Notification sound, General"));
    assert_eq!(element(&rt, "settings-hit-1").label.as_deref(), Some("Desktop notifications, General"));
    press(&mut rt, Key::Down, Mods::default());
    settle(&mut rt);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.settings.page, Some(SettingsPage::General));
    assert_eq!(rt.state.m.read().prefs.notifications, original);
    assert!(element(&rt, Toggle::Notifications.key()).focused);
}

#[test]
fn about_copies_the_running_version_and_never_offers_an_offline_update() {
    let mut rt = review(fixtures());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| s.open_settings_at(SettingsPage::About));
    settle(&mut rt);
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(element(&rt, "version").text, Some(format!("Version {version}")));
    assert!(rt.find("status-disabled").is_some());
    tap(&mut rt, "copy-version");
    assert_eq!(clipboard.text().as_deref(), Some(&format!("Teams {version}")));
}

#[test]
fn settings_dialog_is_centered_and_only_a_backdrop_click_dismisses_it() {
    let mut rt = review(fixtures());
    tap(&mut rt, "open-settings");
    for (w, h, width, height) in [(1600.0, 1100.0, 1280.0, 960.0), (1100.0, 760.0, 1020.0, 680.0), (920.0, 700.0, 872.0, 652.0)] {
        rt.set_viewport((w, h), 1.0);
        settle(&mut rt);
        let panel = element(&rt, "settings");
        assert_eq!(panel.role, "dialog");
        assert_eq!(panel.rect, [(w - width) / 2.0, (h - height) / 2.0, width, height]);
        assert_eq!(element(&rt, "settings-sidebar").rect[2], 240.0);
        assert!(element(&rt, "sidebar-pane").inert);
        assert!(element(&rt, "settings-page").rect[2] <= 896.0);
    }
    for (x, y, open) in [(35.0, 450.0, true), (10.0, 450.0, false)] {
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        settle(&mut rt);
        assert_eq!(rt.state.settings_open(), open);
    }
    assert!(rt.state.composer(Pane::Main).edit.focused);
}

#[test]
fn system_preview_combines_the_two_selected_palettes() {
    let mut rt = review(fixtures());
    rt.update(|s, _| {
        s.set_theme_preference(ThemePreference::Dark);
        s.choose_palette(false, Some("builtin:ocean:light".into()));
        s.choose_palette(true, Some("builtin:ember:dark".into()));
        s.open_settings_at(SettingsPage::Appearance);
    });
    settle(&mut rt);
    let palette = |key: &str, part: &str| {
        let path = element(&rt, key).path;
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(part) && e.path.starts_with(&path))
            .unwrap_or_else(|| panic!("no {part} in {path}")).fill
    };
    assert_eq!(palette("scheme-system", "conversation"), palette("swatch-ocean-light", "conversation"));
    assert_eq!(palette("scheme-system", "reply"), palette("swatch-ember-dark", "reply"));
    assert_ne!(palette("scheme-system", "conversation"), palette("scheme-system", "reply"));
    let active = || rt.elements().into_iter().filter_map(|e| e.text).filter(|line| line.ends_with("· in use")).collect::<Vec<_>>();
    assert_eq!(active(), ["Dark · in use"]);
    tap_scheme(&mut rt, "Light");
    settle(&mut rt);
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Light · in use")));
}

#[test]
fn missing_fonts_are_explained_without_changing_the_saved_choice() {
    let _fonts = own_fonts();
    let mut rt = review(fixtures());
    rt.update(|s, _| {
        s.ui.settings.fonts = Some(vec!["Other Sans".into()]);
        s.m.write().prefs.ui_font = Some("Absent Sans".into());
        s.open_settings_at(SettingsPage::Appearance);
    });
    settle(&mut rt);
    reveal(&mut rt, "row-ui-font");
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|line| line.contains("Absent Sans isn’t installed"))));
    assert_eq!(rt.state.m.read().prefs.ui_font.as_deref(), Some("Absent Sans"));
}

#[test]
fn missing_settings_results_offer_a_clear_action_at_both_widths() {
    let mut rt = review(fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::General));
    for width in [1100.0, 432.0] {
        rt.set_viewport((width, 700.0), 1.0);
        settle(&mut rt);
        tap(&mut rt, "settings-search");
        press(&mut rt, Key::Text("zzzzzzzz".into()), Mods::default());
        settle(&mut rt);
        assert!(rt.find("settings-hit-0").is_none());
        tap(&mut rt, "settings-clear");
        settle(&mut rt);
        assert!(rt.state.ui.settings.search.query().text.is_empty());
        assert!(rt.state.ui.settings.search.query().focused);
        assert!(rt.find("settings-tab-general").is_some());
    }
}

#[test]
fn an_earlier_theme_search_does_not_answer_a_later_one() {
    let mut s = fixtures();
    s.open_add_theme();
    s.ui.settings.theme_search = rune::TextEdit::new("grove");
    s.search_themes();
    let answered = s.ui.settings.vsx.clone();
    s.on_theme_search("ember", Err(anyhow::anyhow!("a slower search")));
    assert_eq!(s.ui.settings.vsx, answered);
}

#[test]
fn settings_close_sits_in_the_top_right_corner_and_sidebar_groups_and_footer_align() {
    let mut s = fixtures();
    s.m.write().me = teams_rune::Me { id: "8:orgid:theo".into(), name: "Theo Hartley".into() };
    let mut rt = teams_rune::testing::runtime_sized(s, (1440.0, 900.0));
    tap(&mut rt, "open-settings");
    settle(&mut rt);
    let dialog = element(&rt, "settings").rect;
    let close = element(&rt, "settings-close").rect;
    let search = element(&rt, "settings-search").rect;
    let header = element(&rt, "pane-header").rect;
    assert!((dialog[0] + dialog[2]) - (close[0] + close[2]) <= 20.0, "close pinned near top-right: dialog={dialog:?} close={close:?}");
    assert!(close[1] - dialog[1] <= 20.0, "close pinned near top edge: dialog={dialog:?} close={close:?}");
    assert!(((search[1] + search[3] / 2.0) - (header[1] + header[3] / 2.0)).abs() <= 2.0, "search and header share center line: search={search:?} header={header:?}");
    assert!(rt.find("nav-group-workspace").is_some());
    assert!(rt.find("settings-account").is_some());
    let about = element(&rt, "settings-tab-about").rect;
    let calls = element(&rt, "settings-tab-calls").rect;
    assert!(about[1] > calls[1] + 100.0, "About pinned near footer: calls={calls:?} about={about:?}");
}
