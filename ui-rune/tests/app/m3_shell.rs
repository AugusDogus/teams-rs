//! The look and the shell, offline on the synthetic fixtures: the filter
//! field (Ctrl+E, typing, Up/Down, Enter, Escape), sections folding under
//! the pointer, Alt+Up/Down, the sidebar's edge dragged between the GPUI
//! app's limits (folding past half the narrowest, as the kit's panes do)
//! and never saved, its fold on the kit's toggle and Ctrl+Shift+B, the
//! views not drawn yet, the top bar's extras, the theme's colours as drawn
//! with sRGB blending, and the window's smallest size.

use rune::{Color, Key, Mods, Runtime};
use teams_model::AppView;
use teams_model::theme::{self as model, Rgba};
use teams_rune::look::Look;
use teams_rune::testing::{self, DESIGN_REVIEW, element, fixtures, keys, press, settle, tap};
use teams_rune::{Cache, Pane, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
const RELEASE: &str = "19:fx-release-train@thread.v2";
const BUILDS: &str = "19:fx-eng-builds@thread.tacv2";

const CTRL: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: true, logo: false };
const ALT: Mods = Mods { shift: false, cmd: false, alt: true, ctrl: false, logo: false };

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    press(rt, Key::Text(text.to_owned()), Mods::default());
}

/// The kit field's own input, inside the box keyed `sidebar-filter`, has
/// the keyboard.
fn filter_focused(rt: &Runtime<Teams>) -> bool {
    rt.elements().iter().any(|e| e.path.ends_with("sidebar-filter/value/input") && e.focused)
}

/// The chats and channels the list shows, by id, in order.
fn listed(rt: &Runtime<Teams>) -> Vec<String> {
    rt.state
        .m
        .read()
        .sidebar
        .rows
        .iter()
        .filter_map(|r| match r {
            teams_model::SideRow::Conv(c) | teams_model::SideRow::Channel(c) => Some(c.id.clone()),
            _ => None,
        })
        .collect()
}

/// The fill of the row drawn in chat `id`'s slot of the list.
fn row_fill(rt: &Runtime<Teams>, id: &str) -> Option<Color> {
    let tail = format!("c-{id}/#0");
    rt.elements().into_iter().find(|e| e.path.ends_with(&tail)).map(|e| e.fill)
}

fn open_id(rt: &Runtime<Teams>) -> Option<String> {
    rt.state.open_id(Pane::Main)
}

#[test]
fn ctrl_e_focuses_the_filter_and_typing_lists_only_the_matches() {
    let mut rt = testing::runtime(fixtures());
    assert!(!filter_focused(&rt));
    press(&mut rt, Key::Command('e'), CTRL);
    assert!(filter_focused(&rt), "Ctrl+E focuses the sidebar's field");
    let whole = rt.state.m.read().sidebar.rows.len();
    typed(&mut rt, "re");
    assert_eq!(rt.state.ui.shell.filter.text, "re");
    let titles: Vec<String> = listed(&rt).iter().filter_map(|id| rt.state.m.read().sidebar.title_of(id).map(str::to_owned)).collect();
    assert_eq!(titles, ["Design review", "Release train", "Lunch crew", "Ada Brennan", "Felix Moreau", "Accessibility review"]);
    assert!(rt.state.m.read().sidebar.rows.len() < whole);
    assert!(keys(&rt, "h-").is_empty(), "no section headers while filtering");
    assert!(rt.find("sidebar-filter/action").is_some(), "and a way to clear it");
}

#[test]
fn up_down_enter_and_escape_in_the_filter() {
    let mut rt = testing::runtime(fixtures());
    press(&mut rt, Key::Command('e'), CTRL);
    typed(&mut rt, "re");
    let t = Look::current();
    assert_eq!(rt.state.filter_highlight().as_deref(), Some(DESIGN_REVIEW), "the keyboard starts on the first match");
    assert_eq!(row_fill(&rt, DESIGN_REVIEW), Some(t.row_active), "lit as the open chat is");
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(rt.state.filter_highlight().as_deref(), Some(RELEASE));
    press(&mut rt, Key::Up, Mods::default());
    press(&mut rt, Key::Up, Mods::default());
    assert_eq!(rt.state.filter_highlight().as_deref(), Some(DESIGN_REVIEW), "and stops at the first");
    press(&mut rt, Key::Down, Mods::default());
    assert_eq!(row_fill(&rt, RELEASE), Some(t.row_active), "the match the keyboard is on is lit");
    assert_ne!(row_fill(&rt, DESIGN_REVIEW), Some(t.row_active), "and only it");

    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(open_id(&rt).as_deref(), Some(RELEASE), "Enter opens it");
    assert_eq!(rt.state.ui.shell.filter.text, "", "and clears the filter");
    assert!(rt.find("h-__recent").is_some(), "the whole list is back");
    assert!(!filter_focused(&rt), "the chat's composer takes the keyboard, as the GPUI app's select_conversation gives it");

    press(&mut rt, Key::Command('e'), CTRL);
    typed(&mut rt, "zz");
    assert!(listed(&rt).is_empty(), "nothing matches");
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(rt.state.ui.shell.filter.text, "", "Escape clears the text");
    assert!(filter_focused(&rt), "and leaves the field focused");
    press(&mut rt, Key::Escape, Mods::default());
    assert!(!filter_focused(&rt), "a second Escape leaves the field");
}

