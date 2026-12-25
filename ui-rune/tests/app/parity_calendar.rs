//! The calendar where it had fallen behind the GPUI app's (the parity
//! pass of 2026-12-10, items K9 to K16), offline over the invented
//! fixtures: the time grid's cards (Join on one that is on, the whole
//! name, time and answer under the pointer, the answer in words, meetings
//! at one time gathered into a block where their lanes would be too narrow
//! to read), the hours' height and its keys.

use rune::{Key, Mods, Runtime};
use teams_model::calendar::{CalView, HOUR_H};
use teams_rune::Teams;
use teams_rune::look::Look;
use teams_rune::testing::{self, calendar as fx, element, keys, settle, tap};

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

fn rect(rt: &Runtime<Teams>, key: &str) -> [f32; 4] {
    rt.presented(key).unwrap_or_else(|| panic!("no element keyed {key}")).0
}

fn text_of(rt: &Runtime<Teams>, key: &str) -> String {
    element(rt, key).text.unwrap_or_default()
}

/// What the element keyed `key` says once the pointer has rested on it,
/// its rows a line apart; the pointer is taken off it after. (Frames by
/// the clock: the grid's opening scroll is still fading its thumb, which
/// asks for frames a window at rest would count as never resting.)
fn tooltip(rt: &mut Runtime<Teams>, key: &str) -> Option<String> {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    for _ in 0..180 {
        rt.frame(1.0 / 60.0);
    }
    let tip = rt.help_tooltip().map(|(t, _)| t.replace('\u{1e}', "\n"));
    rt.pointer_move(2.0, 2.0);
    settle(rt);
    tip
}

/// The fixtures' pairing (on now, 10:00 to 10:45) as a meeting online.
fn pairing_online(own: &mut [teams_model::EventVm]) {
    if let Some(e) = own.iter_mut().find(|e| e.id == "fx-ev-pairing") {
        e.online = true;
        e.join_url = Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx-pairing%40thread.v2/0".to_owned());
    }
}

#[test]
fn a_meeting_that_is_on_has_join_on_its_card() {
    let mut rt = shown_with(CalView::WorkWeek, |own| pairing_online(own));
    // On now: Join. One that has ended, and one hours off, have none.
    assert!(rt.find("evj-fx-ev-pairing").is_some());
    assert_eq!(keys(&rt, "evj-"), ["evj-fx-ev-pairing"], "the standup has ended, the customer call is hours off");
    // Join and the time share the line under the name.
    let (join, time) = (rect(&rt, "evj-fx-ev-pairing"), rect(&rt, "evb-fx-ev-pairing-time"));
    assert!(join[0] < time[0] && (join[1] + join[3] / 2.0 - time[1] - time[3] / 2.0).abs() < 3.0, "join {join:?}, time {time:?}");
    assert_eq!(text_of(&rt, "evb-fx-ev-pairing-time"), "10:00 – 10:45", "whole beside the button, by its two times");
    // It is the way in, as the sheet's Join: this copy says why it doesn't
    // join, and the press is Join's alone (no sheet opens, nothing is carried).
    tap(&mut rt, "evj-fx-ev-pairing");
    settle(&mut rt);
    let held = teams_rune::Held::Offline.notice("Joining a meeting");
    assert_eq!(rt.state.notice_text(), Some(held.as_str()));
    assert!(rt.take_url_requests().is_empty(), "no browser");
    assert!(rt.state.ui.layers.event_flyout.is_none() && rt.state.ui.layers.event_modal.is_none());
    assert!(rt.state.ui.cal.drag.is_none());

    // Within five minutes of its start too: the customer call at 1:00,
    // seen at 12:56, a row of its conflict's block.
    let mut s = fx::shown(CalView::WorkWeek);
    s.ui.cal.now = fx::today().and_hms_opt(12, 56, 0).unwrap_or_default();
    let rt = runtime(s);
    assert_eq!(keys(&rt, "evj-"), ["evj-fx-ev-customer"]);

    // On one you declined it stands back, outlined.
    let rt = shown_with(CalView::Day, |own| {
        pairing_online(own);
        if let Some(e) = own.iter_mut().find(|e| e.id == "fx-ev-pairing") {
            e.response = Some("Declined".to_owned());
        }
    });
    assert!(element(&rt, "evj-fx-ev-pairing").fill.a < 0.01, "no fill on a declined meeting's Join");
}

#[test]
fn switching_clocks_refreshes_calendar_times_and_ranges() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, tx| s.flip(teams_rune::Toggle::Clock24, tx));
    settle(&mut rt);
    assert_eq!(tooltip(&mut rt, "evb-fx-ev-lunch").as_deref(), Some("Lunch talk\n12:00 – 13:00 · Canceled"));
    assert_eq!(teams_model::calendar::format_hour(0), "00:00");
    rt.update(|s, tx| s.flip(teams_rune::Toggle::Clock24, tx));
    settle(&mut rt);
    assert_eq!(tooltip(&mut rt, "evb-fx-ev-lunch").as_deref(), Some("Lunch talk\n12:00 – 1:00 PM · Canceled"));
}

#[test]
fn a_card_says_its_whole_name_time_and_answer_under_the_pointer() {
    let mut rt = shown(CalView::WorkWeek);
    assert_eq!(tooltip(&mut rt, "evb-fx-ev-pairing").as_deref(), Some("Pairing\n10:00 – 10:45 AM · Your meeting"));
    assert_eq!(tooltip(&mut rt, "evb-fx-ev-roadmap").as_deref(), Some("Roadmap sync\n10:30 – 11:30 AM · Tentative"));
    assert_eq!(tooltip(&mut rt, "evb-fx-ev-lunch").as_deref(), Some("Lunch talk\n12:00 – 1:00 PM · Canceled"));
    assert_eq!(tooltip(&mut rt, "evb-fx-ev-standup").as_deref(), Some("Standup\n9:00 – 9:15 AM · Accepted"));
    // Not in streamer mode, where a name isn't said.
    let mut s = fx::shown(CalView::WorkWeek);
    s.m.write().prefs.streamer_mode = true;
    let mut rt = runtime(s);
    assert_eq!(tooltip(&mut rt, "evb-fx-ev-pairing"), None);
}

#[test]
fn an_answer_still_owed_is_hollow_with_its_mark_and_said_in_words() {
    let rt = shown_with(CalView::Day, |own| {
        for e in own.iter_mut() {
            match e.id.as_str() {
                "fx-ev-pairing" => e.response = None,
                "fx-ev-customer" => e.response = Some("Declined".to_owned()),
                _ => {}
            }
        }
    });
    let t = Look::current();
    // Not answered: the page's ground inside a hairline, a ring in its
    // corner, and the answer in words after its time.
    let pairing = element(&rt, "evb-fx-ev-pairing");
    assert_eq!(pairing.fill, t.canvas);
    assert!(rt.find("evb-fx-ev-pairing-outline").is_some() && rt.find("evb-fx-ev-pairing-edge").is_none());
    assert!(rt.find("evb-fx-ev-pairing-mark").is_some());
    assert_eq!(text_of(&rt, "evb-fx-ev-pairing-time"), "10:00 – 10:45 AM · Not answered");
    // Tentative and declined say so too; one you declined stands back.
    assert_eq!(text_of(&rt, "evb-fx-ev-office-time"), "1:30 – 2:30 PM · Tentative");
    assert_eq!(text_of(&rt, "evb-fx-ev-customer-time"), "1:00 – 2:00 PM · Declined");
    assert_eq!(element(&rt, "evb-fx-ev-customer-title").text_color, Some(t.tertiary));
    // Accepted is a filled block with no mark and no word for it.
    assert!(rt.find("evb-fx-ev-interview-mark").is_none() && rt.find("evb-fx-ev-interview-outline").is_none());
    assert_eq!(text_of(&rt, "evb-fx-ev-interview-time"), "1:45 – 2:15 PM");
    // What has ended says its time alone, a step back.
    let standup = element(&rt, "evb-fx-ev-standup-title");
    assert_eq!(standup.text_color, Some(t.tertiary));
}

