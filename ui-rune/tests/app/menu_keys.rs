//! The menus that are rune_kit's Menu (a text field's, a link's, a
//! picture's, a reminder's Snooze, an event's, the Calendars menu, New
//! event's lists) from the keyboard, over the invented fixtures, offline.
//! Each is a `menu` focus group of focusable items, as gpui-component's
//! menus are in the GPUI app: the keyboard goes into one as it opens (its
//! checked item, else its first), Up and Down walk it, wrapping, Enter or
//! Space chooses, Escape closes it with the keyboard back where it was.
//! Items are reached by their role and label (a kit item's key is its
//! place, G1).

use rune::{ElementInfo, Key, Mods, Runtime};
use teams_model::calendar::CalView;
use teams_model::new_event::EventPicker;
use teams_rune::testing::{self, DESIGN_REVIEW, calendar as fx, element, find_label, fixture_me, fixtures, settle, showcase, tap};
use teams_rune::look::Look;
use teams_rune::menus::field::Field;
use teams_rune::{Layer, Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The fixtures signed in, the design review open, its people named.
fn chat() -> Teams {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    for (id, name) in [("fx-lena", "Lena Hoffmann"), ("fx-sam", "Sam Adeyemi"), ("fx-mira", "Mira Okafor")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

fn key(rt: &mut Runtime<Teams>, k: Key) {
    testing::press(rt, k, Mods::default());
    settle(rt);
}

fn space(rt: &mut Runtime<Teams>) {
    key(rt, Key::Text(" ".into()));
}

/// What has the keyboard.
fn focused(rt: &Runtime<Teams>) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|e| e.focused && !e.exiting)
}

fn focused_label(rt: &Runtime<Teams>) -> Option<String> {
    focused(rt).and_then(|e| e.label)
}

/// The label of the row the keyboard is on, shown lit (its highlight
/// drawn), if it is.
fn lit(rt: &Runtime<Teams>) -> Option<String> {
    focused(rt).filter(|e| e.hover >= 1.0).and_then(|e| e.label)
}

fn secondary(rt: &mut Runtime<Teams>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

fn press_off(rt: &mut Runtime<Teams>) {
    rt.pointer_move(4.0, 750.0);
    rt.pointer_down(4.0, 750.0);
    rt.pointer_up(4.0, 750.0);
    settle(rt);
}

#[test]
fn a_fields_menu_opened_by_shift_f10_is_used_from_the_keyboard_end_to_end() {
    let mut rt = shown(chat());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| {
        s.focus_composer(Pane::Main);
        s.composer_mut(Pane::Main).edit.replace_text("hello world");
    });
    settle(&mut rt);
    let shift = Mods { shift: true, ..Mods::default() };
    testing::press(&mut rt, Key::Function(10), shift);
    settle(&mut rt);
    assert_eq!(rt.state.ui.menus.field_menu.map(|m| m.field), Some(Field::Composer(Pane::Main)));
    assert_eq!(element(&rt, "field-menu").role, "menu", "the kit's surface");
    // Nothing selected: Cut and Copy are the kit's disabled items, out of
    // the keyboard's reach; it starts on Paste, unlit until it moves.
    for label in ["Cut", "Copy"] {
        assert!(find_label(&rt, "menuitem", label).is_some_and(|e| !e.focusable), "{label} disabled");
    }
    assert_eq!(focused_label(&rt).as_deref(), Some("Paste"), "the keyboard in the menu");
    assert!(!rt.state.composer(Pane::Main).edit.focused);
    assert_eq!(lit(&rt), None, "nothing lit before a key moves");
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Paste"), "Down shows where it is");
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Select All"));
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Paste"), "wrapping");
    key(&mut rt, Key::Up);
    assert_eq!(lit(&rt).as_deref(), Some("Select All"));
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.menus.field_menu.is_none(), "chosen, it closes");
    assert!(rt.state.composer(Pane::Main).edit.focused, "the composer has the keyboard back");
    assert_eq!(rt.state.composer(Pane::Main).edit.selected(), "hello world");

    // With the text selected, Cut is first; Space chooses as Enter does.
    // (The keyboard having moved, the row it is on shows lit at once.)
    testing::press(&mut rt, Key::Function(10), shift);
    settle(&mut rt);
    assert_eq!(lit(&rt).as_deref(), Some("Cut"));
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Copy"));
    space(&mut rt);
    assert!(rt.state.ui.menus.field_menu.is_none());
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("hello world"));
    assert!(rt.state.composer(Pane::Main).edit.focused);

    // Escape closes it, the composer keeping the keyboard; so does a press
    // of either button off it.
    testing::press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.menus.field_menu.is_some(), "the Menu key");
    key(&mut rt, Key::Escape);
    assert!(rt.state.ui.menus.field_menu.is_none() && rt.state.composer(Pane::Main).edit.focused, "Escape, the keyboard back");
    testing::press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    secondary(&mut rt, 4.0, 750.0);
    assert!(rt.state.ui.menus.field_menu.is_none(), "a secondary press off it");
}

