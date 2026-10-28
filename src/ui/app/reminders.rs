//! Meeting reminders: Exchange keeps a reminder time per event (the lead
//! the event was made with); we ask it for the day's reminders now and
//! then, and when one comes due a card joins the sidebar's notification
//! stack, where the other notifications live, saying what starts when,
//! with Join, Snooze (new Outlook's choices: a while from now, or until
//! shortly before the start) and Dismiss. Join goes to the pre-join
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
        // leaves the stack, unless snoozed past it or rung back just now.
        let mut rang = false;
        for alert in &mut self.meeting_alerts {
            if alert.snoozed_until.is_some_and(|t| t <= now) {
                alert.snoozed_until = None;
                alert.shown_at = now;
                rang = true;
            }
        }
        let before = self.meeting_alerts.len();
        self.meeting_alerts
            .retain(|a| a.snoozed_until.is_some() || a.start + chrono::Duration::minutes(5) > now || a.shown_at + chrono::Duration::minutes(5) > now);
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
                let preview = ringing_line(a, now);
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

    /// Dev hook: `TEAMS_DEBUG_REMINDER=<minutes>[,<minutes>…]` raises an
    /// alert for a made-up meeting that many minutes out (one per entry),
    /// so the cards and the Alerts tab can be looked at without waiting
    /// on Exchange.
    pub(super) fn debug_meeting_alert(&mut self) {
        let Ok(spec) = std::env::var("TEAMS_DEBUG_REMINDER") else { return };
        for (ix, minutes) in spec.split(',').filter_map(|m| m.trim().parse::<i64>().ok()).enumerate() {
            let start = chrono::Utc::now() + chrono::Duration::minutes(minutes);
            self.raise_meeting_alert(&GraphReminder {
                event_id: format!("debug-reminder-{ix}"),
                subject: ["App Dev AI Security", "Ask Larkspur Project Check-In", "Pricing sync"][ix % 3].into(),
                location: "Microsoft Teams Meeting".into(),
                start,
                fire: start,
            });
        }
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
            shown_at: chrono::Utc::now(),
        });
        self.play_alert_sound();
    }

    /// The notification sound: Teams' sound set has no reminder chime (its
    /// "Meet_Up_Reminder" is the lobby's, and sounds like joining a
    /// meeting), and the web client raises no reminder to have one.
    fn play_alert_sound(&self) {
        if self.prefs.notification_sound
            && self.my_presence.as_ref().and_then(|p| p.availability.as_deref()) != Some("DoNotDisturb")
        {
            if let Some(sound) = &self.notify_sound {
                sound.play();
            }
        }
    }

    /// The Snooze menu beside a card's button.
    pub(in crate::ui) fn open_snooze_menu(&mut self, event_id: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.snooze_menu = Some((event_id, pos));
        cx.notify();
    }

    /// The snoozes a card offers, as new Outlook's reminder does: a while
    /// from now, and (while the meeting is still ahead) shortly before it
    /// starts or at its start.
    pub(super) fn snooze_choices(&self, event_id: &str) -> Vec<(Snooze, String)> {
        let mut out = Vec::new();
        if let Some(a) = self.meeting_alerts.iter().find(|a| a.event_id == event_id) {
            let ahead = a.start - chrono::Utc::now();
            if ahead > chrono::Duration::minutes(5) {
                out.push((Snooze::BeforeStart(5), "5 minutes before start".to_string()));
            }
            if ahead > chrono::Duration::zero() {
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
    pub(in crate::ui) fn snooze_meeting_alert(&mut self, event_id: &str, snooze: Snooze, cx: &mut Context<Self>) {
        self.snooze_menu = None;
        if let Some(a) = self.meeting_alerts.iter_mut().find(|a| a.event_id == event_id) {
            let until = match snooze {
                Snooze::For(minutes) => chrono::Utc::now() + chrono::Duration::minutes(minutes),
                Snooze::BeforeStart(minutes) => a.start - chrono::Duration::minutes(minutes),
            };
            a.snoozed_until = Some(until);
        }
        cx.notify();
    }

    /// Dismiss: the card goes, and this reminder stays gone.
    pub(in crate::ui) fn dismiss_meeting_alert(&mut self, event_id: &str, cx: &mut Context<Self>) {
        self.meeting_alerts.retain(|a| a.event_id != event_id);
        self.meeting_alerts_dismissed.insert(event_id.to_string());
        cx.notify();
    }

    /// A snooze cut short: the card is back in the stack now, quietly.
    pub(in crate::ui) fn unsnooze_meeting_alert(&mut self, event_id: &str, cx: &mut Context<Self>) {
        if let Some(a) = self.meeting_alerts.iter_mut().find(|a| a.event_id == event_id) {
            a.snoozed_until = None;
            a.shown_at = chrono::Utc::now();
        }
        cx.notify();
    }

    /// The reminders ringing now (not snoozed): the Alerts tab's count,
    /// and the bell's dot.
    pub(super) fn ringing_alert_count(&self) -> usize {
        self.meeting_alerts.iter().filter(|a| a.snoozed_until.is_none()).count()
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
            let vm = build_event_from_graph(event, None);
            match vm.join_url.clone().filter(|_| join) {
                Some(url) => this.start_call(&url, Some(vm.subject.clone()), cx),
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

impl AppRoot {
    pub(super) fn render_snooze_menu(&self, event_id: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let mut panel = menu::panel(&t).min_w(px(190.)).child(menu::heading(&t, "Snooze"));
        for (ix, (snooze, label)) in self.snooze_choices(&event_id).into_iter().enumerate() {
            let id = event_id.clone();
            panel = panel.child(menu::row(&t, ("snooze-choice", ix), label).on_click(cx.listener(move |this, _, _, cx| {
                this.snooze_meeting_alert(&id, snooze, cx);
            })));
        }
        overlay::Overlay::popover("snooze-menu", pos, 60).render(panel.into_any_element(), overlay::Layer::SnoozeMenu, cx)
    }
}

impl AppRoot {
    /// The Activity view's Alerts tab: the reminders ringing now, with
    /// the card's Snooze, Join and Dismiss, and under a rule the snoozed
    /// ones with when they come back, to bring back or dismiss. A row
    /// opens the event.
    pub(super) fn render_alerts_tab(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let now = chrono::Utc::now();
        let mut ringing: Vec<&MeetingAlert> = self.meeting_alerts.iter().filter(|a| a.snoozed_until.is_none()).collect();
        ringing.sort_by_key(|a| a.start);
        let mut snoozed: Vec<&MeetingAlert> = self.meeting_alerts.iter().filter(|a| a.snoozed_until.is_some()).collect();
        snoozed.sort_by_key(|a| a.snoozed_until);
        if ringing.is_empty() && snoozed.is_empty() {
            return div()
                .id("activity-alerts")
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(t.text_tertiary)
                .child("No meeting reminders: one shows here when it comes due, and stays while snoozed.")
                .into_any_element();
        }
        let hover_bg = t.overlay;
        let heading = |label: String| div().px(px(10.)).pb(px(4.)).text_size(px(11.)).text_color(t.text_tertiary).child(label);
        let pill = |id: String, label: &'static str, icon_name: &'static str, accent: bool| {
            h_flex()
                .id(SharedString::from(id))
                .h(px(26.))
                .px(px(8.))
                .gap(px(5.))
                .items_center()
                .rounded(px(6.))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .bg(if accent { t.accent } else { t.raised })
                .text_color(if accent { gpui::white() } else { t.text_secondary })
                .hover(move |e| if accent { e.opacity(0.9) } else { e.bg(t.sidebar_item_background) })
                .child(icon(icon_name, 12., if accent { gpui::white() } else { t.text_secondary }))
                .child(label)
        };
        let dismiss = |id: &str, cx: &mut Context<Self>| {
            let event_id = id.to_string();
            div()
                .id(SharedString::from(format!("alert-dismiss-{id}")))
                .size(px(26.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(t.raised)
                .hover(|e| e.bg(t.sidebar_item_background))
                .child(icon("x", 13., t.text_secondary))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.dismiss_meeting_alert(&event_id, cx);
                        cx.stop_propagation();
                    }),
                )
        };
        // A row: the mark, the subject over its line, the buttons after.
        let row = |a: &MeetingAlert, ringing: bool, line: String, buttons: Vec<AnyElement>, cx: &mut Context<Self>| {
            let open_id = a.event_id.clone();
            h_flex()
                .id(SharedString::from(format!("alert-{}", a.event_id)))
                .px(px(10.))
                .py(px(8.))
                .gap(px(10.))
                .items_center()
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .on_click(cx.listener(move |this, _, _, cx| this.open_meeting_alert(&open_id, cx)))
                .child(
                    div()
                        .flex_none()
                        .size(px(36.))
                        .rounded_full()
                        .bg(if ringing { t.accent.opacity(0.18) } else { t.raised })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(if ringing { "calendar" } else { "clock" }, 16., if ringing { t.accent } else { t.text_tertiary })),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if ringing { t.text } else { t.text_secondary })
                                .child(if a.subject.is_empty() { "Meeting".to_string() } else { a.subject.clone() }),
                        )
                        .child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_tertiary).child(line)),
                )
                .child(h_flex().flex_none().gap(px(4.)).children(buttons))
        };
        let mut list = v_flex().px(px(8.)).py(px(8.));
        if !ringing.is_empty() {
            list = list.child(heading(format!("Now · {}", ringing.len())));
            for a in ringing.iter() {
                let (snooze_id, join_id) = (a.event_id.clone(), a.event_id.clone());
                let buttons = vec![
                    pill(format!("alert-snooze-{}", a.event_id), "Snooze", "clock", false)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                this.open_snooze_menu(snooze_id.clone(), e.position, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .into_any_element(),
                    pill(format!("alert-join-{}", a.event_id), "Join", "video", true)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.join_meeting_alert(&join_id, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .into_any_element(),
                    dismiss(&a.event_id, cx).into_any_element(),
                ];
                list = list.child(row(a, true, ringing_line(a, now), buttons, cx));
            }
        }
        if !snoozed.is_empty() {
            // Under a rule when there are ringing ones over it.
            let mut group = v_flex().when(!ringing.is_empty(), |d| d.mt(px(6.)).pt(px(10.)).border_t_1().border_color(t.border));
            group = group.child(heading(format!("Snoozed · {}", snoozed.len())));
            for a in snoozed.iter() {
                let back_id = a.event_id.clone();
                let buttons = vec![
                    pill(format!("alert-unsnooze-{}", a.event_id), "Bring back", "bell", false)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.unsnooze_meeting_alert(&back_id, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .into_any_element(),
                    dismiss(&a.event_id, cx).into_any_element(),
                ];
                list = list.child(group.child(row(a, false, snoozed_line(a, now), buttons, cx)));
                group = v_flex();
            }
        }
        v_flex().id("activity-alerts").size_full().overflow_y_scroll().child(list).into_any_element()
    }
}

/// A clock time in the local zone, with the day when it is not today.
fn clock(at: chrono::DateTime<chrono::Utc>) -> String {
    let local = at.with_timezone(&chrono::Local);
    if local.date_naive() == chrono::Local::now().date_naive() {
        local.format("%-I:%M %p").to_string()
    } else {
        local.format("%a %-I:%M %p").to_string()
    }
}

/// A ringing reminder's line: how far off the start is, the start, the
/// place.
fn ringing_line(a: &MeetingAlert, now: chrono::DateTime<chrono::Utc>) -> String {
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
    let mut line = format!("{when} · {}", clock(a.start));
    if !a.location.is_empty() {
        line.push_str(&format!(" · {}", a.location));
    }
    line
}

/// A snoozed reminder's line: when it comes back, and the start.
fn snoozed_line(a: &MeetingAlert, now: chrono::DateTime<chrono::Utc>) -> String {
    let back = a.snoozed_until.map(clock).unwrap_or_default();
    let start = if a.start <= now { format!("started {}", clock(a.start)) } else { format!("starts {}", clock(a.start)) };
    let mut line = format!("Back at {back} · {start}");
    if !a.location.is_empty() {
        line.push_str(&format!(" · {}", a.location));
    }
    line
}

/// A meeting the stack is reminding about.
pub(super) struct MeetingAlert {
    pub(super) event_id: String,
    pub(super) subject: String,
    pub(super) location: String,
    pub(super) start: chrono::DateTime<chrono::Utc>,
    /// Snoozed: hidden until then.
    pub(super) snoozed_until: Option<chrono::DateTime<chrono::Utc>>,
    /// When the card last appeared (raised, or rung back from a snooze).
    pub(super) shown_at: chrono::DateTime<chrono::Utc>,
}

/// How long a reminder card is put away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Snooze {
    /// This many minutes from now.
    For(i64),
    /// Until this many minutes before the meeting starts.
    BeforeStart(i64),
}

fn reminder_key(r: &GraphReminder) -> String {
    format!("{}@{}", r.event_id, r.fire.timestamp())
}
