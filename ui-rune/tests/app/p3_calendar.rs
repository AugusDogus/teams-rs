//! The calendar's and the new event's parity with the GPUI app, offline
//! on the calendar's fixtures: the form and its date picker read the wall
//! clock as they open; the dialog's "Join the meeting now" is underlined;
//! a press in the form puts the attendee suggestions away; the sheet's
//! double click (on its panel, or a second press near the first) opens
//! the dialog and nothing else does; the invitation's links have the link
//! menu and a location link stays selectable; the link menu's Open link
//! goes to the browser; and the reminders setting says what it does.

use chrono::{NaiveDate, NaiveDateTime};
use rune::Runtime;
use teams_model::AppView;
use teams_model::calendar::CalView;
use teams_model::new_event::EventPicker;
use teams_rune::testing::{self, calendar as fx, element, settle, tap};
use teams_rune::{Layer, SettingsPage, Teams, Wall};

fn at(d: u32, h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 10, d).and_then(|d| d.and_hms_opt(h, m, 0)).unwrap_or_default()
}

fn shown(view: CalView) -> Runtime<Teams> {
    let mut rt = testing::runtime(fx::shown(view));
    settle(&mut rt);
    rt
}

/// The wall clock at `now` from here on.
fn wall_at(rt: &mut Runtime<Teams>, now: NaiveDateTime) {
    rt.update(|s, _| {
        let from = s.ui.clock.now();
        s.ui.cal.wall = Wall::Fixed { at: now, from };
    });
}

/// Whether what is drawn for the element keyed `key` has a ring.
fn ringed(rt: &Runtime<Teams>, key: &str) -> bool {
    let [x, y, w, h] = element(rt, key).rect;
    let inside = |r: [f32; 4]| r[0] >= x - 1.0 && r[1] >= y - 1.0 && r[0] + r[2] <= x + w + 1.0 && r[1] + r[3] <= y + h + 1.0;
    let drawn: Vec<_> = crate::window_paint(rt).filter(|i| inside(i.rect)).collect();
    let ring = drawn.iter().any(|i| i.params[0] > 0.0 && i.border[3] > 0.0);
    if !ring {
        eprintln!("{key} at {:?}: {:?}", [x, y, w, h], drawn.iter().map(|i| (i.rect, i.params, i.border)).collect::<Vec<_>>());
    }
    ring
}

#[test]
fn the_form_opens_on_the_wall_clocks_next_half_hour_with_the_calendar_away() {
    let mut rt = shown(CalView::WorkWeek);
    // The calendar's clock stands still away from it.
    rt.update(|s, _| s.show_view(AppView::Chat));
    settle(&mut rt);
    wall_at(&mut rt, at(28, 13, 5));
    rt.update(|s, _| s.open_new_event());
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!((draft.start, draft.end), (at(28, 13, 30), at(28, 14, 0)), "1:05 now: the next half hour");
}

#[test]
fn the_date_picker_rings_today_as_it_opens() {
    let mut rt = shown(CalView::WorkWeek);
    tap(&mut rt, "cal-new");
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().map(|d| d.start), Some(at(28, 10, 30)));
    // Midnight passes with the form open; the picker opens after it.
    wall_at(&mut rt, at(29, 0, 20));
    rt.update(|s, _| s.open_event_picker(EventPicker::StartDate, "ev-preview-day"));
    settle(&mut rt);
    assert!(ringed(&rt, "ev-day-2026-10-29"), "today, the 29th, ringed");
    assert!(!ringed(&rt, "ev-day-2026-10-28"), "the start's day is lit, not ringed");
}

#[test]
fn a_press_elsewhere_in_the_form_puts_the_suggestions_away() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event_suggest(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_picker.is_some(), "suggested");
    // The form's toolbar, in the space between its buttons (the title
    // bar is the kit dialog's own now).
    let (x, y) = rt.find("ev-toolbar-space").unwrap_or_else(|| panic!("no toolbar space"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_picker.is_none(), "put away");
    assert!(rt.state.ui.layers.new_event_form.as_ref().is_some_and(|f| f.draft.picker.is_none()), "the form stays, no picker opened");
}

