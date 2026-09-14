//! Meeting reminders, as the official client raises them: Exchange keeps a
//! reminder time per event (the lead the event was made with); we ask it
//! for the day's reminders now and then, and when one comes due a desktop
//! notification says what starts when, with Join and Dismiss. Join goes to
//! the pre-join screen, where devices and mute are chosen, never straight
//! into the meeting; the notification itself opens the event.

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
            self.notify_reminder(&r, cx);
        }
    }

    fn notify_reminder(&self, r: &GraphReminder, cx: &mut Context<Self>) {
        let skip = |why: &str| log::info!("meeting reminder for {:?} skipped: {why}", r.subject);
        if std::env::var_os("TEAMS_NO_NOTIFY").is_some() {
            return skip("notifications are off for this run");
        }
        if self.my_presence.as_ref().and_then(|p| p.availability.as_deref()) == Some("DoNotDisturb") {
            return skip("do not disturb");
        }
        let start = r.start.with_timezone(&chrono::Local);
        let minutes = (r.start - chrono::Utc::now()).num_minutes();
        let when = if minutes <= 0 {
            "Starting now".to_string()
        } else if minutes == 1 {
            "Starts in 1 minute".to_string()
        } else {
            format!("Starts in {minutes} minutes")
        };
        let mut body = format!("{when} · {}", start.format("%-I:%M %p"));
        if !r.location.is_empty() {
            body.push_str(&format!(" · {}", r.location));
        }
        let title = if r.subject.is_empty() { "Meeting".to_string() } else { r.subject.clone() };
        log::info!("meeting reminder shown for {title:?}: {body}");
        let image = crate::notify::installed_icon_path().filter(|p| p.exists()).map(gpui::SystemNotificationImage::Path);
        cx.show_system_notification(gpui::SystemNotification {
            tag: SharedString::from(format!("reminder:{}", r.event_id)),
            title: SharedString::from(title),
            body: SharedString::from(body),
            actions: vec![
                gpui::SystemNotificationAction { id: "join".into(), label: "Join".into() },
                gpui::SystemNotificationAction { id: "dismiss".into(), label: "Dismiss".into() },
            ],
            image,
        });
        if self.prefs.notification_sound {
            if let Some(sound) = &self.notify_sound {
                sound.play();
            }
        }
    }

    /// The reminder was clicked: Join goes to the pre-join screen for the
    /// meeting (or opens the event when it has no Teams link); the body
    /// opens the event in the calendar; Dismiss just closes it.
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

fn reminder_key(r: &GraphReminder) -> String {
    format!("{}@{}", r.event_id, r.fire.timestamp())
}
