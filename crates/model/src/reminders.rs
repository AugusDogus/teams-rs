//! Meeting reminders apart from drawing them: Exchange keeps a reminder
//! time per event, and when one comes due its meeting joins the
//! notification stack (once), saying what starts when, until it is
//! dismissed, snoozed (new Outlook's choices: a while from now, or until
//! shortly before the start) or the meeting is five minutes under way. A
//! snooze that runs out rings again. Both apps keep the stack in an
//! [`Alerts`] and tick it on their clock.

use std::collections::HashSet;

use chrono::{DateTime, Duration, Local, Utc};
use teams_core::api::client::GraphReminder;

/// How far ahead reminders are fetched.
pub const HORIZON: Duration = Duration::hours(24);
/// How far back: a reminder due while the app wasn't running still shows
/// if its meeting hasn't started.
pub const LOOKBACK: Duration = Duration::hours(1);
/// How often the list is fetched again.
pub const REFRESH: std::time::Duration = std::time::Duration::from_secs(600);
/// How often the stack is ticked.
pub const TICK: std::time::Duration = std::time::Duration::from_secs(30);
/// How long into its meeting a card stays (and how long one rung back
/// stays even then).
pub const LINGER: Duration = Duration::minutes(5);

/// A meeting the stack is reminding about.
#[derive(Clone, Debug, PartialEq)]
pub struct MeetingAlert {
    pub event_id: String,
    pub subject: String,
    pub location: String,
    pub start: DateTime<Utc>,
    /// Snoozed: hidden until then.
    pub snoozed_until: Option<DateTime<Utc>>,
    /// When the card last appeared (raised, or rung back from a snooze).
    pub shown_at: DateTime<Utc>,
}

impl MeetingAlert {
    /// The card's title: the subject, or "Meeting" for none.
    pub fn title(&self) -> &str {
        if self.subject.is_empty() { "Meeting" } else { &self.subject }
    }
}

/// How long a reminder card is put away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Snooze {
    /// This many minutes from now.
    For(i64),
    /// Until this many minutes before the meeting starts.
    BeforeStart(i64),
}

/// What a tick did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ticked {
    /// A card was raised or rung back from its snooze: the sound plays.
    pub rang: bool,
    /// The stack changed.
    pub changed: bool,
}

/// The stack: the meetings it reminds about, the reminders already
/// raised, and the meetings dismissed (not raised again this run for the
/// time they were at).
#[derive(Clone, Debug, Default)]
pub struct Alerts {
    pub alerts: Vec<MeetingAlert>,
    pub fired: HashSet<String>,
    pub dismissed: HashSet<(String, DateTime<Utc>)>,
}

impl Alerts {
    /// The reminders in `list` come due by `now` and not raised yet, each
    /// marked raised: what joins the stack.
    pub fn take_due(&mut self, list: &[GraphReminder], now: DateTime<Utc>) -> Vec<GraphReminder> {
        let due: Vec<GraphReminder> = list.iter().filter(|r| r.fire <= now && r.start + LINGER > now).filter(|r| !self.fired.contains(&reminder_key(r))).cloned().collect();
        for r in &due {
            self.fired.insert(reminder_key(r));
        }
        due
    }

    /// `r`'s meeting joins the stack, unless it is there or was
    /// dismissed: whether it did. One moved since rings for its new time.
    pub fn raise(&mut self, r: &GraphReminder, now: DateTime<Utc>) -> bool {
        // (Meetings start on a minute: seconds apart is the same start.)
        let moved = |start: DateTime<Utc>| (start - r.start).num_minutes() != 0;
        if self.alerts.iter().any(|a| a.event_id == r.event_id && !moved(a.start)) || self.dismissed.iter().any(|(id, start)| *id == r.event_id && !moved(*start)) {
            return false;
        }
        self.alerts.retain(|a| a.event_id != r.event_id);
        self.alerts.push(MeetingAlert {
            event_id: r.event_id.clone(),
            subject: r.subject.clone(),
            location: r.location.clone(),
            start: r.start,
            snoozed_until: None,
            shown_at: now,
        });
        true
    }

