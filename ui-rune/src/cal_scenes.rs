//! The calendar's fixtures and scenes (`--scene calendar`, ...): a week of
//! invented meetings around the fixtures' Wednesday, October 28 2026 at
//! 10:20 (overlapping ones, the user's own, a shared calendar's, all-day
//! ones running past the week's edges, a cancelled one), Outlook's usual
//! working week, the calendars to tick, and the layers each scene opens.
//! The people and meetings are made up.

use chrono::{Duration, NaiveDate, NaiveDateTime};
use teams_core::api::client::GraphReminder;
use teams_core::api::models::{GraphCalendar, GraphEmail, GraphEvent, WorkingHours};
use teams_model::EventVm;
use teams_model::calendar::{Ahead, CalDrag, CalView};
use teams_model::new_event::{EventPicker, EventView};

use crate::calendar::Fetched;
use crate::state::Teams;

/// The fixtures' today.
pub fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 10, 28).unwrap_or_default()
}

fn at(day: NaiveDate, h: u32, m: u32) -> NaiveDateTime {
    day.and_hms_opt(h, m, 0).unwrap_or_default()
}

pub fn recurring_pairing(s: &mut Teams) {
    let mut model = s.m.write();
    let Some(pairing) = model.calendar.events.iter_mut().find(|event| event.id == "fx-ev-pairing") else { return };
    pairing.series = true;
    let mut next = pairing.clone();
    next.id.push_str("-next");
    // (A week on by the wall clock, whatever daylight saving does between.)
    let week_on = |at: chrono::DateTime<chrono::Local>| (at.naive_local() + Duration::days(7)).and_local_timezone(chrono::Local).single();
    next.start = next.start.and_then(week_on);
    next.end = next.end.and_then(week_on);
    model.calendar.events.push(next);
}

pub fn calendar_series(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    recurring_pairing(s);
    s.open_calendar_find();
    s.set_calendar_find_text("pairing");
}

pub fn calendar_compact(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.open_compact_event(at(today(), 14, 0), at(today(), 14, 30));
    s.ui.new_event.title = rune::TextEdit::new("Design review");
    s.ui.new_event.title.focused = true;
}

/// An event of the user's own calendar.
pub fn event(id: &str, subject: &str, start: NaiveDateTime, end: NaiveDateTime) -> EventVm {
    let local = |t: NaiveDateTime| t.and_local_timezone(chrono::Local).single();
    EventVm {
        id: id.to_owned(),
        subject: subject.to_owned(),
        location: String::new(),
        organizer: "Mira Okafor".to_owned(),
        online: false,
        start: local(start),
        end: local(end),
        all_day: false,
        cancelled: false,
        join_url: None,
        series: false,
        response: Some("Accepted".to_owned()),
        chat_id: None,
        body_preview: String::new(),
        calendar: None,
        calendar_id: None,
    }
}

/// An online meeting with its join link and chat.
fn online(mut e: EventVm, thread: &str) -> EventVm {
    e.online = true;
    e.join_url = Some(format!("https://teams.microsoft.com/l/meetup-join/19%3ameeting_{thread}%40thread.v2/0"));
    e.chat_id = Some(format!("19:meeting_{thread}@thread.v2"));
    e.body_preview = "Microsoft Teams meeting\nJoin on your computer, mobile app or room device\nJoin the meeting now\nMeeting ID: 000 000 000 000\n________________\nFor organizers: Meeting options".to_owned();
    e
}

fn mine(mut e: EventVm) -> EventVm {
    e.organizer = crate::testing::fixture_me().name;
    e.response = Some("Organizer".to_owned());
    e
}

fn answered(mut e: EventVm, response: &str) -> EventVm {
    e.response = Some(response.to_owned());
    e
}

fn all_day(id: &str, subject: &str, first: NaiveDate, days: i64) -> EventVm {
    let mut e = event(id, subject, first.and_hms_opt(0, 0, 0).unwrap_or_default(), (first + Duration::days(days)).and_hms_opt(0, 0, 0).unwrap_or_default());
    e.all_day = true;
    e
}