#[test]
fn a_links_menu_is_the_kits_and_takes_the_keyboard() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let url = "https://example.com/build/42";
    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    assert_eq!(element(&rt, "link-menu").role, "menu");
    let menu = element(&rt, "link-menu").rect;
    assert!((menu[0] - 300.0).abs() < 0.5 && (menu[1] - 300.0).abs() < 0.5, "at the press: {menu:?}");
    assert_eq!(focused_label(&rt).as_deref(), Some("Open link"));
    key(&mut rt, Key::Up);
    assert_eq!(lit(&rt).as_deref(), Some("Copy link"), "Up from nothing lit is the last");
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.link_menu.is_none());
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(url));

    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    let _ = rt.take_url_requests();
    assert_eq!(lit(&rt).as_deref(), Some("Open link"), "lit at once, the keyboard having moved");
    key(&mut rt, Key::Enter);
    assert_eq!(rt.take_url_requests(), vec![url.to_owned()], "Open link from the keyboard");

    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    key(&mut rt, Key::Escape);
    assert!(rt.state.ui.layers.link_menu.is_none(), "Escape");
    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    press_off(&mut rt);
    assert!(rt.state.ui.layers.link_menu.is_none(), "a press off it");
}

#[test]
fn a_pictures_menu_copies_from_the_keyboard() {
    let mut rt = shown(testing::lightbox());
    let r = element(&rt, "lightbox-img").rect;
    secondary(&mut rt, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::ImageMenu));
    assert_eq!(element(&rt, "image-menu").role, "menu");
    assert_eq!(focused_label(&rt).as_deref(), Some("Copy image"));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::Lightbox), "chosen, the menu closes over the lightbox");
    assert!(rt.state.notice_text().is_some_and(|t| t.contains("offline")), "offline with nothing cached, it says why");
}

#[test]
fn a_snooze_menu_hangs_under_its_button_and_snoozes_from_the_keyboard() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::snooze_menu(&mut s);
    let mut rt = shown(s);
    assert_eq!(element(&rt, "snooze-menu").role, "menu");
    // Its heading is no stop: the keyboard is on the first choice.
    assert!(find_label(&rt, "menuitem", "Snooze").is_none());
    assert_eq!(focused_label(&rt).as_deref(), Some("5 minutes before start"));
    key(&mut rt, Key::Down);
    space(&mut rt);
    assert!(rt.state.ui.layers.snooze_menu.is_none());
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_none(), "put away");
}

#[test]
fn an_events_menu_deletes_in_the_kits_danger_ink_from_the_keyboard() {
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    let (x, y) = rt.find("evb-fx-ev-pairing").expect("pairing");
    secondary(&mut rt, x, y);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::EventMenu));
    let delete = find_label(&rt, "menuitem", "Delete event").expect("Delete event");
    let words = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", delete.path)) && e.text.as_deref() == Some("Delete event")).expect("its words");
    let danger = Look::current().kit.c.danger.fg;
    assert_eq!(words.text_color, Some(danger), "the danger ink");
    assert_eq!(focused_label(&rt).as_deref(), Some("Open"));
    key(&mut rt, Key::Up);
    assert_eq!(lit(&rt).as_deref(), Some("Delete event"));
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.event_menu.is_none());
    assert!(rt.state.notice_text().unwrap_or_default().starts_with("Deleting an event wasn't sent"), "held");
}

