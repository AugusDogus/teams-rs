//! The calendar over invented fixtures, offline: its views and arrows, the
//! time grid's layout (lanes, the all-day band, the working hours, the now
//! line on the poll clock), the month, the flyout and dialog with Escape,
//! the Calendars menu, and the gestures. Every change the calendar asks
//! for (an answer, a move, a delete) is held here, as an observer's is:
//! a notice, nothing changed, nothing sent.

use chrono::{NaiveDate, NaiveDateTime, Timelike};
use rune::{Key, Mods, Runtime};
use teams_model::AppView;
use teams_model::calendar::{CalView, HOUR_H, lay_out_lanes, timed_hours};
use teams_rune::testing::{self, calendar as fx, keys, settle, tap, tap_label};
use teams_rune::{Layer, Teams};

fn shown(view: CalView) -> Runtime<Teams> {
    let mut rt = testing::runtime(fx::shown(view));
    settle(&mut rt);
    rt
}

fn rect(rt: &Runtime<Teams>, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("no element keyed {key}")).0
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, d).unwrap_or_default()
}

fn at(day: NaiveDate, h: u32, m: u32) -> NaiveDateTime {
    day.and_hms_opt(h, m, 0).unwrap_or_default()
}

fn title(rt: &Runtime<Teams>) -> String {
    testing::element(rt, "chat-title").text.unwrap_or_default()
}

fn escape(rt: &mut Runtime<Teams>) {
    testing::press(rt, Key::Escape, Mods::default());
    settle(rt);
}

fn start_of(rt: &Runtime<Teams>, id: &str) -> Option<NaiveDateTime> {
    rt.state.m.read().calendar.events.iter().find(|e| e.id == id).and_then(|e| e.start).map(|s| s.naive_local())
}

#[test]
fn the_calendar_shows_the_work_week_and_switches_views_from_its_control() {
    let mut rt = shown(CalView::WorkWeek);
    assert_eq!(keys(&rt, "cal-day-").len(), 5);
    assert_eq!(title(&rt), "Oct 26 – 30");
    tap_label(&mut rt, "radio", "Week");
    settle(&mut rt);
    assert_eq!(keys(&rt, "cal-day-").len(), 7, "Sunday to Saturday");
    assert_eq!(title(&rt), "Oct 25 – 31");
    tap_label(&mut rt, "radio", "Day");
    settle(&mut rt);
    assert_eq!(keys(&rt, "cal-day-").len(), 1);
    assert_eq!(title(&rt), "Wed, Oct 28");
    let asked = rt.state.m.read().calendar.load_gen;
    tap_label(&mut rt, "radio", "Month");
    settle(&mut rt);
    assert!(keys(&rt, "cal-day-").is_empty());
    assert_eq!(keys(&rt, "cal-cell-").len(), 35, "the five weeks October has days in");
    assert_eq!(title(&rt), "October");
    // A view change asks for its days again.
    assert!(rt.state.m.read().calendar.load_gen > asked);
    assert_eq!(rt.state.m.read().calendar.cache.shown(), Some(CalView::Month.range(day(28))));
}

#[test]
fn ctrl_4_opens_the_calendar_on_the_morning() {
    let mut s = testing::fixtures();
    s.m.write().me = testing::fixture_me();
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let mods = super::PRIMARY;
    testing::press(&mut rt, Key::Command('4'), mods);
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Calendar);
    let body = rect(&rt, "cal-body");
    let gutter = rect(&rt, "cal-gutter");
    // (With nothing timed on its days, from 8, its label whole.)
    assert!((body[1] - gutter[1] - (8.0 * HOUR_H - 10.0)).abs() < 1.0, "8 AM at the body's top: gutter {gutter:?}, body {body:?}");
}

#[test]
fn the_arrows_and_today_walk_the_days_shown() {
    let mut rt = shown(CalView::WorkWeek);
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    assert_eq!(title(&rt), "Nov 2 – 6");
    tap(&mut rt, "cal-prev");
    tap(&mut rt, "cal-prev");
    settle(&mut rt);
    assert_eq!(title(&rt), "Oct 19 – 23");
    tap(&mut rt, "cal-today");
    settle(&mut rt);
    assert_eq!(title(&rt), "Oct 26 – 30");
    tap_label(&mut rt, "radio", "Month");
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    assert_eq!(title(&rt), "November");
    // The sidebar's month walks without moving the grid; a day there opens it.
    tap(&mut rt, "mini-next");
    settle(&mut rt);
    assert_eq!(testing::element(&rt, "mini-title").text.as_deref(), Some("December 2026"));
    let day = testing::element(&rt, "mini-2026-12-09");
    assert_eq!(day.role, "button");
    assert_eq!(day.label.as_deref(), Some("Wednesday, December 9, 2026"));
    assert!(!day.focusable, "the mini month adds no Tab stops");
    tap(&mut rt, "mini-2026-12-09");
    settle(&mut rt);
    assert_eq!(title(&rt), "December");
    assert_eq!(rt.state.ui.cal.anchor, NaiveDate::from_ymd_opt(2026, 12, 9).unwrap_or_default());
}

