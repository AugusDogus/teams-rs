//! Meeting reminders: Exchange keeps a reminder time per event (the lead
//! the event was made with); we ask it for the day's reminders now and
//! then, and when one comes due a card joins the sidebar's notification
//! stack, where the other notifications live, saying what starts when,
//! with Join, Snooze (five minutes) and Dismiss. Join goes to the pre-join
//! screen, where devices and mute are chosen, never straight into the
//! meeting; the card itself opens the event. The card leaves on its own
//! five minutes into the meeting. (No desktop notification: the official
//! client raises none for a reminder, and one left on the desktop outlives
//! the meeting.)

use std::time::Duration;

use super::*;
use crate::api::client::GraphReminder;

/// How far ahead reminders are fetched, and how often.
const HORIZON: chrono::Duration = chrono::Duration::hours(24);
pub(super) const REFRESH: Duration = Duration::from_secs(600);

impl AppRoot {
    /// Ask Exchange for the reminders due in the day ahead.
    pub(super) fn load_reminders(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.meeting_reminders {
            return;
        }
        let client = self.client.clone();
        let now = chrono::Utc::now();
        // A little back too: a reminder due while we weren't running still
        // shows if its meeting hasn't started.
        self.spawn_api(cx, async move { client.reminder_view(now - chrono::Duration::hours(1), now + HORIZON).await }, |this, result, _| {
            match result {
                Ok(list) => {
                    this.reminders = list;
                    this.reminders_loaded_at = Some(std::time::Instant::now());
                }
                Err(e) => log::warn!("reminders: {e:#}"),
            }
        });
    }

    /// Once in a while: raise what has come due, and refresh the list.
    pub(super) fn tick_reminders(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.meeting_reminders {
            return;
        }
        if self.reminders_loaded_at.is_none_or(|t| t.elapsed() > REFRESH) {
            self.load_reminders(cx);
        }
        let now = chrono::Utc::now();
        let due: Vec<GraphReminder> = self
            .reminders
            .iter()
            .filter(|r| r.fire <= now && r.start + chrono::Duration::minutes(5) > now)
            .filter(|r| !self.reminders_fired.contains(&reminder_key(r)))
            .cloned()
            .collect();
        for r in due {
            self.reminders_fired.insert(reminder_key(&r));
            if std::env::var_os("TEAMS_NO_NOTIFY").is_none() {
                self.raise_meeting_alert(&r);
            }
        }
        // A snooze that has run out rings again; a meeting well under way
        // leaves the stack.
        let now_i = std::time::Instant::now();
        let mut rang = false;
        for alert in &mut self.meeting_alerts {
            if alert.snoozed_until.is_some_and(|t| t <= now_i) {
                alert.snoozed_until = None;
                rang = true;
            }
        }
        let before = self.meeting_alerts.len();
        self.meeting_alerts.retain(|a| a.start + chrono::Duration::minutes(5) > now);
        if rang {
            self.play_alert_sound();
        }
        if rang || self.meeting_alerts.len() != before {
            cx.notify();
        }
    }

    /// The meeting alerts the stack shows now: not snoozed, soonest first.
    pub(super) fn meeting_cards(&self) -> Vec<ActivityCard> {
        let now = chrono::Utc::now();
        let mut alerts: Vec<&MeetingAlert> = self.meeting_alerts.iter().filter(|a| a.snoozed_until.is_none()).collect();
        alerts.sort_by_key(|a| a.start);
        alerts
            .into_iter()
            .map(|a| {
                let start = a.start.with_timezone(&chrono::Local);
                let minutes = (a.start - now).num_minutes();
                let when = if minutes <= 0 {
                    "Starting now".to_string()
                } else if minutes == 1 {
                    "Starts in 1 minute".to_string()
                } else {
                    format!("Starts in {minutes} minutes")
                };
                let mut preview = format!("{when} · {}", start.format("%-I:%M %p"));
                if !a.location.is_empty() {
                    preview.push_str(&format!(" · {}", a.location));
                }
                ActivityCard {
                    id: format!("meeting:{}", a.event_id),
                    actor: String::new(),
                    actor_id: String::new(),
                    line: if a.subject.is_empty() { "Meeting".to_string() } else { a.subject.clone() },
                    preview,
                    when: a.start.to_rfc3339(),
                    kind: CardKind::Meeting,
                }
            })
            .collect()
    }