#[test]
fn the_calendars_menu_ticks_from_the_keyboard_and_stays_open() {
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    tap(&mut rt, "cal-list");
    settle(&mut rt);
    assert_eq!(element(&rt, "calendars-menu").role, "menu");
    let (list, menu) = (element(&rt, "cal-list").rect, element(&rt, "calendars-menu").rect);
    // Under it, 4 points off, its right edge on the button's (the window's
    // edge leaving no room for its left on the button's).
    let under = (menu[1] - (list[1] + list[3] + 4.0)).abs() < 0.5;
    let edge = (menu[0] - list[0]).abs() < 0.5 || (menu[0] + menu[2] - (list[0] + list[2])).abs() < 0.5;
    assert!(under && edge, "under its button: {menu:?} {list:?}");
    // The default calendar always shows: checked and disabled.
    let default = find_label(&rt, "menuitemcheckbox", "Calendar").expect("the default calendar");
    assert!(!default.focusable);
    assert_eq!(focused_label(&rt).as_deref(), Some("Fixture Engineering"));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Fixture Holidays"));
    space(&mut rt);
    assert!(rt.state.m.read().prefs.shown_calendars.contains(&"fx-cal-hol".to_owned()), "ticked");
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::CalendarsMenu), "open still");
    assert_eq!(lit(&rt).as_deref(), Some("Fixture Holidays"), "the keyboard where it was");
    key(&mut rt, Key::Escape);
    assert_eq!(rt.state.ui.layers.top(), None);
    assert_eq!(focused(&rt).and_then(|e| e.key).as_deref(), Some("cal-list"), "back on its button");
}

#[test]
fn new_events_lists_open_on_the_choice_in_force() {
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    rt.update(|s, _| s.open_new_event());
    settle(&mut rt);
    let before = rt.state.new_event_draft().map(|d| d.show_as.label());
    tap(&mut rt, "ev-showas");
    settle(&mut rt);
    assert_eq!(element(&rt, "event-picker-menu").role, "menu");
    assert_eq!(focused_label(&rt).as_deref(), before, "on the one ticked");
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), before, "shown where it is");
    // Down to Free, wherever it is.
    for _ in 0..6 {
        if lit(&rt).as_deref() == Some("Free") {
            break;
        }
        key(&mut rt, Key::Up);
    }
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.new_event_draft().map(|d| d.show_as.label()), Some("Free"));
    assert!(rt.state.new_event_draft().is_some_and(|d| d.picker.is_none()), "the picker closed");
}

/// rune-kit's Menu closes on a primary press off it only (its scrim, G4);
/// ours, the GPUI app's way, on a press of either button, on its way down.
#[test]
fn every_kit_menu_closes_on_a_press_of_either_button_off_it_and_on_escape() {
    type Open = fn(&mut Teams);
    // (The Snooze menu is the same `kit_menu`, hung from a card that a
    // pointer off it would fold away.)
    let menus: [(&str, Open); 4] = [
        ("link-menu", |s| s.open_link_menu("https://example.com/build/42", (300.0, 300.0))),
        ("event-menu", |s| {
            let found = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-pairing").cloned();
            if let Some(e) = found {
                s.open_event_menu(e, (520.0, 420.0));
            }
        }),
        ("calendars-menu", |s| s.open_calendars_menu()),
        ("event-picker-menu", |s| {
            s.open_new_event();
            s.open_event_picker(EventPicker::Reminder, "ev-reminder");
        }),
    ];
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    for (surface, open) in menus {
        let top = |rt: &Runtime<Teams>| rt.state.ui.layers.top().filter(|l| *l != Layer::NewEventForm);
        rt.update(move |s, _| open(s));
        settle(&mut rt);
        assert!(rt.find(surface).is_some(), "{surface} open");
        rt.pointer_move(4.0, 750.0);
        rt.pointer_down(4.0, 750.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(top(&rt), None, "{surface}: closed as the press goes down");
        rt.pointer_up(4.0, 750.0);
        settle(&mut rt);
        rt.update(move |s, _| open(s));
        settle(&mut rt);
        secondary(&mut rt, 4.0, 750.0);
        assert_eq!(top(&rt), None, "{surface}: a secondary press off it");
        rt.update(move |s, _| open(s));
        settle(&mut rt);
        key(&mut rt, Key::Escape);
        assert_eq!(top(&rt), None, "{surface}: Escape");
        rt.update(|s, _| s.close_layer(Layer::NewEventForm));
        settle(&mut rt);
    }
}
