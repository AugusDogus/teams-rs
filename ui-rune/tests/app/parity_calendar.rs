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
fn pairing_online(own: &mut Vec<teams_model::EventVm>) {
    if let Some(e) = own.iter_mut().find(|e| e.id == "fx-ev-pairing") {
        e.online = true;
        e.join_url = Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx-pairing%40thread.v2/0".to_owned());
    }
}

#[test]
fn a_meeting_that_is_on_has_join_on_its_card() {
    let mut rt = shown_with(CalView::WorkWeek, pairing_online);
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
    assert_eq!(text_of(&rt, "calendar-find-none"), "That isn't a date, and no meeting has that in its name.");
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
fn a_question_mark_opens_the_sheet_of_keys_and_what_a_cards_look_means() {
    let mut rt = shown(CalView::WorkWeek);
    let texts = |rt: &Runtime<Teams>| rt.elements().into_iter().filter_map(|e| e.text).collect::<Vec<_>>();
    testing::press(&mut rt, Key::Text("?".to_owned()), Mods { shift: true, ..Mods::default() });
    settle(&mut rt);
    assert_eq!(label_of(&rt, "cal-help-dialog"), "Calendar shortcuts");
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
    assert!(text_of(&rt, "cal-help-note").starts_with("The keys work while the calendar has the keyboard: it has it when opened (Ctrl+4 from anywhere)"), "{}", text_of(&rt, "cal-help-note"));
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

/// The Recordings view's cards say a transcript's progress in its own
/// words, a failure's too, where the list's rows name it a transcript's.
#[cfg(feature = "calls")]
#[test]
fn a_recordings_card_says_a_failed_transcript_as_its_progress_and_a_row_names_it() {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::rc::Rc;
    use teams_call::transcribe::Progress;
    use teams_rune::recordings::card_key;

    const STANDUP: &str = "2026-10-27 14.00 Standup";
    let status = |rt: &Runtime<Teams>| {
        let card = element(rt, &card_key(STANDUP)).path;
        rt.elements().into_iter().find(|e| e.path.starts_with(&card) && e.key.as_deref() == Some("rec-status")).map(|e| (e.text.unwrap_or_default(), e.text_color))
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
    let t = Look::current();
    let failed = || Progress::Failed("no audio".into());
    assert_eq!(status(&shown("Grid", failed())), Some(("Failed: no audio".to_owned(), Some(t.danger))));
    assert_eq!(status(&shown("List", failed())), Some(("Transcript failed: no audio".to_owned(), Some(t.danger))));
    // Under way: the card's line in the quiet ink, the row's a step up.
    assert_eq!(status(&shown("Grid", Progress::Paused(40))), Some(("Paused for the call, 40%".to_owned(), Some(t.tertiary))));
    assert_eq!(status(&shown("List", Progress::Paused(40))), Some(("Paused for the call, 40%".to_owned(), Some(t.secondary))));
}