    /// A snooze that has run out rings again; a meeting well under way
    /// leaves the stack, unless snoozed past it or rung back just now.
    pub fn tick(&mut self, now: DateTime<Utc>) -> Ticked {
        let mut rang = false;
        for alert in &mut self.alerts {
            if alert.snoozed_until.is_some_and(|t| t <= now) {
                alert.snoozed_until = None;
                alert.shown_at = now;
                rang = true;
            }
        }
        let before = self.alerts.len();
        self.alerts.retain(|a| a.snoozed_until.is_some() || a.start + LINGER > now || a.shown_at + LINGER > now);
        Ticked { rang, changed: rang || self.alerts.len() != before }
    }

    /// The cards ringing now (not snoozed), soonest first.
    pub fn ringing(&self) -> Vec<&MeetingAlert> {
        let mut out: Vec<&MeetingAlert> = self.alerts.iter().filter(|a| a.snoozed_until.is_none()).collect();
        out.sort_by_key(|a| a.start);
        out
    }

    /// The snoozed ones, the soonest back first.
    pub fn snoozed(&self) -> Vec<&MeetingAlert> {
        let mut out: Vec<&MeetingAlert> = self.alerts.iter().filter(|a| a.snoozed_until.is_some()).collect();
        out.sort_by_key(|a| a.snoozed_until);
        out
    }

    /// How many ring now: the Alerts tab's count, and the bell's dot.
    pub fn ringing_count(&self) -> usize {
        self.alerts.iter().filter(|a| a.snoozed_until.is_none()).count()
    }

    /// The meeting `event_id`'s card, if it is in the stack.
    pub fn get(&self, event_id: &str) -> Option<&MeetingAlert> {
        self.alerts.iter().find(|a| a.event_id == event_id)
    }

    /// The snoozes a card offers, as new Outlook's reminder does: shortly
    /// before the start or at it while the meeting is still ahead, then a
    /// while from now.
    pub fn snooze_choices(&self, event_id: &str, now: DateTime<Utc>) -> Vec<(Snooze, String)> {
        let mut out = Vec::new();
        if let Some(a) = self.get(event_id) {
            let ahead = a.start - now;
            if ahead > Duration::minutes(5) {
                out.push((Snooze::BeforeStart(5), "5 minutes before start".to_string()));
            }
            if ahead > Duration::zero() {
                out.push((Snooze::BeforeStart(0), "At start time".to_string()));
            }
        }
        for (minutes, label) in [(5, "5 minutes"), (10, "10 minutes"), (15, "15 minutes"), (30, "30 minutes"), (60, "1 hour"), (120, "2 hours")] {
            out.push((Snooze::For(minutes), label.to_string()));
        }
        out
    }

    /// Snooze: the card leaves and comes back with its sound, past the
    /// start if the snooze runs that long.
    pub fn snooze(&mut self, event_id: &str, snooze: Snooze, now: DateTime<Utc>) {
        if let Some(a) = self.alerts.iter_mut().find(|a| a.event_id == event_id) {
            a.snoozed_until = Some(match snooze {
                Snooze::For(minutes) => now + Duration::minutes(minutes),
                Snooze::BeforeStart(minutes) => a.start - Duration::minutes(minutes),
            });
        }
    }

    /// Dismiss: the card goes, and this reminder stays gone.
    pub fn dismiss(&mut self, event_id: &str) {
        let (gone, kept) = std::mem::take(&mut self.alerts).into_iter().partition(|a| a.event_id == event_id);
        self.alerts = kept;
        self.dismissed.extend(gone.into_iter().map(|a| (a.event_id, a.start)));
    }

    /// Event `event_id` starts at another time now: its card goes, and
    /// its reminder is raised anew when that time's comes.
    pub fn event_moved(&mut self, event_id: &str) {
        self.alerts.retain(|a| a.event_id != event_id);
        self.fired.retain(|key| key.rsplit_once('@').is_none_or(|(id, _)| id != event_id));
    }