#[test]
fn a_section_folds_and_unfolds_under_the_pointer() {
    let mut rt = testing::runtime(fixtures());
    let design = format!("c-{DESIGN_REVIEW}");
    assert!(rt.find(&design).is_some());
    tap(&mut rt, "h-fx-pinned");
    settle(&mut rt);
    assert!(rt.find(&design).is_none(), "Pinned folded away its chats");
    assert_eq!(rt.state.m.read().sidebar.expanded.get("fx-pinned"), Some(&false));
    tap(&mut rt, "h-fx-pinned");
    settle(&mut rt);
    assert!(rt.find(&design).is_some(), "and opened again");
}

#[test]
fn alt_up_and_down_walk_the_sidebars_chats() {
    let mut rt = testing::runtime(fixtures());
    let order = listed(&rt);
    press(&mut rt, Key::Down, ALT);
    assert_eq!(open_id(&rt).as_deref(), Some(order[0].as_str()), "with nothing open, the first");
    press(&mut rt, Key::Down, ALT);
    press(&mut rt, Key::Down, ALT);
    assert_eq!(open_id(&rt).as_deref(), Some(order[2].as_str()));
    press(&mut rt, Key::Up, ALT);
    assert_eq!(open_id(&rt).as_deref(), Some(order[1].as_str()));
    // From the filter field too, where the editor would take plain arrows;
    // the chat opened takes the keyboard, as in the GPUI app.
    press(&mut rt, Key::Command('e'), CTRL);
    assert!(filter_focused(&rt));
    press(&mut rt, Key::Down, ALT);
    assert_eq!(open_id(&rt).as_deref(), Some(order[2].as_str()));
    assert!(!filter_focused(&rt));
    // And from the composer, which leaves plain arrows to its editor.
    press(&mut rt, Key::Up, ALT);
    assert_eq!(open_id(&rt).as_deref(), Some(order[1].as_str()));
}

