//! The call's controls in rune-kit's look (kit-plan Lane C, the user's
//! decision 3 of 2026-10-30): every bar control found by its role and
//! label, with the tooltip it had (and the shortcut's keys where it has
//! one); the muted microphone unmistakably red and Leave filled red; none
//! of them in the Tab order, so Space after a click on Mute never mutes
//! again (critique 6); and the bar's menus, which are not layers, closed
//! by their own close on Escape and on a press off them (critique 2).

use rune::{Key, Mods, Runtime};
use teams_rune::call::link::Asked;
use teams_rune::look::Look;
use teams_rune::testing::calls;
use teams_rune::testing::{self, element, find_label, press, settle, tap, tap_label};
use teams_rune::Teams;

fn shown(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// The tooltip the control labelled `label` (role button) shows once the
/// pointer has rested on it; the pointer is taken off it after.
fn tooltip(rt: &mut Runtime<Teams>, label: &str) -> String {
    let e = find_label(rt, "button", label).unwrap_or_else(|| panic!("no button labelled {label:?}"));
    let [x, y, w, h] = e.rect;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    testing::at_rest(rt, 3.0);
    let tip = rt.help_tooltip().map(|(t, _)| t.to_owned()).unwrap_or_else(|| panic!("no tooltip over {label:?}"));
    rt.pointer_move(2.0, 2.0);
    settle(rt);
    tip
}

#[test]
fn every_bar_control_has_its_label_and_tooltip_and_none_takes_the_keyboard() {
    let (s, _) = calls::call_of(3);
    let mut rt = shown(s);
    // Joined muted, as the pre-join screen starts the microphone.
    let tips = [
        ("Unmute", super::shortcut("Unmute  Ctrl+Shift+M", "Unmute  ⇧⌘M")),
        ("Audio devices", "Audio devices"),
        ("Turn camera on", super::shortcut("Turn camera on  Ctrl+Shift+O", "Turn camera on  ⇧⌘O")),
        ("Camera options", "Camera options"),
        ("Share your screen", "Share your screen"),
        ("React", "React"),
        ("Leave", super::shortcut("Leave  Ctrl+Shift+H", "Leave  ⇧⌘H")),
        ("People", "People"),
        ("Notes", "Notes"),
        ("Chat", "Chat"),
    ];
    for (label, tip) in tips {
        assert_eq!(tooltip(&mut rt, label), tip, "{label}'s tooltip");
        let e = find_label(&rt, "button", label).unwrap_or_else(|| panic!("{label}"));
        assert!(!e.focusable, "{label} is out of the Tab order (its keys are the window's)");
    }
    // The muted microphone is red on red, Leave filled red, on the Kit's
    // tokens.
    let k = &Look::current().kit;
    let mic = element(&rt, "call-mic");
    assert_eq!(mic.fill, k.c.danger.bg, "the muted microphone's red tint");
    let glyph = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", mic.path)) && e.key.as_deref() == Some("icon")).and_then(|e| e.text_color);
    assert_eq!(glyph, Some(k.c.danger.icon), "its red glyph");
    assert_eq!(element(&rt, "call-leave").fill, k.c.danger.fg, "Leave filled red");
    // Unmuted, it is a plain ghost button that says Mute.
    tap_label(&mut rt, "button", "Unmute");
    // A pointer press suppresses that element's tooltip until the pointer leaves and returns.
    rt.pointer_move(2.0, 2.0);
    settle(&mut rt);
    assert_eq!(tooltip(&mut rt, "Mute"), super::shortcut("Mute  Ctrl+Shift+M", "Mute  ⇧⌘M"));
    assert_ne!(element(&rt, "call-mic").fill, k.c.danger.bg, "no red once unmuted");
}

#[test]
fn offline_prejoin_uses_the_saved_camera_by_name_after_the_device_order_changes() {
    use std::sync::Arc;
    use teams_rune::call::link::{Device, FakeDialer};

    let (mut s, _) = calls::calling(2);
    s.open_settings_at(teams_rune::SettingsPage::Calls);
    let mut rt = shown(s);
    rt.update(|_, tx| tx.scroll_into_view("row-camera"));
    settle(&mut rt);
    tap(&mut rt, "camera-select-trigger");
    settle(&mut rt);
    tap_label(&mut rt, "option", "HD Camera");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_device.as_deref(), Some("HD Camera"));

    // After a restart a different camera has the old index.
    let mut devices = calls::fixture_devices();
    devices.cameras[0].id = "1".into();
    devices.cameras.insert(0, Device { id: "0".into(), name: "Fixture Laptop Camera".into() });
    let dialer = Arc::new(FakeDialer { devices, ..Default::default() });
    rt.update(|s, _| {
        s.close_settings();
        s.m.write().call.dialer = Some(Box::new(dialer.clone()));
        s.start_call(calls::MEETING_URL, None);
    });
    settle(&mut rt);
    assert!(dialer.previews().is_empty(), "a default does not turn on the camera");
    tap(&mut rt, "prejoin-camera");
    assert_eq!(dialer.camera_previews.lock().expect("previews")[0].device.as_deref(), Some("1"));
    tap(&mut rt, "prejoin-join");
    assert_eq!(dialer.choices()[0].1.camera_device.as_deref(), Some("1"));
}