    /// A card dismissed for something that then failed.
    pub fn put_back(&mut self, alert: MeetingAlert) {
        self.dismissed.remove(&(alert.event_id.clone(), alert.start));
        self.alerts.push(alert);
    }

    /// A snooze cut short: the card is back now, quietly.
    pub fn unsnooze(&mut self, event_id: &str, now: DateTime<Utc>) {
        if let Some(a) = self.alerts.iter_mut().find(|a| a.event_id == event_id) {
            a.snoozed_until = None;
            a.shown_at = now;
        }
    }
}

/// A reminder's identity: its event and when it fires (a reminder moved
/// by its organizer fires again).
pub fn reminder_key(r: &GraphReminder) -> String {
    format!("{}@{}", r.event_id, r.fire.timestamp())
}

/// A clock time in the local zone, with the day when it is not `now`'s.
pub fn clock(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    if local.date_naive() == now.with_timezone(&Local).date_naive() {
        local.format(teams_core::clock::time()).to_string()
    } else {
        local.format(if teams_core::clock::is_24_hour() { "%a %H:%M" } else { "%a %-I:%M %p" }).to_string()
    }
}

/// A ringing reminder's line: how far off the start is, the start, the
/// place.
pub fn ringing_line(a: &MeetingAlert, now: DateTime<Utc>) -> String {
    let minutes = (a.start - now).num_minutes();
    let when = if minutes < -1 {
        format!("Started {} minutes ago", -minutes)
    } else if minutes <= 0 {
        "Starting now".to_string()
    } else if minutes == 1 {
        "Starts in 1 minute".to_string()
    } else {
        format!("Starts in {minutes} minutes")
    };
    let mut line = format!("{when} · {}", clock(a.start, now));
    if !a.location.is_empty() {
        line.push_str(&format!(" · {}", a.location));
    }
    line
}

/// A snoozed reminder's line: when it comes back, and the start.
pub fn snoozed_line(a: &MeetingAlert, now: DateTime<Utc>) -> String {
    let back = a.snoozed_until.map(|t| clock(t, now)).unwrap_or_default();
    let start = if a.start <= now { format!("started {}", clock(a.start, now)) } else { format!("starts {}", clock(a.start, now)) };
    let mut line = format!("Back at {back} · {start}");
    if !a.location.is_empty() {
        line.push_str(&format!(" · {}", a.location));
    }
    line
}