#[test]
fn meetings_at_one_time_stack_in_a_block_where_side_by_side_would_be_too_narrow() {
    // A work week's column has no room for three side by side: one block,
    // headed by how many they are and the time they take together, each
    // meeting a row with its own time.
    let rt = shown(CalView::WorkWeek);
    assert_eq!(text_of(&rt, "cal-conflict-2-0-head"), "3 meetings · 1–2:30");
    let block = rect(&rt, "cal-conflict-2-0");
    let rows: Vec<[f32; 4]> = ["fx-ev-customer", "fx-ev-office", "fx-ev-interview"].iter().map(|id| rect(&rt, &format!("evb-{id}"))).collect();
    for (n, row) in rows.iter().enumerate() {
        assert!(row[0] >= block[0] && row[0] + row[2] <= block[0] + block[2] + 0.5, "row {n} inside the block: {row:?} in {block:?}");
        assert!(row[1] > block[1] + 15.0 && row[1] + row[3] <= block[1] + block[3] + 0.5, "row {n} under its first line: {row:?} in {block:?}");
        assert!((row[2] - rows[0][2]).abs() < 0.5, "each the block's width");
    }
    assert!(rows[0][1] < rows[1][1] && rows[1][1] < rows[2][1], "in the order they start: {rows:?}");
    assert_eq!(text_of(&rt, "evb-fx-ev-customer-own-time"), "1–2");
    assert_eq!(text_of(&rt, "evb-fx-ev-interview-own-time"), "1:45–2:15");
    // A row keeps the mark of an answer still owed (it has no outline to be hollow).
    assert!(rt.find("evb-fx-ev-office-mark").is_some() && rt.find("evb-fx-ev-customer-mark").is_none());
    // Two side by side fit a work week's column: Monday's are cards, no block.
    assert!(keys(&rt, "cal-conflict-0-").is_empty());
    // And each has the conflict's colour along its top.
    let t = Look::current();
    assert_eq!(element(&rt, "evb-fx-ev-review-clash").fill, t.warning);
    assert!(rt.find("evb-fx-ev-roadmap-clash").is_some() && rt.find("evb-fx-ev-lunch-clash").is_none());

    // A day's column has the width: three cards side by side, no block.
    let rt = shown(CalView::Day);
    assert!(keys(&rt, "cal-conflict-").is_empty());
    assert!(rt.find("evb-fx-ev-customer-clash").is_some());
}

#[test]
fn a_cancelled_meeting_at_the_time_of_one_still_on_takes_no_room_from_it() {
    let rt = shown_with(CalView::WorkWeek, |own| {
        if let Some(e) = own.iter_mut().find(|e| e.id == "fx-ev-roadmap") {
            e.cancelled = true;
        }
    });
    // Monday's review has the column to itself, and no conflict's colour.
    assert!(rt.find("evb-fx-ev-roadmap").is_none(), "set aside: the review's sheet names it");
    let colw = rect(&rt, "cal-cols")[2] / 5.0;
    assert!((rect(&rt, "evb-fx-ev-review")[2] - (colw - 6.0)).abs() < 1.0);
    assert!(rt.find("evb-fx-ev-review-clash").is_none());
    // One with the time to itself keeps its card.
    assert!(rt.find("evb-fx-ev-lunch").is_some());
}

#[test]
fn ctrl_shift_comma_and_full_stop_change_the_hours_height_and_zero_resets_it() {
    let mut rt = shown(CalView::WorkWeek);
    let mods = Mods { ctrl: true, shift: true, ..Mods::default() };
    let hours = |rt: &Runtime<Teams>| rect(rt, "cal-gutter")[3] / 24.0;
    assert!((hours(&rt) - HOUR_H).abs() < 0.01 && HOUR_H == 76.0, "as it comes");
    // The time at the grid's top stays there.
    let top_hour = |rt: &Runtime<Teams>| (rect(rt, "cal-body")[1] - rect(rt, "cal-gutter")[1]) / hours(rt);
    let before = top_hour(&rt);
    testing::press(&mut rt, Key::Command('.'), mods);
    settle(&mut rt);
    assert!((hours(&rt) - 92.0).abs() < 0.01, "a step taller: {}", hours(&rt));
    assert!((top_hour(&rt) - before).abs() < 0.02, "{before} then {}", top_hour(&rt));
    testing::press(&mut rt, Key::Command('>'), mods);
    testing::press(&mut rt, Key::Command('>'), mods);
    settle(&mut rt);
    assert!((hours(&rt) - 112.0).abs() < 0.01, "and stops at the tallest");
    testing::press(&mut rt, Key::Command(')'), mods);
    settle(&mut rt);
    assert!((hours(&rt) - HOUR_H).abs() < 0.01, "0 resets it");
    for _ in 0..3 {
        testing::press(&mut rt, Key::Command(','), mods);
    }
    settle(&mut rt);
    assert!((hours(&rt) - 52.0).abs() < 0.01, "and stops at the shortest");
    // Kept as the GPUI app keeps it, in the field both read.
    assert_eq!(rt.state.m.read().prefs.calendar_hour_h, Some(52.0));
    // A card follows: an hour's meeting is an hour tall.
    let planning = rect(&rt, "evb-fx-ev-planning");
    assert!((planning[3] - (52.0 - 3.0)).abs() < 0.5, "{planning:?}");
    // Without Shift, Ctrl+, is Settings' and the hours stay.
    let mut rt = shown(CalView::WorkWeek);
    testing::press(&mut rt, Key::Command('.'), Mods { ctrl: true, ..Mods::default() });
    settle(&mut rt);
    assert!((hours(&rt) - HOUR_H).abs() < 0.01);
}

#[test]
fn a_month_marks_a_day_whose_meetings_share_a_time() {
    let mut rt = shown(CalView::Month);
    let t = Look::current();
    // Wednesday's three at one time, and Monday's two: a dot in the
    // conflict's colour beside the date, which says what it is.
    let (date, dot) = (rect(&rt, "cal-mday-2026-10-28"), element(&rt, "cal-mclash-2026-10-28"));
    assert_eq!(dot.fill, t.warning);
    assert!((dot.rect[2] - 7.0).abs() < 0.1 && dot.rect[0] > date[0] + date[2] && dot.rect[1] > date[1] && dot.rect[1] < date[1] + date[3], "beside the date: {date:?}, {:?}", dot.rect);
    assert_eq!(tooltip(&mut rt, "cal-mclash-2026-10-28").as_deref(), Some("Meetings here share a time"));
    assert!(rt.find("cal-mclash-2026-10-26").is_some());
    assert_eq!(keys(&rt, "cal-mclash-").len(), 2, "no other day");
    // Two groups on one day are counted.
    let mut rt = shown_with(CalView::Month, |own| {
        let (mut a, mut b) = (own[0].clone(), own[0].clone());
        for (e, id, from) in [(&mut a, "fx-a", 15), (&mut b, "fx-b", 15)] {
            e.id = id.to_owned();
            e.start = fx::today().and_hms_opt(from, 0, 0).and_then(|t| t.and_local_timezone(chrono::Local).single());
            e.end = fx::today().and_hms_opt(from + 1, 0, 0).and_then(|t| t.and_local_timezone(chrono::Local).single());
        }
        own.extend([a, b]);
    });
    assert_eq!(tooltip(&mut rt, "cal-mclash-2026-10-28").as_deref(), Some("2 groups of meetings here share a time"));
}

