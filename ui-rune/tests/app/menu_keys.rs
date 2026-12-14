//! Every menu from the keyboard, over the invented fixtures, offline. The
//! plain lists are rune_kit's Menu (a text field's, a link's, a picture's,
//! a reminder's Snooze, an event's, New event's lists); the rest are ours
//! (a message's, a sidebar row's, my presence's, a group's members, the
//! Calendars menu, New event's times, switches and days, the call bar's).
//! Each is a `menu` focus group of focusable rows, as
//! gpui-component's menus are in the GPUI app: the keyboard goes into one
//! as it opens (its checked row, else its first), Up and Down walk it,
//! wrapping, Enter or Space chooses, Escape closes it with the keyboard
//! back where it was, and Right and Left bring a submenu out and put it
//! away. Items are reached by their role and label (a kit item's key is
//! its place, G1).

use rune::{ElementInfo, Key, Mods, Runtime};
use teams_model::calendar::CalView;
use teams_model::new_event::EventPicker;
use teams_rune::composer::Context;
use teams_rune::testing::{self, DESIGN_REVIEW, calendar as fx, element, find_label, fixture_me, fixtures, settle, showcase, tap};
use teams_rune::look::Look;
use teams_rune::menus::field::Field;
use teams_rune::{Held, Layer, Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The fixtures signed in, the design review open, its people named.
fn chat() -> Teams {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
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

/// Down until the row labelled `label` is lit, at most `n` times.
fn down_to(rt: &mut Runtime<Teams>, label: &str, n: usize) {
    for _ in 0..n {
        if lit(rt).as_deref() == Some(label) {
            return;
        }
        key(rt, Key::Down);
    }
    assert_eq!(lit(rt).as_deref(), Some(label), "Down never reached {label}");
}

fn notice(rt: &Runtime<Teams>) -> String {
    element(rt, "notice-text").text.unwrap_or_default()
}

/// The members menu, as the header reaches it: the count opens the list
/// beside the messages (the window has room for it), whose own button
/// opens the menu, as the GPUI app's does.
fn members_menu(rt: &mut Runtime<Teams>) {
    if rt.find("members-panel-menu").is_none() {
        tap(rt, "members-count");
        settle(rt);
    }
    tap(rt, "members-panel-menu");
}

#[test]
fn a_field_menu_stays_on_screen_after_the_window_shrinks() {
    let mut rt = testing::runtime_with_field_menu(chat());
    rt.use_clipboard(&rune::clipboard::memory());
    rt.update(|s, tx| s.open_field_menu(Field::Composer(Pane::Main), (1040.0, 600.0), tx));
    settle(&mut rt);
    rt.set_viewport((720.0, 480.0), 1.25);
    settle(&mut rt);
    let [x, y, w, h] = element(&rt, "field-menu").rect;
    assert!(x >= 0.0 && y >= 0.0 && x + w <= 720.5 && y + h <= 480.5, "{x} {y} {w} {h}");
}

#[test]
fn a_fields_menu_opened_by_shift_f10_is_used_from_the_keyboard_end_to_end() {
    let mut rt = testing::runtime_with_field_menu(chat());
    settle(&mut rt);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    // Something to paste, so Paste is lit (`p5_input` dims it on an empty
    // clipboard).
    clipboard.set_content(rune::ClipboardContent::new("pasted"));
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
    // A message's box has Quote under it (`quotes.rs`).
    key(&mut rt, Key::Down);
    assert!(lit(&rt).is_some_and(|label| label.starts_with("Quote")), "{:?}", lit(&rt));
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Paste"), "wrapping");
    key(&mut rt, Key::Up);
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
    assert_eq!(focused_label(&rt).as_deref(), Some("Open link"));
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Open link"));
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
    // Enter arms it, the keyboard staying on its row (parity K1); Enter
    // again does it.
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.event_menu.as_ref().is_some_and(|m| m.armed));
    assert_eq!(lit(&rt).as_deref(), Some("Delete it? Click again"));
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.event_menu.is_none());
    assert!(rt.state.notice_text().unwrap_or_default().starts_with("Deleting an event wasn't sent"), "held");
}