#[test]
fn overlapping_events_share_their_column_as_lay_out_lanes_places_them() {
    // A day's column has the width for Wednesday's three side by side.
    let rt = shown(CalView::Day);
    let cols = rect(&rt, "cal-cols");
    let colw = cols[2];
    let wed = day(28);
    // The model's placement of Wednesday's events, which the cards follow.
    let on_day = rt.state.events_on(wed);
    let on_day: Vec<&teams_model::EventVm> = on_day.iter().collect();
    let placed = lay_out_lanes(&timed_hours(&on_day, wed));
    let customer = ["fx-ev-customer", "fx-ev-office", "fx-ev-interview"];
    for (lane, lanes, (sf, _, e)) in &placed {
        let (lane_left, lane_w) = (*lane as f32 / *lanes as f32, 1.0 / *lanes as f32);
        let r = rect(&rt, &format!("evb-{}", e.id));
        assert!((r[0] - (cols[0] + colw * lane_left + 3.0)).abs() < 1.0, "{} left {r:?}", e.id);
        assert!((r[2] - (colw * lane_w - 6.0)).abs() < 1.0, "{} width {r:?}", e.id);
        assert!((r[1] - (cols[1] + sf * HOUR_H + 1.5)).abs() < 1.0, "{} top {r:?}", e.id);
        if customer.contains(&e.id.as_str()) {
            assert_eq!(*lanes, 3, "{} is one of three side by side", e.id);
        } else {
            assert_eq!(*lanes, 1, "{} has its column to itself", e.id);
        }
    }
    let lanes: Vec<usize> = customer.iter().filter_map(|id| placed.iter().find(|(_, _, (_, _, e))| e.id == *id).map(|(l, _, _)| *l)).collect();
    assert_eq!(lanes, [0, 1, 2]);
    // In a work week Monday's review and roadmap overlap, each half a
    // column; lunch after them is full width.
    let rt = shown(CalView::WorkWeek);
    let colw = rect(&rt, "cal-cols")[2] / 5.0;
    let (review, roadmap, lunch) = (rect(&rt, "evb-fx-ev-review"), rect(&rt, "evb-fx-ev-roadmap"), rect(&rt, "evb-fx-ev-lunch"));
    assert!((review[2] - roadmap[2]).abs() < 0.5 && roadmap[0] > review[0] + review[2]);
    assert!((lunch[2] - (colw - 6.0)).abs() < 1.0);
}

#[test]
fn the_all_day_band_lays_bars_across_their_days_and_folds_past_six_lanes() {
    let mut rt = shown(CalView::WorkWeek);
    // The conference began the Friday before: a bar from Monday with no
    // edge of its own there; the offsite runs on past Friday.
    let cols = rect(&rt, "cal-cols");
    let colw = cols[2] / 5.0;
    let conference = rect(&rt, "eva-fx-ev-conference-0");
    assert!((conference[2] - (2.0 * colw - 4.0)).abs() < 1.0, "Monday and Tuesday: {conference:?}");
    let offsite = rect(&rt, "eva-fx-ev-offsite-3");
    assert!((offsite[0] - (cols[0] + 3.0 * colw + 2.0)).abs() < 1.0);
    assert!(keys(&rt, "allday-more-").is_empty());
    let mut s = fx::shown(CalView::WorkWeek);
    fx::calendar_folded(&mut s);
    rt = testing::runtime(s);
    settle(&mut rt);
    let more = keys(&rt, "allday-more-");
    assert_eq!(more.len(), 5, "a +N cell per day");
    assert!(rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|t| t.starts_with('+'))));
    tap(&mut rt, "allday-gutter");
    settle(&mut rt);
    assert!(rt.state.ui.cal.allday_expanded);
    assert!(keys(&rt, "allday-more-").is_empty(), "every lane shows");
}