#[test]
fn a_month_shows_the_weeks_it_has_days_in() {
    // October 2026 has days in five weeks.
    let mut rt = shown(CalView::Month);
    assert_eq!(keys(&rt, "cal-cell-").len(), 35);
    let five = rect(&rt, "cal-cell-2026-10-28")[3];
    // August 2026 starts on a Saturday: six, each shorter.
    for _ in 0..2 {
        tap(&mut rt, "cal-prev");
    }
    settle(&mut rt);
    assert_eq!(keys(&rt, "cal-cell-").len(), 42);
    assert!(rt.find("cal-cell-2026-07-26").is_some() && rt.find("cal-cell-2026-09-05").is_some());
    assert!(rect(&rt, "cal-cell-2026-08-12")[3] < five - 10.0);
}

#[test]
fn a_months_row_is_its_mark_its_name_and_its_start_and_says_the_rest_under_the_pointer() {
    let mut rt = shown(CalView::Month);
    let t = Look::current();
    let inside = |rt: &Runtime<Teams>, key: &str| {
        let path = element(rt, key).path;
        rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).collect::<Vec<_>>()
    };
    // Its mark, then its name, then its start at the row's end.
    let (mark, start) = (rect(&rt, "evm-fx-ev-pairing-2026-10-28-mark"), rect(&rt, "evm-fx-ev-pairing-2026-10-28-start"));
    let name = inside(&rt, "evm-fx-ev-pairing-2026-10-28").into_iter().find(|e| e.text.as_deref() == Some("Pairing")).expect("its name");
    assert!(mark[0] < name.rect[0] && name.rect[0] < start[0], "mark {mark:?}, name {:?}, start {start:?}", name.rect);
    assert_eq!(text_of(&rt, "evm-fx-ev-pairing-2026-10-28-start"), "10:00");
    // A name that is whole without its start but would be cut beside it
    // has the row: it is what tells one meeting from another.
    assert!(rt.find("evm-fx-ev-customer-2026-10-28-start").is_none());
    // The mark is how you answered: accepted its calendar's dot, an
    // answer owed a ring, tentative and declined their glyphs; an all-day
    // event is a bar with none.
    let marks = |rt: &Runtime<Teams>, key: &str| inside(rt, &format!("{key}-mark"));
    assert!(marks(&rt, "evm-fx-ev-customer-2026-10-28").iter().any(|e| (e.rect[2] - 6.0).abs() < 0.1 && e.fill == t.accent), "accepted: a dot");
    assert!(marks(&rt, "evm-fx-ev-office-2026-10-28").iter().all(|e| e.fill.a < 0.01), "tentative: a glyph, no dot");
    assert!(rt.find("evm-fx-ev-offsite-2026-10-30-mark").is_none());
    // One you declined stands back; what has ended is faint.
    let planning = inside(&rt, "evm-fx-ev-planning-2026-10-29").into_iter().find(|e| e.text.as_deref() == Some("Planning")).expect("planning");
    assert_eq!(planning.text_color, Some(t.tertiary));
    let (ended, on) = (rt.presented("evm-fx-ev-standup-2026-10-28").map(|(_, o)| o), rt.presented("evm-fx-ev-customer-2026-10-28").map(|(_, o)| o));
    assert!(ended.is_some_and(|o| (o - 0.55).abs() < 0.01) && on.is_some_and(|o| o > 0.99), "{ended:?} {on:?}");
    // The whole name, time and answer under the pointer.
    assert_eq!(tooltip(&mut rt, "evm-fx-ev-customer-2026-10-28").as_deref(), Some("Customer call\n1:00 – 2:00 PM · Accepted"));
    assert_eq!(tooltip(&mut rt, "evm-fx-ev-office-2026-10-28").as_deref(), Some("Office hours\n1:30 – 2:30 PM · Tentative"));
    assert_eq!(tooltip(&mut rt, "evm-fx-ev-offsite-2026-10-30").as_deref(), Some("Offsite"));
}

#[test]
fn a_week_narrows_only_empty_weekends_and_keeps_every_row_aligned() {
    let busy = shown_with(CalView::Week, |own| own.retain(|e| e.id != "fx-ev-offsite"));
    // The conference begins the week before and still covers Sunday.
    assert!((rect(&busy, "cal-day-6")[2] - rect(&busy, "cal-day-1")[2]).abs() < 1.0);

    let rt = shown_with(CalView::Week, |own| own.retain(|e| !e.all_day));
    let weekday = rect(&rt, "cal-day-1")[2];
    for key in ["cal-day-0", "cal-day-6"] {
        assert!((rect(&rt, key)[2] - 0.45 * weekday).abs() < 1.0, "{key}");
    }
    for (day, key, inset) in [
        ("cal-day-0", "cal-off-0-0", 0.0),
        ("cal-day-1", "evb-fx-ev-lunch", 3.0),
        ("cal-day-3", "cal-now", 0.0),
        ("cal-day-3", "cal-conflict-3-0", 1.0),
        ("cal-day-5", "eva-fx-ev-holiday-5", 2.0),
    ] {
        let [x, _, w, _] = rect(&rt, day);
        let [left, _, width, _] = rect(&rt, key);
        assert!((left - x - inset).abs() < 1.0 && (width - w + 2.0 * inset).abs() < 1.0, "{key}: {left} {width} in {x} {w}");
    }
}

#[test]
fn drawing_near_the_edge_of_a_wide_friday_marks_both_times_and_opens_friday() {
    let mut rt = shown_with(CalView::Week, |own| own.retain(|e| !e.all_day));
    let [left, _, width, _] = rect(&rt, "cal-day-5");
    let x = left + width - 6.0;
    let y = rect(&rt, "cal-cols")[1] + 11.0 * HOUR_H + 2.0;
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x, y + HOUR_H);
    rt.frame(1.0 / 60.0);
    assert_eq!(text_of(&rt, "cal-drag-time-0"), "11:00");
    assert_eq!(text_of(&rt, "cal-drag-time-1"), "12:00");
    assert!((rect(&rt, "cal-blocking")[0] - left - 2.0).abs() < 1.0);
    rt.pointer_up(x, y + HOUR_H);
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().expect("the new event").start.date(), fx::today() + chrono::Duration::days(2));
    assert!((rect(&rt, "cal-draft-slot")[0] - left - 2.0).abs() < 1.0);
    assert!(keys(&rt, "cal-drag-time-").is_empty());
}