#[test]
fn the_calendars_menu_ticks_from_the_keyboard_and_stays_open() {
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    // A press opens it at the press (`p5_input`) and leaves its button
    // the keyboard; from the keyboard, Space opens it under the button.
    tap(&mut rt, "cal-list");
    settle(&mut rt);
    key(&mut rt, Key::Escape);
    assert_eq!(focused(&rt).and_then(|e| e.key).as_deref(), Some("cal-list"));
    space(&mut rt);
    assert_eq!(element(&rt, "calendars-menu").role, "menu");
    let (list, menu) = (element(&rt, "cal-list").rect, element(&rt, "calendars-menu").rect);
    // Under it, 4 points off, its right edge on the button's (the window's
    // edge leaving no room for its left on the button's).
    let under = (menu[1] - (list[1] + list[3] + 4.0)).abs() < 0.5;
    let edge = (menu[0] - list[0]).abs() < 0.5 || (menu[0] + menu[2] - (list[0] + list[2])).abs() < 0.5;
    assert!(under && edge, "under its button: {menu:?} {list:?}");
    for view in CalView::ALL {
        let item = element(&rt, &format!("calendar-view-{}", view.label()));
        assert_eq!(item.role, "menuitemradio");
    }
    // The default calendar always shows: checked and disabled.
    let default = find_label(&rt, "menuitemcheckbox", "Calendar").expect("the default calendar");
    assert!(!default.focusable);
    assert_eq!(focused_label(&rt).as_deref(), Some("Engineering"));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Holidays"));
    space(&mut rt);
    assert!(rt.state.m.read().prefs.shown_calendars.contains(&"fx-cal-hol".to_owned()), "ticked");
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::CalendarsMenu), "open still");
    assert_eq!(lit(&rt).as_deref(), Some("Holidays"), "the keyboard where it was");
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

#[test]
fn compact_end_times_show_the_conflict_without_overprinting_the_meeting() {
    let mut rt = testing::runtime_sized(fx::shown(CalView::WorkWeek), (720.0, 562.0));
    settle(&mut rt);
    let start = fx::today().and_hms_opt(10, 0, 0).expect("10 AM");
    rt.update(|s, _| s.open_compact_event(start, start + chrono::Duration::minutes(30)));
    settle(&mut rt);
    rt.update(|s, _| s.open_event_picker(EventPicker::EndTime, "quick-end"));
    rt.frame(1.0 / 60.0);
    let [_, y, _, h] = element(&rt, "event-picker-menu").rect;
    assert!(y >= 0.0 && y + h <= 562.0, "menu at {y} with height {h}");
    settle(&mut rt);
    let slot = element(&rt, "cal-draft-slot");
    assert!(!rt.elements().iter().any(|e| e.path.starts_with(&slot.path) && e.text.is_some()));
    assert_eq!(element(&rt, "quick-overlap").label.as_deref(), Some("Overlaps Pairing"));
    assert_eq!(focused_label(&rt).as_deref(), Some("10:30 AM  30 min"));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert_eq!(element(&rt, "quick-end").label.as_deref(), Some("11:00 AM"));
    assert!(rt.find("event-picker-menu").is_none());
}