    /// Dev hook: `TEAMS_DEBUG_REMINDER=<minutes>` raises an alert for a
    /// made-up meeting that many minutes out, so the card can be looked at
    /// without waiting on Exchange.
    pub(super) fn debug_meeting_alert(&mut self) {
        let Some(minutes) = std::env::var("TEAMS_DEBUG_REMINDER").ok().and_then(|m| m.parse::<i64>().ok()) else { return };
        let start = chrono::Utc::now() + chrono::Duration::minutes(minutes);
        self.raise_meeting_alert(&GraphReminder {
            event_id: "debug-reminder".into(),
            subject: "App Dev AI Security".into(),
            location: "Microsoft Teams Meeting".into(),
            start,
            fire: start,
        });
    }

    /// A reminder has come due: its meeting joins the stack (once), with a
    /// sound as a message would bring.
    fn raise_meeting_alert(&mut self, r: &GraphReminder) {
        if self.meeting_alerts.iter().any(|a| a.event_id == r.event_id) || self.meeting_alerts_dismissed.contains(&r.event_id) {
            return;
        }
        log::info!("meeting alert shown for {:?}", r.subject);
        self.meeting_alerts.push(MeetingAlert {
            event_id: r.event_id.clone(),
            subject: r.subject.clone(),
            location: r.location.clone(),
            start: r.start,
            snoozed_until: None,
        });
        self.play_alert_sound();
    }

    fn play_alert_sound(&self) {
        if self.prefs.notification_sound
            && self.my_presence.as_ref().and_then(|p| p.availability.as_deref()) != Some("DoNotDisturb")
        {
            if let Some(sound) = &self.notify_sound {
                sound.play();
            }
        }
    }

    /// Snooze: the card leaves for five minutes and comes back with its
    /// sound.
    pub(in crate::ui) fn snooze_meeting_alert(&mut self, event_id: &str, cx: &mut Context<Self>) {
        if let Some(a) = self.meeting_alerts.iter_mut().find(|a| a.event_id == event_id) {
            a.snoozed_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(5 * 60));
        }
        cx.notify();
    }

    /// Dismiss: the card goes, and this reminder stays gone.
    pub(in crate::ui) fn dismiss_meeting_alert(&mut self, event_id: &str, cx: &mut Context<Self>) {
        self.meeting_alerts.retain(|a| a.event_id != event_id);
        self.meeting_alerts_dismissed.insert(event_id.to_string());
        cx.notify();
    }

    /// The card was clicked: the event opens in the calendar.
    pub(in crate::ui) fn open_meeting_alert(&mut self, event_id: &str, cx: &mut Context<Self>) {
        self.reminder_response(event_id.to_string(), None, cx);
    }

    /// Join: the card goes, and the meeting's pre-join screen opens (or
    /// the event, when it has no Teams link).
    pub(in crate::ui) fn join_meeting_alert(&mut self, event_id: &str, cx: &mut Context<Self>) {
        self.dismiss_meeting_alert(event_id, cx);
        self.reminder_response(event_id.to_string(), Some("join"), cx);
    }

    /// The card was acted on: Join goes to the pre-join screen for the
    /// meeting (or opens the event when it has no Teams link); anything else
    /// opens the event in the calendar. (Also the desktop notification's
    /// response, for one shown by an older build.)
    pub(super) fn reminder_response(&mut self, event_id: String, action: Option<&str>, cx: &mut Context<Self>) {
        if action == Some("dismiss") {
            return;
        }
        let join = action == Some("join");
        let client = self.client.clone();
        let id = event_id.clone();
        self.spawn_api(cx, async move { client.graph_event(&id).await }, move |this, result, cx| {
            let Ok(event) = result else { return };
            let vm = build_event_from_graph(event, "");
            match vm.join_url.clone().filter(|_| join) {
                Some(url) => this.start_call(&url, cx),
                None => {
                    this.settings_page = None;
                    this.show_calendar(cx);
                    this.open_event(vm, cx);
                }
            }
            cx.notify();
        });
    }
}

/// A meeting the stack is reminding about.
pub(super) struct MeetingAlert {
    pub(super) event_id: String,
    pub(super) subject: String,
    pub(super) location: String,
    pub(super) start: chrono::DateTime<chrono::Utc>,
    /// Snoozed: hidden until then.
    pub(super) snoozed_until: Option<std::time::Instant>,
}

fn reminder_key(r: &GraphReminder) -> String {
    format!("{}@{}", r.event_id, r.fire.timestamp())
}