#[test]
fn a_carry_and_a_stretch_leave_the_old_slot_and_say_the_changing_time() {
    let mut rt = shown_with(CalView::Week, |own| own.retain(|e| !e.all_day));
    let card = "evb-fx-ev-pairing";
    let [old_x, old_y, _, old_h] = rect(&rt, card);
    let [left, _, width, _] = rect(&rt, "cal-day-5");
    let friday = left + width - 6.0;
    for (key, time) in [(card, "11:00"), ("evg-b-fx-ev-pairing", "11:45")] {
        let (x, y) = rt.find(key).expect("card or grip");
        let target = if key == card { friday } else { x };
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(1.0 / 60.0);
        rt.pointer_move(target, y + HOUR_H);
        rt.frame(1.0 / 60.0);
        assert_eq!(text_of(&rt, "cal-drag-time-0"), time);
        let [gx, gy, _, gh] = rect(&rt, "cal-drag-origin");
        assert!((gx - old_x).abs() <= 1.0 && (gy - old_y).abs() < 1.0 && (gh - old_h).abs() < 1.0);
        if key == card {
            assert!((rect(&rt, card)[0] - left - 3.0).abs() < 1.0, "the pointer is still over Friday");
        }
        rt.pointer_up(target, y + HOUR_H);
        settle(&mut rt);
        assert!(rt.find("cal-drag-origin").is_none() && keys(&rt, "cal-drag-time-").is_empty());
    }
}

#[test]
fn a_month_with_nothing_on_its_weekends_gives_their_width_to_the_working_days() {
    let all = rect(&shown(CalView::Month), "cal-cell-2026-10-03");
    let weekday = rect(&shown(CalView::Month), "cal-cell-2026-10-07");
    assert!((all[2] - weekday[2]).abs() < 1.0, "the offsite runs over a weekend: seven equal days");
    let rt = shown_with(CalView::Month, |own| own.retain(|e| !e.all_day));
    let (sat, wed) = (rect(&rt, "cal-cell-2026-10-03"), rect(&rt, "cal-cell-2026-10-07"));
    assert!((sat[2] - 48.0).abs() < 0.5 && wed[2] > weekday[2] + 10.0, "sat {sat:?}, wed {wed:?}");
}

/// The calendar's find over the fixtures' week with `words` typed.
fn finding(words: &'static str, change: impl FnOnce(&mut Teams)) -> Runtime<Teams> {
    let mut s = fx::shown(CalView::WorkWeek);
    change(&mut s);
    s.open_calendar_find();
    s.set_calendar_find_text(words);
    runtime(s)
}

fn label_of(rt: &Runtime<Teams>, key: &str) -> String {
    element(rt, key).label.unwrap_or_default()
}

#[test]
fn a_found_meeting_is_a_row_on_two_lines_and_a_series_says_it_repeats() {
    // A meeting: its name over its day and time.
    let rt = finding("planning", |_| {});
    assert_eq!(label_of(&rt, "calendar-hit-0"), "Planning · Thu, Oct 29 · 3:00 – 4:00 PM");
    let path = element(&rt, "calendar-hit-0").path;
    let lines: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/")) && e.text.is_some()).collect();
    let (name, when) = (lines.iter().find(|e| e.text.as_deref() == Some("Planning")).expect("its name"), lines.iter().find(|e| e.text.as_deref() == Some("Thu, Oct 29 · 3:00 – 4:00 PM")).expect("when"));
    assert!(name.rect[1] + name.rect[3] <= when.rect[1] + 1.0, "its name over when it is: {:?} {:?}", name.rect, when.rect);
    assert!(lines.iter().any(|e| e.text.as_deref() == Some("Enter")), "the lit row is the one Enter takes");

    // A series is one row: which occurrence it is, and that it repeats.
    let mut rt = finding("pairing", fx::recurring_pairing);
    assert_eq!(label_of(&rt, "calendar-hit-0"), "Pairing · Next: Wed, Oct 28 · 10:00 – 10:45 AM · repeats");
    assert_eq!(label_of(&rt, "calendar-series-0"), "1 more");
    assert!(rt.find("calendar-hit-1").is_none());
    // Unfolded, an occurrence is its day and time alone, under its series.
    tap(&mut rt, "calendar-series-0");
    settle(&mut rt);
    assert!(rt.find("calendar-find-input").is_some() && rt.state.ui.layers.event_modal.is_none(), "the press is the fold's alone");
    assert_eq!(label_of(&rt, "calendar-hit-1"), "Pairing · Wed, Nov 4 · 10:00 – 10:45 AM");
    let (head, nested) = (rect(&rt, "calendar-hit-0"), rect(&rt, "calendar-hit-1"));
    assert!(nested[3] < head[3] - 8.0, "one line, shorter than its series' row: {head:?} {nested:?}");
    assert_eq!(label_of(&rt, "calendar-series-0"), "1 more", "the fold keeps its words; its chevron turns");

    // An occurrence called off, under its series, says so in words.
    let mut rt = finding("pairing", |s| {
        fx::recurring_pairing(s);
        if let Some(e) = s.m.write().calendar.events.iter_mut().find(|e| e.id == "fx-ev-pairing-next") {
            e.cancelled = true;
        }
    });
    tap(&mut rt, "calendar-series-0");
    settle(&mut rt);
    assert_eq!(label_of(&rt, "calendar-hit-1"), "Pairing · Wed, Nov 4 · 10:00 – 10:45 AM · canceled");
}

#[test]
fn find_says_what_it_looked_through_only_when_it_searched() {
    // Nothing found: that, and still what was looked through.
    let rt = finding("zzzz", |_| {});
    assert_eq!(label_of(&rt, "calendar-find-none"), "That isn't a date, and no meeting has that in its name.");
    assert!(text_of(&rt, "calendar-find-scope").starts_with("Only the weeks loaded so far are searched"));
    assert!(rt.find("calendar-hit-0").is_none());
    // A date alone wasn't a search: its row, and no such line.
    let rt = finding("tomorrow", |_| {});
    assert_eq!(label_of(&rt, "calendar-hit-0"), "Go to Thursday, October 29, 2026");
    assert!(rt.find("calendar-find-scope").is_none() && rt.find("calendar-find-none").is_none());
    // A line that reads as a new event: what it would make, over when.
    let rt = finding("Design sync tomorrow 1pm", |_| {});
    assert_eq!(label_of(&rt, "calendar-hit-0"), "Create \u{201c}Design sync\u{201d} · Thu, Oct 29 · 1:00 – 1:30 PM");
}

#[test]
fn physical_control_can_move_the_start_with_alt_shift() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| s.ui.cal.focus = Some("fx-ev-pairing".to_owned()));
    testing::press(&mut rt, Key::Down, Mods { ctrl: true, cmd: !cfg!(target_os = "macos"), alt: true, shift: true, logo: false });
    let held = teams_rune::Held::Offline.notice("Changing an event's time");
    assert_eq!(rt.state.notice_text(), Some(held.as_str()));
}

