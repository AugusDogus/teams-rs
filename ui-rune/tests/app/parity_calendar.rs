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