/// `TEAMS_DEBUG_REMINDER=<minutes>[,<minutes>…]`: the starts of the
/// made-up meetings a dev hook raises, that many minutes from `now`.
pub fn debug_starts(spec: &str, now: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    spec.split(',').filter_map(|m| m.trim().parse::<i64>().ok()).map(|m| now + Duration::minutes(m)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_793_180_000, 0).unwrap_or_default()
    }

    fn reminder(id: &str, start_in: i64, fire_in: i64) -> GraphReminder {
        GraphReminder {
            event_id: id.into(),
            subject: format!("Fixture {id}"),
            location: String::new(),
            start: now() + Duration::minutes(start_in),
            fire: now() + Duration::minutes(fire_in),
        }
    }

    #[test]
    fn a_reminder_rings_once_when_due_and_leaves_five_minutes_in() {
        let mut alerts = Alerts::default();
        let list = vec![reminder("a", 15, 0), reminder("b", 60, 45), reminder("old", -10, -25)];
        let due = alerts.take_due(&list, now());
        assert_eq!(due.iter().map(|r| r.event_id.as_str()).collect::<Vec<_>>(), ["a"], "b isn't due; old is over");
        assert!(alerts.raise(&due[0], now()));
        assert!(alerts.take_due(&list, now()).is_empty(), "raised once");
        assert_eq!(alerts.ringing_count(), 1);
        assert_eq!(alerts.tick(now() + Duration::minutes(19)), Ticked { rang: false, changed: false });
        assert_eq!(alerts.tick(now() + Duration::minutes(21)), Ticked { rang: false, changed: true });
        assert!(alerts.alerts.is_empty());
    }

    #[test]
    fn a_meeting_moved_here_rings_for_its_new_time_alone() {
        let mut alerts = Alerts::default();
        let due = alerts.take_due(&[reminder("a", 15, 0)], now());
        alerts.raise(&due[0], now());
        alerts.snooze("a", Snooze::BeforeStart(5), now());
        alerts.event_moved("a");
        assert!(alerts.alerts.is_empty(), "nothing rings at the old time");
        // Moved back, it rings again.
        let due = alerts.take_due(&[reminder("a", 15, 0)], now());
        assert!(alerts.raise(&due[0], now()));
    }

    #[test]
    fn a_snooze_puts_it_away_and_it_rings_again() {
        let mut alerts = Alerts::default();
        alerts.raise(&reminder("a", 15, 0), now());
        let choices: Vec<String> = alerts.snooze_choices("a", now()).into_iter().map(|(_, l)| l).collect();
        assert_eq!(choices[..3], ["5 minutes before start", "At start time", "5 minutes"]);
        alerts.snooze("a", Snooze::BeforeStart(5), now());
        assert_eq!(alerts.ringing_count(), 0);
        assert_eq!(alerts.snoozed().len(), 1);
        assert_eq!(alerts.tick(now() + Duration::minutes(9)), Ticked::default());
        assert_eq!(alerts.tick(now() + Duration::minutes(10)), Ticked { rang: true, changed: true });
        assert_eq!(alerts.ringing_count(), 1);
        // Once started, the choices are a while from now alone.
        assert_eq!(alerts.snooze_choices("a", now() + Duration::minutes(16)).len(), 6);
    }

    #[test]
    fn a_dismissed_one_stays_gone() {
        let mut alerts = Alerts::default();
        let r = reminder("a", 15, 0);
        alerts.raise(&r, now());
        alerts.dismiss("a");
        assert!(alerts.alerts.is_empty());
        assert!(!alerts.raise(&r, now()));
    }

    #[test]
    fn lines_say_how_far_off_it_is() {
        let mut a = MeetingAlert { event_id: "a".into(), subject: String::new(), location: "Room 4".into(), start: now() + Duration::minutes(10), snoozed_until: None, shown_at: now() };
        assert!(ringing_line(&a, now()).starts_with("Starts in 10 minutes · "), "{}", ringing_line(&a, now()));
        assert!(ringing_line(&a, now()).ends_with(" · Room 4"));
        assert!(ringing_line(&a, now() + Duration::minutes(10)).starts_with("Starting now"));
        assert!(ringing_line(&a, now() + Duration::minutes(13)).starts_with("Started 3 minutes ago"));
        assert_eq!(a.title(), "Meeting");
        a.snoozed_until = Some(now() + Duration::minutes(5));
        assert!(snoozed_line(&a, now()).starts_with("Back at "));
        assert_eq!(debug_starts("5, x,30", now()), vec![now() + Duration::minutes(5), now() + Duration::minutes(30)]);
    }

    #[test]
    fn a_dismissed_meeting_that_is_moved_rings_for_its_new_time() {
        let mut alerts = Alerts::default();
        alerts.raise(&reminder("a", 15, 0), now());
        alerts.dismiss("a");
        assert!(!alerts.raise(&reminder("a", 15, 0), now()), "not again for the time dismissed");
        let later = now() + Duration::minutes(240);
        let due = alerts.take_due(&[reminder("a", 255, 240)], later);
        assert!(alerts.raise(&due[0], later));
    }

    #[test]
    fn a_card_in_the_stack_takes_its_meetings_new_time() {
        let mut alerts = Alerts::default();
        alerts.raise(&reminder("a", 15, 0), now());
        alerts.snooze("a", Snooze::For(120), now());
        assert!(alerts.raise(&reminder("a", 60, 45), now() + Duration::minutes(45)));
        let card = alerts.get("a").expect("one card");
        assert_eq!((card.start, card.snoozed_until, alerts.alerts.len()), (now() + Duration::minutes(60), None, 1));
    }
}