#[test]
fn a_question_mark_opens_the_sheet_of_keys_and_what_a_cards_look_means() {
    let mut rt = shown(CalView::WorkWeek);
    let texts = |rt: &Runtime<Teams>| rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>();
    testing::press(&mut rt, Key::Text("?".to_owned()), Mods { shift: true, ..Mods::default() });
    settle(&mut rt);
    assert_eq!(label_of(&rt, "cal-help-dialog"), "Calendar shortcuts");
    let last = rt.elements().into_iter().find(|e| e.label.as_deref().is_some_and(|l| l.starts_with("Undo, redo a move,"))).unwrap();
    assert!(last.label.as_deref().unwrap().contains(super::shortcut("Ctrl+Shift+Z", "⇧⌘Z")));
    let redo = rt.elements().into_iter().filter(|e| e.path.starts_with(&last.path) && e.path.contains("keys-1")).filter_map(|e| e.text).collect::<Vec<_>>();
    assert_eq!(redo, [super::shortcut("Ctrl", "⇧"), super::shortcut("Shift", "⌘"), "Z"]);
    assert!((last.visible[3] - last.rect[3]).abs() < 0.5, "all shortcuts fit at the default window size");
    let said = texts(&rt);
    for words in [
        "Open the calendar, from anywhere",
        "Hour height, 0 resets",
        "Show / hide agenda",
        "This sheet",
        "Change its start",
        "Delete or cancel it (asks again)",
        "Five-minute steps",
        "Open, cancel or delete",
        "Filled: you accepted, or it is yours",
        "Outlined with a ring: not answered",
        "Outlined with a question: tentative",
        "Outlined with a barred circle: declined",
        "Muted: it has ended",
        "Struck through: canceled",
        "Join: on now, or starts within 5 minutes",
        "Amber (a dot on a month's day): shared time",
    ] {
        assert!(said.iter().any(|t| t == words), "the sheet says {words:?}");
    }
    for title in ["GO", "EVENTS", "WITH THE POINTER", "ON A CARD"] {
        assert!(said.iter().any(|t| t == title), "a group titled {title}");
    }
    assert!(text_of(&rt, "cal-help-note").starts_with(&format!("The keys work while the calendar has the keyboard: it has it when opened ({} from anywhere)", super::shortcut("Ctrl+4", "⌘4"))), "{}", text_of(&rt, "cal-help-note"));
    // While it is open the calendar's keys are its own: M doesn't change the view.
    testing::press(&mut rt, Key::Text("m".to_owned()), Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.cal.view, CalView::WorkWeek);
    // Escape closes it, and the keys are the calendar's again.
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("cal-help-dialog").is_none() && !rt.state.ui.cal.help);
    testing::press(&mut rt, Key::Text("m".to_owned()), Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.cal.view, CalView::Month);

    // In a short window the sheet stays inside it, its columns scrolling.
    let mut s = fx::shown(CalView::WorkWeek);
    s.open_calendar_help();
    let mut rt = testing::runtime_sized(s, (900.0, 420.0));
    settle(&mut rt);
    let panel = rect(&rt, "cal-help-dialog");
    assert!(panel[1] >= 0.0 && panel[1] + panel[3] <= 420.5 && panel[0] >= 0.0 && panel[0] + panel[2] <= 900.5, "{panel:?}");
    assert!(rect(&rt, "cal-help-note")[1] + rect(&rt, "cal-help-note")[3] <= panel[1] + panel[3], "when the keys work is still said");
}

#[test]
fn the_calendars_menu_heads_its_parts_says_each_views_key_and_leads_to_the_sheet() {
    let mut rt = shown(CalView::WorkWeek);
    rt.update(|s, _| s.open_calendars_menu());
    settle(&mut rt);
    let inside = |rt: &Runtime<Teams>, key: &str| {
        let path = element(rt, key).path;
        rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect::<Vec<_>>()
    };
    let menu = inside(&rt, "calendars-menu");
    let at = |words: &str| menu.iter().position(|t| t == words).unwrap_or_else(|| panic!("the menu says {words:?}: {menu:?}"));
    assert!(at("View") < at("Day") && at("Month") < at("Calendars") && at("Calendars") < at("Engineering") && at("Engineering") < at("Shortcuts and legend"), "{menu:?}");
    // Each view's key beside it, and the sheet's.
    for (view, key) in [("Day", "D"), ("3 days", "3"), ("Work week", "X"), ("Week", "W"), ("Month", "M")] {
        assert!(inside(&rt, &format!("calendar-view-{view}")).iter().any(|t| t == key), "{view} says {key}");
    }
    assert!(inside(&rt, "cal-menu-help").iter().any(|t| t == "?"));
    // The row closes the menu and opens the sheet.
    tap(&mut rt, "cal-menu-help");
    settle(&mut rt);
    assert!(rt.state.ui.layers.calendars_menu.is_none());
    assert_eq!(label_of(&rt, "cal-help-dialog"), "Calendar shortcuts");
}

/// The fixtures' week with event `id`'s sheet open and `detail` read for it.
fn sheet_of(view: CalView, id: &'static str, detail: Option<teams_core::api::models::GraphEvent>, change: impl FnOnce(&mut teams_model::EventVm)) -> Runtime<Teams> {
    let mut s = fx::shown(view);
    if let Some(e) = s.m.write().calendar.own.iter_mut().find(|e| e.id == id) {
        change(e);
    }
    s.merge_events();
    if let Some(detail) = detail {
        s.on_event_detail(Ok(detail));
    }
    let mut rt = runtime(s);
    rt.update(move |s, _| {
        let e = s.m.read().calendar.events.iter().find(|e| e.id == id).cloned().unwrap_or_else(|| panic!("no event {id}"));
        s.open_event(e);
    });
    settle(&mut rt);
    rt
}

fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect()
}

#[test]
fn an_events_sheet_opens_beside_its_card_or_centred_where_there_is_none() {
    // A card with room on the side of the days after it: the sheet there,
    // against the card's lane, level with its top, the window a little dimmed.
    let rt = sheet_of(CalView::WorkWeek, "fx-ev-standup-mon", None, |_| {});
    let (card, sheet) = (rect(&rt, "evb-fx-ev-standup-mon"), rect(&rt, "event-sheet"));
    assert!((sheet[0] - (card[0] + card[2] + 3.0 + 6.0)).abs() < 1.5, "card {card:?}, sheet {sheet:?}");
    assert!((sheet[1] - card[1]).abs() < 1.5, "level with its top: card {card:?}, sheet {sheet:?}");
    assert!((sheet[2] - 460.0).abs() < 0.5);
    let t = Look::current();
    assert!(element(&rt, "event-scrim").fill.a < t.scrim.a - 0.05, "dimmed less than a dialog's window");
    assert!(rt.find("evb-fx-ev-standup-mon-ring").is_some(), "its card ringed");
    // Friday's has no room there: on the card's other side.
    let rt = sheet_of(CalView::WorkWeek, "fx-ev-demo", None, |_| {});
    let (card, sheet) = (rect(&rt, "evb-fx-ev-demo"), rect(&rt, "event-sheet"));
    assert!((sheet[0] + sheet[2] - (card[0] - 3.0 - 6.0)).abs() < 1.5, "card {card:?}, sheet {sheet:?}");
    assert!(sheet[1] + sheet[3] <= 760.0 - 7.5, "{sheet:?}");
    // A card low in the window, a sheet too tall to start level with it:
    // slid up to end at the window's foot, no further.
    let rt = sheet_of(CalView::WorkWeek, "fx-ev-customer", Some(fx::customer_detail()), |_| {});
    let (card, sheet) = (rect(&rt, "evb-fx-ev-customer"), rect(&rt, "event-sheet"));
    assert!(card[1] + sheet[3] > 760.0 - 8.0, "the fixture's sheet doesn't fit under its card's top: {card:?} {sheet:?}");
    assert!((sheet[1] + sheet[3] - (760.0 - 8.0)).abs() < 1.0, "{sheet:?}");
    // The month has no card to open beside, nor an all-day event: centred
    // over the window dimmed as a dialog dims it.
    for (view, id) in [(CalView::Month, "fx-ev-planning"), (CalView::WorkWeek, "fx-ev-offsite")] {
        let rt = sheet_of(view, id, None, |_| {});
        let sheet = rect(&rt, "event-sheet");
        assert!((sheet[0] + sheet[2] / 2.0 - 550.0).abs() < 1.0 && (sheet[1] + sheet[3] / 2.0 - 380.0).abs() < 1.0, "{id} centred: {sheet:?}");
        assert_eq!(element(&rt, "event-scrim").fill.a, t.scrim.a);
    }
    // A window too narrow for it on either side of the card: centred too.
    let mut s = fx::shown(CalView::Day);
    s.m.write().prefs.calendar_agenda_open = Some(false);
    let mut rt = testing::runtime_sized(s, (760.0, 600.0));
    settle(&mut rt);
    rt.update(|s, _| {
        let e = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-pairing").cloned().expect("pairing");
        s.open_event(e);
    });
    settle(&mut rt);
    let sheet = rect(&rt, "event-sheet");
    assert!((sheet[0] + sheet[2] / 2.0 - 380.0).abs() < 1.0, "{sheet:?}");
}