#[test]
fn the_hours_outside_the_working_week_are_hatched() {
    let mut rt = shown(CalView::WorkWeek);
    assert_eq!(keys(&rt, "cal-off-").len(), 10, "before 8 and after 5 on each weekday");
    let morning = rect(&rt, "cal-off-0-0");
    assert!((morning[3] - 8.0 * HOUR_H).abs() < 0.5);
    tap_label(&mut rt, "radio", "Week");
    settle(&mut rt);
    let off = keys(&rt, "cal-off-");
    assert_eq!(off.len(), 12, "and all of Saturday and Sunday");
    assert!((rect(&rt, "cal-off-0-0")[3] - 24.0 * HOUR_H).abs() < 0.5, "Sunday whole");
}

#[test]
fn the_month_lists_what_a_day_has_lines_for_then_how_many_more() {
    let rt = shown(CalView::Month);
    assert!(rt.find("cal-cell-2026-09-27").is_some(), "from the Sunday before the first");
    assert!(rt.find("cal-cell-2026-10-31").is_some() && rt.find("cal-cell-2026-11-01").is_none(), "the weeks October has days in");
    // The default window's cells have five lines: Wednesday's five fit.
    assert_eq!(keys(&rt, "evm-").iter().filter(|k| k.ends_with("2026-10-28") && !k.ends_with("-mark") && !k.ends_with("-start")).count(), 5);
    assert!(rt.find("cal-mmore-2026-10-28").is_none());
    // The offsite is on each of its days.
    assert!(rt.find("evm-fx-ev-offsite-2026-10-31").is_some());
    let faint = rt.presented("cal-cell-2026-09-27").map(|(_, o)| o).unwrap_or(1.0);
    assert!(faint < 0.5, "a day outside the month is faint: {faint}");
    // A short window's have two, and the rest are counted beside the date.
    let mut rt = testing::runtime_sized(fx::shown(CalView::Month), (1100.0, 420.0));
    settle(&mut rt);
    let rows: Vec<String> = keys(&rt, "evm-").into_iter().filter(|k| k.ends_with("2026-10-28")).collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    let date = testing::element(&rt, "cal-mday-2026-10-28");
    assert_eq!(date.label.as_deref(), Some("Wednesday, October 28, 2026"));
    assert!(!date.focusable, "month dates stay out of the Tab order");
    let button = testing::element(&rt, "cal-mmore-2026-10-28");
    assert_eq!(button.role, "button");
    assert_eq!(button.label.as_deref(), Some("+3 more"));
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&button.path) && e.text.as_deref() == Some("+3 more")));
    let (date, more) = (rect(&rt, "cal-mday-2026-10-28"), rect(&rt, "cal-mmore-2026-10-28"));
    assert!(more[0] > date[0] + date[2] && (more[1] + more[3] / 2.0 - date[1] - date[3] / 2.0).abs() < 3.0, "beside the date, taking no line from a name: {date:?} {more:?}");
    tap(&mut rt, "cal-mmore-2026-10-28");
    settle(&mut rt);
    assert_eq!(rt.state.ui.cal.view, CalView::Day);
    assert_eq!(rt.state.ui.cal.anchor, day(28));
}

#[test]
fn the_now_line_moves_on_the_poll_clock() {
    let mut rt = shown(CalView::WorkWeek);
    let y0 = rect(&rt, "cal-now")[1];
    let cols = rect(&rt, "cal-cols");
    assert!((y0 - (cols[1] + (10.0 + 20.0 / 60.0) * HOUR_H)).abs() < 1.0, "10:20");
    let pill = |rt: &Runtime<Teams>| testing::element(rt, "cal-now-pill").path;
    let pill_text = |rt: &Runtime<Teams>| {
        let p = pill(rt);
        rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{p}/")) && e.text.is_some()).and_then(|e| e.text)
    };
    assert_eq!(pill_text(&rt).as_deref(), Some("10:20"), "the time alone, on the line's own colour");
    for _ in 0..60 * 3 {
        rt.frame(1.0);
    }
    settle(&mut rt);
    let y1 = rect(&rt, "cal-now")[1];
    assert!((y1 - y0 - 3.0 * HOUR_H / 60.0).abs() < 0.2, "three minutes on: {y0} to {y1}");
    assert_eq!(pill_text(&rt).as_deref(), Some("10:23"));
    assert_eq!(rt.state.ui.cal.now.minute(), 23);
}

