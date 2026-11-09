//! The calendar's ranges as the GPUI app holds them, offline over the
//! invented fixtures, each fetch's answer fed in as the network would
//! hand it: a range seen before is drawn at once and fetched fresh
//! behind, the ranges the arrows lead to are fetched one at a time after
//! a whole fetch, a fetch whose calendars didn't all answer is neither
//! held nor drawn over a whole one (a failed calendar isn't drawn as
//! empty), the user's own calendar unread changes nothing, and a change
//! of the calendars shown drops what is held.

use chrono::{NaiveDate, NaiveDateTime};
use rune::Runtime;
use teams_model::EventVm;
use teams_model::calendar::{Ahead, CalView, Range};
use teams_rune::Teams;
use teams_rune::calendar::Fetched;
use teams_rune::testing::{self, calendar as fx, settle, tap, tap_label};

fn shown(view: CalView) -> Runtime<Teams> {
    let mut rt = testing::runtime(fx::shown(view));
    settle(&mut rt);
    rt
}

fn at(d: u32, h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 11, d).and_then(|d| d.and_hms_opt(h, m, 0)).unwrap_or_default()
}

/// The work week the arrows lead to from the fixtures' (November 2 to 6),
/// and the one before (October 19 to 23).
fn next_week() -> Range {
    CalView::WorkWeek.range(fx::today() + chrono::Duration::days(7))
}

fn week_before() -> Range {
    CalView::WorkWeek.range(fx::today() - chrono::Duration::days(7))
}

/// An invented meeting of the week after the fixtures'.
fn next_weeks() -> Vec<EventVm> {
    vec![fx::event("fx-ev-kickoff", "Fixture kickoff", at(3, 10, 0), at(3, 11, 0))]
}

/// The newest fetch asked for.
fn asked(rt: &Runtime<Teams>) -> u32 {
    rt.state.m.read().calendar.load_gen
}

/// `range`'s fetch of generation `generation` landing.
fn land(rt: &mut Runtime<Teams>, range: Range, generation: u32, ahead: Ahead, own: anyhow::Result<Vec<EventVm>>, shared: Vec<EventVm>, whole: bool) {
    rt.update(|s, _| {
        s.on_calendar_fetched(range, generation, ahead, Fetched { own, shared, whole, listed: None });
    });
    settle(rt);
}

fn drawn(rt: &Runtime<Teams>, id: &str) -> bool {
    rt.find(&format!("evb-{id}")).is_some()
}

#[test]
fn a_range_seen_is_drawn_at_once_and_fetched_fresh_behind() {
    let mut rt = shown(CalView::WorkWeek);
    // The week shown came whole, so the next one was asked for after it.
    let ahead = asked(&rt);
    land(&mut rt, next_week(), ahead, Ahead::Back, Ok(next_weeks()), Vec::new(), true);
    assert!(drawn(&rt, "fx-ev-customer") && !drawn(&rt, "fx-ev-kickoff"), "held, not drawn: it isn't the week shown");

    // A step on: drawn at once from what is held, and fetched fresh.
    let before = asked(&rt);
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    assert!(drawn(&rt, "fx-ev-kickoff"), "the week held is drawn before any fetch lands");
    assert!(asked(&rt) > before, "and fetched fresh behind");
    // The fresh fetch replaces it when in.
    let mut fresh = next_weeks();
    fresh.push(fx::event("fx-ev-retro", "Fixture retro", at(5, 15, 0), at(5, 16, 0)));
    let range = rt.state.ui.cal.range();
    let generation = asked(&rt);
    land(&mut rt, range, generation, Ahead::Both, Ok(fresh), Vec::new(), true);
    assert!(drawn(&rt, "fx-ev-kickoff") && drawn(&rt, "fx-ev-retro"));

    // And back: the fixtures' week at once.
    tap(&mut rt, "cal-prev");
    settle(&mut rt);
    assert!(drawn(&rt, "fx-ev-customer") && !drawn(&rt, "fx-ev-retro"));

    // A day of a week held is drawn from it.
    tap_label(&mut rt, "radio", "Day");
    settle(&mut rt);
    assert!(drawn(&rt, "fx-ev-customer"), "Wednesday from the week held");
}