#[test]
fn new_events_times_switches_and_days_take_the_keyboard() {
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    rt.update(|s, _| s.open_new_event());
    settle(&mut rt);
    // The start's times: on the start, then the half hour after it.
    let start = rt.state.new_event_draft().map(|d| d.start).expect("the form");
    rt.update(|s, _| s.open_event_picker(EventPicker::StartTime, "ev-when"));
    settle(&mut rt);
    let menu = element(&rt, "event-picker-menu");
    assert_eq!(menu.role, "menu");
    let times = element(&rt, "ev-time-scroll");
    assert!(times.path.starts_with(&menu.path));
    assert_eq!(times.rect[3], 280.0);
    let on = focused(&rt).and_then(|e| e.key).expect("a time has the keyboard");
    assert_eq!(on, format!("ev-time-{}", start.format("%H%M")), "the start's own");
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    let moved = rt.state.new_event_draft().map(|d| d.start).expect("the form");
    assert_eq!(moved - start, chrono::Duration::minutes(30));

    // The attendance switches: a row flips with Space, the picker open
    // still, and the switch in it is no stop of its own.
    rt.update(|s, _| s.open_event_picker(EventPicker::Attendance, "ev-attendance"));
    settle(&mut rt);
    assert_eq!(focused_label(&rt).as_deref(), Some("Optional attendees"));
    let optional = rt.state.new_event_draft().is_some_and(|d| d.show_optional);
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Optional attendees"));
    space(&mut rt);
    assert_eq!(rt.state.new_event_draft().map(|d| d.show_optional), Some(!optional));
    assert!(rt.state.new_event_draft().is_some_and(|d| d.picker.is_some()), "open still");
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Request responses"), "the next row, not the switch");
    key(&mut rt, Key::Escape);

    // The days: on the start's, Right to the next, Enter picks it.
    rt.update(|s, _| s.open_event_picker(EventPicker::StartDate, "ev-preview-day"));
    settle(&mut rt);
    let day = start.date();
    assert_eq!(focused(&rt).and_then(|e| e.key), Some(format!("ev-day-{day}")));
    key(&mut rt, Key::Right);
    key(&mut rt, Key::Enter);
    let picked = rt.state.new_event_draft().map(|d| d.start.date()).expect("the form");
    assert_eq!(picked, day + chrono::Duration::days(1));
}

/// rune-kit's Menu closes on a primary press off it only (its scrim, G4);
/// ours, the GPUI app's way, on a press of either button, on its way down.
/// (The Calendars menu, ours on the same backdrop, with them.)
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

#[test]
fn a_messages_menu_walks_its_faces_then_its_rows_and_gives_the_keyboard_back() {
    let mut rt = shown(showcase());
    rt.update(|s, _| s.focus_composer(Pane::Main));
    settle(&mut rt);
    const MINE_LINK: &str = "1761577800000";
    let k = format!("m-{MINE_LINK}");
    rt.update(move |_, tx| tx.scroll_into_view(k.clone()));
    settle(&mut rt);
    let row = element(&rt, &format!("m-{MINE_LINK}")).path;
    let body = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("b0.0")).expect("its text").rect;
    secondary(&mut rt, body[0] + 4.0, body[1] + body[3] / 2.0);
    assert!(rt.state.ui.layers.msg_menu.is_some());
    // The keyboard on its first face; Down walks the faces, More
    // reactions, then the rows.
    let first = focused(&rt).and_then(|e| e.key).expect("the keyboard in the menu");
    assert!(first.starts_with("msg-menu-react-"), "{first}");
    down_to(&mut rt, "Reply", 12);
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.msg_menu.is_none());
    assert!(matches!(&rt.state.composer(Pane::Main).context, Context::Reply(r) if r.id == MINE_LINK), "replying");

    secondary(&mut rt, body[0] + 4.0, body[1] + body[3] / 2.0);
    assert!(!rt.state.composer(Pane::Main).edit.focused);
    key(&mut rt, Key::Escape);
    assert!(rt.state.ui.layers.msg_menu.is_none());
    assert!(rt.state.composer(Pane::Main).edit.focused, "the composer has the keyboard back");
}

