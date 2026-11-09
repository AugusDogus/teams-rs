//! Input as the GPUI app takes it, offline on the synthetic fixtures: a
//! text field's Paste dimmed while the clipboard holds nothing; the
//! Calendars menu and New event's pickers opening as the press goes
//! down, at the press; New event's attendee suggestions put away as their
//! field lets the keyboard go, the press landing where it does.

use rune::{ClipboardContent, Key, Mods, Runtime};
use teams_model::calendar::CalView;
use teams_model::new_event::EventPicker;
use teams_rune::cal_scenes as fx;
use teams_rune::testing::{self, DESIGN_REVIEW, element, find_label, settle, tap};
use teams_rune::{Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The design review open, its box focused.
fn review() -> Runtime<Teams> {
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    shown(s)
}

/// A secondary press on the element keyed `key`, and the frames after it.
fn right_click(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

/// Whether the field menu's Paste can be chosen (the kit's disabled item
/// is out of the keyboard's reach).
fn paste_enabled(rt: &Runtime<Teams>) -> bool {
    find_label(rt, "menuitem", "Paste").unwrap_or_else(|| panic!("no Paste")).focusable
}

#[test]
fn paste_is_dimmed_while_the_clipboard_holds_nothing() {
    let mut rt = review();
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    right_click(&mut rt, "composer-input");
    assert!(rt.find("field-menu").is_some(), "the menu");
    assert!(!paste_enabled(&rt), "an empty clipboard: Paste dimmed, as gpui-component's input menu has it");
    assert!(find_label(&rt, "menuitem", "Select All").is_some_and(|e| e.focusable), "Select All as ever");
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    clipboard.set_content(ClipboardContent::new("pasted"));
    right_click(&mut rt, "composer-input");
    assert!(paste_enabled(&rt), "something on it: Paste lit");
    // A picture alone is something to paste too.
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    let picture = rune::ClipboardImage::from_png(testing::art::landscape("fx-p5", 4, 4)).unwrap_or_else(|| panic!("the picture"));
    clipboard.set_content(ClipboardContent::new("").with_image(picture));
    right_click(&mut rt, "composer-input");
    assert!(paste_enabled(&rt), "a picture: Paste lit");
}

/// Whether the menu keyed `menu` hangs from (x, y): its left edge there (its
/// right, with no room right of it), its top there (its bottom, with no
/// room under it).
fn hangs_from(rt: &Runtime<Teams>, menu: &str, x: f32, y: f32) -> bool {
    let [mx, my, mw, mh] = element(rt, menu).rect;
    let hangs = (my - y).abs() < 1.0 || (my + mh - y).abs() < 1.0;
    let beside = (mx - x).abs() < 1.0 || (mx + mw - x).abs() < 1.0;
    beside && hangs
}

#[test]
fn the_calendars_menu_and_new_events_pickers_open_as_the_press_goes_down_at_the_press() {
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    let [bx, by, bw, bh] = element(&rt, "cal-list").rect;
    let (px, py) = (bx + bw / 2.0 + 3.0, by + bh / 2.0 - 2.0);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    settle(&mut rt);
    assert!(rt.state.ui.layers.calendars_menu.is_some(), "open as the press goes down");
    assert!(hangs_from(&rt, "calendars-menu", px, py + 12.0), "12 points under the press, as the GPUI app's: {:?}", element(&rt, "calendars-menu").rect);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert!(rt.state.ui.layers.calendars_menu.is_some() && hangs_from(&rt, "calendars-menu", px, py + 12.0), "the release changes nothing");
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);

    // New event's Show as, pressed off its middle.
    rt.update(|s, _| s.open_new_event());
    settle(&mut rt);
    let [bx, by, _, bh] = element(&rt, "ev-showas").rect;
    let (px, py) = (bx + 9.0, by + bh - 5.0);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().and_then(|d| d.picker.as_ref().map(|p| p.0)), Some(EventPicker::ShowAs), "open as the press goes down");
    assert!(hangs_from(&rt, "event-picker-menu", px, py), "at the press: {:?}", element(&rt, "event-picker-menu").rect);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert!(hangs_from(&rt, "event-picker-menu", px, py), "the release changes nothing");
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);

    // From the keyboard: under its control.
    rt.update(|s, _| s.open_event_picker(EventPicker::ShowAs, "ev-showas"));
    settle(&mut rt);
    let [bx, by, _, bh] = element(&rt, "ev-showas").rect;
    let [mx, my, ..] = element(&rt, "event-picker-menu").rect;
    assert!((mx - bx).abs() < 1.0 && (my - (by + bh + 4.0)).abs() < 1.0, "under the button: {mx},{my} and {bx},{by}+{bh}");
}

#[test]
fn the_attendee_suggestions_go_as_their_field_lets_the_keyboard_go_the_press_landing() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event_suggest(&mut s);
    let mut rt = shown(s);
    assert!(rt.find("ev-sug-option-fx-lena").is_some(), "suggested under the field");
    assert!(rt.find("ev-sug-scrim").is_none(), "nothing under the list");
    // A press on the title: it takes the keyboard, and the list goes, as a
    // press anywhere else in the GPUI app's form puts it away.
    tap(&mut rt, "ev-title");
    settle(&mut rt);
    assert!(rt.state.ui.new_event.title.focused, "the press reached the title");
    assert!(rt.state.ui.layers.event_picker.is_none() && rt.find("ev-sug-option-fx-lena").is_none(), "the suggestions went");
}
