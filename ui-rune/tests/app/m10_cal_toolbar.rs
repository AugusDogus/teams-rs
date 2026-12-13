//! The calendar's top bar and its days as the GPUI app draws them since
//! 5a99b0f and f2c70b1, offline over the invented fixtures: Today and the
//! arrows lead, ahead of the title, so a title of another width never
//! moves them; the views, New and Calendars sit at the bar's right, the
//! space between moving the window; today's header cell is tinted under a
//! bar in the accent with its date a filled circle, its column and its
//! strip of the all-day band tinted, and the dates of days gone by dimmed.

use rune::{Color, ElementInfo, Runtime};
use teams_model::calendar::CalView;
use teams_rune::Teams;
use teams_rune::look::Look;
use teams_rune::testing::{self, calendar as fx, element, settle, tap, tap_label};

fn shown(view: CalView) -> Runtime<Teams> {
    let mut rt = testing::runtime_sized(fx::shown(view), (1280.0, 800.0));
    settle(&mut rt);
    rt
}

fn rect(rt: &Runtime<Teams>, key: &str) -> [f32; 4] {
    element(rt, key).rect
}

/// The text drawn inside the element keyed `key`.
fn text_in(rt: &Runtime<Teams>, key: &str) -> ElementInfo {
    let path = element(rt, key).path;
    rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{path}/")) && e.text.is_some()).unwrap_or_else(|| panic!("no text in {key}"))
}

/// `c` is `hue` at opacity `a`.
fn is(c: Color, hue: Color, a: f32) -> bool {
    (c.r - hue.r).abs() < 0.01 && (c.g - hue.g).abs() < 0.01 && (c.b - hue.b).abs() < 0.01 && (c.a - a).abs() < 0.01
}

#[test]
fn today_and_the_arrows_lead_and_a_title_of_another_width_never_moves_them() {
    let mut rt = shown(CalView::WorkWeek);
    let controls = ["cal-today", "cal-prev", "cal-next", "cal-views", "cal-new", "cal-list"];
    let at = |rt: &Runtime<Teams>| controls.map(|k| rect(rt, k));
    let first = at(&rt);
    let title = rect(&rt, "chat-title");
    let [today, prev, next, views, new, list] = first;
    assert!(today[0] < prev[0] && prev[0] < next[0] && next[0] + next[2] <= title[0], "Today and the arrows ahead of the title: {first:?}, title {title:?}");
    // The views, New and Calendars at the right, past the space that moves
    // the window.
    assert!(views[0] > title[0] + title[2] + 40.0 && views[0] < new[0] && new[0] < list[0], "{first:?}, title {title:?}");
    // The kit's toolbar band, padded 12 points at its ends.
    let bar = rect(&rt, "toolbar");
    let right = if cfg!(target_os = "linux") { rect(&rt, "window-controls")[0] } else { bar[0] + bar[2] };
    assert!(list[0] + list[2] <= right, "Calendars sits before the caption controls");

    // Another week, then the month: the titles' widths differ, the controls
    // stay where they are.
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Nov 2 – 6, 2026"));
    assert_ne!(rect(&rt, "chat-title")[2], title[2]);
    assert_eq!(at(&rt), first);
    tap_label(&mut rt, "radio", "Month");
    settle(&mut rt);
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("November 2026"));
    assert_eq!(at(&rt), first);
}

#[test]
fn calendar_controls_leave_room_for_the_date_and_arrows() {
    for width in [960.0, 1100.0, 1140.0, 1280.0, 1320.0] {
        let mut rt = testing::runtime_sized(fx::shown(CalView::Week), (width, 760.0));
        settle(&mut rt);
        let next = rect(&rt, "cal-next");
        let date = rect(&rt, "chat-title");
        let controls = rect(&rt, "cal-controls");
        assert!(next[0] + next[2] <= date[0] && date[0] + date[2] <= controls[0], "{width}: {next:?} {date:?} {controls:?}");
        assert!(date[2] > 0.0 && !element(&rt, "chat-title").text_cut, "the whole week at {width}: {date:?}");
        if rt.find("cal-views").is_none() {
            tap(&mut rt, "cal-list");
            settle(&mut rt);
            tap(&mut rt, "calendar-view-Month");
            settle(&mut rt);
            assert_eq!(rt.state.ui.cal.view, CalView::Month);
        }
    }
}

