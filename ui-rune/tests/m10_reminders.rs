//! Meeting reminders over the calendar's invented fixtures, offline: a
//! reminder joins the sidebar's stack when it comes due on the poll clock
//! and leaves five minutes into its meeting; Snooze puts it away until its
//! time, Dismiss for good, Join takes it off and reads the event; the card
//! opens the event.

use chrono::Duration;
use rune::Runtime;
use teams_core::api::client::GraphReminder;
use teams_model::AppView;
use teams_model::calendar::CalView;
use teams_rune::testing::{self, calendar as fx, settle, tap};
use teams_rune::{Layer, Teams};

fn reminder(s: &Teams, id: &str, start_in: i64, fire_in: i64) -> GraphReminder {
    let now = s.ui.cal.wall.now_utc(s.ui.clock.now());
    GraphReminder {
        event_id: id.to_owned(),
        subject: format!("Fixture {id}"),
        location: String::new(),
        start: now + Duration::minutes(start_in),
        fire: now + Duration::minutes(fire_in),
    }
}

/// `seconds` of the poll clock, a frame a second.
fn wait(rt: &mut Runtime<Teams>, seconds: u32) {
    for _ in 0..seconds {
        rt.frame(1.0);
    }
}

/// Bring the pointer onto the stack's card for `event_id`: onto the
/// stack, which fans out, then onto the card where it went.
fn hover(rt: &mut Runtime<Teams>, event_id: &str) {
    let key = format!("activity-card-meeting:{event_id}");
    for _ in 0..2 {
        let (x, y) = rt.find(&key).expect("the card");
        rt.pointer_move(x, y);
        settle(rt);
    }
}

#[test]
fn a_reminder_joins_the_stack_when_it_comes_due_and_leaves_once_the_meeting_is_under_way() {
    let mut rt = testing::runtime(fx::shown(CalView::WorkWeek));
    rt.update(|s, _| {
        let list = vec![reminder(s, "fx-r1", 3, 1)];
        s.on_reminders(Ok(list));
    });
    wait(&mut rt, 2);
    assert!(rt.find("activity-card-meeting:fx-r1").is_none(), "not due yet");
    wait(&mut rt, 60);
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-r1").is_some(), "due a minute in, on the half minute's tick");
    let line = testing::element(&rt, "activity-line-meeting:fx-r1").text;
    assert_eq!(line.as_deref(), Some("Fixture fx-r1"));
    // Five minutes into the meeting it goes by itself.
    wait(&mut rt, 7 * 60);
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-r1").is_none());
}

#[test]
fn snooze_puts_the_card_away_until_shortly_before_the_start() {
    let mut rt = testing::runtime(fx::ringing());
    settle(&mut rt);
    hover(&mut rt, "fx-ev-customer");
    assert!(rt.state.ui.activity.stack_open);
    tap(&mut rt, "meeting-snooze-meeting:fx-ev-customer");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::SnoozeMenu));
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "5 minutes before start"), "{texts:?}");
    tap(&mut rt, "snooze-choice-0");
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_none(), "put away");
    assert!(rt.state.ui.layers.snooze_menu.is_none());
    // The meeting is ten minutes out: it rings again at five before.
    wait(&mut rt, 4 * 60);
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_none());
    wait(&mut rt, 70);
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_some(), "back");
}

#[test]
fn dismiss_takes_the_card_off_for_good() {
    let mut rt = testing::runtime(fx::ringing());
    settle(&mut rt);
    hover(&mut rt, "fx-ev-pairing");
    tap(&mut rt, "activity-dismiss-meeting:fx-ev-pairing");
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-ev-pairing").is_none());
    // The list asked for again doesn't bring it back.
    rt.update(|s, _| {
        let list = fx::reminder_list(s);
        s.on_reminders(Ok(list));
    });
    wait(&mut rt, 31);
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-ev-pairing").is_none());
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_some());
}

#[test]
fn join_takes_the_card_off_and_opens_the_meeting_or_its_event() {
    let mut rt = testing::runtime(fx::ringing());
    settle(&mut rt);
    hover(&mut rt, "fx-ev-customer");
    tap(&mut rt, "meeting-join-meeting:fx-ev-customer");
    settle(&mut rt);
    assert!(rt.find("activity-card-meeting:fx-ev-customer").is_none());
    // The event read: with a Teams link it is opened in the browser and
    // nothing in the window changes.
    let mut event = fx::customer_detail();
    event.online_meeting = serde_json::from_value(serde_json::json!({ "joinUrl": "https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx%40thread.v2/0" })).ok();
    rt.update(|s, _| s.show_view(AppView::Chat));
    let e = event.clone();
    rt.update(move |s, tx| {
        s.on_reminder_event(true, Ok(e), tx);
    });
    assert!(rt.state.ui.shell.view == AppView::Chat);
    assert!(rt.state.ui.layers.event_modal.is_none());
    // Pressing a card (no join) shows the event in the calendar.
    rt.update(move |s, tx| {
        s.on_reminder_event(false, Ok(event), tx);
    });
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == AppView::Calendar);
    assert_eq!(rt.state.ui.layers.event_modal.as_ref().map(|m| m.event.id.as_str()), Some("fx-ev-customer"));
}

#[test]
fn the_stack_fans_out_under_the_pointer_with_the_meetings_buttons() {
    let mut rt = testing::runtime(fx::ringing());
    settle(&mut rt);
    assert!(rt.find("meeting-join-meeting:fx-ev-pairing").is_none(), "collapsed: no buttons");
    let collapsed = rt.presented("activity-stack").map(|(r, _)| r[3]).unwrap_or_default();
    hover(&mut rt, "fx-ev-pairing");
    let open = rt.presented("activity-stack").map(|(r, _)| r[3]).unwrap_or_default();
    assert!(open > collapsed, "fanned out: {collapsed} to {open}");
    assert!(rt.find("meeting-join-meeting:fx-ev-pairing").is_some());
    assert!(rt.find("meeting-snooze-meeting:fx-ev-pairing").is_some());
    // The soonest is in front: the pairing starts first.
    let cards = testing::keys(&rt, "activity-card-meeting:");
    assert_eq!(cards.len(), 2, "two due; the third not yet");
}