#[test]
fn a_press_opens_the_sheet_beside_its_card_and_escape_closes_it() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| {
        s.on_event_detail(Ok(fx::customer_detail()));
    });
    tap(&mut rt, "evb-fx-ev-customer");
    settle(&mut rt);
    let sheet = rt.state.ui.layers.event_modal.clone().expect("the sheet");
    assert_eq!(sheet.event.id, "fx-ev-customer");
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::EventModal));
    let card = rect(&rt, "evb-fx-ev-customer");
    let panel = rect(&rt, "event-sheet");
    // Wednesday's column hasn't the room on the side of the days after
    // it: against the card's other edge, level with its top, inside the window.
    assert!((panel[0] + panel[2] - (card[0] - 3.0 - 6.0)).abs() < 1.5, "against the card's edge: card {card:?}, sheet {panel:?}");
    assert!(panel[1] >= 8.0 && panel[1] + panel[3] <= 760.0 - 7.5, "inside the window: {panel:?}");
    assert_eq!(testing::element(&rt, "ev-dlg-title").text.as_deref(), Some("Customer call"));
    assert!(rt.find("ev-dlg-join").is_some() && rt.find("ev-dlg-chat").is_some());
    // The card it is about is the one the keyboard is on, ringed.
    assert_eq!(rt.state.ui.cal.focus.as_deref(), Some("fx-ev-customer"));
    assert!(rt.find("evb-fx-ev-customer-ring").is_some());
    escape(&mut rt);
    assert!(rt.state.ui.layers.event_modal.is_none());
    assert_eq!(rt.state.ui.layers.top(), None);
    assert_eq!(rt.state.ui.cal.focus.as_deref(), Some("fx-ev-customer"), "closing its sheet leaves the arrows where they were");
}

#[test]
fn a_double_press_opens_the_event_and_escape_closes_it() {
    let mut rt = shown(CalView::WorkWeek);
    let (x, y) = rt.find("evb-fx-ev-planning").expect("the planning card");
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    // The first press opened its sheet; the second, beside it within the
    // double click's time, leaves it open.
    let modal = rt.state.ui.layers.event_modal.clone().expect("the sheet");
    assert_eq!(modal.event.id, "fx-ev-planning");
    assert_eq!(testing::element(&rt, "ev-dlg-title").text.as_deref(), Some("Planning"));
    assert_eq!(testing::element(&rt, "ev-dlg-answer").text.as_deref(), Some("You declined"));
    assert_eq!(testing::element(&rt, "ev-dlg-attendees-loading").label.as_deref(), Some("Loading attendees"));
    escape(&mut rt);
    assert!(rt.state.ui.layers.event_modal.is_none());
    // A press beside the sheet once that time has passed closes it.
    tap(&mut rt, "evb-fx-ev-planning");
    assert!(rt.state.ui.layers.event_modal.is_some());
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_modal.is_none(), "a press beside it closes it");
}

#[test]
fn an_answer_to_an_invitation_is_held_and_changes_nothing() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| {
        let e = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-planning").cloned().expect("planning");
        s.open_event(e);
    });
    settle(&mut rt);
    tap(&mut rt, "ev-dlg-rsvp-Accept");
    settle(&mut rt);
    let notice = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(notice.starts_with("Answering an invitation wasn't sent") && notice.contains("nothing changed"), "{notice}");
    assert_eq!(rt.state.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-planning").and_then(|e| e.response.clone()).as_deref(), Some("Declined"));
    assert!(rt.state.m.read().calendar.responding.is_empty(), "nothing is on its way");
}