/// A press and its release at (x, y), and the frame after.
fn click(rt: &mut Runtime<Teams>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}

#[test]
fn pressing_one_event_then_another_closes_the_sheet_and_opens_neither() {
    let mut rt = shown(CalView::WorkWeek);
    tap(&mut rt, "evb-fx-ev-customer");
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|f| f.event.id.as_str()), Some("fx-ev-customer"));
    // Within a double click's time, but on the planning card, which the
    // sheet's backdrop is over.
    let (x, y) = rt.find("evb-fx-ev-planning").expect("the planning card");
    click(&mut rt, x, y);
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_modal.is_none(), "closed, and the planning's not opened by the press that closed it");
}

#[test]
fn a_press_on_the_sheet_keeps_it() {
    let mut rt = shown(CalView::WorkWeek);
    tap(&mut rt, "evb-fx-ev-customer");
    settle(&mut rt);
    // The sheet's own head, beside its title.
    let [x, y, w, _] = element(&rt, "ev-dlg-head").rect;
    let (px, py) = (x + w / 2.0, y + 4.0);
    click(&mut rt, px, py);
    click(&mut rt, px, py);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|m| m.event.id.as_str()), Some("fx-ev-customer"), "a press, or two, on the sheet is its own");
}

#[test]
fn the_invitations_links_have_the_link_menu_whose_open_goes_to_the_browser() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::event_modal(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let link = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("The agenda")).expect("the invitation's link");
    // On its words, at the start of the line.
    let (x, y) = (link.rect[0] + 12.0, link.rect[1] + link.rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::LinkMenu));
    let _ = rt.take_url_requests();
    testing::tap_label(&mut rt, "menuitem", "Open link");
    settle(&mut rt);
    assert_eq!(rt.take_url_requests(), ["https://example.com/agenda"]);
    assert!(rt.state.ui.layers.link_menu.is_none());
}

#[test]
fn the_link_menus_open_hands_even_a_meeting_link_to_the_browser() {
    let mut rt = shown(CalView::WorkWeek);
    let meeting = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx%40thread.v2/0";
    rt.update(|s, _| s.open_link_menu(meeting, (400.0, 300.0)));
    settle(&mut rt);
    let _ = rt.take_url_requests();
    testing::tap_label(&mut rt, "menuitem", "Open link");
    settle(&mut rt);
    assert_eq!(rt.take_url_requests(), [meeting], "the browser, as the GPUI app's menu");
    assert!(!rt.state.call_shown(), "no pre-join screen");
}

#[test]
fn a_location_link_stays_selectable_and_keeps_its_menu() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::event_modal(&mut s);
    if let Some(m) = s.ui.layers.event_modal.as_mut() {
        m.event.location = "https://example.com/room".to_owned();
    }
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let [x, y, w, h] = element(&rt, "ev-where-dlg").rect;
    let line = crate::window_paint(&rt).find(|i| i.rect[0] >= x - 0.5 && i.rect[1] >= y && i.rect[1] + i.rect[3] <= y + h + 0.5 && i.rect[3] <= 2.5 && i.rect[2] > 40.0);
    assert!(line.is_some(), "underlined, as a link");
    // Dragged across from past its end (a press on the link itself is
    // the link's), its words are selected.
    rt.pointer_move(x + w - 2.0, y + h / 2.0);
    rt.pointer_down(x + w - 2.0, y + h / 2.0);
    for step in 1..=10 {
        rt.pointer_move(x + w - 2.0 - (w - 3.0) * step as f32 / 10.0, y + h / 2.0);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + 1.0, y + h / 2.0);
    settle(&mut rt);
    let selected = element(&rt, "ev-where-dlg").selected.unwrap_or_default();
    assert!(selected.contains("example.com"), "selected: {selected:?}");
    // A secondary press on it offers to open or copy it.
    rt.pointer_move(x + 12.0, y + h / 2.0);
    rt.secondary_down(x + 12.0, y + h / 2.0);
    rt.secondary_up(x + 12.0, y + h / 2.0);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.link_menu.as_ref().map(|m| m.url.as_str()), Some("https://example.com/room"));
}

