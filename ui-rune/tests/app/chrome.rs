//! The shared chrome (`chrome.rs`) on its own, drawn by views of the
//! test's: a dialog closes through the close it was given, by Escape, its
//! Close button and a press off its panel (not with `keep`); a kit button
//! made to keep the keyboard leaves the focused field focused, where a
//! plain one takes it; a filled button and the menu rows say what they
//! are; and `testing::find_label` reaches a control by its role and label.

use rune::{Cx, El, Key, Mods, Runtime, TextEdit, col, text, text_input};
use rune_kit::{Button, ButtonVariant};
use teams_rune::Teams;
use teams_rune::chrome::{self, Dialog, Tone};
use teams_rune::look::{self, Look};
use teams_rune::testing::{self, contrast, find_label, no_cache, press, tap, tap_label};

/// Preferences for the Kit's own surfaces: glass, on unless turned off,
/// turned off.
fn glass_off() -> teams_rune::Prefs {
    teams_rune::Prefs { glass: Some(false), ..Default::default() }
}

fn closed(s: &mut Teams) {
    s.notify("closed");
}

fn with_dialog(_: &Teams, cx: &mut Cx<Teams>) -> El {
    let t = Look::install(&glass_off(), cx.system_dark());
    let dialog = Dialog::new("fx", "Fixture dialog", closed).description("A dialog of the test's own.").child(text("Body").key("fx-body"));
    col().key("root").w_full().h_full().child(text("Behind").key("behind")).child(dialog.build(&t))
}

fn with_kept_dialog(_: &Teams, cx: &mut Cx<Teams>) -> El {
    let t = Look::install(&Default::default(), cx.system_dark());
    col().key("root").w_full().h_full().child(Dialog::new("fx", "Fixture dialog", closed).keep().build(&t))
}

fn closes(rt: &Runtime<Teams>) -> bool {
    rt.state.notice_text() == Some("closed")
}

#[test]
fn a_dialog_closes_by_its_own_close_on_escape_close_and_a_press_off_it() {
    let mut rt = testing::runtime_of(no_cache(), with_dialog);
    let panel = find_label(&rt, "dialog", "Fixture dialog").unwrap_or_else(|| panic!("the dialog, by its role and title"));
    assert_eq!(panel.key.as_deref(), Some("fx-dialog"));
    assert!(rt.find("fx-body").is_some() && rt.find("fx-scrim").is_some());
    assert_eq!(panel.fill, Look::current().kit.c.layer_01, "glass off: the Kit's first layer");
    assert!(!closes(&rt));
    press(&mut rt, Key::Escape, Mods::default());
    assert!(closes(&rt), "Escape");

    let mut rt = testing::runtime_of(no_cache(), with_dialog);
    tap_label(&mut rt, "button", "Close");
    assert!(closes(&rt), "its Close button");

    let mut rt = testing::runtime_of(no_cache(), with_dialog);
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    rt.frame(1.0 / 60.0);
    assert!(closes(&rt), "a press off the panel");

    let mut rt = testing::runtime_of(no_cache(), with_kept_dialog);
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    rt.frame(1.0 / 60.0);
    assert!(!closes(&rt), "kept: a press off it leaves it");
    press(&mut rt, Key::Escape, Mods::default());
    assert!(closes(&rt), "but Escape closes it");
}

/// The filter, focused, and two kit buttons that count their presses in
/// the notice: one made to keep the keyboard, one plain.
fn field_and_buttons(s: &Teams, cx: &mut Cx<Teams>) -> El {
    let t = Look::install(&Default::default(), cx.system_dark());
    let count = |s: &mut Teams, which: &str| {
        let n = s.notice_text().and_then(|n| n.strip_prefix(which)).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
        s.notify(format!("{which}{}", n + 1));
    };
    let quiet = chrome::keeps_focus(Button::new("Quiet").variant(ButtonVariant::GhostMuted).on_press(move |s: &mut Teams| count(s, "quiet ")).build(&t.kit).key("quiet"));
    let plain = Button::new("Plain").variant(ButtonVariant::GhostMuted).on_press(move |s: &mut Teams| count(s, "plain ")).build(&t.kit).key("plain");
    let field = text_input(&s.ui.shell.filter, look::LABEL).key("fx-field").w(200.0).on_edit(|s: &mut Teams| &mut s.ui.shell.filter);
    col().key("root").w_full().h_full().gap(8.0).child(field).child(quiet).child(plain)
}

#[test]
fn a_button_that_keeps_focus_leaves_the_field_focused_and_space_to_the_window() {
    let mut s = no_cache();
    s.ui.shell.filter = TextEdit::new("");
    s.ui.shell.filter.focused = true;
    let mut rt = testing::runtime_of(s, field_and_buttons);
    rt.frame(1.0 / 60.0);
    assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("fx-field") && e.focused), "the field has the keyboard");
    let quiet = find_label(&rt, "button", "Quiet").unwrap_or_else(|| panic!("the quiet button"));
    assert!(!quiet.focusable, "out of the Tab order");
    tap(&mut rt, "quiet");
    assert_eq!(rt.state.notice_text(), Some("quiet 1"), "pressed");
    assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("fx-field") && e.focused), "the field keeps the keyboard");
    press(&mut rt, Key::Text("x".into()), Mods::default());
    assert_eq!(rt.state.ui.shell.filter.text, "x", "typing still reaches the field");
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(rt.state.notice_text(), Some("quiet 1"), "Space types, it never presses the button");

    // A plain kit button takes the keyboard on a press (what keeps_focus
    // is for), and Space then presses it again.
    tap(&mut rt, "plain");
    assert_eq!(rt.state.notice_text(), Some("plain 1"));
    assert!(!rt.elements().iter().any(|e| e.key.as_deref() == Some("fx-field") && e.focused), "the field lost the keyboard");
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert_eq!(rt.state.notice_text(), Some("plain 2"), "Space pressed the focused button");
}

