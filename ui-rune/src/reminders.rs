//! Meeting reminders, as the GPUI app's (`src/ui/app/reminders.rs` and the
//! stack in `src/ui/sidebar.rs`): Exchange keeps a reminder time per event;
//! the day's reminders are asked for now and then, and when one comes due
//! its meeting's card joins the sidebar's stack over the footer, saying
//! what starts when. Under the pointer the stack fans out and a meeting's
//! card offers Snooze (new Outlook's choices), Join and Dismiss; the card
//! itself opens the event. Snoozing and dismissing are this window's own;
//! Join goes where the GPUI app's goes, the meeting's pre-join screen
//! (`Teams::start_call`), where this window joins calls; elsewhere the
//! notice says why not.
//! A card leaves on its own five minutes into its meeting.
//!
//! The reminders' tick and lines are `teams_model::reminders`'s; the
//! stack they join, beside the Activity feed's cards, is
//! `activity::stack`'s.

use rune::{El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use teams_core::api::client::GraphReminder;
use teams_core::api::models::GraphEvent;
use teams_model::activity::{ActivityCard, CardKind};
use teams_model::reminders::{self as rm, Alerts, MeetingAlert, Snooze};

use crate::icons;
use crate::layers::Layer;
use crate::look::{self, Look};
use crate::menus::Place;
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

/// A card's Snooze menu, while open: its meeting, the button it was
/// opened from, and the window point the press on it landed on (the
/// menu's corner, as the GPUI app's popover sits at the click: the card
/// under it may fold away once the pointer is on the menu); none when the
/// keyboard pressed it, and the menu hangs under the button.
#[derive(Clone, Debug, PartialEq)]
pub struct SnoozeMenu {
    pub event_id: String,
    pub anchor: String,
    pub at: Option<(f32, f32)>,
}

/// The made-up meetings `TEAMS_DEBUG_REMINDER` raises (invented, as the
/// fixtures are).
const DEBUG_SUBJECTS: [&str; 3] = ["Design review", "Release check-in", "Planning"];

impl Teams {
    /// The clock the reminders run on (the system's in a window).
    fn reminder_now(&self) -> chrono::DateTime<chrono::Utc> {
        self.ui.cal.wall.now_utc(self.ui.clock.now())
    }

    /// Ask Exchange for the reminders due in the day ahead (and the hour
    /// before, for one due while this window wasn't open). Reads only.
    pub fn load_reminders(&mut self) {
        if !self.m.read().prefs.meeting_reminders {
            return;
        }
        let now = self.reminder_now();
        self.svc.spawn(move |client| async move { client.reminder_view(now - rm::LOOKBACK, now + rm::HORIZON).await }, |s: &mut Teams, result, _| s.on_reminders(result));
    }

    /// The reminders came: they are looked at now, and every half minute.
    pub fn on_reminders(&mut self, result: anyhow::Result<Vec<GraphReminder>>) -> bool {
        match result {
            Ok(list) => {
                self.m.write().reminders.list = list;
                self.m.write().reminders.loaded_at = Some(self.ui.clock.now());
                self.arm_reminder_tick(0.0);
                true
            }
            Err(e) => {
                log::warn!("reminders: {e:#}");
                // Asked for again on the next half minute's tick, as the
                // GPUI app's tick does while none have come: the tick runs
                // whatever the fetch did.
                self.m.write().reminders.loaded_at = None;
                self.arm_reminder_tick(rm::TICK.as_secs_f64());
                false
            }
        }
    }

    /// The tick in `after` seconds, unless one is armed by then.
    fn arm_reminder_tick(&mut self, after: f64) {
        let at = self.ui.clock.now() + after;
        if self.m.read().reminders.next_tick.is_some_and(|next| next <= at) {
            return;
        }
        self.m.write().reminders.next_tick = Some(at);
        self.ui.timers.arm(at, Timer::Reminders);
    }

    /// Reminders turned back on in the settings: the day's are asked for
    /// again, as the GPUI app's switch does, and the half minute's tick,
    /// which stopped while they were off, runs again.
    pub(crate) fn reminders_turned_on(&mut self) {
        self.load_reminders();
        self.arm_reminder_tick(rm::TICK.as_secs_f64());
    }

    /// The half minute's tick: what has come due is raised, a snooze run
    /// out rings again, a meeting well under way leaves; the list is asked
    /// for again every ten minutes. Whether the stack changed.
    pub fn tick_reminders(&mut self) -> bool {
        let clock = self.ui.clock.now();
        // A timer an earlier tick replaced is no tick.
        if self.m.read().reminders.next_tick.is_some_and(|next| next > clock + 0.001) {
            return false;
        }
        self.m.write().reminders.next_tick = None;
        if !self.m.read().prefs.meeting_reminders {
            return false;
        }
        if self.svc.online() && self.m.read().reminders.loaded_at.is_none_or(|at| clock - at > rm::REFRESH.as_secs_f64()) {
            self.m.write().reminders.loaded_at = Some(clock);
            self.load_reminders();
        }
        let now = self.reminder_now();
        let mut changed = false;
        let (raised, ticked) = {
            let r = &mut self.m.write().reminders;
            for due in r.alerts.take_due(&r.list.clone(), now) {
                if std::env::var_os("TEAMS_NO_NOTIFY").is_none() && r.alerts.raise(&due, now) {
                    log::info!("meeting alert shown for an event starting at {}", due.start);
                    changed = true;
                }
            }
            // A raised alert, or a snooze run out ringing again, comes with
            // the sound (the live copy's).
            (changed, r.alerts.tick(now))
        };
        changed |= ticked.changed;
        if raised || ticked.rang {
            self.play_alert_sound();
        }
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
            self.m.write().reminders.alerts.raise(&r, now);
        }
        self.arm_reminder_tick(rm::TICK.as_secs_f64());
    }

    /// The meeting cards the stack shows now: not snoozed, soonest first
    /// (the GPUI app's `meeting_cards`).
    pub fn meeting_cards(&self) -> Vec<ActivityCard> {
        let now = self.reminder_now();
        self.m.read()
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

    /// The Snooze menu from the button keyed `anchor`, under it (the
    /// keyboard pressed it).
    pub fn open_snooze_menu(&mut self, event_id: &str, anchor: String) {
        self.open_snooze_menu_at(event_id, anchor, None);
    }

    /// The Snooze menu from the button keyed `anchor`: at `at`, the window
    /// point a press on it went down on, else under it.
    pub fn open_snooze_menu_at(&mut self, event_id: &str, anchor: String, at: Option<(f32, f32)>) {
        self.ui.layers.snooze_menu = Some(SnoozeMenu { event_id: event_id.to_owned(), anchor, at });
    }

    /// Snooze: the card goes, and comes back when the snooze runs out.
    pub fn snooze_meeting_alert(&mut self, event_id: &str, snooze: Snooze) {
        self.ui.layers.snooze_menu = None;
        let now = self.reminder_now();
        self.m.write().reminders.alerts.snooze(event_id, snooze, now);
        self.arm_reminder_tick(rm::TICK.as_secs_f64());
    }

    /// Dismiss: the card goes, and this reminder stays gone.
    pub fn dismiss_meeting_alert(&mut self, event_id: &str) {
        self.m.write().reminders.alerts.dismiss(event_id);
        let card = format!("meeting:{event_id}");
        if self.ui.activity.hovered_card.as_deref() == Some(card.as_str()) {
            self.ui.activity.hovered_card = None;
        }
    }

    /// The card was pressed: the event opens in the calendar.
    pub fn open_meeting_alert(&mut self, event_id: &str) {
        self.reminder_response(event_id, false);
    }

    /// Join: the card goes, and the meeting is joined (the event opens,
    /// when it has no Teams link).
    pub fn join_meeting_alert(&mut self, event_id: &str) {
        self.dismiss_meeting_alert(event_id);
        self.reminder_response(event_id, true);
    }

    /// A card acted on: the event is read, then joined or opened.
    fn reminder_response(&mut self, event_id: &str, join: bool) {
        let id = event_id.to_owned();
        self.svc.spawn(move |client| async move { client.graph_event(&id).await }, move |s: &mut Teams, result, _| s.on_reminder_event(join, result));
    }

    /// The event a card was acted on for: Join joins its Teams meeting
    /// (`Teams::start_call`); else (or with no link) the calendar shows it,
    /// its dialog open.
    pub fn on_reminder_event(&mut self, join: bool, result: anyhow::Result<GraphEvent>) -> bool {
        let Ok(event) = result else { return false };
        let vm = teams_model::vm::build_event_from_graph(event, None);
        match vm.join_url.clone().filter(|_| join) {
            Some(url) => self.start_call(&url, Some(vm.subject.clone())),
            None => {
                self.show_view(teams_model::AppView::Calendar);
                self.open_event(vm);
            }
        }
        true
    }

    /// The reminders ringing now (not snoozed): the Alerts tab's count,
    /// and the bell's dot (the GPUI app's `ringing_alert_count`).
    pub fn ringing_alert_count(&self) -> usize {
        self.m.read().reminders.alerts.ringing_count()
    }

    /// A snooze cut short: the card is back in the stack now, quietly (the
    /// GPUI app's `unsnooze_meeting_alert`).
    pub fn unsnooze_meeting_alert(&mut self, event_id: &str) {
        let now = self.reminder_now();
        self.m.write().reminders.alerts.unsnooze(event_id, now);
    }
}

/// A small button (Snooze, Join, Bring back), on the stack's meeting
/// cards and the Alerts tab's rows: the kit's, Join its submit button
/// (rune-kit has no accent-filled one), the others neutral. Its press is
/// the caller's.
pub(crate) fn pill(key: String, label: &str, glyph: &'static rune::Icon, accent: bool, t: &Look) -> El {
    pill_sized(key, label, glyph, accent, ControlSize::Regular, t)
}

/// [`pill`] at `size`: the stack's cards take the kit's small one, so the
/// meeting's name keeps some of the card beside its three buttons (the
/// GPUI app's pills leave it about a third).
pub(crate) fn pill_sized(key: String, label: &str, glyph: &'static rune::Icon, accent: bool, size: ControlSize, t: &Look) -> El {
    let variant = if accent { ButtonVariant::Submit } else { ButtonVariant::Neutral };
    Button::new(label).icon(glyph).variant(variant).control_size(size).build(&t.kit).key(key)
}

/// `button` doing `act` as a press on it goes down (a drag's first phase:
/// rune's `on_press` waits for the release), as the GPUI app's stack and
/// reminder buttons act on `on_mouse_down`: the stack slides as it opens
/// under the pointer, and a click (a press and a release on one spot)
/// begun during the slide fell through to the card, opening the meeting.
/// What it does takes its card or row away, so the release finds nothing;
/// `on_press` is the keyboard's.
pub(crate) fn acts_on_press_down(button: El, act: impl Fn(&mut Teams) + Clone + 'static) -> El {
    let down = act.clone();
    button
        .on_drag(move |s: &mut Teams, d: &mut rune::Drag, tx: &mut rune::Tx| crate::menus::on_press_down(d, tx, |_| down(s)))
        .on_press(move |s: &mut Teams| act(s))
}

/// A card's or row's Dismiss: the kit's icon button, keyed `key`.
pub(crate) fn dismiss_button(key: String, t: &Look) -> El {
    IconButton::new(t.kit.glyph.close).variant(IconButtonVariant::Neutral).control_size(ControlSize::Regular).label("Dismiss").help("Dismiss").build(&t.kit).key(key)
}

/// A reminder's Snooze button, keyed `key`: its menu opens as a press on
/// it goes down, at the point it landed on (the GPUI app's buttons act on
/// the press: the card may slide from under the pointer), or under it
/// from the keyboard.
pub(crate) fn snooze_pill(key: String, event_id: &str, t: &Look) -> El {
    snooze_pill_sized(key, event_id, ControlSize::Regular, t)
}

/// [`snooze_pill`] at `size`.
pub(crate) fn snooze_pill_sized(key: String, event_id: &str, size: ControlSize, t: &Look) -> El {
    let (id, anchor) = (event_id.to_owned(), key.clone());
    let open = move |s: &mut Teams, at: Option<(f32, f32)>| s.open_snooze_menu_at(&id, anchor.clone(), at);
    let shown = key.clone();
    let is_open = move |s: &Teams| s.ui.layers.snooze_menu.as_ref().is_some_and(|m| m.anchor == shown);
    crate::menus::opens_on_press_down(pill_sized(key, "Snooze", &icons::CLOCK, false, size, t), open, is_open)
}

/// A card's Snooze menu: rune_kit's Menu (`menus::kit_menu`, keyed
/// `snooze`: its surface `snooze-menu`), at the press on Snooze, or under
/// Snooze when the keyboard pressed it.
pub fn snooze_view(s: &Teams, m: &SnoozeMenu) -> El {
    let now = s.reminder_now();
    let choices = s.m.read().reminders.alerts.snooze_choices(&m.event_id, now);
    let place = match m.at {
        Some((x, y)) => Place::At(x, y),
        None => Place::By { key: m.anchor.clone(), placement: rune_kit::Placement::BottomStart, gap: 4.0 },
    };
    let id = m.event_id.clone();
    crate::menus::kit_menu("snooze", place, Teams::dismiss_top_layer, move |menu| {
        choices.into_iter().fold(menu.min_width(190.0).group_label("Snooze"), |menu, (snooze, label)| {
            let id = id.clone();
            menu.item(rune_kit::MenuItem::new(label).on_select(move |s: &mut Teams| {
                s.close_layer(Layer::SnoozeMenu);
                s.snooze_meeting_alert(&id, snooze);
            }))
        })
    })
}

/// The Activity view's Alerts tab, as the GPUI app's `render_alerts_tab`:
/// the reminders ringing now, with the card's Snooze, Join and Dismiss,
/// and under a rule the snoozed ones with when they come back, to bring
/// back or dismiss. A row opens the event.
pub fn alerts_tab(s: &Teams, t: &Look) -> El {
    let model = s.m.read();
    let now = s.reminder_now();
    let ringing = model.reminders.alerts.ringing();
    let snoozed = model.reminders.alerts.snoozed();
    if ringing.is_empty() && snoozed.is_empty() {
        let line = text("No meeting reminders: one shows here when it comes due, and stays while snoozed.").font(look::NOTE).color(t.tertiary).wrap();
        return col().key("activity-alerts").w_full().grow(1.0).min_h(0.0).center().px(24.0).child(line);
    }
    let mut list = col().w_full().px(8.0).py(8.0);
    if !ringing.is_empty() {
        list = list.child(heading(format!("Now · {}", ringing.len()), t));
        for a in &ringing {
            let id = &a.event_id;
            let join_id = id.clone();
            let buttons = [
                snooze_pill(format!("alert-snooze-{id}"), id, t),
                pill(format!("alert-join-{id}"), "Join", &icons::VIDEO, true, t).on_press(move |s: &mut Teams| s.join_meeting_alert(&join_id)),
                dismiss(id, t),
            ];
            list = list.child(alert_row(a, true, rm::ringing_line(a, now), buttons, t));
        }
    }
    if !snoozed.is_empty() {
        // Under a rule when there are ringing ones over it.
        if !ringing.is_empty() {
            list = list.child(el().w_full().h(1.0).mt(6.0).mb(10.0).fill(t.border));
        }
        list = list.child(heading(format!("Snoozed · {}", snoozed.len()), t));
        for a in &snoozed {
            let back = a.event_id.clone();
            let buttons = [
                pill(format!("alert-unsnooze-{}", a.event_id), "Bring back", &icons::BELL, false, t).on_press(move |s: &mut Teams| s.unsnooze_meeting_alert(&back)),
                dismiss(&a.event_id, t),
            ];
            list = list.child(alert_row(a, false, rm::snoozed_line(a, now), buttons, t));
        }
    }
    crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Alerts), col().key("activity-alerts").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list))
}

