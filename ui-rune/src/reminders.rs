//! Meeting reminders, as the GPUI app's (`src/ui/app/reminders.rs` and the
//! stack in `src/ui/sidebar.rs`): Exchange keeps a reminder time per event;
//! the day's reminders are asked for now and then, and when one comes due
//! its meeting's card joins the sidebar's stack over the footer, saying
//! what starts when. Under the pointer the stack fans out and a meeting's
//! card offers Snooze (new Outlook's choices), Join and Dismiss; the card
//! itself opens the event. Snoozing and dismissing are this window's own;
//! Join opens the meeting's link in the browser until this copy places
//! calls. A card leaves on its own five minutes into its meeting.
//!
//! The reminders' tick and lines are `teams_model::reminders`'s; the
//! stack they join, beside the Activity feed's cards, is
//! `activity::stack`'s.

use rune::{Align, Color, Cursor, El, Side, Tx, icon, row, text};
use teams_core::api::client::GraphReminder;
use teams_core::api::models::GraphEvent;
use teams_model::activity::{ActivityCard, CardKind};
use teams_model::reminders::{self as rm, Alerts, Snooze};

use crate::calendar::ts;
use crate::layers::Layer;
use crate::look::Look;
use crate::menu::{self, Place};
use crate::state::Teams;
use crate::timers::Timer;

/// The reminders, as far as this window knows them.
#[derive(Default)]
pub struct RemindersModel {
    /// The day's reminders from Exchange, when fetched, and when (on the
    /// poll clock).
    pub list: Vec<GraphReminder>,
    pub loaded_at: Option<f64>,
    /// The stack's meetings, the reminders raised and the meetings
    /// dismissed this run.
    pub alerts: Alerts,
    /// When the next tick is due on the poll clock, when one is armed.
    pub next_tick: Option<f64>,
}

/// A card's Snooze menu, while open: its meeting, and the button it hangs
/// under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnoozeMenu {
    pub event_id: String,
    pub anchor: String,
}

/// The made-up meetings `TEAMS_DEBUG_REMINDER` raises (invented, as the
/// fixtures are).
const DEBUG_SUBJECTS: [&str; 3] = ["Fixture design review", "Fixture release check-in", "Fixture planning"];

impl Teams {
    /// The clock the reminders run on (the system's in a window).
    fn reminder_now(&self) -> chrono::DateTime<chrono::Utc> {
        self.ui.cal.wall.now_utc(self.ui.clock.now())
    }

    /// Ask Exchange for the reminders due in the day ahead (and the hour
    /// before, for one due while this window wasn't open). Reads only.
    pub fn load_reminders(&mut self) {
        if !self.m.prefs.meeting_reminders {
            return;
        }
        let now = self.reminder_now();
        self.svc.spawn(move |client| async move { client.reminder_view(now - rm::LOOKBACK, now + rm::HORIZON).await }, |s: &mut Teams, result, _| s.on_reminders(result));
    }

    /// The reminders came: they are looked at now, and every half minute.
    pub fn on_reminders(&mut self, result: anyhow::Result<Vec<GraphReminder>>) -> bool {
        match result {
            Ok(list) => {
                self.m.reminders.list = list;
                self.m.reminders.loaded_at = Some(self.ui.clock.now());
                self.arm_reminder_tick(0.0);
                true
            }
            Err(e) => {
                log::warn!("reminders: {e:#}");
                false
            }
        }
    }

    /// The tick in `after` seconds, unless one is armed by then.
    fn arm_reminder_tick(&mut self, after: f64) {
        let at = self.ui.clock.now() + after;
        if self.m.reminders.next_tick.is_some_and(|next| next <= at) {
            return;
        }
        self.m.reminders.next_tick = Some(at);
        self.ui.timers.arm(at, Timer::Reminders);
    }

    /// The half minute's tick: what has come due is raised, a snooze run
    /// out rings again, a meeting well under way leaves; the list is asked
    /// for again every ten minutes. Whether the stack changed.
    pub fn tick_reminders(&mut self) -> bool {
        let clock = self.ui.clock.now();
        // A timer an earlier tick replaced is no tick.
        if self.m.reminders.next_tick.is_some_and(|next| next > clock + 0.001) {
            return false;
        }
        self.m.reminders.next_tick = None;
        if !self.m.prefs.meeting_reminders {
            return false;
        }
        if self.svc.online() && self.m.reminders.loaded_at.is_none_or(|at| clock - at > rm::REFRESH.as_secs_f64()) {
            self.m.reminders.loaded_at = Some(clock);
            self.load_reminders();
        }
        let now = self.reminder_now();
        let r = &mut self.m.reminders;
        let mut changed = false;
        for due in r.alerts.take_due(&r.list.clone(), now) {
            if std::env::var_os("TEAMS_NO_NOTIFY").is_none() && r.alerts.raise(&due, now) {
                log::info!("meeting alert shown for an event starting at {}", due.start);
                changed = true;
            }
        }
        changed |= r.alerts.tick(now).changed;
        self.arm_reminder_tick(rm::TICK.as_secs_f64());
        changed
    }