#[test]
fn carrying_one_of_ours_shows_where_it_goes_then_is_held_and_snaps_back() {
    let mut rt = shown(CalView::WorkWeek);
    let before = rect(&rt, "evb-fx-ev-pairing");
    let (x, y) = rt.find("evb-fx-ev-pairing").expect("pairing");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    for step in 1..=8 {
        rt.pointer_move(x, y + step as f32 * HOUR_H / 4.0);
        rt.frame(1.0 / 60.0);
    }
    let carried = rect(&rt, "evb-fx-ev-pairing");
    assert!((carried[1] - before[1] - 2.0 * HOUR_H).abs() < 1.0, "two hours on: {before:?} to {carried:?}");
    let (_, flying_start, _) = rt.state.ui.cal.drag.as_ref().and_then(|d| d.in_flight()).map(|(id, a, b)| (id.to_owned(), a, b)).expect("in flight");
    assert_eq!(flying_start, at(day(28), 12, 0));
    rt.pointer_up(x, y + 2.0 * HOUR_H);
    settle(&mut rt);
    let notice = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(notice.starts_with("Moving an event wasn't sent"), "{notice}");
    assert_eq!(start_of(&rt, "fx-ev-pairing"), Some(at(day(28), 10, 0)), "it stayed");
    assert!((rect(&rt, "evb-fx-ev-pairing")[1] - before[1]).abs() < 1.0, "and is drawn there again");
    assert!(rt.state.ui.layers.event_modal.is_none(), "the release opened nothing");
    // Its bottom edge stretches it, and is held the same way.
    let (gx, gy) = rt.find("evg-b-fx-ev-pairing").expect("the bottom grip");
    rt.pointer_move(gx, gy);
    rt.pointer_down(gx, gy);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(gx, gy + HOUR_H);
    rt.frame(1.0 / 60.0);
    let stretched = rect(&rt, "evb-fx-ev-pairing");
    assert!((stretched[3] - before[3] - HOUR_H).abs() < 1.0, "an hour longer: {stretched:?}");
    rt.pointer_up(gx, gy + HOUR_H);
    settle(&mut rt);
    assert!(rt.state.notice_text().unwrap_or_default().starts_with("Changing an event's time wasn't sent"));
    assert!((rect(&rt, "evb-fx-ev-pairing")[3] - before[3]).abs() < 1.0);
    // The next press on an event is a press: no press followed the grip's
    // release to take the stretch's mark.
    tap(&mut rt, "evb-fx-ev-customer");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|f| f.event.id.as_str()), Some("fx-ev-customer"), "the first press after a stretch opens its sheet");
    escape(&mut rt);
    // A carry let go with the pointer off its card (out past the columns,
    // over the hours, where the card stays put) has no press after it
    // either.
    let cols = rect(&rt, "cal-cols");
    let (x, y) = rt.find("evb-fx-ev-pairing").expect("pairing");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    for step in 1..=4 {
        rt.pointer_move(x, y + step as f32 * HOUR_H / 4.0);
        rt.frame(1.0 / 60.0);
    }
    let off = cols[0] - 20.0;
    rt.pointer_move(off, y + HOUR_H);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(off, y + HOUR_H);
    settle(&mut rt);
    assert!(rt.state.notice_text().unwrap_or_default().starts_with("Moving an event wasn't sent"));
    tap(&mut rt, "evb-fx-ev-customer");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|f| f.event.id.as_str()), Some("fx-ev-customer"), "the first press after a carry let go elsewhere opens its sheet");
}

#[test]
fn a_press_whose_pointer_trembles_opens_the_event_and_moves_nothing() {
    let mut rt = shown(CalView::WorkWeek);
    let [x, top, w, _] = rect(&rt, "evb-fx-ev-pairing");
    // Right above where the minute under the pointer rounds to the next quarter.
    let (x, y) = (x + w / 2.0, top + HOUR_H * 3.0 / 8.0 - 0.5);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x, y + 1.0);
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x, y + 1.0);
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), None, "nothing was moved");
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|f| f.event.id.as_str()), Some("fx-ev-pairing"));
}

#[test]
fn a_meeting_someone_else_organised_doesnt_move() {
    let mut rt = shown(CalView::WorkWeek);
    let before = rect(&rt, "evb-fx-ev-customer");
    let (x, y) = rt.find("evb-fx-ev-customer").expect("customer");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x, y + HOUR_H);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.ui.cal.drag.is_none());
    assert!((rect(&rt, "evb-fx-ev-customer")[1] - before[1]).abs() < 0.5);
    assert!(rt.find("evg-b-fx-ev-customer").is_none(), "no grips");
    rt.pointer_up(x, y + HOUR_H);
}

#[test]
fn blocking_out_empty_time_opens_a_new_event_for_it() {
    let mut rt = shown(CalView::WorkWeek);
    let cols = rect(&rt, "cal-cols");
    let colw = cols[2] / 5.0;
    // Thursday at 11:00, to 12:30.
    let x = cols[0] + 3.5 * colw;
    let y = cols[1] + 11.0 * HOUR_H + 2.0;
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x, y + 1.5 * HOUR_H);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("cal-blocking").is_some(), "the window being blocked out");
    rt.pointer_up(x, y + 1.5 * HOUR_H);
    settle(&mut rt);
    let draft = rt.state.new_event_draft().expect("the new event's form");
    assert_eq!((draft.start, draft.end), (at(day(29), 11, 0), at(day(29), 12, 30)));
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::NewEventForm));
    let slot = rect(&rt, "cal-draft-slot");
    let form = rect(&rt, "new-event-dialog");
    assert!(form[0] + form[2] <= slot[0], "the form flips to the left of the Thursday slot");
}