/// Drag the sidebar's edge (`SplitView`'s grip) `dx` points.
fn drag_edge(rt: &mut Runtime<Teams>, dx: f32) {
    let (x, y) = rt.find("sidebar-grip").unwrap_or_else(|| panic!("no resize grip"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=10 {
        rt.pointer_move(x + dx * step as f32 / 10.0, y);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + dx, y);
    settle(rt);
}

#[test]
fn the_sidebars_edge_drags_between_the_gpui_apps_limits_folds_past_half_the_narrowest_and_is_never_saved() {
    let dir = std::env::temp_dir().join(format!("teams-rune-m3-resize-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let fixtures_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::copy(fixtures_dir.join("sidebar.json"), dir.join("sidebar.json")).unwrap_or_else(|e| panic!("{e}"));
    let prefs = br#"{"theme":"Dark","sidebar_w":300.0,"something_else":[1,2]}"#;
    std::fs::write(dir.join("prefs.json"), prefs).unwrap_or_else(|e| panic!("{e}"));

    let mut rt = testing::runtime(Teams::from_cache(Cache::Disk(dir.clone()), None));
    assert_eq!(rt.state.ui.shell.sidebar_w(), 300.0, "the GPUI app's width");
    assert_eq!(element(&rt, "pane-content").rect[2], 300.0);
    drag_edge(&mut rt, 40.0);
    assert_eq!(rt.state.ui.shell.sidebar_w(), 340.0);
    assert_eq!(element(&rt, "pane-content").rect[2], 340.0, "the sidebar follows the pointer");
    drag_edge(&mut rt, 900.0);
    assert_eq!(rt.state.ui.shell.sidebar_w(), 480.0, "no wider than the GPUI app's widest");
    // Above half the narrowest, it stops at the narrowest.
    drag_edge(&mut rt, -340.0);
    assert_eq!(rt.state.ui.shell.sidebar_w(), 220.0, "no narrower than its narrowest");
    let [left, _, width, _] = element(&rt, "pane-content").rect;
    assert_eq!(element(&rt, "main").rect[0], left + width, "the chat pane takes the room");
    // Past half of it, it folds away, keeping its width for its return.
    drag_edge(&mut rt, -200.0);
    assert!(rt.state.ui.shell.collapsed(), "dragged past half its narrowest, it folds away");
    assert_eq!((rt.state.ui.shell.sidebar_w(), element(&rt, "sidebar-pane").rect[2]), (220.0, 0.0));

    assert_eq!(std::fs::read(dir.join("prefs.json")).ok().as_deref(), Some(&prefs[..]), "prefs.json is as it was");
    let mut files: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    files.sort();
    assert_eq!(files, ["prefs.json", "sidebar.json"], "and nothing was written beside it");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_double_click_on_the_edge_returns_the_gpui_apps_width_which_the_live_copy_keeps() {
    // A saved width with a fraction, which the pane rounds to a whole
    // point: kept as read until it changes, so nothing is written at the
    // start.
    let dir = std::env::temp_dir().join(format!("teams-rune-m3-reset-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let fixtures_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::copy(fixtures_dir.join("sidebar.json"), dir.join("sidebar.json")).unwrap_or_else(|e| panic!("{e}"));
    let prefs = br#"{"theme":"Dark","sidebar_w":312.4}"#;
    std::fs::write(dir.join("prefs.json"), prefs).unwrap_or_else(|e| panic!("{e}"));
    let mut s = Teams::from_cache(Cache::Disk(dir.clone()), None);
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    testing::at_rest(&mut rt, 0.5);
    assert_eq!(rt.state.ui.shell.sidebar_w(), 312.0);
    assert_eq!(std::fs::read(dir.join("prefs.json")).ok().as_deref(), Some(&prefs[..]), "nothing written while nothing changed");
    // A double-click on the grip: the GPUI app's 280, kept.
    let (x, y) = rt.find("sidebar-grip").unwrap_or_else(|| panic!("no resize grip"));
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    testing::at_rest(&mut rt, 0.5);
    assert_eq!(rt.state.ui.shell.sidebar_w(), 280.0, "back to the GPUI app's width");
    let file: serde_json::Value = std::fs::read(dir.join("prefs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    assert_eq!(file["sidebar_w"], 280.0, "kept in prefs.json, though no drag ended");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_settings_pages_edge_keeps_the_width_once_its_drag_ends_and_a_double_click_resets_it() {
    // The live copy, over a prefs.json of the test's own: the width is
    // written once, at the release, not on every frame of the drag (the
    // GPUI app shares the file).
    let dir = std::env::temp_dir().join(format!("teams-rune-m3-edge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let fixtures_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::copy(fixtures_dir.join("sidebar.json"), dir.join("sidebar.json")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.join("prefs.json"), br#"{"theme":"Dark","sidebar_w":300.0}"#).unwrap_or_else(|e| panic!("{e}"));
    let saved = |dir: &std::path::Path| -> serde_json::Value {
        let file: serde_json::Value = std::fs::read(dir.join("prefs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        file["sidebar_w"].clone()
    };
    let mut s = Teams::from_cache(Cache::Disk(dir.clone()), None);
    s.svc.offline_mode = teams_core::api::Mode::Live;
    let mut rt = testing::runtime(s);
    rt.update(|s, _| s.open_settings());
    settle(&mut rt);
    let (x, y) = rt.find("sidebar-resize").unwrap_or_else(|| panic!("no edge on the settings page"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=10 {
        rt.pointer_move(x + 4.0 * step as f32, y);
        rt.frame(1.0 / 60.0);
        rt.frame(0.2);
        assert_eq!(saved(&dir), 300.0, "nothing written while the drag is on (step {step})");
    }
    assert_eq!(rt.state.ui.shell.sidebar_w(), 340.0, "the sidebar follows the pointer");
    rt.pointer_up(x + 40.0, y);
    settle(&mut rt);
    testing::at_rest(&mut rt, 0.5);
    assert_eq!(saved(&dir), 340.0, "kept once it ends");
    // A double-click returns the GPUI app's width, as on the pane's grip.
    let (x, y) = rt.find("sidebar-resize").unwrap_or_else(|| panic!("no edge on the settings page"));
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    testing::at_rest(&mut rt, 0.5);
    assert_eq!(rt.state.ui.shell.sidebar_w(), 280.0);
    assert_eq!(saved(&dir), 280.0);
    // The page closing under a drag (a shortcut) ends it: the width it
    // had is kept, and the poll waits for no release.
    let (x, y) = rt.find("sidebar-resize").unwrap_or_else(|| panic!("no edge on the settings page"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=3 {
        rt.pointer_move(x + 10.0 * step as f32, y);
        rt.frame(1.0 / 60.0);
    }
    rt.update(|s, _| s.close_settings());
    settle(&mut rt);
    rt.pointer_up(x + 30.0, y);
    settle(&mut rt);
    testing::at_rest(&mut rt, 0.5);
    assert!(!rt.state.ui.shell.edge_drag, "no drag left on");
    assert_eq!(saved(&dir), f64::from(rt.state.ui.shell.sidebar_w()), "the width it was left at is kept");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_sidebar_slides_away_and_back_on_its_toggle_and_ctrl_shift_b() {
    let mut rt = testing::runtime(fixtures());
    let w = rt.state.ui.shell.sidebar_w();
    assert_eq!(element(&rt, "sidebar-toggle").label.as_deref(), Some("Hide sidebar"));
    tap(&mut rt, "sidebar-toggle");
    let mid = element(&rt, "sidebar-pane").rect[2];
    assert!(mid > 0.0 && mid < w, "it slides: {mid} of {w} after a frame");
    settle(&mut rt);
    assert_eq!(element(&rt, "sidebar-pane").rect[2], 0.0);
    assert_eq!(element(&rt, "main").rect[0], 8.0, "the chat pane has the window, inside the card's frame");
    assert!(rt.find("sidebar-grip").is_none(), "no edge to drag while it's away");
    assert_eq!(element(&rt, "sidebar-toggle").label.as_deref(), Some("Show sidebar"), "the toggle stays, in the band");
    press(&mut rt, Key::Command('b'), Mods { shift: true, ..CTRL });
    let mid = element(&rt, "sidebar-pane").rect[2];
    assert!(mid > 0.0 && mid < w, "Ctrl+Shift+B brings it back, sliding: {mid} of {w}");
    settle(&mut rt);
    assert_eq!(element(&rt, "sidebar-pane").rect[2], w);
    assert_eq!(element(&rt, "pane-content").rect[2], w, "its rows kept their width throughout");
    // From the composer too, which leaves Ctrl+Shift+B to the window.
    tap(&mut rt, &format!("c-{MIRA}"));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).edit.focused);
    press(&mut rt, Key::Command('b'), Mods { shift: true, ..CTRL });
    settle(&mut rt);
    assert!(rt.state.ui.shell.collapsed(), "folded from the composer");
    // Ctrl+E brings a folded sidebar back, its filter taking the keyboard.
    press(&mut rt, Key::Command('e'), CTRL);
    settle(&mut rt);
    assert!(!rt.state.ui.shell.collapsed() && filter_focused(&rt));
}

#[test]
fn the_views_not_drawn_yet_say_so_and_a_chat_brings_the_chat_view_back() {
    let mut rt = testing::runtime(fixtures());
    tap(&mut rt, "act-calendar");
    assert!(rt.state.ui.shell.view == AppView::Calendar, "the view is {}", stringify!(Calendar));
    // The calendar is drawn (M10), titled by the days it shows.
    assert!(rt.find("view-placeholder").is_none() && rt.find("calendar").is_some());
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Oct 26 – 30, 2026"));
    tap(&mut rt, "open-activity");
    assert!(rt.state.ui.shell.view == AppView::Activity, "the view is {}", stringify!(Activity));
    // The Activity view is drawn too (M9).
    assert!(rt.find("view-placeholder").is_none() && rt.find("activity").is_some());
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Activity"));
    tap(&mut rt, "act-recordings");
    assert!(rt.state.ui.shell.view == AppView::Recordings, "the view is {}", stringify!(Recordings));
    // Drawn with the calls feature (M14: none recorded in the fixtures),
    // a note without it.
    assert!(rt.find("view-placeholder").is_some() || rt.find("recordings-empty").is_some());
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Recordings"));
    settle(&mut rt);
    tap(&mut rt, &format!("c-{MIRA}"));
    assert!(rt.state.ui.shell.view == AppView::Chat, "the view is {}", stringify!(Chat));
    assert!(rt.find("view-placeholder").is_none());
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Mira Okafor"));
}

#[test]
fn team_tiles_switch_the_sidebar_between_channels_and_chats() {
    let mut teams = fixtures();
    teams.m.write().prefs.teams_in_sidebar = Some(false);
    teams.refresh_sidebar();
    let mut rt = testing::runtime(teams);
    let original = rt.state.open_id(Pane::Main);
    let team = "space-19:fx-eng-general@thread.tacv2";
    let channel = "ch-19:fx-eng-general@thread.tacv2";
    assert!(rt.find(channel).is_none());
    tap(&mut rt, team);
    settle(&mut rt);
    assert!(rt.find(channel).is_some());
    assert_eq!(rt.state.open_id(Pane::Main), original);
    assert!(rt.find(&format!("c-{MIRA}")).is_none());
    tap(&mut rt, "space-home");
    settle(&mut rt);
    assert!(rt.find(&format!("c-{MIRA}")).is_some());
    assert!(rt.find(channel).is_none());
}

#[test]
fn a_views_button_pressed_again_keeps_its_view_selected() {
    let mut rt = testing::runtime(fixtures());
    let shown = |rt: &rune::Runtime<teams_rune::Teams>| rt.state.ui.shell.view;
    // The calendar's month in the sidebar comes and goes with it, moving
    // Recordings: each press lands once the sidebar has settled.
    let press = |rt: &mut rune::Runtime<teams_rune::Teams>, key: &str| {
        tap(rt, key);
        settle(rt);
    };
    press(&mut rt, "act-calendar");
    assert!(shown(&rt) == AppView::Calendar);
    press(&mut rt, "act-calendar");
    assert!(shown(&rt) == AppView::Calendar);
    press(&mut rt, "open-activity");
    assert!(shown(&rt) == AppView::Activity);
    press(&mut rt, "open-activity");
    assert!(shown(&rt) == AppView::Activity);
    press(&mut rt, "act-recordings");
    press(&mut rt, "act-recordings");
    assert!(shown(&rt) == AppView::Recordings);
}

#[test]
fn the_top_bar_names_a_groups_size_a_persons_presence_and_a_channels_files() {
    let mut s = fixtures();
    for c in s.m.write().sidebar.teams.iter_mut().flat_map(|t| t.channels.iter_mut()) {
        c.group_id = Some("fx-engineering-group".to_owned());
    }
    let mut rt = testing::runtime(s);
    tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
    let count: Vec<String> = rt.elements().into_iter().filter(|e| e.path.contains("members-count")).filter_map(|e| e.text).collect();
    assert_eq!(count, ["4"], "three others and me");
    assert!(rt.find("dm-presence").is_none());
    tap(&mut rt, &format!("c-{MIRA}"));
    assert!(rt.find("dm-presence").is_some() && rt.find("dm-call-btn").is_some() && rt.find("dm-add-people-btn").is_some());
    assert!(rt.find("members-count").is_none());
    rt.update(|s, tx| s.open_from_sidebar(BUILDS, tx));
    settle(&mut rt);
    assert!(rt.find("channel-files-btn").is_some(), "a channel's Files");
}

/// `c` as drawn, back in sRGB.
fn srgb(c: Color) -> [f32; 4] {
    let e = rune::color::srgb_encode;
    [e(c.r), e(c.g), e(c.b), c.a]
}

fn same(drawn: Color, token: Rgba) -> bool {
    srgb(drawn).iter().zip([token.r, token.g, token.b, token.a]).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[test]
fn the_theme_is_drawn_in_its_own_colours_with_srgb_blending() {
    for (prefs_json, system_dark, theme) in [
        // No choice: OpenCode's kit, in the palettes' terms.
        ("{}", true, teams_rune::look::theme_of(None, true, &[])),
        ("{}", false, teams_rune::look::theme_of(None, false, &[])),
        (r#"{"theme":"Dark","dark_theme":"builtin:t3-chat:dark","glass_opacity":69}"#, false, model::theme_among(Some("builtin:t3-chat:dark"), true, &[])),
        (r#"{"theme":"System","light_theme":"builtin:ocean:light","contrast":150}"#, false, model::theme_among(Some("builtin:ocean:light"), false, &[]).with_look(model::Look { contrast: 150, glass_opacity: 80 })),
    ] {
        let mut s = fixtures();
        s.m.write().prefs = serde_json::from_str(prefs_json).unwrap_or_else(|e| panic!("{e}"));
        let mut rt = testing::runtime_with(s, system_dark);
        tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
        assert!(rt.srgb_blend(), "the window blends in sRGB, as GPUI does");
        let t = Look::current();
        let case = format!("{prefs_json} dark={system_dark}");
        assert!(same(element(&rt, "sidebar-slot").fill, theme.sidebar), "{case}: the sidebar");
        assert!(same(element(&rt, "main-pane").fill, theme.canvas), "{case}: the canvas, the main card's ground");
        assert!(same(element(&rt, "chat-title").text_color.unwrap_or_default(), theme.text), "{case}: the title");
        let open = row_fill(&rt, DESIGN_REVIEW);
        assert!(open.is_some_and(|f| same(f, theme.sidebar_row_active)), "{case}: the open chat's row, translucent as it is: {open:?}");
        // Every token, both ways, and the Kit made of them per plan §2.7.
        for (drawn, token) in [(t.border, theme.border), (t.overlay, theme.overlay), (t.selection, theme.selection), (t.accent, theme.accent), (t.ghost, theme.text_ghost), (t.danger_soft, theme.danger_soft)] {
            assert!(same(drawn, token), "{case}: {drawn:?} for {token:?}");
        }
        let k = &t.kit;
        assert_eq!((k.c.bg_base, k.c.text_base, k.c.text_muted, k.c.text_faint, k.c.icon_faint), (t.canvas, t.text, t.secondary, t.tertiary, t.ghost));
        assert_eq!((k.c.border_base, k.c.border_strong, k.c.hover, k.c.pressed), (t.border, t.border_strong, t.overlay, t.overlay_strong), "{case}: raw translucent tokens");
        assert_eq!((k.c.bg_accent, k.c.text_accent), (t.accent, t.accent_text));
        // A dialog dims the window with the Kit's scrim, which over glass
        // (a palette's start) is the T3 Code backdrop.
        assert_eq!(k.c.scrim, t.scrim, "{case}: the scrim");
        if t.glass {
            assert!(same(t.scrim, theme.backdrop()), "{case}: over glass, the dialog backdrop");
        }
        // The window blends in sRGB, so nothing translucent is re-solved.
        assert_eq!(k.alpha(t.accent, 0.3), t.accent.alpha(0.3), "{case}: Kit::alpha leaves alpha alone");
    }
}

#[test]
fn the_window_keeps_the_gpui_apps_smallest_size() {
    assert_eq!(testing::min_size(), Some((720.0, 480.0)));
}

#[test]
fn mutes_set_on_this_computer_quiet_their_channels_and_teams() {
    let (engineering, operations) = ("19:fx-eng-general@thread.tacv2", "19:fx-ops-general@thread.tacv2");
    // A team's General channel has the team's own id.
    let eng_general = engineering;
    let mut s = fixtures();
    // Builds for good, Operations as a team, and a mute on Engineering's
    // General that ran out long ago.
    s.m.write().prefs = serde_json::from_str(&format!(r#"{{"teams_in_sidebar":true,"mutes": {{"{BUILDS}": null, "team:{operations}": null, "{eng_general}": 1}}}}"#))
        .unwrap_or_else(|e| panic!("{e}"));
    s.toggle(engineering, false);
    s.toggle(operations, false);
    let channel = |s: &Teams, id: &str| {
        s.m.read().sidebar.rows.iter().find_map(|r| match r {
            teams_model::SideRow::Channel(c) if c.id == id => Some((c.muted, c.unread)),
            _ => None,
        })
    };
    let team = |s: &Teams, id: &str| {
        s.m.read().sidebar.rows.iter().find_map(|r| match r {
            teams_model::SideRow::Team { id: t, muted, unread, .. } if t == id => Some((*muted, *unread)),
            _ => None,
        })
    };
    assert_eq!(channel(&s, BUILDS), Some((true, true)), "muted here, still unread");
    assert_eq!(team(&s, engineering), Some((false, false)), "its only unread channel is muted, so its team isn't lit");
    assert_eq!(channel(&s, eng_general), Some((false, false)), "a mute that ran out is off");
    assert_eq!(team(&s, operations).map(|(muted, _)| muted), Some(true));
    assert_eq!(channel(&s, "19:fx-ops-rota@thread.tacv2").map(|(muted, _)| muted), Some(true), "a channel of a team muted here");
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let row = element(&rt, &format!("ch-{BUILDS}")).path;
    let under: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{row}/"))).collect();
    assert_eq!(under.iter().filter(|e| e.role == "icon").count(), 1, "the bell-off mark");
    assert!(!under.iter().any(|e| e.rect[2] == 7.0 && e.rect[3] == 7.0), "no unread dot");
}

/// The paint laid exactly over the element keyed `key` (its own ground, a
/// ring inside its edge), as `(fill alpha, border alpha, border width)`,
/// none of them nothing.
fn drawn_over(rt: &Runtime<Teams>, key: &str) -> Vec<(f32, f32, f32)> {
    let r = element(rt, key).rect;
    rt.instances
        .iter()
        .filter(|i| i.rect.iter().zip(r).all(|(a, b)| (a - b).abs() < 0.5))
        .map(|i| (i.fill[3], i.border[3], i.params[0]))
        .filter(|&(fill, border, _)| fill > 0.0 || border > 0.0)
        .collect()
}

/// The search is a row as T3 Code's sidebar draws it (its
/// `SidebarThreadHeader`): no ground of its own at rest, the sidebar rows'
/// hover wash under the pointer, and that wash while it has the keyboard,
/// with the kit's focus colour at 70% as a one-point ring inside its edge.
#[test]
fn the_filter_has_no_ground_at_rest_and_the_rows_ground_while_focused() {
    for (prefs_json, system_dark) in [("{}", true), ("{}", false), (r#"{"light_theme":"builtin:t3-chat:light"}"#, false), (r#"{"dark_theme":"builtin:t3-chat:dark"}"#, true)] {
        let mut s = fixtures();
        s.m.write().prefs = serde_json::from_str(prefs_json).unwrap_or_else(|e| panic!("{e}"));
        let mut rt = testing::runtime_with(s, system_dark);
        settle(&mut rt);
        let t = Look::current();
        let case = format!("{prefs_json} dark={system_dark}");
        let rest = element(&rt, "act-search");
        assert_eq!(rest.fill, Color::TRANSPARENT, "{case}: no ground at rest");
        assert_eq!(element(&rt, "sidebar-filter").fill, Color::TRANSPARENT, "{case}: nor the field's own");
        assert!(drawn_over(&rt, "act-search").is_empty(), "{case}: nothing drawn under it: {:?}", drawn_over(&rt, "act-search"));

        let [x, y, w, h] = rest.rect;
        rt.pointer_move(x + w / 2.0, y + h / 2.0);
        settle(&mut rt);
        assert!(element(&rt, "act-search").hover > 0.99, "{case}: it lights under the pointer");
        assert_eq!(drawn_over(&rt, "act-search").len(), 1, "{case}: on the rows' wash, no ring: {:?}", drawn_over(&rt, "act-search"));
        rt.pointer_move(2.0, 2.0);
        settle(&mut rt);

        press(&mut rt, Key::Command('e'), CTRL);
        settle(&mut rt);
        assert!(filter_focused(&rt), "{case}");
        assert_eq!(element(&rt, "act-search").fill, t.kit.c.hover, "{case}: the sidebar rows' hover ground while focused");
        let rings: Vec<_> = drawn_over(&rt, "act-search").into_iter().filter(|&(fill, _, _)| fill == 0.0).collect();
        assert_eq!(rings.len(), 1, "{case}: one ring: {rings:?}");
        let (_, alpha, width) = rings[0];
        assert!((alpha - t.kit.c.border_focus.a * 0.7).abs() < 0.01 && width == 1.0, "{case}: the focus colour at 70%, one point wide: {rings:?}");
    }
}

/// The kit's focus rings are the palette's `ring`, as T3 Code draws its
/// focus (`--ring`): T3 Chat's dark rings in its pink (#db2777), not its
/// crimson accent (#a3004c); a theme naming no ring (the imported fixture)
/// rings in its accent; OpenCode keeps its own.
#[test]
fn the_focus_ring_follows_the_palettes_ring() {
    let hex = |h: u32| teams_rune::look::color(Rgba::hex(h));
    let imported = include_str!("../fixtures/themes/imported.json");
    for (prefs_json, dark, want) in [
        (r#"{"theme":"Dark","dark_theme":"builtin:t3-chat:dark"}"#, true, hex(0xdb2777)),
        (r#"{"theme":"Light","light_theme":"builtin:t3-chat:light"}"#, false, hex(0xdb2777)),
        (r#"{"theme":"Dark","dark_theme":"builtin:ocean:dark"}"#, true, hex(0x70b9ee)),
        (imported, true, hex(0xe0915a)),
        ("{}", true, rune_theme_opencode::kit(true).c.border_focus),
        ("{}", false, rune_theme_opencode::kit(false).c.border_focus),
    ] {
        let mut s = fixtures();
        s.m.write().prefs = serde_json::from_str(prefs_json).unwrap_or_else(|e| panic!("{e}"));
        let mut rt = testing::runtime_with(s, dark);
        settle(&mut rt);
        let t = Look::current();
        assert_eq!(t.kit.c.border_focus, want, "{prefs_json}: the kit's focus ring");
        if prefs_json.contains("t3-chat:dark") {
            assert_ne!(t.kit.c.border_focus, t.accent, "set apart from the accent");
        }
    }
}

/// "Teams" over the sidebar's title-bar row starts where the kit's row
/// clears its leading edge (`sidebar-titlebar-clear`), as the kit's own
/// header slot did until rune e332e48: past the traffic lights on macOS
/// (their room faked here, 67 points, as `Cx::chrome_insets` reports it
/// there), at the pane's padding elsewhere, and past the toggle as the
/// pane folds.
#[test]
fn the_sidebars_title_starts_where_the_kits_title_bar_row_clears_the_lights() {
    for leading in [67.0, 0.0] {
        let mut rt = testing::runtime(fixtures());
        let mut insets = rune::ChromeInsets::default();
        insets.leading = leading;
        rt.set_chrome_insets(insets);
        settle(&mut rt);
        for state in ["open", "folded"] {
            if state == "folded" {
                tap(&mut rt, "sidebar-toggle");
                settle(&mut rt);
            }
            let clear = element(&rt, "sidebar-titlebar-clear").rect;
            let header = element(&rt, "sidebar-header");
            let r = header.rect;
            assert!((r[0] - (clear[0] + clear[2])).abs() < 0.5, "leading {leading}, {state}: the title starts where the row's clearance ends: {r:?} after {clear:?}");
            if state == "open" && leading > 0.0 {
                let under = format!("{}/", header.path);
                let words = rt.elements().into_iter().find(|e| e.path.starts_with(&under) && e.text.as_deref() == Some("Teams")).map(|e| e.rect).unwrap_or_else(|| panic!("the title"));
                assert!(words[0] >= leading + 8.0, "leading {leading}: \"Teams\" clear of the lights: {words:?}");
            }
        }
    }
}

/// The colours of the edges drawn round the element keyed `key`, as
/// premultiplied sRGB (the window blends in sRGB).
fn edges(rt: &Runtime<Teams>, key: &str) -> Vec<[f32; 4]> {
    let r = element(rt, key).rect;
    rt.instances.iter().filter(|i| i.border[3] > 0.0 && i.params[0] > 0.0 && i.rect.iter().zip(r).all(|(a, b)| (a - b).abs() < 1.0)).map(|i| i.border).collect()
}

fn edged_in(edges: &[[f32; 4]], c: Color) -> bool {
    let want = c.premul_srgb(1.0);
    edges.iter().any(|e| e.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01))
}

/// What is ours or in focus without being focused is edged in the accent,
/// as the GPUI app edges it (`t.accent`), never in a palette's focus ring:
/// our reaction chip and the org view's person. Under T3 Chat's dark the
/// two differ (crimson #a3004c, pink #db2777); OpenCode edges them in its
/// `border_focus`, as it always has.
#[test]
fn our_reaction_chip_and_the_org_views_person_are_edged_in_the_accent_not_the_focus_ring() {
    let org = testing::scenes().iter().find(|(n, _)| *n == "org").map(|(_, f)| *f).unwrap_or_else(|| panic!("no org scene"));
    for (prefs_json, dark) in [(r#"{"theme":"Dark","dark_theme":"builtin:t3-chat:dark"}"#, true), (r#"{"theme":"Light","light_theme":"builtin:t3-chat:light"}"#, false), ("{}", true), ("{}", false)] {
        let mut s = testing::notes();
        s.m.write().prefs = serde_json::from_str(prefs_json).unwrap_or_else(|e| panic!("{e}"));
        let mut rt = testing::runtime_with(s, dark);
        settle(&mut rt);
        let t = Look::current();
        let want = if prefs_json == "{}" { rune_theme_opencode::kit(dark).c.border_focus } else { t.accent };
        let case = format!("{prefs_json} dark={dark}");
        if prefs_json.contains("t3-chat:dark") {
            assert_ne!(t.accent, t.kit.c.border_focus, "{case}: T3 Chat's dark rings apart from its accent");
        }
        let chip = edges(&rt, "rx-1761750000000-like");
        assert!(edged_in(&chip, want), "{case}: our 👍 chip in the accent: {chip:?}");

        let mut s = testing::fixtures();
        org(&mut s);
        s.m.write().prefs = serde_json::from_str(prefs_json).unwrap_or_else(|e| panic!("{e}"));
        let mut rt = testing::runtime_with(s, dark);
        settle(&mut rt);
        let card = edges(&rt, "org-card-fx-lena");
        assert!(edged_in(&card, want), "{case}: the org view's person in the accent: {card:?}");
    }
}

/// The main card's edge shows on every side, as the kit draws it round
/// the card: nothing drawn after it in the card covers it at its left,
/// its right or its foot (the card's content has no ground of its own).
#[test]
fn the_main_cards_edge_shows_on_every_side() {
    for dark in [true, false] {
        let mut rt = testing::runtime_with(fixtures(), dark);
        settle(&mut rt);
        for view in ["default", "chat"] {
            if view == "chat" {
                tap(&mut rt, &format!("c-{DESIGN_REVIEW}"));
                settle(&mut rt);
            }
            let case = format!("{view} dark={dark}");
            let [x, y, w, h] = element(&rt, "main-pane").rect;
            let ring = rt.instances.iter().rposition(|i| i.border[3] > 0.0 && i.params[0] > 0.0 && [x, y, w, h].iter().zip(i.rect).all(|(a, b)| (a - b).abs() < 1.0));
            let Some(ring) = ring else { panic!("{case}: no edge drawn round the card") };
            let points = [(x + 0.5, y + h / 2.0), (x + w - 0.5, y + h / 2.0), (x + w / 2.0, y + h - 0.5)];
            let over = |rect: [f32; 4], clip: [f32; 4], (px, py): (f32, f32)| {
                let [l, t, iw, ih] = rect;
                let [cl, ct, cr, cb] = clip;
                px >= l && px < l + iw && py >= t && py < t + ih && px >= cl && px < cr && py >= ct && py < cb
            };
            // What paints: not a layer's scope records or an effect's slot.
            let paints = |kind: f32| ![rune::render::KIND_LAYER, rune::render::KIND_LAYER_END, rune::render::KIND_EFFECT].contains(&kind);
            let covering: Vec<_> = rt.instances[ring + 1..].iter().filter(|i| paints(i.params[1]) && i.fill[3] > 0.9 && points.iter().any(|&p| over(i.rect, i.clip, p))).map(|i| (i.rect, i.fill, i.params[1])).collect();
            assert!(covering.is_empty(), "{case}: drawn over the card's edge: {covering:?}");
        }
    }
}