#[test]
fn the_reminders_setting_says_it_is_a_card_in_the_stack() {
    let mut rt = testing::runtime(testing::fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::General));
    settle(&mut rt);
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    let line = texts.iter().find(|t| t.contains("reminder comes due")).expect("the reminders' line");
    assert!(line.contains("sidebar") && line.contains("Snooze") && line.contains("No desktop notification"), "{line}");
    assert!(!texts.iter().any(|t| t.starts_with("A desktop notification when a meeting")), "the GPUI app's stale words");
}

#[test]
fn the_new_events_description_grows_from_five_lines_to_twenty_then_scrolls() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    // The field's viewport, which auto_grow sizes: the parent of the text
    // input inside the kit's text area keyed `ev-body`.
    let height = |rt: &Runtime<Teams>| {
        let area = element(rt, "ev-body").path;
        let field = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{area}/")) && e.key.as_deref() == Some("input")).map(|e| e.path).unwrap_or_default();
        let viewport = field.rsplit_once('/').map(|(p, _)| p.to_owned()).unwrap_or_default();
        rt.elements().into_iter().find(|e| e.path == viewport).map_or(0.0, |e| e.rect[3])
    };
    let lines = |n: usize| (1..=n).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let empty = height(&rt);
    assert!(empty > 0.0);
    rt.update(|s, _| s.ui.new_event.body.replace_text(lines(3)));
    settle(&mut rt);
    assert!((height(&rt) - empty).abs() < 0.5, "three lines: still five tall");
    rt.update(|s, _| s.ui.new_event.body.replace_text(lines(10)));
    settle(&mut rt);
    assert!((height(&rt) - empty * 2.0).abs() < 1.0, "ten lines: ten tall, {} for {empty}", height(&rt));
    rt.update(|s, _| s.ui.new_event.body.replace_text(lines(40)));
    settle(&mut rt);
    assert!((height(&rt) - empty * 4.0).abs() < 1.0, "forty lines: twenty tall, {} for {empty}", height(&rt));
}

#[test]
fn a_meeting_chats_join_comes_with_the_time_while_the_calendar_is_away() {
    let (_, scene) = testing::scenes().iter().find(|(n, _)| *n == "parity-meeting-header").expect("scene");
    let mut s = testing::fixtures();
    scene(&mut s);
    let now = s.ui.cal.now;
    let local = |m: i64| (now + chrono::Duration::minutes(m)).and_local_timezone(chrono::Local).single();
    for e in s.m.write().calendar.events.iter_mut().filter(|e| e.id == "fx-ev-weekly-planning") {
        (e.start, e.end) = (local(60), local(90));
    }
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    assert!(rt.find("meeting-join-soon").is_none());
    wall_at(&mut rt, now + chrono::Duration::minutes(55));
    for _ in 0..61 { rt.frame(1.0); }
    assert!(rt.find("meeting-join-soon").is_some(), "five minutes off, and no Join");
}

#[test]
fn the_calendar_comes_back_on_today_and_asks_again() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| s.show_view(teams_model::AppView::Chat));
    let asked = rt.state.m.read().calendar.load_gen;
    let later = rt.state.ui.cal.now + chrono::Duration::days(7);
    wall_at(&mut rt, later);
    rt.update(|s, _| s.show_view(teams_model::AppView::Calendar));
    let (first, until) = rt.state.ui.cal.range();
    assert!((first..until).contains(&later.date()), "{first} to {until}");
    assert!(rt.state.m.read().calendar.load_gen > asked);
}