fn heading(label: String, t: &Look) -> El {
    col().px(10.0).pb(4.0).child(text(label).font(t.kit.ty.small_medium).color(t.kit.c.text_faint))
}

/// A row's dismiss: the reminder put away for good.
fn dismiss(event_id: &str, t: &Look) -> El {
    let id = event_id.to_owned();
    dismiss_button(format!("alert-dismiss-{event_id}"), t).on_press(move |s: &mut Teams| s.dismiss_meeting_alert(&id))
}

/// A row: the mark, the subject over its line, the buttons after.
fn alert_row<const N: usize>(a: &MeetingAlert, ringing: bool, line: String, buttons: [El; N], t: &Look) -> El {
    let (glyph, mark_fill, mark_color) = if ringing { (&icons::CALENDAR, t.accent.alpha(0.18), t.accent) } else { (&icons::CLOCK, t.raised, t.tertiary) };
    let mark = col().size(36.0, 36.0).radius(18.0).fill(mark_fill).center().child(icon(glyph, 16.0).color(mark_color));
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .child(t.name(a.title()).font(t.kit.ty.ui_medium).color(if ringing { t.text } else { t.secondary }).truncate())
        .child(text(line).font(look::SMALL).color(t.tertiary).truncate());
    let id = a.event_id.clone();
    // The kit's washes under the pointer and while pressed.
    t.kit
        .interactive(row().key(format!("alert-{}", a.event_id)).w_full().px(10.0).py(8.0).gap(10.0).items_center().radius(t.kit.radius.lg))
        .child(mark)
        .child(words)
        .child(row().gap(4.0).children(buttons))
        .on_press(move |s: &mut Teams| s.open_meeting_alert(&id))
}
