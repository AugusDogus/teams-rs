//! The calendar's events as the GPUI app draws them, offline over the
//! invented fixtures: a card reads top down (its title, then its time,
//! then its place) with its calendar's colour down its leading edge;
//! events side by side give the start alone and leave the organizer's
//! picture to the sheet, as does an event a shared calendar organizes
//! itself and any card in a week's narrow column; what has ended stands
//! back; a cancelled event is struck through over no fill;
//! the all-day bars take their calendar's colour without its name; and
//! the month leads each day with the user's own calendar, a timed event
//! its colour's dot and start, an all-day one a bar.

use rune::{Color, ElementInfo, Runtime};
use teams_model::calendar::CalView;
use teams_rune::Teams;
use teams_rune::look::Look;
use teams_rune::testing::{self, calendar as fx, element, settle};

fn runtime(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn shown(view: CalView) -> Runtime<Teams> {
    runtime(fx::shown(view))
}

/// The fixtures' calendar in `view` with `change` made to the user's own
/// events.
fn shown_with(view: CalView, change: impl FnOnce(&mut Vec<teams_model::EventVm>)) -> Runtime<Teams> {
    let mut s = fx::shown(view);
    change(&mut s.m.write().calendar.own);
    s.merge_events();
    runtime(s)
}

/// What is drawn inside the element keyed `key`.
fn inside(rt: &Runtime<Teams>, key: &str) -> Vec<ElementInfo> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).collect()
}

fn texts(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    inside(rt, key).into_iter().filter_map(|e| e.text).collect()
}

/// The organizers' pictures drawn inside the element keyed `key`: their
/// 16 point discs (a picture, or its initials until one comes).
fn faces(rt: &Runtime<Teams>, key: &str) -> usize {
    inside(rt, key).into_iter().filter(|e| (e.rect[2] - 16.0).abs() < 0.5 && (e.rect[3] - 16.0).abs() < 0.5).count()
}

/// `c` is `hue` at opacity `a`.
fn is(c: Color, hue: Color, a: f32) -> bool {
    (c.r - hue.r).abs() < 0.01 && (c.g - hue.g).abs() < 0.01 && (c.b - hue.b).abs() < 0.01 && (c.a - a).abs() < 0.01
}

#[test]
fn a_card_reads_top_down_with_its_calendars_colour_down_its_edge() {
    let rt = shown_with(CalView::WorkWeek, |own| {
        if let Some(e) = own.iter_mut().find(|e| e.id == "fx-ev-planning") {
            e.location = "Room Aurora".to_owned();
            e.response = Some("Accepted".to_owned());
        }
    });
    let t = Look::current();
    let card = element(&rt, "evb-fx-ev-planning");
    let (title, time, place) = (element(&rt, "evb-fx-ev-planning-title"), element(&rt, "evb-fx-ev-planning-time"), element(&rt, "evb-fx-ev-planning-place"));
    assert!(title.rect[1] < time.rect[1] && time.rect[1] < place.rect[1], "title {:?}, time {:?}, place {:?}", title.rect, time.rect, place.rect);
    assert_eq!(time.text.as_deref(), Some("3:00 – 4:00 PM"), "its time under its title, the range in a column to itself");
    assert_eq!(place.text.as_deref(), Some("Room Aurora"));
    assert!(time.rect[1] < card.rect[1] + 30.0, "near the top, not along the bottom: {:?} in {:?}", time.rect, card.rect);
    // In a week's column the width is the meeting's name's: the
    // organizer's picture is left to its sheet.
    assert_eq!(faces(&rt, "evb-fx-ev-planning"), 0);
    // The calendar's colour down the leading edge, over a tinted fill.
    let edge = element(&rt, "evb-fx-ev-planning-edge");
    assert!((edge.rect[0] - card.rect[0]).abs() < 0.5 && (edge.rect[2] - 3.0).abs() < 0.5 && (edge.rect[3] - card.rect[3]).abs() < 0.5, "edge {:?}, card {:?}", edge.rect, card.rect);
    assert!(is(edge.fill, t.accent, 1.0), "the user's own calendar's colour: {:?}", edge.fill);
    assert!(is(card.fill, t.accent, 0.18), "{:?}", card.fill);
    // What has ended stands back: its edge in the quiet ink, its ground fainter.
    assert!(is(element(&rt, "evb-fx-ev-deploy-edge").fill, t.tertiary, 0.5));
    assert!(is(element(&rt, "evb-fx-ev-deploy").fill, t.success, 0.18 * 0.35), "a shared calendar's, in its own colour");

    // A day's column has the room: an hour's card there has the picture.
    let rt = shown(CalView::Day);
    assert_eq!(faces(&rt, "evb-fx-ev-pairing"), 1, "the organizer's picture beside its time");
}

