//! The 2026-12-10 parity pass over the menus, dialogs, settings, profile
//! card, recordings and palette, then the calendar and the call screens:
//! each test holds the Rune window to what the GPUI app does in a state
//! the resting render doesn't show (a setting held, a row that does
//! nothing, a long reply, the pointer over a control).

use rune::{Key, Mods, Runtime};
use teams_rune::testing::{self, element, press, settle, tap};
use teams_rune::{SettingsPage, Teams};

/// Scene `name`'s window, some frames in.
fn scene(name: &str) -> Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    let mut rt = testing::runtime(s);
    // Not `settle`: a scene that is loading something never does.
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

/// `key` scrolled into view.
fn reveal(rt: &mut Runtime<Teams>, key: &str) {
    let k = key.to_owned();
    rt.update(move |_, tx| {
        tx.instant();
        tx.scroll_into_view(k);
    });
    settle(rt);
}

/// The pointer in the middle of the element keyed `key`, and a frame.
fn over(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
}

/// Every text under the element keyed `key`.
fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let all = rt.elements();
    let Some(root) = all.iter().find(|e| e.key.as_deref() == Some(key)) else { return Vec::new() };
    let prefix = format!("{}/", root.path);
    all.iter().filter(|e| e.path.starts_with(&prefix)).filter_map(|e| e.text.clone()).collect()
}

#[test]
fn m15_glass_opacity_is_held_while_glass_is_off() {
    let mut rt = scene("settings-appearance");
    reveal(&mut rt, "glass-opacity");
    // Off its default, so its reset arrow shows while glass is on.
    rt.update(|s, _| s.set_dial(teams_rune::Dial::GlassOpacity, 60));
    settle(&mut rt);
    assert!(teams_rune::look::Look::current().glass, "glass starts on");
    assert!(element(&rt, "glass-opacity").focusable);
    assert!(rt.find("glass-opacity-reset").is_some());

    reveal(&mut rt, "glass-toggle");
    tap(&mut rt, "glass-toggle");
    settle(&mut rt);
    assert!(!teams_rune::look::Look::current().glass);
    reveal(&mut rt, "glass-opacity");
    let rail = element(&rt, "glass-opacity");
    assert!(!rail.focusable, "the held slider is no stop of the keyboard's");
    assert!(rt.find("glass-opacity-reset").is_none(), "nothing to reset while it does nothing");
    assert!(texts_in(&rt, "row-glass-opacity").iter().any(|t| t.starts_with("Off while Glass is off")), "the row says why");
    // The setting is kept, and a key on the rail changes nothing.
    rt.update(|_, tx| tx.focus("glass-opacity", true));
    press(&mut rt, Key::Right, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.glass_opacity, 60);
    // A drag along it changes nothing either.
    let r = element(&rt, "glass-opacity").rect;
    let y = r[1] + r[3] / 2.0;
    rt.pointer_move(r[0] + 4.0, y);
    rt.pointer_down(r[0] + 4.0, y);
    rt.pointer_move(r[0] + r[2] - 4.0, y);
    rt.pointer_up(r[0] + r[2] - 4.0, y);
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.glass_opacity, 60);
}

#[test]
fn m21_a_member_who_cant_be_removed_is_no_lit_row() {
    let mut rt = scene("chat");
    tap(&mut rt, "members-count");
    settle(&mut rt);
    // My own row does nothing: not a stop, not lit, the arrow over it.
    let me = element(&rt, "member-fx-me");
    assert!(!me.focusable);
    over(&mut rt, "member-fx-me");
    let me = element(&rt, "member-fx-me");
    assert!(me.hover == 0.0 && !me.focused, "my own row stays unlit under the pointer");
    assert_eq!(rt.cursor(), rune::Cursor::Default);
    // Someone who can be removed is the menu's row, and shows the remove
    // button under the pointer.
    assert!(element(&rt, "member-fx-sam").focusable);
    over(&mut rt, "member-fx-sam");
    assert!(rt.find("member-remove-fx-sam").is_some());
    assert_eq!(rt.cursor(), rune::Cursor::Default, "the row's press is its own");
    over(&mut rt, "member-remove-fx-sam");
    assert_eq!(rt.cursor(), rune::Cursor::Pointer, "the remove button under the hand");
}

#[allow(dead_code)]
fn open_settings(rt: &mut Runtime<Teams>, page: SettingsPage) {
    rt.update(move |s, _| s.open_settings_at(page));
    settle(rt);
}