/// The user's own week of meetings.
pub fn own_events() -> Vec<EventVm> {
    let d = today();
    let (mon, tue, thu, fri) = (d - Duration::days(2), d - Duration::days(1), d + Duration::days(1), d + Duration::days(2));
    let mut review = mine(event("fx-ev-review", "Design review", at(mon, 10, 0), at(mon, 11, 0)));
    review.location = "Room Aurora".to_owned();
    vec![
        online(event("fx-ev-standup-mon", "Standup", at(mon, 9, 0), at(mon, 9, 15)), "fx-standup"),
        review,
        answered(event("fx-ev-roadmap", "Roadmap sync", at(mon, 10, 30), at(mon, 11, 30)), "TentativelyAccepted"),
        {
            // Called off by its organizer, still on the calendar.
            let mut e = answered(event("fx-ev-lunch", "Lunch talk", at(mon, 12, 0), at(mon, 13, 0)), "NotResponded");
            e.cancelled = true;
            e
        },
        online(event("fx-ev-standup", "Standup", at(d, 9, 0), at(d, 9, 15)), "fx-standup"),
        mine(event("fx-ev-pairing", "Pairing", at(d, 10, 0), at(d, 10, 45))),
        online(event("fx-ev-customer", "Customer call", at(d, 13, 0), at(d, 14, 0)), "fx-customer"),
        answered(event("fx-ev-office", "Office hours", at(d, 13, 30), at(d, 14, 30)), "TentativelyAccepted"),
        event("fx-ev-interview", "Interview", at(d, 13, 45), at(d, 14, 15)),
        answered(event("fx-ev-planning", "Planning", at(thu, 15, 0), at(thu, 16, 0)), "Declined"),
        mine(event("fx-ev-demo", "Demo day", at(fri, 16, 0), at(fri, 17, 30))),
        all_day("fx-ev-conference", "Conference", d - Duration::days(5), 5),
        all_day("fx-ev-offsite", "Offsite", thu, 6),
        {
            let mut e = event("fx-ev-review-tue", "Release train", at(tue, 14, 0), at(tue, 15, 30));
            e.series = true;
            e
        },
    ]
}

/// The shared calendar's events.
pub fn shared_events() -> Vec<EventVm> {
    let d = today();
    let mut holiday = all_day("fx-ev-holiday", "Holiday", d + Duration::days(2), 1);
    holiday.calendar = Some("Engineering".to_owned());
    holiday.calendar_id = Some("fx-cal-eng".to_owned());
    let mut deploy = event("fx-ev-deploy", "Deploy window", at(d - Duration::days(1), 16, 0), at(d - Duration::days(1), 17, 0));
    // Organized by the calendar itself, as a department's PTO is.
    deploy.organizer = "Engineering".to_owned();
    deploy.calendar = Some("Engineering".to_owned());
    deploy.calendar_id = Some("fx-cal-eng".to_owned());
    vec![holiday, deploy]
}

fn graph_calendar(id: &str, name: &str, default: bool) -> GraphCalendar {
    let owner = if default { GraphEmail { name: "Alex Brandt".to_owned(), address: "alex@example.com".to_owned() } } else { GraphEmail { name: name.to_owned(), address: "eng@example.com".to_owned() } };
    GraphCalendar { id: id.to_owned(), name: name.to_owned(), is_default_calendar: default, can_edit: !default, owner: Some(owner) }
}

/// The calendars Graph shows the fixtures' user.
pub fn calendars() -> Vec<GraphCalendar> {
    vec![graph_calendar("fx-cal-default", "Calendar", true), graph_calendar("fx-cal-eng", "Engineering", false), graph_calendar("fx-cal-hol", "Holidays", false)]
}

/// Outlook's usual working week: weekdays, 8 to 5.
pub fn working_hours() -> WorkingHours {
    use chrono::Weekday::*;
    WorkingHours { days: vec![Mon, Tue, Wed, Thu, Fri], start_min: 8 * 60, end_min: 17 * 60 }
}

/// The customer call's details: its attendees and how they answered.
pub fn customer_detail() -> GraphEvent {
    let attendee = |name: &str, address: &str, response: &str, kind: &str| {
        serde_json::json!({ "type": kind, "status": { "response": response }, "emailAddress": { "name": name, "address": address } })
    };
    let json = serde_json::json!({
        "id": "fx-ev-customer",
        "subject": "Customer call",
        "attendees": [
            attendee("Lena Hoffmann", "lena@example.com", "accepted", "required"),
            attendee("Sam Adeyemi", "sam@example.com", "accepted", "required"),
            attendee("Clara Novak", "clara@example.com", "tentativelyAccepted", "optional"),
            attendee("Tomas Varga", "tomas@example.com", "none", "required"),
        ],
        "body": { "contentType": "html", "content": "<p>Agenda: the fixture rollout, then questions.</p><p><a href=\"https://example.com/agenda\">The agenda</a></p>" }
    });
    serde_json::from_value(json).unwrap_or_default()
}

