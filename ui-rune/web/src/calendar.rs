//! A calendar local to this page. No addresses or invitations leave the demo.
use chrono::{Datelike, Duration, NaiveDateTime};
use teams_core::api::{client::ScheduleView, models::{GraphAttendee, GraphEmail, GraphEvent, GraphResponseStatus}};
use teams_model::new_event::{NewEventDraft, Repeat, SCHEDULE_DAYS};

use crate::{Teams, cal_scenes, layers::Layer};

pub(super) fn seed(s: &mut Teams) {
    let email = "theo.hartley@larkspur.example";
    s.on_my_email(Ok(email.into()));
    let mut model = s.m.write();
    let c = &mut model.calendar;
    for cal in &mut c.calendars {
        if let Some(owner) = &mut cal.owner {
            owner.address = if cal.is_default_calendar { email.into() } else { format!("{}@larkspur.example", cal.name.to_lowercase()) };
        }
    }
    // No Graph request can finish offline. Supply a detail even for
    // appointments with no guests, so their panels never wait for one.
    for event in c.own.iter_mut().chain(&mut c.shared) {
        let mut detail = GraphEvent { id: event.id.clone(), subject: event.subject.clone(), ..Default::default() };
        if event.online {
            for (name, response) in [("Clara Whitmore", "accepted"), ("Felix Calder", "tentativelyAccepted")] {
                detail.attendees.push(GraphAttendee {
                    kind: "required".into(),
                    status: GraphResponseStatus { response: response.into() },
                    email_address: GraphEmail { name: name.into(), address: super::workspace::email(name) },
                });
            }
            let customer = event.id == "fx-ev-customer";
            event.chat_id = (!customer).then(|| super::workspace::STANDUP.into());
            event.body_preview = if customer {
                "Walk through the release plan and take questions.".into()
            } else {
                "Share progress and flag anything blocking the team.".into()
            };
        }
        c.details.insert(event.id.clone(), detail);
    }
    c.cache.clear();
    drop(model);
    s.merge_events();
}

impl Teams {
    /// Give each guest a stable sample schedule. The organizer's busy slots
    /// come from the displayed calendar, including changes made in this tab.
    pub(crate) fn sample_schedule(&mut self, seq: u64, emails: Vec<String>, minutes: i64) {
        let Some(draft) = self.new_event_draft() else { return };
        let from = draft.start.date();
        let earliest = draft.start.max(self.ui.cal.wall.now(self.ui.clock.now()));
        let start = from.and_time(chrono::NaiveTime::MIN);
        let mut views = Vec::new();
        let mut available = vec![true; 48 * SCHEDULE_DAYS as usize];
        for email in emails {
            let calendar = &self.m.read().calendar;
            let mine = calendar.my_email.as_ref() == Some(&email);
            let block = 18 + email.bytes().map(usize::from).sum::<usize>() % 13;
            let mut view = String::new();
            for (i, free) in available.iter_mut().enumerate() {
                let at = start + Duration::minutes(i as i64 * 30);
                let busy = if mine {
                    calendar.own.iter().any(|e| {
                        !e.cancelled && !e.all_day && e.response.as_deref() != Some("Declined")
                            && e.start.zip(e.end).is_some_and(|(a, b)| a.naive_local() < at + Duration::minutes(30) && at < b.naive_local())
                    })
                } else {
                    (block..block + 2).contains(&(i % 48)) || (24..26).contains(&(i % 48))
                };
                view.push(if busy { '2' } else { '0' });
                *free &= at >= earliest && !busy && (16..34).contains(&(i % 48)) && at.weekday().number_from_monday() <= 5;
            }
            views.push(ScheduleView { email, view });
        }
        let slots = ((minutes + 29) / 30) as usize;
        let times = available.windows(slots).enumerate()
            .filter(|(_, window)| window.iter().all(|free| *free))
            .map(|(i, _)| start + Duration::minutes(i as i64 * 30))
            .filter_map(|at| Some((utc(at)?, utc(at + Duration::minutes(minutes))?)))
            .take(10).collect();
        self.on_event_schedule(seq, from, Ok(views));
        self.on_event_suggestions(seq, Ok(times));
    }

    pub(crate) fn save_sample_event(&mut self, draft: NewEventDraft<String>, subject: String, location: String, details: String) {
        if draft.repeat != Repeat::Never {
            self.notify("The demo saves one meeting at a time. Select Event instead of Series to save.");
            return;
        }
        self.ui.web.event_number += 1;
        let id = format!("fx-demo-{}", self.ui.web.event_number);
        let mut event = cal_scenes::event(&id, &subject, draft.start, draft.end);
        if event.start.is_none() || event.end.is_none() {
            self.notify("Choose an unambiguous start and end time.");
            return;
        }
        event.organizer = self.m.read().me.name.clone();
        event.response = Some("Organizer".into());
        event.location = location;
        event.body_preview = details;
        event.all_day = draft.all_day;
        event.online = draft.online;
        if draft.online {
            event.join_url = Some(format!("https://teams.microsoft.com/l/meetup-join/19%3ameeting_{id}%40thread.v2/0"));
        }
        let mut detail = GraphEvent { id: id.clone(), subject, ..Default::default() };
        for (kind, people) in [("required", &draft.required), ("optional", &draft.optional)] {
            detail.attendees.extend(people.iter().map(|p| GraphAttendee {
                kind: kind.into(),
                email_address: GraphEmail { name: p.display_name.clone(), address: p.email.clone().unwrap_or_default() },
                ..Default::default()
            }));
        }
        {
            let c = &mut self.m.write().calendar;
            c.details.insert(id, detail);
            if let Some(cal) = c.calendars.iter().find(|cal| Some(&cal.id) == draft.calendar.as_ref() && !cal.is_default_calendar) {
                event.calendar = Some(cal.name.clone());
                event.calendar_id = Some(cal.id.clone());
                c.shared.push(event.clone());
            } else {
                c.own.push(event.clone());
            }
            c.cache.clear();
        }
        self.close_layer(Layer::NewEventForm);
        self.merge_events();
        self.cal_go_to(draft.start.date());
        self.open_event(event);
        self.notify("Saved in this demo. No invitations were sent.");
    }
}

fn utc(at: NaiveDateTime) -> Option<chrono::DateTime<chrono::Utc>> {
    Some(at.and_local_timezone(chrono::Local).single()?.to_utc())
}
