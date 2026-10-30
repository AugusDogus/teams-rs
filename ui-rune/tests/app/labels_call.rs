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
        ("Unmute", "Unmute  Ctrl+Shift+M"),
        ("Audio devices", "Audio devices"),
        ("Turn camera on", "Turn camera on  Ctrl+Shift+O"),
        ("Camera options", "Camera options"),
        ("Share your screen", "Share your screen"),
        ("React", "React"),
        ("Leave", "Leave  Ctrl+Shift+H"),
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
    assert_eq!(element(&rt, "call-leave").fill, k.c.danger.icon, "Leave filled red");
    // Unmuted, it is a plain ghost button that says Mute.
    tap_label(&mut rt, "button", "Unmute");
    settle(&mut rt);
    assert_eq!(tooltip(&mut rt, "Mute"), "Mute  Ctrl+Shift+M");
    assert_ne!(element(&rt, "call-mic").fill, k.c.danger.bg, "no red once unmuted");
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