#[test]
fn the_compact_event_form_fits_beside_or_above_its_slot() {
    let open = |size, day, hour| {
        let mut rt = testing::runtime_sized(fx::shown(CalView::WorkWeek), size);
        settle(&mut rt);
        rt.update(|s, _| {
            let start = at(day, hour, 0);
            s.open_compact_event(start, start + chrono::Duration::minutes(30));
        });
        settle(&mut rt);
        let slot = rect(&rt, "cal-draft-slot");
        let form = rect(&rt, "new-event-dialog");
        assert!(form[0] >= 0.0 && form[0] + form[2] <= size.0, "{size:?} {slot:?} {form:?}");
        assert!(form[1] >= 0.0 && form[1] + form[3] <= size.1, "{size:?} {slot:?} {form:?}");
        (slot, form)
    };

    let (slot, form) = open((1100.0, 760.0), day(26), 14);
    assert!(form[0] >= slot[0] + slot[2], "room on the right: {slot:?} {form:?}");

    let (slot, form) = open((720.0, 480.0), day(26), 10);
    assert!(form[1] + form[3] <= slot[1] || form[1] >= slot[1] + slot[3],
        "narrow window: {slot:?} {form:?}");
}

#[test]
fn an_empty_slot_opens_a_compact_form_on_a_double_click() {
    let mut rt = shown(CalView::WorkWeek);
    let [left, top, width, _] = rect(&rt, "cal-cols");
    let (x, y) = (left + width * 0.5, top + 11.0 * HOUR_H + 3.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.new_event_draft().is_none());

    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(rt.find("new-event-compact").is_some());
    assert_eq!(rt.state.new_event_draft().map(|d| (d.start, d.end)), Some((at(day(28), 11, 0), at(day(28), 11, 30))));

    rt.pointer_move(x + 30.0, y + 45.0);
    rt.pointer_down(x + 30.0, y + 45.0);
    rt.pointer_up(x + 30.0, y + 45.0);
    settle(&mut rt);
    assert!(rt.state.new_event_draft().is_none(), "an outside click dismisses the untitled form");
}

#[test]
fn the_compact_form_edits_its_draft_before_expanding() {
    use teams_model::new_event::EventPicker;

    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| s.open_compact_event(at(day(28), 10, 0), at(day(28), 10, 30)));
    settle(&mut rt);
    assert!(rt.find("dialog-title").is_none());
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Overlaps Pairing")));
    for (key, which) in [("quick-day", EventPicker::StartDate), ("quick-start", EventPicker::StartTime), ("quick-end", EventPicker::EndTime)] {
        tap(&mut rt, key);
        settle(&mut rt);
        assert_eq!(rt.state.new_event_draft().and_then(|d| d.picker.as_ref().map(|p| p.0)), Some(which));
        testing::press(&mut rt, Key::Escape, Mods::default());
        settle(&mut rt);
    }

    tap(&mut rt, "quick-online");
    assert!(rt.state.new_event_draft().is_some_and(|d| !d.online));
    tap(&mut rt, "ev-expand");
    settle(&mut rt);
    assert!(rt.find("dialog-title").is_some());
    assert!(rt.state.new_event_draft().is_some_and(|d| !d.online && d.start == at(day(28), 10, 0)));
}

#[test]
fn the_calendars_menu_ticks_shared_calendars_for_this_window_only() {
    let mut rt = shown(CalView::WorkWeek);
    let file = rt.state.svc.cache.read("prefs.json").ok().flatten();
    tap(&mut rt, "cal-list");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::CalendarsMenu));
    let generation = rt.state.m.read().calendar.load_gen;
    tap_label(&mut rt, "menuitemcheckbox", "Holidays");
    settle(&mut rt);
    assert!(rt.state.m.read().prefs.shown_calendars.contains(&"fx-cal-hol".to_owned()));
    assert_eq!(rt.state.svc.cache.read("prefs.json").ok().flatten(), file, "an offline window's prefs.json as read, never written");
    assert_eq!(rt.state.m.read().calendar.load_gen, generation + 1, "the days load again");
    // The default calendar can't be unticked.
    tap_label(&mut rt, "menuitemcheckbox", "Calendar");
    assert_eq!(rt.state.m.read().calendar.load_gen, generation + 1);
    escape(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None);
}

#[test]
fn one_of_ours_has_a_menu_whose_delete_is_held() {
    let mut rt = shown(CalView::WorkWeek);
    let (x, y) = rt.find("evb-fx-ev-pairing").expect("pairing");
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::EventMenu));
    // Deleting asks once more (parity K1): the first press arms the row.
    tap_label(&mut rt, "menuitem", "Delete event");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::EventMenu), "still open, asking");
    tap_label(&mut rt, "menuitem", "Delete it? Click again");
    settle(&mut rt);
    assert!(rt.state.notice_text().unwrap_or_default().starts_with("Deleting an event wasn't sent"));
    assert!(start_of(&rt, "fx-ev-pairing").is_some(), "still on the calendar");
    // Someone else's has no menu.
    let (x, y) = rt.find("evb-fx-ev-customer").expect("customer");
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_menu.is_none());
}