#[test]
fn a_sidebar_rows_submenu_comes_out_on_right_and_goes_on_left() {
    let mut rt = shown(chat());
    let (x, y) = rt.find(&format!("c-{DESIGN_REVIEW}")).expect("the row");
    secondary(&mut rt, x, y);
    assert_eq!(focused_label(&rt).as_deref(), Some("Move to section"));
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Move to section"));
    key(&mut rt, Key::Right);
    let menu = rt.state.ui.layers.sidebar_menu.clone().expect("the menu");
    assert_eq!(menu.open, Some(teams_rune::SubMenu::Sections), "out");
    assert_eq!(lit(&rt).as_deref(), Some("Pinned"), "the keyboard in it, on the chat's own section");
    key(&mut rt, Key::Down);
    assert_ne!(lit(&rt).as_deref(), Some("Pinned"), "Down walks the submenu");
    key(&mut rt, Key::Left);
    assert_eq!(rt.state.ui.layers.sidebar_menu.as_ref().and_then(|m| m.open), None, "Left puts it away");
    assert_eq!(lit(&rt).as_deref(), Some("Move to section"), "the keyboard back on its row");
    // Enter brings it out too. Escape returns to the parent menu first.
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.ui.layers.sidebar_menu.as_ref().and_then(|m| m.open), Some(teams_rune::SubMenu::Sections));
    assert_eq!(lit(&rt).as_deref(), Some("Pinned"));
    key(&mut rt, Key::Escape);
    assert_eq!(rt.state.ui.layers.sidebar_menu.as_ref().and_then(|m| m.open), None);
    assert_eq!(focused_label(&rt).as_deref(), Some("Move to section"));
    key(&mut rt, Key::Escape);
    assert_eq!(rt.state.ui.layers.top(), None, "Escape closes the menu");

    // A plain row: Down to Mark as unread, Enter. Held offline.
    secondary(&mut rt, x, y);
    down_to(&mut rt, "Mute", 6);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.ui.layers.top(), None);
    assert_eq!(notice(&rt), Held::Offline.notice("Muting a chat"));
}

#[test]
fn my_presences_status_is_set_from_the_keyboard() {
    let mut rt = shown(chat());
    tap(&mut rt, "me-avatar");
    settle(&mut rt);
    assert!(rt.state.ui.layers.presence_menu.is_some());
    assert_eq!(focused(&rt).and_then(|e| e.key).as_deref(), Some("presence-status"));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Right);
    assert_eq!(rt.state.ui.layers.presence_menu.as_ref().and_then(|m| m.sub), Some(teams_rune::PresenceSub::Status));
    assert!(focused(&rt).and_then(|e| e.key).is_some_and(|k| k.starts_with("presence-choice-")), "the keyboard in the statuses");
    down_to(&mut rt, "Busy", 8);
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.presence_menu.is_none());
    assert_eq!(notice(&rt), Held::Offline.notice("Setting your status"));
}

/// While the status message is typed its field has the keyboard, and
/// rune gives a highlight row no focus from the pointer then; the menu's
/// rows, and a submenu's, light under the pointer all the same, as the
/// GPUI app's do, the field keeping the keyboard.
#[test]
fn my_presences_rows_light_under_the_pointer_while_its_status_message_is_typed() {
    let mut rt = shown(chat());
    tap(&mut rt, "me-avatar");
    settle(&mut rt);
    tap(&mut rt, "presence-note");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.presence_menu.as_ref().map(|m| m.editing), Some(true));
    assert!(rt.state.ui.menus.status_note.focused, "the field has the keyboard");
    let over = |rt: &mut Runtime<Teams>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        rt.pointer_move(x, y);
        settle(rt);
    };
    over(&mut rt, "presence-sign-out");
    assert!(element(&rt, "presence-sign-out").hover > 0.0, "Sign out lit under the pointer");
    assert!(rt.state.ui.menus.status_note.focused, "the field keeps the keyboard");
    // The status row brings its submenu out and is held lit while it is.
    over(&mut rt, "presence-status");
    assert_eq!(rt.state.ui.layers.presence_menu.as_ref().and_then(|m| m.sub), Some(teams_rune::PresenceSub::Status));
    assert_eq!(element(&rt, "presence-status").fill, Look::current().kit.c.hover, "held lit");
    assert!(rt.state.ui.menus.status_note.focused, "the field keeps the keyboard");
    over(&mut rt, "presence-choice-Busy");
    assert!(element(&rt, "presence-choice-Busy").hover > 0.0, "a status lit under the pointer");
    assert!(rt.state.ui.menus.status_note.focused, "the field keeps the keyboard");
}