fn filled_and_menu(_: &Teams, cx: &mut Cx<Teams>) -> El {
    let t = Look::install(&glass_off(), cx.system_dark());
    let leave = chrome::filled(&t.kit, "Leave", None, Tone::Danger).key("fx-leave").on_press(|s: &mut Teams| s.notify("left"));
    let accept = chrome::filled(&t.kit, "Accept", None, Tone::Success).key("fx-accept");
    let menu = chrome::menu(&t).key("fx-menu").child(chrome::menu_heading(&t, "Fixture group")).child(chrome::menu_item(&t, "fx-item", None, "Fixture item").child(chrome::menu_check(&t, true))).child(chrome::menu_separator(&t));
    let pill = chrome::notice_pill(&t, "fx-notice", text("Saved"));
    col().key("root").w_full().h_full().gap(8.0).child(leave).child(accept).child(menu).child(pill)
}

#[test]
fn the_filled_buttons_menu_rows_and_notice_pill_are_on_the_kits_tokens() {
    let mut rt = testing::runtime_of(no_cache(), filled_and_menu);
    let k = &Look::current().kit;
    let leave = find_label(&rt, "button", "Leave").unwrap_or_else(|| panic!("Leave, by its label"));
    assert_eq!(leave.fill, k.c.danger.fg, "filled red");
    assert!(!leave.focusable, "out of the Tab order unless its caller says");
    assert_eq!(find_label(&rt, "button", "Accept").map(|e| e.fill), Some(k.c.success.fg), "filled green");
    tap(&mut rt, "fx-leave");
    assert_eq!(rt.state.notice_text(), Some("left"));
    let item = find_label(&rt, "menuitem", "Fixture item").unwrap_or_else(|| panic!("the menu row, by its label"));
    assert_eq!(item.rect[3], 28.0, "the kit's 28 point rows");
    assert_eq!(testing::element(&rt, "fx-menu").fill, k.c.layer_01);
    assert_eq!(testing::element(&rt, "fx-notice").role, "status");
}

/// The filled buttons on OpenCode's Kit for one appearance.
fn filled_on(dark: bool) -> El {
    let k = rune_theme_opencode::kit(dark);
    let leave = chrome::filled(k, "Leave", None, Tone::Danger).key("fx-leave");
    let accept = chrome::filled(k, "Accept", None, Tone::Success).key("fx-accept");
    col().key("root").w_full().h_full().gap(8.0).child(leave).child(accept)
}

fn filled_dark(_: &Teams, _: &mut Cx<Teams>) -> El {
    filled_on(true)
}

fn filled_light(_: &Teams, _: &mut Cx<Teams>) -> El {
    filled_on(false)
}

#[test]
fn a_filled_buttons_words_read_on_its_fill_in_either_appearance() {
    // OpenCode's dark state colours are light (a bright green, a salmon
    // red), its light ones dark: white words on the dark theme's could
    // hardly be read.
    for (dark, view) in [(true, filled_dark as fn(&Teams, &mut Cx<Teams>) -> El), (false, filled_light)] {
        let rt = testing::runtime_of(no_cache(), view);
        let k = rune_theme_opencode::kit(dark);
        for (key, fill) in [("fx-leave", k.c.danger.fg), ("fx-accept", k.c.success.fg)] {
            let button = testing::element(&rt, key);
            assert_eq!(button.fill, fill, "{key} keeps its tone's fill");
            let words = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", button.path)) && e.text.is_some()).unwrap_or_else(|| panic!("{key}'s words"));
            let ink = words.text_color.unwrap_or_else(|| panic!("{key}'s ink"));
            assert!(contrast(ink, fill) >= 4.5, "{key} in the {} theme: {:.2}:1", if dark { "dark" } else { "light" }, contrast(ink, fill));
        }
    }
}

/// Scene `name`'s window, settled.
fn scene(name: &str) -> rune::Runtime<Teams> {
    let make = testing::scenes().iter().find(|(n, _)| *n == name).map(|(_, f)| *f).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    make(&mut s);
    let mut rt = testing::runtime(s);
    testing::settle(&mut rt);
    rt
}

#[test]
fn every_dialogs_other_action_is_a_ghost_beside_its_submit() {
    // `menus::dialogs`' Cancel, the camera background's setup and New
    // custom emoji alike: the one that goes ahead filled, the others
    // drawn on nothing until the pointer is on them.
    for (name, other, submit) in [("rename", "Cancel", "Save"), ("new-custom-emoji", "Cancel", "Add"), ("matting-offer", "Not now", "Accept and download")] {
        let rt = scene(name);
        let button = |label: &str| rt.elements().into_iter().find(|e| e.role == "button" && e.label.as_deref().is_some_and(|l| l.starts_with(label))).unwrap_or_else(|| panic!("{name}: no {label}"));
        assert_eq!(button(other).fill.a, 0.0, "{name}: {other} a ghost");
        assert!(button(submit).fill.a > 0.0, "{name}: {submit} filled");
    }
}

#[test]
fn the_raised_popovers_float_on_one_surface() {
    // The event flyout on the person's card's surface (the kit's raised
    // popover recipe), not a menu's.
    let (flyout, card) = (scene("event-flyout"), scene("profile"));
    let (flyout, card) = (testing::element(&flyout, "event-flyout"), testing::element(&card, "profile-card"));
    assert_eq!((flyout.fill, flyout.radius), (card.fill, card.radius), "one surface");
    assert_eq!(flyout.fill, look::color(Look::current().theme.glass_surface().surface), "the glass, on unless turned off");
}