#[test]
fn join_says_this_copy_doesnt_join_yet_and_never_hands_the_link_to_the_browser() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update_if(|s, _| s.on_event_detail(Ok(fx::customer_detail())));
    tap(&mut rt, "evb-fx-ev-customer");
    settle(&mut rt);
    tap(&mut rt, "ev-dlg-join");
    settle(&mut rt);
    let held = teams_rune::Held::Offline.notice("Joining a meeting");
    assert!(rt.take_url_requests().is_empty(), "no browser");
    assert_eq!(rt.state.notice_text(), Some(held.as_str()));
    assert!(rt.state.ui.layers.event_modal.is_none(), "the sheet closes, as the GPUI app's Join closes it");
}

fn open_event(rt: &mut Runtime<Teams>, id: &'static str) {
    rt.update(move |s, _| {
        let e = s.m.read().calendar.events.iter().find(|e| e.id == id).cloned().unwrap_or_else(|| panic!("no event {id}"));
        s.open_event(e);
    });
    settle(rt);
}

#[test]
fn the_sheet_is_as_tall_as_what_it_says_and_a_long_invitation_scrolls_in_it() {
    let mut rt = testing::runtime_sized(fx::shown(CalView::WorkWeek), (1200.0, 900.0));
    settle(&mut rt);
    // Nothing in its invitation and its attendees not read: a short sheet.
    open_event(&mut rt, "fx-ev-pairing");
    let short = rect(&rt, "event-sheet");
    assert!((short[2] - 460.0).abs() < 0.5 && short[3] < 360.0, "sized to what it says: {short:?}");
    escape(&mut rt);
    // A long invitation scrolls within its own height, the sheet inside
    // the window.
    let paragraphs: String = (1..=60).map(|i| format!("<p>Agenda item {i}.</p>")).collect();
    let detail: teams_core::api::models::GraphEvent =
        serde_json::from_value(serde_json::json!({ "id": "fx-ev-customer", "subject": "Customer call", "body": { "contentType": "html", "content": paragraphs } })).unwrap_or_default();
    rt.update_if(|s, _| s.on_event_detail(Ok(detail)));
    open_event(&mut rt, "fx-ev-customer");
    let tall = rect(&rt, "event-sheet");
    let body = rect(&rt, "ev-dlg-body");
    assert!((body[3] - 340.0).abs() < 1.0, "the invitation at its own cap: {body:?}");
    assert!(tall[1] >= 8.0 && tall[1] + tall[3] <= 900.0 - 7.5 && body[1] + body[3] <= tall[1] + tall[3], "inside the sheet, inside the window: {body:?} in {tall:?}");
    // In a short window the sheet stops at the window's height less its
    // margins, and what is under its head scrolls.
    let mut rt = testing::runtime_sized(fx::shown(CalView::WorkWeek), (1200.0, 420.0));
    settle(&mut rt);
    let paragraphs: String = (1..=60).map(|i| format!("<p>Agenda item {i}.</p>")).collect();
    let detail: teams_core::api::models::GraphEvent =
        serde_json::from_value(serde_json::json!({ "id": "fx-ev-customer", "subject": "Customer call", "body": { "contentType": "html", "content": paragraphs } })).unwrap_or_default();
    rt.update_if(|s, _| s.on_event_detail(Ok(detail)));
    open_event(&mut rt, "fx-ev-customer");
    let sheet = rect(&rt, "event-sheet");
    assert!(sheet[3] <= 420.0 - 32.0 + 0.5 && sheet[1] >= 8.0 && sheet[1] + sheet[3] <= 420.0 - 7.5, "{sheet:?}");
}

#[test]
fn a_meeting_s_join_and_chat_are_offered_in_its_sheet() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| {
        s.on_event_detail(Ok(fx::customer_detail()));
        let e = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned().expect("customer");
        s.open_event(e);
    });
    settle(&mut rt);
    for key in ["ev-dlg-join", "ev-dlg-chat", "ev-dlg-copy"] {
        assert!(rt.find(key).is_some(), "{key}");
    }
    // (Joining is the button's: the invitation doesn't repeat it.)
    let sheet = format!("{}/", testing::element(&rt, "event-sheet").path);
    assert!(!rt.elements().iter().any(|e| e.path.starts_with(&sheet) && e.text.as_deref().is_some_and(|text| text.contains("meetup-join"))));
    // Who else is coming is a line that unfolds to the list.
    tap(&mut rt, "ev-dlg-attendees");
    settle(&mut rt);
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    for want in ["Accepted: 2", "Tentative: 1", "Didn't respond: 1", "Optional"] {
        assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
    }
    // Chat opens the meeting's chat in the chat view.
    tap(&mut rt, "ev-dlg-chat");
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Chat);
    assert_eq!(rt.state.open_id(teams_rune::Pane::Main).as_deref(), Some("19:meeting_fx-customer@thread.v2"));
    assert!(rt.state.ui.layers.event_modal.is_none());
}