#[test]
fn events_side_by_side_give_the_start_alone_and_leave_the_picture_to_the_flyout() {
    let rt = shown(CalView::WorkWeek);
    // Monday's two overlapping events, each half a column.
    assert_eq!(element(&rt, "evb-fx-ev-review-time").text.as_deref(), Some("10:00 AM"));
    assert_eq!(faces(&rt, "evb-fx-ev-review"), 0, "no organizer's picture side by side");
    // An event its shared calendar organizes (a department's PTO) has no
    // picture either.
    assert_eq!(faces(&rt, "evb-fx-ev-deploy"), 0);
    // A short card in a work week has its start beside its title.
    assert!(texts(&rt, "evb-fx-ev-standup").iter().any(|t| t == "9:00"), "{:?}", texts(&rt, "evb-fx-ev-standup"));

    // A full week's column has room for the two times under the title
    // (never one cut short), but not for the start beside a strip's name.
    let rt = shown(CalView::Week);
    assert_eq!(element(&rt, "evb-fx-ev-pairing-time").text.as_deref(), Some("10:00 – 10:45"));
    assert!(!texts(&rt, "evb-fx-ev-standup").iter().any(|t| t == "9:00"), "{:?}", texts(&rt, "evb-fx-ev-standup"));
}

#[test]
fn a_cancelled_event_is_struck_through_over_no_fill() {
    let rt = shown_with(CalView::WorkWeek, |own| {
        if let Some(e) = own.iter_mut().find(|e| e.id == "fx-ev-conference") {
            e.cancelled = true;
        }
    });
    let t = Look::current();
    // The fixtures' lunch talk was called off.
    let card = element(&rt, "evb-fx-ev-lunch");
    assert!(card.fill.a < 0.01, "no fill: {:?}", card.fill);
    assert!(is(element(&rt, "evb-fx-ev-lunch-edge").fill, t.accent, 0.4), "a fainter edge");
    assert_eq!(element(&rt, "evb-fx-ev-lunch-title").text_color, Some(t.tertiary));
    assert_eq!(element(&rt, "evb-fx-ev-pairing-title").text_color, Some(t.text), "one not cancelled, and still on");
    // An all-day one over a faint fill.
    let chip = element(&rt, "eva-fx-ev-conference-0");
    assert!(is(chip.fill, t.accent, 0.06), "{:?}", chip.fill);
    assert!(is(element(&rt, "eva-fx-ev-offsite-3").fill, t.accent, 0.18));

    // And so in the month.
    let rt = shown_with(CalView::Month, |own| {
        if let Some(e) = own.iter_mut().find(|e| e.id == "fx-ev-planning") {
            e.cancelled = true;
        }
    });
    let row = inside(&rt, "evm-fx-ev-planning-2026-10-29");
    let title = row.iter().find(|e| e.text.as_deref() == Some("Planning")).map(|e| e.text_color);
    assert_eq!(title, Some(Some(t.tertiary)));
}

#[test]
fn the_all_day_bars_take_their_calendars_colour_without_its_name() {
    let rt = shown(CalView::WorkWeek);
    let t = Look::current();
    let holiday = element(&rt, "eva-fx-ev-holiday-4");
    assert_eq!((holiday.role, holiday.label.as_deref()), ("button", Some("Holiday")));
    assert!(is(holiday.fill, t.success, 0.18), "the shared calendar's colour: {:?}", holiday.fill);
    assert!(is(element(&rt, "eva-fx-ev-holiday-4-edge").fill, t.success, 1.0));
    assert_eq!(texts(&rt, "eva-fx-ev-holiday-4"), ["Holiday"], "without the calendar's name after it");
    // One begun before the week has its mark there, not the edge.
    assert!(rt.find("eva-fx-ev-conference-0-edge").is_none());
    assert_eq!(texts(&rt, "eva-fx-ev-conference-0").first().map(String::as_str), Some("‹"));
}

#[test]
fn the_month_leads_each_day_with_the_users_own_calendar() {
    let rt = shown(CalView::Month);
    let t = Look::current();
    // Friday: the user's offsite (all day) and demo (at four), the shared
    // calendar's holiday last, though it starts before the demo.
    let y = |id: &str| element(&rt, &format!("evm-{id}-2026-10-30")).rect[1];
    assert!(y("fx-ev-offsite") < y("fx-ev-demo") && y("fx-ev-demo") < y("fx-ev-holiday"), "{} {} {}", y("fx-ev-offsite"), y("fx-ev-demo"), y("fx-ev-holiday"));
    // A timed event its colour's dot and start, an all-day one a bar.
    assert_eq!(element(&rt, "evm-fx-ev-demo-2026-10-30").role, "button");
    let demo = inside(&rt, "evm-fx-ev-demo-2026-10-30");
    assert!(demo.iter().any(|e| (e.rect[2] - 6.0).abs() < 0.5 && (e.rect[3] - 6.0).abs() < 0.5 && is(e.fill, t.accent, 1.0)), "its dot");
    assert!(demo.iter().any(|e| e.text.as_deref() == Some("4:00")), "its start");
    assert!(element(&rt, "evm-fx-ev-demo-2026-10-30").fill.a < 0.01);
    assert!(is(element(&rt, "evm-fx-ev-holiday-2026-10-30").fill, t.success, 0.18));
    assert!(is(element(&rt, "evm-fx-ev-offsite-2026-10-30").fill, t.accent, 0.18));
}