#[test]
fn the_three_day_view_pages_in_three_day_steps() {
    let mut rt = shown(CalView::Day);
    tap_label(&mut rt, "radio", "3 days");
    settle(&mut rt);
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Oct 28 – 30, 2026"));
    assert!(rt.find("cal-day-2").is_some());
    assert!(rt.find("cal-day-3").is_none());
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Oct 31 – Nov 2, 2026"));
}

#[test]
fn calendar_find_goes_to_a_date_and_can_start_a_named_event() {
    let mut rt = shown(CalView::Day);
    tap(&mut rt, "cal-find-open");
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Text("tomorrow".to_owned()), rune::Mods::default());
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    assert!(rt.find("calendar-find-input").is_none());
    assert_eq!(element(&rt, "chat-title").text.as_deref(), Some("Thu, Oct 29, 2026"));
    tap(&mut rt, "cal-find-open");
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Text("Design sync tomorrow 1pm".to_owned()), rune::Mods::default());
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    let draft = rt.state.new_event_draft().expect("the event form");
    assert_eq!(draft.start.to_string(), "2026-10-29 13:00:00");
    assert_eq!(rt.state.ui.new_event.title.text, "Design sync");
    assert!(rt.find("new-event-compact").is_some());
    tap(&mut rt, "ev-expand");
    settle(&mut rt);
    assert!(rt.find("new-event-compact").is_none());
    assert_eq!(rt.state.ui.new_event.title.text, "Design sync");
    assert_eq!(rt.state.new_event_draft().expect("expanded form").start.to_string(), "2026-10-29 13:00:00");
}

#[test]
fn calendar_find_expands_recurring_results_without_opening_the_meeting() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| fx::recurring_pairing(s));
    tap(&mut rt, "cal-find-open");
    rt.update(|s, _| s.set_calendar_find_text("pairing"));
    settle(&mut rt);
    assert!(rt.find("calendar-hit-1").is_none());
    tap(&mut rt, "calendar-series-0");
    settle(&mut rt);
    assert!(rt.find("calendar-hit-1").is_some());
    assert!(rt.state.ui.layers.event_modal.is_none());
    testing::press(&mut rt, rune::Key::Down, rune::Mods::default());
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_modal.is_some());
    assert_eq!(rt.state.ui.cal.anchor.to_string(), "2026-11-04");
}

#[test]
fn arrow_keys_focus_events_and_enter_opens_one() {
    let mut rt = shown(CalView::WorkWeek);
    testing::press(&mut rt, rune::Key::Down, rune::Mods::default());
    let first = rt.state.ui.cal.focus.clone().expect("an event has focus");
    testing::press(&mut rt, rune::Key::Down, rune::Mods::default());
    let next = rt.state.ui.cal.focus.as_deref().expect("another event has focus");
    assert_ne!(first, next);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_modal.is_some());
}

#[test]
fn today_is_marked_and_the_days_gone_by_are_dimmed() {
    let rt = shown(CalView::WorkWeek);
    let t = Look::current();
    // Monday to Friday, the fixtures' today a Wednesday.
    // Today is its date's filled circle and the now line, no tint or bar
    // besides: the events keep the colour.
    assert!(element(&rt, "cal-day-2").fill.a < 0.01 && rt.find("cal-today-bar").is_none());
    assert!(is(element(&rt, "cal-date-2").fill, t.accent, 1.0), "its date a filled circle");
    assert_eq!(text_in(&rt, "cal-date-2").text_color, Some(Color::WHITE));
    assert_eq!(text_in(&rt, "cal-date-0").text_color, Some(t.tertiary), "Monday has gone by");
    assert_eq!(text_in(&rt, "cal-date-1").text_color, Some(t.tertiary));
    assert_eq!(text_in(&rt, "cal-date-3").text_color, Some(t.text), "Thursday is to come");
    // No tint down its column or its strip of the all-day band; the now
    // line crosses it alone.
    assert!(rt.find("cal-today-col").is_none() && rt.find("allday-today").is_none());
    let cols = rect(&rt, "cal-cols");
    let now = rect(&rt, "cal-now");
    assert!((now[0] - (cols[0] + 2.0 * cols[2] / 5.0)).abs() < 1.0 && (now[2] - cols[2] / 5.0).abs() < 1.0, "{now:?} in {cols:?}");

    // The month's today is a filled circle too.
    let rt = shown(CalView::Month);
    assert!(is(element(&rt, "cal-mday-2026-10-28").fill, t.accent, 1.0));
    assert_eq!(text_in(&rt, "cal-mday-2026-10-28").text_color, Some(Color::WHITE));
    assert!(element(&rt, "cal-mday-2026-10-29").fill.a < 0.01);
}