/// The fixtures signed in, the calendar shown in `view` on the fixtures'
/// week with its events, calendars and working hours loaded.
pub fn shown(view: CalView) -> Teams {
    let mut s = crate::scenes::fixtures();
    s.m.write().me = crate::testing::fixture_me();
    for (id, name) in [("fx-mira", "Mira Okafor"), ("fx-lena", "Lena Hoffmann"), ("fx-sam", "Sam Adeyemi")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.m.write().prefs.shown_calendars = vec!["fx-cal-eng".to_owned()];
    s.ui.cal.view = view;
    s.show_view(teams_model::AppView::Calendar);
    s.load_calendar();
    land(&mut s, Ok(own_events()), shared_events());
    s.on_working_hours(Ok(working_hours()));
    s
}

/// The days shown's fetch (the newest asked for) landing whole, with the
/// fixtures' calendars listed.
pub fn land(s: &mut Teams, own: anyhow::Result<Vec<EventVm>>, shared: Vec<EventVm>) -> bool {
    let generation = s.m.read().calendar.load_gen;
    let range = s.ui.cal.range();
    s.on_calendar_fetched(range, generation, Ahead::Both, Fetched { own, shared, whole: true, listed: Some(calendars()) })
}

/// Reminders due now and in a few minutes, for the stack.
pub fn reminder_list(s: &Teams) -> Vec<GraphReminder> {
    let now = s.ui.cal.wall.now_utc(s.ui.clock.now());
    let r = |id: &str, subject: &str, start_in: i64, fire_in: i64| GraphReminder {
        event_id: id.to_owned(),
        subject: subject.to_owned(),
        location: "Microsoft Teams Meeting".to_owned(),
        start: now + Duration::minutes(start_in),
        fire: now + Duration::minutes(fire_in),
    };
    vec![r("fx-ev-customer", "Customer call", 10, 0), r("fx-ev-pairing", "Pairing", 3, -1), r("fx-ev-planning", "Planning", 90, 75)]
}

/// The calendar with two reminders ringing in the sidebar's stack.
pub fn ringing() -> Teams {
    let mut s = shown(CalView::WorkWeek);
    let list = reminder_list(&s);
    s.on_reminders(Ok(list));
    s.tick_reminders();
    s
}

/// The calendar's scenes, by name (`scenes::SCENES` lists them).
pub fn calendar(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
}

/// The work week with the meeting that is on now (the pairing) one that
/// can be joined, and the one after it not answered: Join on a card, and
/// an answer owed said in words.
pub fn calendar_join(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    for e in s.m.write().calendar.own.iter_mut() {
        match e.id.as_str() {
            "fx-ev-pairing" => {
                e.online = true;
                e.join_url = Some("https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx-pairing%40thread.v2/0".to_owned());
            }
            "fx-ev-demo" => e.response = None,
            _ => {}
        }
    }
    s.merge_events();
}

pub fn calendar_week(s: &mut Teams) {
    *s = shown(CalView::Week);
}

pub fn calendar_day(s: &mut Teams) {
    *s = shown(CalView::Day);
}

pub fn calendar_month(s: &mut Teams) {
    *s = shown(CalView::Month);
}

pub fn calendar_folded(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    let mut events = own_events();
    for i in 0..8 {
        events.push(all_day(&format!("fx-ev-trip-{i}"), &format!("Trip {i}"), today() - Duration::days(1), 2));
    }
    s.m.write().calendar.own = events;
    s.merge_events();
}

pub fn calendar_drag(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    let e = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-pairing").cloned();
    if let Some(mut drag) = e.and_then(|e| CalDrag::carry(&e, 10 * 60)) {
        drag.follow(today() - Duration::days(2), 3, 15 * 60);
        s.ui.cal.drag = Some(drag);
    }
}

pub fn calendar_blocking(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    let mut drag = CalDrag::create(4, today() + Duration::days(2), 11 * 60);
    drag.follow(today(), 4, 12 * 60 + 30);
    s.ui.cal.drag = Some(drag);
}

pub fn event_flyout(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.on_event_detail(Ok(customer_detail()));
    let found = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned();
    if let Some(e) = found {
        s.ui.cal.press = Some(crate::calendar::Press { key: "evb-fx-ev-customer".to_owned(), x: 20.0, y: 14.0 });
        s.open_event_flyout(e, "evb-fx-ev-customer");
    }
}

pub fn event_modal(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.on_event_detail(Ok(customer_detail()));
    let found = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-customer").cloned();
    if let Some(e) = found {
        s.open_event(e);
    }
}

pub fn event_menu(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    let found = s.m.read().calendar.events.iter().find(|e| e.id == "fx-ev-pairing").cloned();
    if let Some(e) = found {
        s.open_event_menu(e, (520.0, 420.0));
    }
}

pub fn calendars_menu(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.open_calendars_menu();
}

pub fn new_event(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    new_event_with_people(s);
}

pub fn new_event_scheduler(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    new_event_with_people(s);
    s.set_event_view(EventView::Scheduler);
}

pub fn new_event_picker(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.open_new_event();
    s.open_event_picker(EventPicker::StartDate, "ev-preview-day");
}

/// New event's Show as list, one of its lists that are rune_kit's Menu.
pub fn new_event_showas(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.open_new_event();
    s.open_event_picker(EventPicker::ShowAs, "ev-showas");
}

/// New event's calendars, opened at a press on its calendar's button (the
/// list ours, as the Calendars menu: its names are names).
pub fn new_event_calendars(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.open_new_event();
    s.open_event_picker_at(EventPicker::Calendar, "ev-calendar", Some((190.0, 160.0)));
}

pub fn new_event_suggest(s: &mut Teams) {
    *s = shown(CalView::WorkWeek);
    s.open_new_event();
    // Typed into the attendee field, which has the keyboard.
    s.ui.new_event.title.focused = false;
    s.ui.new_event.attendee = rune::TextEdit::new("le");
    s.ui.new_event.attendee.focused = true;
    let seq = s.ui.new_event.attendee_seq;
    s.on_attendee_results(seq, false, Ok(people()));
}

pub fn reminders(s: &mut Teams) {
    *s = ringing();
    s.ui.activity.stack_open = true;
    s.ui.activity.hovered_card = Some("meeting:fx-ev-pairing".to_owned());
}

/// The Activity view with reminders over the invented feed: the pairing
/// ringing, the customer call snoozed.
pub fn activity_alerts(s: &mut Teams) {
    *s = crate::panel_scenes::activity();
    let list = reminder_list(s);
    s.on_reminders(Ok(list));
    s.tick_reminders();
    s.snooze_meeting_alert("fx-ev-customer", teams_model::reminders::Snooze::BeforeStart(5));
}

pub fn snooze_menu(s: &mut Teams) {
    *s = ringing();
    s.ui.activity.stack_open = true;
    s.ui.activity.hovered_card = Some("meeting:fx-ev-customer".to_owned());
    s.open_snooze_menu("fx-ev-customer", "meeting-snooze-meeting:fx-ev-customer".to_owned());
}

/// People the attendee lookup finds.
pub fn people() -> Vec<teams_core::api::models::Person> {
    let p = |id: &str, name: &str, email: &str| teams_core::api::models::Person { object_id: id.to_owned(), display_name: name.to_owned(), email: Some(email.to_owned()) };
    vec![p("fx-lena", "Lena Hoffmann", "lena@example.com"), p("fx-leo", "Leo Brandt", "leo@example.com")]
}

/// A new event for the fixtures' Wednesday afternoon with two people
/// invited and their free/busy in.
fn new_event_with_people(s: &mut Teams) {
    s.open_new_event_at(Some((at(today(), 14, 0), at(today(), 15, 0))));
    s.ui.new_event.title = rune::TextEdit::new("Kickoff");
    s.ui.new_event.location = rune::TextEdit::new("Room Aurora");
    for (i, p) in people().into_iter().enumerate() {
        s.add_event_attendee(p, i == 1);
    }
    s.on_my_email(Ok("alex@example.com".to_owned()));
    let seq = s.ui.new_event.schedule_seq;
    let free = "0".repeat(48 * 3);
    let busy = "0".repeat(28) + "22" + &"0".repeat(48 * 3 - 30);
    let views = vec![
        teams_core::api::client::ScheduleView { email: "alex@example.com".to_owned(), view: "0".repeat(18) + "2222" + &"0".repeat(48 * 3 - 22) },
        teams_core::api::client::ScheduleView { email: "lena@example.com".to_owned(), view: busy },
        teams_core::api::client::ScheduleView { email: "leo@example.com".to_owned(), view: free },
    ];
    s.on_event_schedule(seq, today(), Ok(views));
    s.on_categories(Ok(vec![("Fixture red".to_owned(), "preset0".to_owned()), ("Fixture green".to_owned(), "preset3".to_owned())]));
}