#[test]
fn the_sheet_heads_with_the_meeting_and_join_then_your_answer_then_its_facts() {
    let rt = sheet_of(CalView::WorkWeek, "fx-ev-customer", Some(fx::customer_detail()), |_| {});
    // Which meeting and when, Join and Close in its head; your answer's
    // row under it; then the facts, the invitation, its chat and link.
    assert_eq!(text_of(&rt, "ev-dlg-title"), "Customer call");
    assert_eq!(text_of(&rt, "ev-dlg-when"), "Wed, Oct 28 · 1:00 – 2:00 PM");
    let y = |key: &str| rect(&rt, key)[1];
    let head = rect(&rt, "ev-dlg-head");
    for key in ["ev-dlg-title", "ev-dlg-join", "ev-dlg-close"] {
        assert!(y(key) >= head[1] && y(key) < head[1] + head[3], "{key} in the head");
    }
    assert!(y("ev-dlg-head") < y("ev-dlg-toolbar") && y("ev-dlg-toolbar") < y("ev-dlg-facts") && y("ev-dlg-facts") < y("ev-dlg-body") && y("ev-dlg-body") < y("ev-dlg-secondary"));
    assert_eq!(label_of(&rt, "ev-dlg-chat"), "Open chat");
    assert_eq!(label_of(&rt, "ev-dlg-copy"), "Copy link");
    let facts = texts_in(&rt, "ev-dlg-facts");
    let at = |words: &str| facts.iter().position(|t| t == words).unwrap_or_else(|| panic!("the facts say {words:?}: {facts:?}"));
    assert!(at("Organizer") < at("Sloane Avery") && at("Sloane Avery") < at("Attendees"), "{facts:?}");
    // (A place that only says it is a Teams meeting is left out: Join says so.)
    assert!(!facts.iter().any(|t| t == "Where") || !facts.iter().any(|t| t == "Microsoft Teams Meeting"));
    // The invitation doesn't repeat Join.
    assert!(!texts_in(&rt, "ev-dlg-body").iter().any(|t| t == "Join the meeting now" || t == "Microsoft Teams"));
    // Close has the keyboard as it opens, so Enter never joins.
    let close = element(&rt, "ev-dlg-close").path;
    let focused: Vec<String> = rt.elements().into_iter().filter(|e| e.focused).map(|e| e.path).collect();
    assert!(!focused.is_empty() && focused.iter().all(|path| path.starts_with(&close)), "{focused:?}");
    // An event with nothing in its invitation says so.
    let rt = sheet_of(CalView::WorkWeek, "fx-ev-pairing", None, |_| {});
    assert_eq!(text_of(&rt, "ev-dlg-no-details"), "No details in the invitation.");
    assert!(rt.find("ev-dlg-secondary").is_none() && rt.find("ev-dlg-join").is_none(), "no chat, no link, no Join");
}

#[test]
fn attendees_are_a_summary_line_with_faces_that_unfolds_to_the_list() {
    let mut rt = sheet_of(CalView::WorkWeek, "fx-ev-customer", Some(fx::customer_detail()), |_| {});
    // Four others: counted, their faces before the line, a chevron after.
    assert_eq!(text_of(&rt, "ev-dlg-summary"), "2 of 4 accepted · 1 tentative");
    assert_eq!(element(&rt, "ev-dlg-facts").role, "description-list");
    let summary = "2 of 4 accepted · 1 tentative";
    let trigger = testing::find_label(&rt, "button", summary).expect("the attendee disclosure");
    assert!(trigger.path.starts_with(&element(&rt, "ev-dlg-attendees").path));
    let faces = rect(&rt, "ev-dlg-faces");
    assert!(faces[0] < rect(&rt, "ev-dlg-summary")[0] && (faces[2] - (4.0 * 22.0 + 3.0 * 2.0)).abs() < 1.0, "four faces: {faces:?}");
    assert!(rt.find("ev-dlg-tracking").is_none(), "folded until asked for");
    let before = rect(&rt, "event-sheet")[3];
    testing::tap_label(&mut rt, "button", summary);
    settle(&mut rt);
    let list = texts_in(&rt, "ev-dlg-tracking");
    // (Each with their face, its initials here.)
    assert_eq!(list, ["Accepted: 2", "CW", "Clara Whitmore", "Required", "FC", "Felix Calder", "Required", "Tentative: 1", "CD", "Camille Durand", "Optional", "Didn't respond: 1", "OS", "Oliver Sterling", "Required"]);
    assert!(rect(&rt, "event-sheet")[3] > before + 100.0, "the sheet grows with it");
    assert!(rect(&rt, "ev-dlg-tracking")[3] <= 220.5, "in its own height");
    // A press on the line folds it again.
    testing::tap_label(&mut rt, "button", summary);
    settle(&mut rt);
    assert!(rt.find("ev-dlg-tracking").is_none());
    // Not yet read: said so, with no faces.
    let mut rt = sheet_of(CalView::WorkWeek, "fx-ev-planning", None, |_| {});
    assert!(rt.find("ev-dlg-attendees-loading").is_some());
    assert!(rt.find("ev-dlg-faces").is_none());
    assert!(rt.find("ev-dlg-summary").is_none());
    rt.update(|s, _| s.m.write().calendar.details_asked.clear());
    settle(&mut rt);
    tap(&mut rt, "ev-dlg-retry");
    settle(&mut rt);
    assert!(rt.find("ev-dlg-attendees-loading").is_some());
}