#[test]
#[cfg(feature = "calls")]
fn offline_meeting_line_opens_the_recording_for_that_thread_and_time() -> std::io::Result<()> {
    use teams_core::api::models::{Message, MessagesPage};
    use teams_rune::Pane;

    const CHAT: &str = "19:meeting_fx-customer@thread.v2";
    // Every recording has the same title. The newest two belong to another
    // occurrence and another chat. A transcript alone opens no audio device.
    let root = tempfile::tempdir()?;
    for (id, thread, started) in [
        ("later", CHAT, "2026-10-29T13:00:00Z"),
        ("other", testing::DESIGN_REVIEW, "2026-10-28T13:03:00Z"),
        ("match", CHAT, "2026-10-28T13:01:00Z"),
    ] {
        let dir = root.path().join(id);
        std::fs::create_dir(&dir)?;
        let meta = serde_json::json!({"title": "Customer call", "thread": thread, "started": started, "me": "Theo Hartley"});
        std::fs::write(dir.join("meta.json"), meta.to_string())?;
    }
    std::fs::write(root.path().join("match/transcript.vtt"), "WEBVTT\n\n00:00:00.000 --> 00:00:02.000\n<v Theo Hartley>Review the rollout.\n\n")?;

    let mut s = testing::fixtures();
    fx::event_modal(&mut s);
    s.ui.recordings.root = root.path().to_owned();
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    tap(&mut rt, "ev-dlg-chat");
    let ended = Message {
        id: "1793196000000".into(),
        messagetype: Some("Event/Call".into()),
        composetime: Some("2026-10-28T14:00:00Z".into()),
        content: Some("<callId>fx-customer</callId><ended/><duration>3600</duration>".into()),
        ..Default::default()
    };
    rt.update_if(|s, _| s.on_page(Pane::Main, CHAT, false, Ok(MessagesPage { messages: vec![ended], sync_state: None, backward_link: None })));
    settle(&mut rt);
    tap(&mut rt, "call-recording");
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Recordings);
    assert_eq!(rt.state.ui.recordings.open.as_deref(), Some("match"));
    assert!(rt.find("rec-cue-0").is_some());
    assert!(rt.elements().iter().any(|e| e.text.as_deref() == Some("Review the rollout.")));
    Ok(())
}

#[test]
fn todays_weekday_is_written_in_the_accents_ink_not_its_fill() {
    // OpenCode's accent fill is a deep blue that reads at 3:1 on its dark
    // ground; its ink (`text_accent`) is the lighter blue.
    let rt = shown(CalView::WorkWeek);
    let t = teams_rune::look::Look::current();
    assert_ne!(t.accent, t.accent_text);
    let days = testing::element(&rt, "cal-days");
    let inks: Vec<rune::Color> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", days.path)) && e.text.is_some()).filter_map(|e| e.text_color).collect();
    assert!(inks.contains(&t.accent_text), "today's name in the accent's ink");
    assert!(!inks.contains(&t.accent), "no day's words in the accent's fill");
}

#[test]
fn a_narrow_event_sheet_fits_the_window_and_confirms_copying_the_link() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::event_modal(&mut s);
    let mut rt = testing::runtime_sized(s, (432.0, 640.0));
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    settle(&mut rt);
    let [left, _, width, _] = rect(&rt, "event-sheet");
    assert!(left >= 8.0 && left + width <= 424.0);
    for key in ["ev-dlg-join", "ev-dlg-close", "ev-dlg-rsvp-Decline", "ev-dlg-copy"] {
        let [x, _, w, _] = rect(&rt, key);
        assert!(x >= left && x + w <= left + width, "{key}");
    }
    rt.update(|_, tx| tx.scroll_into_view("ev-dlg-copy"));
    settle(&mut rt);
    tap(&mut rt, "ev-dlg-copy");
    let modal = rt.state.ui.layers.event_modal.as_ref().expect("event stays open");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), modal.event.join_url.as_deref());
    assert_eq!(testing::element(&rt, "ev-dlg-copy").label.as_deref(), Some("Copied"));
}

#[test]
fn an_event_opened_again_is_read_again() {
    let mut s = fx::shown(CalView::WorkWeek);
    s.on_event_detail(Ok(fx::customer_detail()));
    let e = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned().expect("event");
    s.open_event(e);
    assert!(s.m.read().calendar.details_asked.contains("fx-ev-customer"));
}