#[test]
fn the_ranges_ahead_are_fetched_one_at_a_time_after_a_whole_fetch() {
    let mut rt = shown(CalView::WorkWeek);
    let first = asked(&rt);
    // One asked after the week shown came whole: the next week alone.
    assert_eq!(rt.state.m.read().calendar.cache.shown(), Some(CalView::WorkWeek.range(fx::today())));
    land(&mut rt, next_week(), first, Ahead::Back, Ok(next_weeks()), Vec::new(), true);
    assert_eq!(asked(&rt), first + 1, "then the week before, once the next is in");
    land(&mut rt, week_before(), first + 1, Ahead::Done, Ok(Vec::new()), Vec::new(), true);
    assert_eq!(asked(&rt), first + 1, "and nothing after it");
    assert!(rt.state.m.read().calendar.cache.holds(week_before()) && rt.state.m.read().calendar.cache.holds(next_week()));

    // A fetch whose calendars didn't all answer leads to nothing more.
    let mut rt = shown(CalView::WorkWeek);
    let first = asked(&rt);
    land(&mut rt, next_week(), first, Ahead::Back, Ok(next_weeks()), Vec::new(), false);
    assert_eq!(asked(&rt), first, "the mailbox isn't asked more after a fetch that wasn't answered whole");
    assert!(!rt.state.m.read().calendar.cache.holds(next_week()), "nor is it held");
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    assert!(!drawn(&rt, "fx-ev-kickoff"), "so the step waits for its fetch");
}

#[test]
fn a_calendar_that_failed_is_not_drawn_as_one_with_no_events() {
    let mut rt = shown(CalView::WorkWeek);
    assert!(drawn(&rt, "fx-ev-deploy"), "the shared calendar's event");
    // The days shown fetched again; the shared calendar fails this time.
    rt.update(|s, _| s.load_calendar());
    let range = rt.state.ui.cal.range();
    let generation = asked(&rt);
    land(&mut rt, range, generation, Ahead::Both, Ok(fx::own_events()), Vec::new(), false);
    assert!(drawn(&rt, "fx-ev-deploy"), "still drawn from the whole fetch held");
    assert!(rt.state.m.read().calendar.cache.held(range).is_some_and(|(_, shared)| shared.iter().any(|e| e.id == "fx-ev-deploy")));
}

#[test]
fn the_users_own_calendar_unread_changes_nothing() {
    let mut rt = shown(CalView::WorkWeek);
    let ahead = asked(&rt);
    land(&mut rt, next_week(), ahead, Ahead::Back, Err(anyhow::anyhow!("an invented failure")), next_weeks(), true);
    assert!(!rt.state.m.read().calendar.cache.holds(next_week()), "nothing held from half a fetch");
    assert_eq!(asked(&rt), ahead, "and nothing more asked");
    let range = rt.state.ui.cal.range();
    land(&mut rt, range, ahead, Ahead::Both, Err(anyhow::anyhow!("an invented failure")), Vec::new(), true);
    assert!(drawn(&rt, "fx-ev-customer") && drawn(&rt, "fx-ev-deploy"), "the days shown keep what they had");
}

#[test]
fn a_change_of_the_calendars_shown_drops_what_is_held() {
    let mut rt = shown(CalView::WorkWeek);
    let ahead = asked(&rt);
    land(&mut rt, next_week(), ahead, Ahead::Back, Ok(next_weeks()), Vec::new(), true);
    assert!(rt.state.m.read().calendar.cache.holds(next_week()));
    tap(&mut rt, "cal-list");
    settle(&mut rt);
    testing::tap_label(&mut rt, "menuitemcheckbox", "Fixture Holidays");
    settle(&mut rt);
    assert!(!rt.state.m.read().calendar.cache.holds(next_week()), "every range held may be stale");
    assert!(asked(&rt) > ahead, "and the days shown are fetched");
    testing::press(&mut rt, rune::Key::Escape, rune::Mods::default());
    settle(&mut rt);
    tap(&mut rt, "cal-next");
    settle(&mut rt);
    assert!(!drawn(&rt, "fx-ev-kickoff"), "the next week waits for its fetch");
}