#[test]
fn invitations_keep_one_response_group_while_sending_and_after_confirmation() {
    let filled = |rt: &Runtime<Teams>, key: &str| element(rt, key).fill.a > 0.5;
    let mut rt = sheet_of(CalView::WorkWeek, "fx-ev-customer", None, |e| e.response = None);
    assert_eq!(text_of(&rt, "ev-dlg-answer"), "Not answered");
    assert!(!filled(&rt, "ev-dlg-rsvp-Accept") && !filled(&rt, "ev-dlg-join"));
    let positions = |rt: &Runtime<Teams>| ["Accept", "Tentative", "Decline"].map(|answer| rect(rt, &format!("ev-dlg-rsvp-{answer}")));
    let before = positions(&rt);
    for answer in ["Accept", "Tentative", "Decline"] {
        rt.update(move |s, _| {
            s.m.write().calendar.responding.insert("fx-ev-customer".into(), answer);
        });
        settle(&mut rt);
        assert!(rt.find("ev-dlg-answer").is_none());
        assert_eq!(element(&rt, "ev-dlg-status").label, Some(format!("Sending response: {answer}")));
        let [x, y, w, h] = rect(&rt, &format!("ev-dlg-rsvp-{answer}"));
        let [left, top, width, height] = rect(&rt, "ev-dlg-sending");
        assert!((left + width / 2.0 - x - w / 2.0).abs() < 1.0);
        assert!((top + height / 2.0 - y - h / 2.0).abs() < 1.0);
        assert!(rt.find("ev-dlg-confirmed").is_none());
        assert_eq!(positions(&rt), before);
        for choice in ["Accept", "Tentative", "Decline"] {
            assert!(element(&rt, &format!("ev-dlg-rsvp-{choice}")).disabled);
        }
    }
    // A failed request leaves the old answer and allows retry.
    rt.update(|s, _| s.m.write().calendar.responding.clear());
    settle(&mut rt);
    assert_eq!(text_of(&rt, "ev-dlg-answer"), "Not answered");
    assert!(!element(&rt, "ev-dlg-rsvp-Accept").disabled);
    assert!(rt.find("ev-dlg-sending").is_none());
    let rt = sheet_of(CalView::WorkWeek, "fx-ev-customer", None, |e| e.response = Some("Accepted".into()));
    assert_eq!(positions(&rt), before);
    assert!(rt.find("ev-dlg-confirmed").is_some());
    assert!(filled(&rt, "ev-dlg-rsvp-Accept"));
    // Within a quarter of an hour of its start: Join leads.
    let mut s = fx::shown(CalView::WorkWeek);
    s.ui.cal.wall = teams_rune::Wall::Fixed { at: fx::today().and_hms_opt(12, 50, 0).unwrap_or_default(), from: s.ui.clock.now() };
    if let Some(e) = s.m.write().calendar.own.iter_mut().find(|e| e.id == "fx-ev-customer") {
        e.response = None;
    }
    s.merge_events();
    let mut rt = runtime(s);
    rt.update(|s, _| {
        let e = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned().expect("customer");
        s.open_event(e);
    });
    settle(&mut rt);
    assert!(filled(&rt, "ev-dlg-join") && !filled(&rt, "ev-dlg-rsvp-Accept"));
    // Answered: the three in one control, the answer given ticked.
    let rt = sheet_of(CalView::WorkWeek, "fx-ev-planning", None, |_| {});
    assert_eq!(text_of(&rt, "ev-dlg-answer"), "You declined");
    let group = rect(&rt, "ev-dlg-rsvp");
    for answer in ["Accept", "Tentative", "Decline"] {
        let b = rect(&rt, &format!("ev-dlg-rsvp-{answer}"));
        assert!(b[0] >= group[0] && b[0] + b[2] <= group[0] + group[2] + 0.5, "{answer} in the one control");
    }
}

#[cfg(feature = "calls")]
#[test]
fn recording_pills_keep_full_progress_and_error_details_in_both_layouts() {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::rc::Rc;
    use teams_call::transcribe::Progress;
    use teams_rune::recordings::card_key;

    const STANDUP: &str = "2026-10-27 14.00 Standup";
    let status = |rt: &Runtime<Teams>| {
        let card = element(rt, &card_key(STANDUP)).path;
        let pill = rt.elements().into_iter().find(|e| e.path.starts_with(&card) && e.key.as_deref() == Some("rec-status"))?;
        let words = rt.elements().into_iter().find(|e| e.path.starts_with(&pill.path) && e.text.is_some())?;
        Some((words.text?, pill.label?, pill.help?))
    };
    // The view in `layout` ("List" or "Grid", its switch's words) with the
    // standup's transcript at `progress`.
    let shown = |layout: &str, progress: Progress| {
        let mut s = teams_rune::rec_scenes::recordings();
        let queue: Rc<RefCell<HashMap<PathBuf, Progress>>> = Rc::default();
        queue.borrow_mut().insert(s.ui.recordings.root.join(STANDUP), progress);
        s.ui.recordings.queue_of = Rc::new(move |dir| queue.borrow().get(dir).cloned());
        let mut rt = runtime(s);
        testing::tap_label(&mut rt, "radio", layout);
        for _ in 0..5 {
            rt.frame(0.1);
        }
        rt
    };
    for layout in ["List", "Grid"] {
        let failed = shown(layout, Progress::Failed("no audio".into()));
        let detail = "Transcript failed: no audio".to_owned();
        assert_eq!(status(&failed), Some(("Transcript failed".into(), detail.clone(), detail)));
        let paused = shown(layout, Progress::Paused(40));
        let detail = "Paused for the call, 40%".to_owned();
        assert_eq!(status(&paused), Some(("Paused, 40%".into(), detail.clone(), detail)));
    }
}

/// The call screens where a state had been missed (the parity pass's
/// K20 to K24): at the smallest window, with long names, muted.
#[cfg(feature = "calls")]
mod call_screens {
    use rune::Runtime;
    use teams_rune::Teams;
    use teams_rune::call::controls::CallSide;
    use teams_rune::look::Look;
    use teams_rune::testing::{self, calls, element, keys, settle};

    fn shown(s: Teams, size: (f32, f32)) -> Runtime<Teams> {
        let mut rt = testing::runtime_sized(s, size);
        settle(&mut rt);
        rt
    }

    fn rect(rt: &Runtime<Teams>, key: &str) -> [f32; 4] {
        rt.presented(key).unwrap_or_else(|| panic!("no element keyed {key}")).0
    }

    /// Whether `inner` is inside `outer`, to half a point.
    fn within(inner: [f32; 4], outer: [f32; 4]) -> bool {
        inner[0] >= outer[0] - 0.5 && inner[1] >= outer[1] - 0.5 && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5 && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
    }

    #[test]
    fn a_small_tile_cuts_the_name_short_and_keeps_you_and_the_mute_mark() {
        // Five people beside the people panel in the smallest window:
        // tiles some 88 points wide. We are muted, as a call starts.
        let (mut s, _) = calls::call_of(5);
        s.toggle_call_side(CallSide::People);
        let rt = shown(s, (720.0, 480.0));
        let me = "8:orgid:fx-me";
        let tile = rect(&rt, &format!("call-tile-{me}"));
        assert!(tile[2] < 100.0, "a small tile: {tile:?}");
        // Ours says "(You)" and its mark; with no room left for the name
        // beside them it has none (a sliver of an ellipsis says nothing).
        let (you, mark) = (rect(&rt, &format!("tile-you-{me}")), rect(&rt, &format!("call-tile-muted-{me}")));
        assert!(within(you, tile) && within(mark, tile) && you[0] + you[2] <= mark[0] + 0.5, "(You) {you:?}, mark {mark:?}, tile {tile:?}");
        assert!(rt.find(&format!("tile-name-{me}")).is_none());
        // Someone else's, muted: the name cut short, then the mark, inside.
        let lena = "8:orgid:fx-lena";
        let (tile, name, mark) = (rect(&rt, &format!("call-tile-{lena}")), rect(&rt, &format!("tile-name-{lena}")), rect(&rt, &format!("call-tile-muted-{lena}")));
        assert!(within(name, tile) && within(mark, tile) && name[0] + name[2] <= mark[0] + 0.5 && name[2] >= 18.0, "name {name:?}, mark {mark:?}, tile {tile:?}");
        // Every other tile's name stays inside its tile too.
        for key in keys(&rt, "tile-name-") {
            let id = key.trim_start_matches("tile-name-");
            assert!(within(rect(&rt, &key), rect(&rt, &format!("call-tile-{id}"))), "{id}");
        }
        // Under a shared screen the strip's small tiles do the same.
        let (mut s, call) = calls::call_of(9);
        calls::share_from(&mut s, &call);
        let rt = shown(s, (720.0, 480.0));
        let tile = rect(&rt, &format!("call-tile-{me}"));
        for key in [format!("tile-you-{me}"), format!("call-tile-muted-{me}")] {
            assert!(within(rect(&rt, &key), tile), "{key} inside {tile:?}: {:?}", rect(&rt, &key));
        }
        // In a window with the room our tile has its name whole before "(You)".
        let (s, _) = calls::call_of(2);
        let rt = shown(s, (1100.0, 760.0));
        let (name, you) = (element(&rt, &format!("tile-name-{me}")), rect(&rt, &format!("tile-you-{me}")));
        assert_eq!(name.text.as_deref(), Some("Theo Hartley"));
        assert!(name.rect[0] + name.rect[2] <= you[0] + 0.5);
    }