#[test]
fn offline_prejoin_meter_tracks_noise_speech_and_mute() {
    let (s, dialer) = calls::prejoin();
    let mut rt = shown(s);
    tap(&mut rt, "prejoin-mic");
    let mic = dialer.mic_previews.lock().expect("microphone previews")[0].clone();
    let t = Look::current();
    let check = |rt: &mut Runtime<Teams>, lit: usize, ink| {
        testing::at_rest(rt, 0.15);
        let meter = format!("{}/", element(rt, "prejoin-meter").path);
        let cells: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&meter)).map(|e| e.fill).collect();
        assert_eq!(cells.len(), 24);
        assert_eq!(cells[..lit], vec![ink; lit]);
        assert_eq!(cells[lit..], vec![t.overlay_strong; 24 - lit]);
    };
    *mic.level.lock().expect("level") = (0.25, false);
    check(&mut rt, 6, t.tertiary);
    *mic.level.lock().expect("level") = (0.75, true);
    check(&mut rt, 18, t.accent);
    tap(&mut rt, "prejoin-mic");
    check(&mut rt, 0, t.accent);
}

#[test]
fn space_after_a_click_on_mute_leaves_the_microphone_as_the_click_left_it() {
    let (s, call) = calls::call_of(2);
    let mut rt = shown(s);
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.muted));
    let space = |rt: &mut Runtime<Teams>| {
        for _ in 0..2 {
            press(rt, Key::Text(" ".into()), Mods::default());
        }
        settle(rt);
    };
    // Unmute with the pointer, Space; mute with the pointer, Space.
    tap(&mut rt, "call-mic");
    settle(&mut rt);
    space(&mut rt);
    tap(&mut rt, "call-mic");
    settle(&mut rt);
    assert!(!element(&rt, "call-mic").focused, "the click left nothing focused on the button");
    space(&mut rt);
    assert_eq!(call.asked(), vec![Asked::Muted(false), Asked::Muted(true)], "Space pressed nothing on the bar");
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.muted), "muted, as the second click left it");
    // The same for the camera and the side panels' switch.
    for key in ["call-video", "call-people-count"] {
        tap(&mut rt, key);
        settle(&mut rt);
        let before = call.asked().len();
        let side = rt.state.m.read().call.ui.side;
        space(&mut rt);
        assert_eq!(call.asked().len(), before, "Space after {key} asked the call nothing");
        assert_eq!(rt.state.m.read().call.ui.side, side, "nor moved the side panel");
    }
}

#[test]
fn duplicate_cameras_stay_distinct_through_prejoin() {
    use teams_rune::call::link::{Device, FakeDialer};
    let (mut s, _) = calls::calling(2);
    let mut devices = calls::fixture_devices();
    devices.cameras.push(Device { id: "second".into(), name: "HD Camera".into() });
    let dialer = std::sync::Arc::new(FakeDialer { devices, ..Default::default() });
    s.m.write().call.dialer = Some(Box::new(dialer.clone()));
    s.open_settings_at(teams_rune::SettingsPage::Calls);
    let mut rt = shown(s);
    tap(&mut rt, "camera-select-trigger");
    settle(&mut rt);
    tap_label(&mut rt, "option", "HD Camera (2)");
    settle(&mut rt);
    assert_eq!(rt.state.preferred_camera_here().as_deref(), Some("second"));
    rt.update(|s, _| {
        s.close_settings();
        s.start_call(calls::MEETING_URL, None);
    });
    settle(&mut rt);
    tap(&mut rt, "prejoin-join");
    assert_eq!(dialer.choices()[0].1.camera_device.as_deref(), Some("second"));
}