    /// Dev hook: `TEAMS_DEBUG_REMINDER=<minutes>[,<minutes>…]` raises an
    /// alert for a made-up meeting that many minutes out (one per entry),
    /// so the cards can be looked at without waiting on Exchange.
    pub fn debug_meeting_alert(&mut self) {
        let Ok(spec) = std::env::var("TEAMS_DEBUG_REMINDER") else { return };
        let now = self.reminder_now();
        for (ix, start) in rm::debug_starts(&spec, now).into_iter().enumerate() {
            let r = GraphReminder {
                event_id: format!("debug-reminder-{ix}"),
                subject: DEBUG_SUBJECTS[ix % DEBUG_SUBJECTS.len()].into(),
                location: "Microsoft Teams Meeting".into(),
                start,
                fire: start,
            };
            self.m.reminders.alerts.raise(&r, now);
        }
        self.arm_reminder_tick(rm::TICK.as_secs_f64());
    }

    /// The meeting cards the stack shows now: not snoozed, soonest first
    /// (the GPUI app's `meeting_cards`).
    pub fn meeting_cards(&self) -> Vec<ActivityCard> {
        let now = self.reminder_now();
        self.m
            .reminders
            .alerts
            .ringing()
            .into_iter()
            .map(|a| ActivityCard {
                id: format!("meeting:{}", a.event_id),
                actor: String::new(),
                actor_id: String::new(),
                line: a.title().to_owned(),
                preview: rm::ringing_line(a, now),
                when: a.start.to_rfc3339(),
                kind: CardKind::Meeting,
            })
            .collect()
    }

    /// The Snooze menu under the button keyed `anchor`.
    pub fn open_snooze_menu(&mut self, event_id: &str, anchor: String) {
        self.ui.layers.snooze_menu = Some(SnoozeMenu { event_id: event_id.to_owned(), anchor });
    }

    /// Snooze: the card goes, and comes back when the snooze runs out.
    pub fn snooze_meeting_alert(&mut self, event_id: &str, snooze: Snooze) {
        self.ui.layers.snooze_menu = None;
        let now = self.reminder_now();
        self.m.reminders.alerts.snooze(event_id, snooze, now);
        self.arm_reminder_tick(rm::TICK.as_secs_f64());
    }

    /// Dismiss: the card goes, and this reminder stays gone.
    pub fn dismiss_meeting_alert(&mut self, event_id: &str) {
        self.m.reminders.alerts.dismiss(event_id);
        let card = format!("meeting:{event_id}");
        if self.ui.activity.hovered_card.as_deref() == Some(card.as_str()) {
            self.ui.activity.hovered_card = None;
        }
    }

    /// The card was pressed: the event opens in the calendar.
    pub fn open_meeting_alert(&mut self, event_id: &str) {
        self.reminder_response(event_id, false);
    }

    /// Join: the card goes, and the meeting's link opens (the event, when
    /// it has no Teams link).
    pub fn join_meeting_alert(&mut self, event_id: &str) {
        self.dismiss_meeting_alert(event_id);
        self.reminder_response(event_id, true);
    }

    /// A card acted on: the event is read, then joined or opened.
    fn reminder_response(&mut self, event_id: &str, join: bool) {
        let id = event_id.to_owned();
        self.svc.spawn(move |client| async move { client.graph_event(&id).await }, move |s: &mut Teams, result, tx| s.on_reminder_event(join, result, tx));
    }

    /// The event a card was acted on for: Join opens its Teams link; else
    /// (or with none) the calendar shows it, its dialog open.
    pub fn on_reminder_event(&mut self, join: bool, result: anyhow::Result<GraphEvent>, tx: &mut Tx) -> bool {
        let Ok(event) = result else { return false };
        let vm = teams_model::vm::build_event_from_graph(event, None);
        match vm.join_url.clone().filter(|_| join) {
            Some(url) => {
                if let Err(e) = tx.open_url(&url) {
                    log::info!("a meeting's link wasn't opened: {e}");
                }
            }
            None => {
                self.show_view(teams_model::AppView::Calendar);
                self.open_event(vm);
            }
        }
        true
    }

}

/// A small pill button (Snooze, Join), on the stack's meeting cards and
/// the Alerts tab's rows.
pub(crate) fn pill(key: String, label: &str, glyph: &'static rune::Icon, accent: bool, t: &Look) -> El {
    let (bg, fg) = if accent { (t.accent, Color::WHITE) } else { (t.raised, t.secondary) };
    let p = row().key(key).h(26.0).px(8.0).gap(5.0).items_center().radius(6.0).fill(bg).cursor(Cursor::Pointer).child(icon(glyph, 12.0).color(fg)).child(text(label.to_owned()).font(ts(11.5, 600.0)).color(fg));
    if accent { p } else { p.hover(t.sidebar_item) }
}

/// A card's Snooze menu.
pub fn snooze_view(s: &Teams, m: &SnoozeMenu) -> El {
    let t = Look::current();
    let now = s.reminder_now();
    let mut panel = menu::panel(&t).min_w(190.0).child(menu::heading(&t, "Snooze"));
    for (ix, (snooze, label)) in s.m.reminders.alerts.snooze_choices(&m.event_id, now).into_iter().enumerate() {
        let id = m.event_id.clone();
        panel = panel.child(menu::row_of(&t, format!("snooze-choice-{ix}"), label).on_press(move |s: &mut Teams| {
            s.close_layer(Layer::SnoozeMenu);
            s.snooze_meeting_alert(&id, snooze);
        }));
    }
    menu::popover("snooze-menu", Place::By { key: m.anchor.clone(), side: Side::Bottom, align: Align::Start, gap: 4.0 }, panel, None)
}