    #[test]
    fn the_pre_join_card_fits_the_smallest_window_with_its_buttons_in_reach() {
        let (s, _) = calls::prejoin();
        let rt = shown(s, (720.0, 480.0));
        let window = [0.0, 0.0, 720.0, 480.0];
        let card = rect(&rt, "prejoin-card");
        assert!(within(card, window) && card[1] >= 15.5 && card[1] + card[3] <= 480.0 - 15.5, "{card:?}");
        for key in ["prejoin-title", "prejoin-cancel", "prejoin-join"] {
            assert!(within(rect(&rt, key), card), "{key} inside the card: {:?} in {card:?}", rect(&rt, key));
        }
        // In a window with the room it is as tall as what it holds, nothing scrolling.
        let (s, _) = calls::prejoin();
        let rt = shown(s, (1100.0, 760.0));
        let (card, body) = (rect(&rt, "prejoin-card"), rect(&rt, "prejoin-body"));
        assert!(card[3] < 760.0 - 32.0 && body[3] > 400.0, "{card:?} {body:?}");
        // The meter's cells are there, dim, from the first frame.
        let t = Look::current();
        let meter = element(&rt, "prejoin-meter").path;
        let cells: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{meter}/"))).collect();
        assert_eq!(cells.len(), 24);
        assert!(cells.iter().all(|c| c.fill == t.overlay_strong), "dim cells while the microphone is off");
    }

    #[test]
    fn the_microphones_chevron_is_red_while_muted() {
        let t = Look::current();
        let icon_ink = |rt: &Runtime<Teams>, key: &str| {
            let path = element(rt, key).path;
            rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{path}/")) && e.key.as_deref() == Some("icon")).map(|e| e.text_color)
        };
        // Joined muted: the button and its chevron both in the danger ink.
        let (s, _) = calls::call_of(2);
        let mut rt = shown(s, (1100.0, 760.0));
        let muted = element(&rt, "call-mic-more");
        assert_eq!((muted.role, muted.label.as_deref()), ("button", Some("Audio devices")));
        assert_eq!(icon_ink(&rt, "call-mic-more"), Some(Some(t.kit.c.danger.icon)));
        // It still opens its menu.
        testing::tap(&mut rt, "call-mic-more");
        settle(&mut rt);
        assert_eq!(rt.state.call_popover(), Some("devices"));
        // Unmuted: the kit's own again.
        rt.update(|s, _| s.toggle_mute());
        settle(&mut rt);
        assert_ne!(icon_ink(&rt, "call-mic-more"), Some(Some(t.kit.c.danger.icon)));
    }

    #[test]
    fn a_long_callers_name_is_cut_short_and_accept_stays_in_the_window() {
        let (mut s, _) = calls::ringing();
        if let Some(ring) = s.m.write().call.incoming.as_mut() {
            ring.caller_name = "Maximiliana Alexandrovna Featherstonehaugh-Cholmondeley of the Northern Office".to_owned();
        }
        let rt = shown(s, (720.0, 480.0));
        let window = [0.0, 0.0, 720.0, 480.0];
        for key in ["incoming-call", "incoming-decline", "incoming-accept", "incoming-caller"] {
            assert!(within(rect(&rt, key), window), "{key}: {:?}", rect(&rt, key));
        }
        let (name, decline) = (rect(&rt, "incoming-caller"), rect(&rt, "incoming-decline"));
        assert!(name[0] + name[2] <= decline[0], "the name ends before Decline: {name:?} {decline:?}");
    }
}

#[test]
fn k17_the_top_bar_counts_the_conflicts_in_the_days_shown_and_opens_the_agenda() {
    // Short of room (the usual window beside its sidebar), the agenda's
    // own button says the count.
    let narrow = shown(CalView::WorkWeek);
    let conflicts = narrow.state.calendar_conflicts();
    assert!(conflicts > 0, "the fixture week has meetings that share a time");
    let said = if conflicts == 1 { "1 conflict".to_owned() } else { format!("{conflicts} conflicts") };
    assert!(narrow.find("cal-conflicts").is_none());
    assert_eq!(label_of(&narrow, "cal-agenda-conflicts"), said);
    assert_eq!(element(&narrow, "cal-agenda-conflicts").role, "status");
    // With room, a count of its own beside the way to the agenda.
    let mut rt = testing::runtime_sized(fx::shown(CalView::WorkWeek), (1280.0, 800.0));
    settle(&mut rt);
    assert!(rt.find("cal-agenda-conflicts").is_none());
    let pill = element(&rt, "cal-conflicts");
    assert_eq!(pill.label.as_deref(), Some(said.as_str()));
    assert_eq!(pill.help.as_deref(), Some("Meetings that share a time: see them in the agenda"));
    let agenda = element(&rt, "cal-agenda-toggle");
    assert!(agenda.help.as_deref().is_some_and(|tip| tip.starts_with("Open agenda (A) \u{b7} ") && tip.contains("scheduling conflict")), "{:?}", agenda.help);
    // A press opens the agenda, and never closes it.
    tap(&mut rt, "cal-conflicts");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.calendar_agenda_open, Some(true));
    assert_eq!(element(&rt, "cal-agenda-toggle").help.as_deref(), Some("Hide agenda (A)"));
    tap(&mut rt, "cal-conflicts");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.calendar_agenda_open, Some(true));
    tap(&mut rt, "cal-title");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.calendar_agenda_open, Some(false));
    // A week with nothing sharing a time has no count.
    let quiet = shown_with(CalView::WorkWeek, |events| events.clear());
    assert!(quiet.find("cal-conflicts").is_none() && quiet.find("cal-agenda-conflicts").is_none());
    assert_eq!(element(&quiet, "cal-agenda-toggle").help.as_deref(), Some("Show agenda (A)"));
}

#[test]
fn narrow_shortcut_sheets_stack_the_groups_so_the_labels_fit() {
    let mut state = fx::shown(CalView::WorkWeek);
    state.open_calendar_help();
    let mut rt = testing::runtime_sized(state, (520.0, 660.0));
    settle(&mut rt);
    let [x, y, width, height] = rect(&rt, "cal-help-events");
    let [next_x, next_y, ..] = rect(&rt, "cal-help-change-event-times");
    assert!(width > 350.0 && x == next_x && next_y >= y + height);
}