#[test]
fn the_bars_menus_close_by_their_own_close_on_escape_and_a_press_off_them() {
    let (s, _) = calls::call_of(3);
    let mut rt = shown(s);
    for (opener, menu, kind) in [("call-mic-more", "call-devices", "devices"), ("call-video-more", "call-camera-menu", "camera")] {
        // Escape.
        tap(&mut rt, opener);
        settle(&mut rt);
        assert_eq!(rt.state.call_popover(), Some(kind));
        assert!(rt.find(menu).is_some(), "{menu} drawn");
        press(&mut rt, Key::Escape, Mods::default());
        settle(&mut rt);
        assert_eq!(rt.state.call_popover(), None, "Escape closed {menu}");
        assert!(rt.find(menu).is_none());
        assert!(rt.state.m.read().call.call.is_some(), "and nothing else: the call goes on");
        // A press off it, on the stage.
        tap(&mut rt, opener);
        settle(&mut rt);
        assert_eq!(rt.state.call_popover(), Some(kind));
        tap(&mut rt, "call-stage");
        settle(&mut rt);
        assert_eq!(rt.state.call_popover(), None, "a press on the stage closed {menu}");
        // A press on it (its heading) stays its own.
        tap(&mut rt, opener);
        settle(&mut rt);
        let [x, y, ..] = element(&rt, menu).rect;
        rt.pointer_move(x + 20.0, y + 12.0);
        rt.pointer_down(x + 20.0, y + 12.0);
        rt.pointer_up(x + 20.0, y + 12.0);
        settle(&mut rt);
        assert_eq!(rt.state.call_popover(), Some(kind), "a press on {menu} itself keeps it");
        rt.update(|s, _| s.close_call_popover());
        settle(&mut rt);
    }
    // The menu is no modal: Mute still mutes under the open menu.
    tap(&mut rt, "call-mic-more");
    settle(&mut rt);
    let muted = rt.state.m.read().call.call.as_ref().is_some_and(|c| c.muted);
    tap(&mut rt, "call-mic");
    settle(&mut rt);
    assert_ne!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.muted), muted, "Mute pressed under the open menu");
}

/// The call's filled buttons follow the theme: Leave and Decline in its
/// red (OpenCode's salmon, a palette's `destructive`), Accept in its green
/// (OpenCode's own; under a T3 Code palette or an imported theme, T3
/// Code's `--success`, #10b981, which it fills with whatever the theme),
/// their words in
/// whichever of black and white reads on the fill.
#[test]
fn the_calls_red_and_green_follow_the_theme() {
    use teams_model::theme::{self as model, ThemePreference};
    let imported: serde_json::Value = serde_json::from_str(include_str!("../fixtures/themes/imported.json")).unwrap_or_default();
    let imported: Vec<model::ImportedTheme> = serde_json::from_value(imported["imported_themes"].clone()).unwrap_or_default();
    for (choice, dark) in [
        (None, true),
        (None, false),
        (Some("builtin:t3-chat:dark"), true),
        (Some("builtin:t3-chat:light"), false),
        (Some("builtin:ocean:dark"), true),
        (Some("imported:fixture-dusk-dark"), true),
        (Some("imported:fixture-dusk-light"), false),
    ] {
        let case = format!("{choice:?} dark {dark}");
        let (mut s, _) = calls::ringing();
        {
            let mut m = s.m.write();
            m.prefs.theme = if dark { ThemePreference::Dark } else { ThemePreference::Light };
            m.prefs.dark_theme = choice.filter(|_| dark).map(str::to_owned);
            m.prefs.light_theme = choice.filter(|_| !dark).map(str::to_owned);
            m.prefs.imported_themes = imported.clone();
        }
        let rt = shown(s);
        let (red, green) = match choice {
            None => {
                let oc = rune_theme_opencode::kit(dark);
                (oc.c.danger.fg, oc.c.success.fg)
            }
            Some(id) => {
                let theme = teams_rune::look::palette_of(Some(id), dark, &imported).unwrap_or_else(|| panic!("{case}: no palette"));
                (teams_rune::look::color(theme.danger), teams_rune::look::color(model::Rgba::hex(0x10b981)))
            }
        };
        let decline = element(&rt, "incoming-decline");
        let accept = element(&rt, "incoming-accept");
        assert_eq!(decline.fill, red, "{case}: Decline in the theme's red");
        assert_eq!(accept.fill, green, "{case}: Accept in its green");
        for (button, label) in [(&accept, "Accept"), (&decline, "Decline")] {
            let words = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", button.path)) && e.text.as_deref() == Some(label));
            let ink = words.and_then(|e| e.text_color).unwrap_or_else(|| panic!("{case}: {label}'s words"));
            assert!(testing::contrast(ink, button.fill) >= 4.5, "{case}: {label}'s words at {:.2}:1", testing::contrast(ink, button.fill));
        }
    }
}