#[test]
fn a_groups_members_are_walked_and_one_removed_from_the_keyboard() {
    let mut rt = shown(chat());
    members_menu(&mut rt);
    settle(&mut rt);
    assert!(rt.state.ui.layers.members_menu.is_some());
    // My own row does nothing, so it is no stop (parity M21): the
    // keyboard starts on the first member who can be removed.
    assert_eq!(focused(&rt).and_then(|e| e.key).as_deref(), Some("member-fx-lena"));
    down_to(&mut rt, "Felix Calder", 6);
    assert!(rt.find("member-remove-fx-sam").is_none());
    // Enter on a member shows their remove button, the next stop down.
    key(&mut rt, Key::Enter);
    assert!(rt.find("member-remove-fx-sam").is_some());
    key(&mut rt, Key::Down);
    assert_eq!(focused(&rt).and_then(|e| e.key).as_deref(), Some("member-remove-fx-sam"));
    assert!(focused(&rt).is_some_and(|e| e.focus_visible));
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.members_menu.is_none());
    assert_eq!(notice(&rt), Held::Offline.notice("Removing someone from a chat"));
    // Leave asks twice, from the keyboard too.
    members_menu(&mut rt);
    settle(&mut rt);
    down_to(&mut rt, "Leave", 10);
    key(&mut rt, Key::Enter);
    assert_eq!(lit(&rt).as_deref(), Some("Leave the chat? Click again"));
    key(&mut rt, Key::Enter);
    assert_eq!(notice(&rt), Held::Offline.notice("Leaving a chat"));
}

#[cfg(feature = "calls")]
#[test]
fn the_call_bars_device_menu_takes_the_keyboard_once_reached_and_leaves_it_else() {
    let (s, call) = testing::calls::call_of(2);
    let mut rt = shown(s);
    tap(&mut rt, "call-mic-more");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("devices"));
    let menu = element(&rt, "call-devices").path;
    // Not a modal: nothing has the keyboard for it, and a row is lit under
    // the pointer without taking it.
    assert!(focused(&rt).is_none_or(|e| !e.path.starts_with(&menu)));
    let (x, y) = rt.find("call-dev-Microphone-fx-usb-mic").expect("a microphone");
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert!(element(&rt, "call-dev-Microphone-fx-usb-mic").hover > 0.0, "lit under the pointer");
    assert!(focused(&rt).is_none_or(|e| !e.path.starts_with(&menu)), "the pointer takes no keyboard");
    // Tab reaches its rows; Down walks them; Enter chooses.
    let mut reached = false;
    for _ in 0..80 {
        key(&mut rt, Key::Tab);
        if focused(&rt).is_some_and(|e| e.path.starts_with(&format!("{menu}/"))) {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the menu");
    assert!(focused(&rt).is_some_and(|e| e.focus_visible), "its ring shows");
    let first = focused(&rt).and_then(|e| e.key);
    key(&mut rt, Key::Down);
    assert_ne!(focused(&rt).and_then(|e| e.key), first, "Down walks it");
    for _ in 0..8 {
        if focused(&rt).and_then(|e| e.key).as_deref() == Some("call-dev-Microphone-fx-usb-mic") {
            break;
        }
        key(&mut rt, Key::Down);
    }
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.call_popover(), None);
    assert_eq!(call.asked().last(), Some(&teams_rune::call::link::Asked::Devices(Some("fx-usb-mic".into()), None)));
}
