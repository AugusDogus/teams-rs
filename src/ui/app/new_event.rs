//! Scheduling a meeting, as the official client's "New event" dialog: a
//! toolbar (Event or Series, show as, reminder, category, sensitivity,
//! then Save or Send), the calendar it goes on, a title with sensitivity,
//! required and optional attendees (suggested as you type, each marked
//! available or not for the time chosen), the time with a Scheduler, a
//! location, the Teams meeting switch, a description, and a preview of the
//! day beside it. The Scheduler shows everyone's free/busy over the days
//! around the time, with Exchange's time suggestions. Exchange makes the
//! meeting, its join link and the invitations.

use std::time::Duration;

use chrono::{Datelike as _, Timelike as _};

use super::*;
use crate::api::client::{NewEvent, ScheduleView};

/// The dialog's draft: what its text fields don't hold.
#[derive(Clone)]
pub(super) struct NewEventDraft {
    pub(super) required: Vec<Person>,
    pub(super) optional: Vec<Person>,
    /// Wall-clock, local.
    pub(super) start: chrono::NaiveDateTime,
    pub(super) end: chrono::NaiveDateTime,
    pub(super) all_day: bool,
    pub(super) online: bool,
    pub(super) show_as: ShowAs,
    pub(super) reminder: Option<i64>,
    pub(super) category: Option<String>,
    pub(super) private: bool,
    pub(super) repeat: Repeat,
    pub(super) request_responses: bool,
    pub(super) hide_attendees: bool,
    pub(super) allow_proposals: bool,
    /// Which of our calendars (its id); the default when `None`.
    pub(super) calendar: Option<String>,
    pub(super) view: EventView,
    /// Where the small sheet is anchored beside the grid (centred in the
    /// window when `None`).
    pub(super) quick_at: Option<(gpui::Point<Pixels>, gpui::Anchor)>,
    pub(super) show_optional: bool,
    /// The open picker or menu and where it opened.
    pub(super) picker: Option<(EventPicker, gpui::Point<Pixels>)>,
    /// The month a date picker shows.
    pub(super) picker_month: chrono::NaiveDate,
    /// Everyone's free/busy over the days from `schedule_from`, a digit per
    /// half hour, once looked up.
    pub(super) schedule: Vec<ScheduleView>,
    pub(super) schedule_from: Option<chrono::NaiveDate>,
    /// Exchange's suggested times, and which one the arrows are on.
    pub(super) suggestions: Vec<(chrono::NaiveDateTime, chrono::NaiveDateTime)>,
    pub(super) suggestion_ix: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EventView {
    Details,
    Scheduler,
    /// The small sheet beside the grid: a title, the time, the Teams
    /// switch and Save, with the way to the whole dialog.
    Quick,
}

/// The small sheet's width.
const QUICK_W: f32 = 340.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EventPicker {
    StartDate,
    EndDate,
    StartTime,
    EndTime,
    ShowAs,
    Reminder,
    Category,
    Sensitivity,
    Repeat,
    Calendar,
    Attendance,
    Options,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ShowAs {
    Free,
    Tentative,
    Busy,
    Away,
    WorkingElsewhere,
}

impl ShowAs {
    const ALL: [ShowAs; 5] = [ShowAs::Free, ShowAs::Tentative, ShowAs::Busy, ShowAs::Away, ShowAs::WorkingElsewhere];
    fn label(self) -> &'static str {
        match self {
            ShowAs::Free => "Free",
            ShowAs::Tentative => "Tentative",
            ShowAs::Busy => "Busy",
            ShowAs::Away => "Away",
            ShowAs::WorkingElsewhere => "Working elsewhere",
        }
    }
    fn graph(self) -> &'static str {
        match self {
            ShowAs::Free => "free",
            ShowAs::Tentative => "tentative",
            ShowAs::Busy => "busy",
            ShowAs::Away => "oof",
            ShowAs::WorkingElsewhere => "workingElsewhere",
        }
    }
}

/// How a series repeats: the official client's ready-made choices.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Repeat {
    Never,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Yearly,
}

impl Repeat {
    const ALL: [Repeat; 6] = [Repeat::Never, Repeat::Daily, Repeat::Weekdays, Repeat::Weekly, Repeat::Monthly, Repeat::Yearly];
    fn label(self, start: chrono::NaiveDate) -> String {
        match self {
            Repeat::Never => "Does not repeat".into(),
            Repeat::Daily => "Every day".into(),
            Repeat::Weekdays => "Every weekday".into(),
            Repeat::Weekly => format!("Every week on {}", start.format("%A")),
            Repeat::Monthly => format!("Every month on day {}", start.day()),
            Repeat::Yearly => format!("Every year on {}", start.format("%B %-d")),
        }
    }
    /// Graph's `recurrence`, open-ended from the start.
    fn graph(self, start: chrono::NaiveDate) -> Option<serde_json::Value> {
        let day = start.format("%A").to_string().to_lowercase();
        let pattern = match self {
            Repeat::Never => return None,
            Repeat::Daily => serde_json::json!({ "type": "daily", "interval": 1 }),
            Repeat::Weekdays => serde_json::json!({ "type": "weekly", "interval": 1, "daysOfWeek": ["monday", "tuesday", "wednesday", "thursday", "friday"] }),
            Repeat::Weekly => serde_json::json!({ "type": "weekly", "interval": 1, "daysOfWeek": [day] }),
            Repeat::Monthly => serde_json::json!({ "type": "absoluteMonthly", "interval": 1, "dayOfMonth": start.day() }),
            Repeat::Yearly => serde_json::json!({ "type": "absoluteYearly", "interval": 1, "dayOfMonth": start.day(), "month": start.month() }),
        };
        Some(serde_json::json!({ "pattern": pattern, "range": { "type": "noEnd", "startDate": start.format("%Y-%m-%d").to_string() } }))
    }
}

/// The reminder choices, in minutes before the start.
const REMINDERS: [(Option<i64>, &str); 8] = [
    (None, "Don't remind me"),
    (Some(0), "At time of event"),
    (Some(5), "5 minutes before"),
    (Some(10), "10 minutes before"),
    (Some(15), "15 minutes before"),
    (Some(30), "30 minutes before"),
    (Some(60), "1 hour before"),
    (Some(24 * 60), "1 day before"),
];

/// How long typing pauses before people are looked up.
const SUGGEST_DEBOUNCE: Duration = Duration::from_millis(300);
/// The Scheduler shows this many days from the start's day.
const SCHEDULE_DAYS: i64 = 3;
/// The Scheduler's hours, and the width of each half hour.
const SCHEDULE_FIRST_HOUR: u32 = 7;
const SCHEDULE_LAST_HOUR: u32 = 19;
const SLOT_W: f32 = 26.;
/// The day preview's half-hour height.
const PREVIEW_SLOT_H: f32 = 22.;
/// The day preview's height.
const PREVIEW_H: f32 = 470.;

/// One person's standing for a window: from their free/busy digits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    Available,
    Unavailable,
    Unknown,
}

impl AppRoot {
    /// Open the dialog with a fresh draft: the calendar's day (today when
    /// the week shown has it), the next half hour, and thirty minutes.
    pub(super) fn open_new_event(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_new_event_at(None, window, cx);
    }

    /// A small sheet for an event at a time chosen on the grid (a window
    /// drawn there, a double click, `c`), beside that time, or written in
    /// the find field (`title`), in the middle of the window: its title,
    /// time and Teams switch, Save, and the way to the whole dialog.
    pub(super) fn open_quick_event(&mut self, at: (chrono::NaiveDateTime, chrono::NaiveDateTime), title: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_event.is_some() {
            return;
        }
        self.open_new_event_at(Some(at), window, cx);
        // (One written in the find field may be in a week the grid has
        // yet to lay out: no place to stand beside.)
        let anchor = if title.is_none() { self.cal_anchor_beside(at.0, QUICK_W) } else { None };
        if let Some(draft) = self.new_event.as_mut() {
            draft.view = EventView::Quick;
            draft.quick_at = anchor;
        }
        if let Some(title) = title {
            self.event_title_input.update(cx, |input, cx| input.set_value(title, window, cx));
        }
        cx.notify();
    }

    /// What the event being made runs into, in words ("Overlaps Interview
    /// Schedule, 9:30 – 10:30 AM, and 1 more").
    fn event_overlap_words(&self, draft: &NewEventDraft) -> Option<(String, String)> {
        if draft.all_day {
            return None;
        }
        let mut seen = HashSet::new();
        let overlaps: Vec<&EventVm> = self
            .events
            .iter()
            .filter(|e| !e.all_day && !e.cancelled && seen.insert(e.id.as_str()))
            .filter(|e| e.start.zip(e.end).is_some_and(|(s, en)| s.naive_local() < draft.end && en.naive_local() > draft.start))
            .collect();
        let first = overlaps.first()?;
        let when = first.start.zip(first.end).map(|(s, en)| format!("{} – {}", s.format("%-I:%M"), en.format("%-I:%M %p"))).unwrap_or_default();
        // (What it is, then when: the small sheet gives each a line.)
        Some((
            format!("Overlaps {}", first.subject),
            match overlaps.len() - 1 {
                0 => when,
                rest => format!("{when}, and {rest} more"),
            },
        ))
    }

    /// The small sheet (see `open_quick_event`).
    fn render_quick_event(&self, draft: NewEventDraft, cx: &mut Context<Self>) -> AnyElement {
        use gpui_component::Sizable as _;
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let chip = |id: &'static str, text: String, which: EventPicker| {
            h_flex()
                .id(id)
                .flex_none()
                .h(px(28.))
                .px(px(8.))
                .items_center()
                .rounded(px(6.))
                .border_1()
                .border_color(t.border_strong)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .text_size(px(13.))
                .text_color(t.text)
                .child(text)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_event_picker(which, e.position, cx);
                    }),
                )
        };
        let online = draft.online;
        let titled = !self.event_title_input.read(cx).value().trim().is_empty();
        let panel = v_flex()
            .id("quick-event")
            .w(px(QUICK_W))
            .rounded(px(12.))
            .map(|d| t.glass_dialog(d))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px(px(14.)).pt(px(12.)).pb(px(4.)).font_weight(FontWeight::SEMIBOLD).child(Input::new(&self.event_title_input).appearance(false).with_size(gpui_component::Size::Size(px(19.)))))
            .child(
                h_flex()
                    .px(px(14.))
                    .py(px(6.))
                    .gap(px(6.))
                    .items_center()
                    .flex_wrap()
                    .child(chip("quick-day", draft.start.format("%a, %b %-d").to_string(), EventPicker::StartDate))
                    .child(chip("quick-start", draft.start.format("%-I:%M %p").to_string(), EventPicker::StartTime))
                    .child(div().flex_none().text_size(px(13.)).text_color(t.text_tertiary).child("to"))
                    .child(chip("quick-end", draft.end.format("%-I:%M %p").to_string(), EventPicker::EndTime)),
            )
            // What it runs into on one line, when on the next: a long
            // name cut short still leaves the time whole.
            .children(self.event_overlap_words(&draft).map(|(what, when)| {
                h_flex()
                    .px(px(14.))
                    .pb(px(4.))
                    .gap(px(6.))
                    .items_start()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(t.warning)
                    .child(div().flex_none().h(px(16.)).flex().items_center().child(Icon::new(IconName::Info).size(px(13.)).text_color(t.warning)))
                    .child(v_flex().min_w_0().child(div().truncate().child(what)).child(div().child(when)))
            }))
            .child(
                h_flex()
                    .id("quick-online")
                    .px(px(14.))
                    .py(px(8.))
                    .gap(px(10.))
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(36.))
                            .h(px(20.))
                            .rounded_full()
                            .bg(if online { t.accent } else { t.overlay_strong })
                            .relative()
                            .child(div().absolute().top(px(2.)).left(px(if online { 18. } else { 2. })).size(px(16.)).rounded_full().bg(gpui::white())),
                    )
                    .child(div().text_size(px(13.)).text_color(t.text).child("Teams meeting"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = this.new_event.as_mut() {
                            d.online = !d.online;
                        }
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .px(px(10.))
                    .py(px(8.))
                    .gap(px(8.))
                    .items_center()
                    .border_t_1()
                    .border_color(t.border)
                    // People, a place, a series and the rest: the whole dialog.
                    .child(
                        div()
                            .id("quick-more")
                            .h(px(28.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .text_size(px(12.5))
                            .text_color(t.text_secondary)
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg).text_color(t.text))
                            .child("More options")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(d) = this.new_event.as_mut() {
                                    d.view = EventView::Details;
                                    d.quick_at = None;
                                    d.picker = None;
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(self.event_primary_button(&draft, &t, cx)),
            );
        // Beside its time on the grid, or in the middle of the window. A
        // press elsewhere puts it away, unless it has been given a title.
        let sheet = match draft.quick_at {
            Some((at, corner)) => overlay::Overlay::popover("quick-event", at, 60).anchor(corner),
            None => overlay::Overlay::modal("quick-event").dim(0.35),
        };
        let sheet = if titled { sheet.keep_on_backdrop_click() } else { sheet };
        // (On a band of the page's ground, so it stands clear of the cards around it.)
        let panel = div().p(px(2.)).rounded(px(14.)).bg(t.canvas).child(panel);
        let sheet = sheet.render(panel.into_any_element(), overlay::Layer::NewEventForm, cx);
        // (A date or time picker opened from it is drawn over it.)
        let picker = draft.picker.map(|(which, pos)| self.render_event_picker(&draft, which, pos, cx));
        div().absolute().inset_0().child(sheet).children(picker).into_any_element()
    }

    /// Open the dialog for a window chosen on the grid (a drag across
    /// empty time), or for the default one.
    pub(super) fn open_new_event_at(&mut self, at: Option<(chrono::NaiveDateTime, chrono::NaiveDateTime)>, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_event.is_some() {
            return;
        }
        let today = chrono::Local::now().date_naive();
        let (start_d, end_d) = self.cal_range();
        let day = if (start_d..end_d).contains(&today) { today } else { self.cal_anchor };
        let now = chrono::Local::now().naive_local();
        let next_half = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now)
            + chrono::Duration::minutes(if now.minute() < 30 { 30 } else { 60 });
        let (start, end) = at.unwrap_or_else(|| {
            let start = day.and_time(next_half.time());
            (start, start + chrono::Duration::minutes(30))
        });
        let day = start.date();
        for input in [&self.event_title_input, &self.event_attendee_input, &self.event_optional_input, &self.event_location_input] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.event_body_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.attendee_results.clear();
        self.new_event = Some(NewEventDraft {
            required: Vec::new(),
            optional: Vec::new(),
            start,
            end,
            all_day: false,
            online: true,
            show_as: ShowAs::Busy,
            reminder: Some(15),
            category: None,
            private: false,
            repeat: Repeat::Never,
            request_responses: true,
            hide_attendees: false,
            allow_proposals: true,
            calendar: None,
            view: EventView::Details,
            quick_at: None,
            show_optional: false,
            picker: None,
            picker_month: day.with_day(1).unwrap_or(day),
            schedule: Vec::new(),
            schedule_from: None,
            suggestions: Vec::new(),
            suggestion_ix: None,
        });
        self.new_event_focus_pending = true;
        // The day preview opens with the event a third of the way down:
        // the hours before it over it, the rest of its day under.
        let top = ((start.time().hour() as f32 + start.time().minute() as f32 / 60.) * 2. * PREVIEW_SLOT_H - PREVIEW_H / 3.).clamp(0., 48. * PREVIEW_SLOT_H - PREVIEW_H);
        self.event_preview_scroll.set_offset(gpui::point(px(0.), px(-top)));
        if self.my_email.is_none() {
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.my_email().await }, |this, result, cx| {
                if let Ok(email) = result {
                    this.my_email = Some(email);
                    this.refresh_event_schedule(cx);
                }
            });
        }
        if self.event_categories.is_none() {
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.master_categories().await }, |this, result, cx| {
                if let Ok(cats) = result {
                    this.event_categories = Some(cats);
                    cx.notify();
                }
            });
        }
        if self.graph_calendars.is_empty() {
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.graph_calendars().await }, |this, result, cx| {
                if let Ok(cals) = result {
                    this.graph_calendars = cals;
                    cx.notify();
                }
            });
        }
        self.refresh_event_schedule(cx);
        cx.notify();
    }

    // ---- Attendees ----

    /// An attendee field changed: look people up once typing pauses.
    pub(super) fn attendee_query_changed(&mut self, optional: bool, cx: &mut Context<Self>) {
        let input = if optional { &self.event_optional_input } else { &self.event_attendee_input };
        let q = input.read(cx).value().trim().to_string();
        self.attendee_seq += 1;
        let seq = self.attendee_seq;
        self.attendee_results_for_optional = optional;
        if q.chars().count() < 2 {
            self.attendee_results.clear();
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SUGGEST_DEBOUNCE).await;
            this.update(cx, |this, cx| {
                if this.attendee_seq != seq || this.new_event.is_none() {
                    return;
                }
                let client = this.client.clone();
                this.spawn_api(cx, async move { client.search_people(&q).await }, move |this, result, cx| {
                    if this.attendee_seq != seq {
                        return;
                    }
                    if let Ok(people) = result {
                        let picked: Vec<String> = this
                            .new_event
                            .as_ref()
                            .map(|d| d.required.iter().chain(d.optional.iter()).map(|p| p.object_id.clone()).collect())
                            .unwrap_or_default();
                        this.attendee_results = people.into_iter().filter(|p| !picked.contains(&p.object_id)).take(8).collect();
                        cx.notify();
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    /// Enter in an attendee field takes the first suggestion.
    pub(super) fn pick_first_attendee(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.attendee_results.first().cloned() {
            let optional = self.attendee_results_for_optional;
            self.add_event_attendee(p, optional, cx);
        }
    }

    pub(super) fn add_event_attendee(&mut self, person: Person, optional: bool, cx: &mut Context<Self>) {
        if let Some(draft) = self.new_event.as_mut() {
            let list = if optional { &mut draft.optional } else { &mut draft.required };
            if !list.iter().any(|p| p.object_id == person.object_id) {
                list.push(person);
            }
        }
        self.attendee_results.clear();
        self.attendee_seq += 1;
        self.attendee_clear_pending = Some(optional);
        self.attendee_focus_pending = Some(optional);
        self.refresh_event_schedule(cx);
        cx.notify();
    }

    fn remove_event_attendee(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.new_event.as_mut() {
            draft.required.retain(|p| p.object_id != id);
            draft.optional.retain(|p| p.object_id != id);
        }
        self.refresh_event_schedule(cx);
        cx.notify();
    }

    // ---- Free/busy and suggestions ----

    /// Everyone's free/busy over the days from the start's day, and
    /// Exchange's suggested times for the week, looked up afresh.
    fn refresh_event_schedule(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.new_event.as_ref() else { return };
        let from = draft.start.date();
        let mut emails: Vec<String> = self.my_email.iter().cloned().collect();
        emails.extend(draft.required.iter().chain(draft.optional.iter()).filter_map(|p| p.email.clone()));
        let attendee_emails: Vec<String> = draft.required.iter().chain(draft.optional.iter()).filter_map(|p| p.email.clone()).collect();
        let minutes = (draft.end - draft.start).num_minutes().max(15);
        self.schedule_seq += 1;
        let seq = self.schedule_seq;
        let client = self.client.clone();
        let tz = local_time_zone();
        let start = from.and_hms_opt(0, 0, 0).unwrap_or(draft.start);
        let end = start + chrono::Duration::days(SCHEDULE_DAYS);
        self.spawn_api(
            cx,
            async move { client.get_schedule(&emails, start, end, &tz, 30).await },
            move |this, result, cx| {
                if this.schedule_seq != seq {
                    return;
                }
                if let (Ok(views), Some(d)) = (result, this.new_event.as_mut()) {
                    d.schedule = views;
                    d.schedule_from = Some(from);
                    cx.notify();
                }
            },
        );
        let client = self.client.clone();
        let window_from = chrono::Local::now().with_timezone(&chrono::Utc);
        let window_to = window_from + chrono::Duration::days(7);
        self.spawn_api(
            cx,
            async move { client.find_meeting_times(&attendee_emails, window_from, window_to, minutes, 10).await },
            move |this, result, cx| {
                if this.schedule_seq != seq {
                    return;
                }
                if let (Ok(times), Some(d)) = (result, this.new_event.as_mut()) {
                    d.suggestions = times
                        .into_iter()
                        .map(|(s, e)| (s.with_timezone(&chrono::Local).naive_local(), e.with_timezone(&chrono::Local).naive_local()))
                        .collect();
                    d.suggestion_ix = None;
                    cx.notify();
                }
            },
        );
    }

    /// Someone's standing for the draft's window, from the free/busy
    /// looked up (unknown before it arrives, or without an address).
    fn standing(&self, draft: &NewEventDraft, email: Option<&str>) -> Standing {
        let (Some(email), Some(from)) = (email, draft.schedule_from) else { return Standing::Unknown };
        let Some(view) = draft.schedule.iter().find(|s| s.email.eq_ignore_ascii_case(email)) else { return Standing::Unknown };
        let digits = slot_digits(&view.view, from, draft.start, draft.end);
        if digits.is_empty() {
            Standing::Unknown
        } else if digits.iter().all(|d| *d == '0') {
            Standing::Available
        } else {
            Standing::Unavailable
        }
    }

    // ---- Dates and times ----

    fn open_event_picker(&mut self, which: EventPicker, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(d) = self.new_event.as_mut() {
            let day = if which == EventPicker::EndDate { d.end.date() } else { d.start.date() };
            d.picker_month = day.with_day(1).unwrap_or(day);
            d.picker = Some((which, pos));
        }
        self.attendee_results.clear();
        cx.notify();
    }

    fn close_event_picker(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.new_event.as_mut() {
            d.picker = None;
        }
        cx.notify();
    }

    /// The start moved: the meeting keeps its length.
    fn move_event_start(&mut self, start: chrono::NaiveDateTime, cx: &mut Context<Self>) {
        let day_changed = if let Some(d) = self.new_event.as_mut() {
            let length = d.end - d.start;
            let changed = d.start.date() != start.date();
            d.start = start;
            d.end = start + length;
            d.picker = None;
            changed
        } else {
            false
        };
        if day_changed {
            self.refresh_event_schedule(cx);
        }
        cx.notify();
    }

    fn set_event_day(&mut self, which: EventPicker, day: chrono::NaiveDate, cx: &mut Context<Self>) {
        match which {
            EventPicker::EndDate => {
                if let Some(d) = self.new_event.as_mut() {
                    d.end = day.and_time(d.end.time());
                    if d.end <= d.start {
                        d.end = d.start + chrono::Duration::minutes(30);
                    }
                    d.picker = None;
                }
                cx.notify();
            }
            _ => {
                let Some(start) = self.new_event.as_ref().map(|d| day.and_time(d.start.time())) else { return };
                self.move_event_start(start, cx);
            }
        }
    }

    fn set_event_time(&mut self, which: EventPicker, time: chrono::NaiveTime, cx: &mut Context<Self>) {
        match which {
            EventPicker::EndTime => {
                if let Some(d) = self.new_event.as_mut() {
                    d.end = d.end.date().and_time(time);
                    if d.end <= d.start {
                        d.end = d.start.date().succ_opt().unwrap_or(d.start.date()).and_time(time);
                    }
                    d.picker = None;
                }
                self.refresh_event_schedule(cx);
            }
            _ => {
                let Some(start) = self.new_event.as_ref().map(|d| d.start.date().and_time(time)) else { return };
                self.move_event_start(start, cx);
            }
        }
    }

    /// The arrows on Time suggestions: the next (or previous) one becomes
    /// the meeting's time.
    fn step_suggestion(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(d) = self.new_event.as_ref() else { return };
        if d.suggestions.is_empty() {
            return;
        }
        let n = d.suggestions.len();
        let ix = match d.suggestion_ix {
            None => 0,
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
        };
        let (s, e) = d.suggestions[ix];
        let day_changed = d.start.date() != s.date();
        if let Some(d) = self.new_event.as_mut() {
            d.start = s;
            d.end = e;
            d.suggestion_ix = Some(ix);
        }
        if day_changed {
            self.refresh_event_schedule(cx);
        }
        cx.notify();
    }

    // ---- Sending ----

    /// Send (or save) the meeting. An attendee picked from a recent chat
    /// comes without an address; the people search supplies it.
    pub(super) fn send_new_event(&mut self, cx: &mut Context<Self>) {
        if self.new_event_sending {
            return;
        }
        let Some(draft) = self.new_event.clone() else { return };
        let subject = self.event_title_input.read(cx).value().trim().to_string();
        if subject.is_empty() {
            self.status = Some("Give the event a title.".into());
            cx.notify();
            return;
        }
        let location = self.event_location_input.read(cx).value().trim().to_string();
        let details = self.event_body_input.read(cx).value().trim().to_string();
        let body_html = if details.is_empty() { String::new() } else { crate::util::compose_html(&details) };
        let (start, end) = if draft.all_day {
            let first = draft.start.date().and_hms_opt(0, 0, 0).unwrap_or(draft.start);
            let last = draft.end.date().max(draft.start.date());
            (first, last.succ_opt().unwrap_or(last).and_hms_opt(0, 0, 0).unwrap_or(draft.end))
        } else {
            (draft.start, draft.end)
        };
        if end <= start {
            self.status = Some("The event has to end after it starts.".into());
            cx.notify();
            return;
        }
        self.new_event_sending = true;
        cx.notify();
        let client = self.client.clone();
        let time_zone = local_time_zone();
        self.spawn_api(
            cx,
            async move {
                let resolve = async |people: &[Person]| -> Result<Vec<(String, String)>> {
                    let mut out = Vec::new();
                    for p in people {
                        let email = match &p.email {
                            Some(e) => e.clone(),
                            None => client
                                .search_people(&p.display_name)
                                .await?
                                .into_iter()
                                .find(|r| r.object_id == p.object_id)
                                .and_then(|r| r.email)
                                .ok_or_else(|| anyhow::anyhow!("no address on file for {}", p.display_name))?,
                        };
                        out.push((email, p.display_name.clone()));
                    }
                    Ok(out)
                };
                let required = resolve(&draft.required).await?;
                let optional = resolve(&draft.optional).await?;
                client
                    .create_event(&NewEvent {
                        subject,
                        start,
                        end,
                        time_zone,
                        all_day: draft.all_day,
                        required,
                        optional,
                        location,
                        body_html,
                        online: draft.online,
                        show_as: draft.show_as.graph().into(),
                        reminder: draft.reminder,
                        categories: draft.category.iter().cloned().collect(),
                        private: draft.private,
                        recurrence: draft.repeat.graph(draft.start.date()),
                        response_requested: draft.request_responses,
                        hide_attendees: draft.hide_attendees,
                        allow_new_time_proposals: draft.allow_proposals,
                        calendar_id: draft.calendar.clone(),
                    })
                    .await
            },
            |this, result, cx| {
                this.new_event_sending = false;
                match result {
                    Ok(_) => {
                        this.new_event = None;
                        this.status = Some("Event saved".into());
                        this.calendar_changed(cx);
                        this.load_reminders(cx);
                    }
                    Err(e) => this.status = Some(format!("Event not saved: {e:#}")),
                }
                cx.notify();
            },
        );
    }

    // ---- The dialog ----

    pub(super) fn render_new_event(&self, draft: NewEventDraft, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if draft.view == EventView::Quick {
            return self.render_quick_event(draft, cx);
        }
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let viewport = window.viewport_size();
        let w = (viewport.width - px(120.)).min(px(1180.));
        // (The form's view is as tall as its form and the day beside it.)
        let h = (viewport.height - px(60.)).min(px(if draft.view == EventView::Scheduler { 920. } else { 644. }));
        let body: AnyElement = match draft.view {
            EventView::Details | EventView::Quick => self.render_event_details(&draft, &t, cx),
            EventView::Scheduler => self.render_event_scheduler(&draft, &t, cx),
        };
        let title_bar = h_flex()
            .h(px(52.))
            .pl(px(16.))
            .pr(px(10.))
            .items_center()
            .justify_between()
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("New event"))
            // (Save beside the way out, over both of the dialog's views.)
            .child(h_flex().gap(px(10.)).items_center().child(self.event_primary_button(&draft, &t, cx)).child(
                div()
                    .id("ev-close")
                    .p(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("x", 15., t.text_secondary))
                    .on_click(cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::NewEventForm, cx))),
            ));
        let mut panel = v_flex()
            .id("new-event-dialog")
            .w(w)
            .h(h)
            .map(|d| t.glass_dialog(d))
            .rounded(px(10.))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    if !this.attendee_results.is_empty() {
                        this.attendee_results.clear();
                        cx.notify();
                    }
                }),
            )
            .child(title_bar)
            .child(body);
        if let Some(popover) = self.render_attendee_suggestions(cx) {
            panel = panel.child(popover);
        }
        if let Some((which, pos)) = draft.picker {
            panel = panel.child(self.render_event_picker(&draft, which, pos, cx));
        }
        overlay::Overlay::modal("new-event").keep_on_backdrop_click().render(panel.into_any_element(), overlay::Layer::NewEventForm, cx)
    }

    /// A toolbar button with a glyph, a label and a chevron, opening a menu.
    fn event_menu_button(&self, id: &'static str, glyph: &'static str, label: Option<String>, which: EventPicker, t: &Theme, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let hover_bg = t.overlay;
        h_flex()
            .id(id)
            .h(px(30.))
            .px(px(8.))
            .gap(px(6.))
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |d| d.bg(hover_bg))
            .child(icon(glyph, 15., t.text_secondary))
            // (Settings, a step under the form they sit over.)
            .children(label.map(|l| div().text_size(px(12.5)).text_color(t.text_secondary).child(l)))
            .child(icon("chevron-down", 12., t.text_tertiary))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_event_picker(which, e.position, cx);
                }),
            )
    }

    fn event_primary_button(&self, draft: &NewEventDraft, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let invites = !draft.required.is_empty() || !draft.optional.is_empty();
        let sending = self.new_event_sending;
        h_flex()
            .id("ev-send")
            .h(px(32.))
            .px(px(16.))
            .gap(px(8.))
            .items_center()
            .rounded(px(6.))
            .bg(t.accent)
            .text_color(gpui::white())
            .text_size(px(13.5))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|d| d.opacity(0.9))
            .when(sending, |d| d.opacity(0.6))
            // (Its key: Enter in the small sheet's title, Ctrl+Enter in
            // the whole dialog's.)
            .tooltip({
                let key = if draft.view == EventView::Quick { "Enter" } else { "Ctrl+Enter" };
                let what = if invites { "Send" } else { "Save" };
                move |window, cx| gpui_component::tooltip::Tooltip::new(format!("{what} ({key}, in the title)")).build(window, cx)
            })
            .when(invites, |d| d.child(icon("send", 15., gpui::white())))
            .child(if sending {
                "Sending…"
            } else if invites {
                "Send"
            } else {
                "Save"
            })
            .on_click(cx.listener(|this, _, _, cx| this.send_new_event(cx)))
            .into_any_element()
    }

    /// The Details view: the toolbar, the form beside the day preview,
    /// and the description.
    fn render_event_details(&self, draft: &NewEventDraft, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        use gpui_component::Sizable as _;
        let hover_bg = t.overlay;
        // What an event seldom needs changed, as one quiet row under the
        // form's own: whether it repeats, how it shows, its reminder,
        // category and sensitivity.
        let options = h_flex()
            .pl(px(42.))
            .pr(px(16.))
            .pt(px(2.))
            .gap(px(2.))
            .flex_wrap()
            .child(self.event_menu_button("ev-series", "repeat", Some(draft.repeat.label(draft.start.date())), EventPicker::Repeat, t, cx))
            .child(self.event_menu_button("ev-showas", "calendar-check", Some(draft.show_as.label().into()), EventPicker::ShowAs, t, cx))
            .child(self.event_menu_button("ev-reminder", "bell", Some("Reminder".into()), EventPicker::Reminder, t, cx))
            .child(self.event_menu_button("ev-category", "tag", Some("Category".into()), EventPicker::Category, t, cx));
        // (Who may see it sits with which calendar it is on, a line down:
        // the row over it is then one line.)
        let sensitivity = self.event_menu_button("ev-sensitivity", "lock", Some(if draft.private { "Private".into() } else { "Sensitivity".into() }), EventPicker::Sensitivity, t, cx);

        // A row: its glyph, then its content, on a rule.
        let row = |glyph: &'static str, content: AnyElement, trailing: Option<AnyElement>| {
            h_flex()
                .px(px(16.))
                .py(px(4.))
                .items_center()
                .gap(px(14.))
                .child(div().w(px(20.)).flex().justify_center().child(icon(glyph, 16., t.text_secondary)))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h(px(40.))
                        .items_center()
                        .border_b_1()
                        .border_color(t.border)
                        .child(div().flex_1().min_w_0().child(content))
                        .children(trailing),
                )
        };

        // Which calendar.
        let calendar_name = draft
            .calendar
            .as_ref()
            .and_then(|id| self.graph_calendars.iter().find(|c| &c.id == id))
            .or_else(|| self.graph_calendars.iter().find(|c| c.is_default_calendar))
            .map(|c| match c.owner.as_ref().map(|o| o.address.clone()).filter(|a| !a.is_empty()).or_else(|| self.my_email.clone()) {
                Some(addr) => format!("{} ({addr})", c.name),
                None => c.name.clone(),
            })
            .unwrap_or_else(|| "Calendar".into());
        let calendar = h_flex()
            .px(px(16.))
            .pt(px(10.))
            .gap(px(14.))
            .items_center()
            .child(div().w(px(20.)).flex().justify_center().child(div().size(px(10.)).rounded_full().bg(t.accent)))
            .child(
                h_flex()
                    .id("ev-calendar")
                    .h(px(30.))
                    .px(px(4.))
                    .gap(px(10.))
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .cursor_pointer()
                    .child(div().text_size(px(13.5)).text_color(t.text).child(calendar_name))
                    .child(icon("chevron-down", 12., t.text_tertiary))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_event_picker(EventPicker::Calendar, e.position, cx);
                        }),
                    ),
            )
            .child(div().flex_1())
            .child(sensitivity);

        // Title.
        let title = row(
            "pencil",
            // (What the meeting is called, the form's first and largest
            // line; its sensitivity is with the settings in the bar.)
            // (The field's own size table tops out at 16 px: a size given in pixels is drawn at seven eighths of it.)
            div().py(px(4.)).font_weight(FontWeight::SEMIBOLD).child(Input::new(&self.event_title_input).appearance(false).with_size(gpui_component::Size::Size(px(24.)))).into_any_element(),
            None,
        );

        // Attendees: chips with their standing, then the field.
        let chips = |people: &[Person], input: &Entity<InputState>, zone: &Zone, cx: &mut Context<Self>| {
            let mut line = h_flex().flex_wrap().items_center().gap(px(6.)).relative();
            for p in people {
                let id = p.object_id.clone();
                let standing = self.standing(draft, p.email.as_deref());
                let (label, color) = match standing {
                    Standing::Available => ("Available", t.success),
                    Standing::Unavailable => ("Unavailable", t.danger),
                    Standing::Unknown => ("", t.text_tertiary),
                };
                line = line.child(
                    h_flex()
                        .id(SharedString::from(format!("ev-att-{}", p.object_id)))
                        .pl(px(3.))
                        .pr(px(6.))
                        .py(px(3.))
                        .gap(px(8.))
                        .items_center()
                        .rounded(px(8.))
                        .bg(t.inset)
                        .border_1()
                        .border_color(t.border)
                        .child(self.look().avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 28.))
                        .child(
                            v_flex()
                                .child(div().text_size(px(12.5)).text_color(t.text).child(self.name_el(&p.display_name)))
                                .when(!label.is_empty(), |d| d.child(div().text_size(px(10.5)).text_color(color).child(label))),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("ev-att-x-{}", p.object_id)))
                                .p(px(3.))
                                .rounded_full()
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover_bg))
                                .child(icon("x", 12., t.text_secondary))
                                .on_click(cx.listener(move |this, _, _, cx| this.remove_event_attendee(&id, cx))),
                        ),
                );
            }
            line.child(div().min_w(px(220.)).flex_1().text_size(px(13.5)).child(Input::new(input).appearance(false)))
                .child(zone_recorder(zone))
        };
        let required = row(
            "users",
            chips(&draft.required, &self.event_attendee_input, &self.attendee_zone, cx).into_any_element(),
            Some(
                h_flex()
                    .id("ev-attendance")
                    .h(px(28.))
                    .px(px(6.))
                    .gap(px(4.))
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("user-cog", 15., t.text_secondary))
                    .child(icon("chevron-down", 12., t.text_tertiary))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_event_picker(EventPicker::Attendance, e.position, cx);
                        }),
                    )
                    .into_any_element(),
            ),
        );
        let optional = (draft.show_optional || !draft.optional.is_empty()).then(|| {
            row("user-cog", chips(&draft.optional, &self.event_optional_input, &self.optional_zone, cx).into_any_element(), None)
        });

        // The time line and the Scheduler: the day, the start and the end
        // each a control of its own (the end's day too when it is another
        // day's), then the time zone by name.
        let when_chip = |id: &'static str, text: String, which: EventPicker| {
            h_flex()
                .id(id)
                .flex_none()
                .h(px(28.))
                .px(px(8.))
                .items_center()
                .rounded(px(6.))
                .border_1()
                .border_color(t.border_strong)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .text_size(px(13.))
                .text_color(t.text)
                .child(text)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_event_picker(which, e.position, cx);
                    }),
                )
        };
        let quiet = |text: &'static str| div().flex_none().text_size(px(13.)).text_color(t.text_tertiary).child(text);
        let same_day = draft.start.date() == draft.end.date();
        let zone = local_time_zone();
        let zone = zone.rsplit('/').next().unwrap_or(&zone).replace('_', " ");
        let time = row(
            "clock",
            h_flex()
                .id("ev-when")
                .min_h(px(30.))
                .py(px(1.))
                .gap(px(6.))
                .items_center()
                .flex_wrap()
                .child(when_chip("ev-when-day", draft.start.format("%a, %b %-d").to_string(), EventPicker::StartDate))
                .when(!draft.all_day, |d| d.child(when_chip("ev-when-start", draft.start.format("%-I:%M %p").to_string(), EventPicker::StartTime)))
                .child(quiet("to"))
                .when(!same_day || draft.all_day, |d| d.child(when_chip("ev-when-end-day", draft.end.format("%a, %b %-d").to_string(), EventPicker::EndDate)))
                .when(!draft.all_day, |d| d.child(when_chip("ev-when-end", draft.end.format("%-I:%M %p").to_string(), EventPicker::EndTime)))
                // (All day: the times give way to the days alone.)
                .child(
                    h_flex()
                        .id("ev-allday")
                        .flex_none()
                        .ml(px(4.))
                        .gap(px(6.))
                        .items_center()
                        .cursor_pointer()
                        .child(
                            div()
                                .w(px(28.))
                                .h(px(16.))
                                .rounded_full()
                                .bg(if draft.all_day { t.accent } else { t.overlay_strong })
                                .relative()
                                .child(div().absolute().top(px(2.)).left(px(if draft.all_day { 14. } else { 2. })).size(px(12.)).rounded_full().bg(gpui::white())),
                        )
                        .child(div().text_size(px(12.5)).text_color(if draft.all_day { t.text } else { t.text_tertiary }).child("All day"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = this.new_event.as_mut() {
                                d.all_day = !d.all_day;
                            }
                            cx.notify();
                        })),
                )
                .into_any_element(),
            Some(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .when(!draft.all_day, |d| d.child(h_flex().flex_none().gap(px(5.)).items_center().px(px(4.)).child(icon("globe", 13., t.text_tertiary)).child(div().text_size(px(12.)).text_color(t.text_tertiary).child(zone))))
                    .child(
                        h_flex()
                            .id("ev-scheduler")
                            .h(px(28.))
                            .px(px(8.))
                            .gap(px(6.))
                            .items_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("calendar-check", 14., t.text_secondary))
                            .child(div().text_size(px(13.)).text_color(t.text_secondary).child("Scheduler"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(d) = this.new_event.as_mut() {
                                    d.view = EventView::Scheduler;
                                    d.picker = None;
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            ),
        );
        let location = row("map-pin", div().text_size(px(13.5)).child(Input::new(&self.event_location_input).appearance(false)).into_any_element(), None);
        let online = draft.online;
        let teams = h_flex()
            .px(px(16.))
            .py(px(8.))
            .items_center()
            .gap(px(14.))
            .child(div().w(px(20.)).flex().justify_center().child(icon("video", 16., t.text_secondary)))
            .child(
                h_flex()
                    .id("ev-online")
                    .gap(px(10.))
                    .items_center()
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(40.))
                            .h(px(20.))
                            .rounded_full()
                            .bg(if online { t.accent } else { t.overlay_strong })
                            .relative()
                            .child(div().absolute().top(px(2.)).left(px(if online { 22. } else { 2. })).size(px(16.)).rounded_full().bg(gpui::white())),
                    )
                    .child(div().text_size(px(13.5)).text_color(t.text).child("Teams meeting"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = this.new_event.as_mut() {
                            d.online = !d.online;
                        }
                        cx.notify();
                    })),
            );

        // What it runs into, in words under its time (the day beside the
        // form shows it; saving is still allowed: an overlap can be meant).
        let overlap_note = self.event_overlap_words(draft).map(|(what, when)| format!("{what}, {when}")).map(|text| {
            h_flex()
                .pl(px(50.))
                .pr(px(16.))
                .pt(px(2.))
                .pb(px(4.))
                .gap(px(6.))
                .items_center()
                .text_size(px(12.))
                .text_color(t.warning)
                .child(div().flex_none().child(Icon::new(IconName::Info).size(px(13.)).text_color(t.warning)))
                .child(div().min_w_0().truncate().child(text))
        });
        let form = v_flex()
            .rounded(px(8.))
            .bg(t.canvas)
            .pt(px(4.))
            .pb(px(6.))
            .child(title)
            .child(required)
            .children(optional)
            .child(time)
            .children(overlap_note)
            .child(location)
            .child(teams)
            .child(options)
            // Which calendar it goes on, last and quiet: it is seldom changed.
            .child(calendar);
        let details = h_flex()
            .flex_1()
            .rounded(px(8.))
            .bg(t.canvas)
            .items_stretch()
            .gap(px(14.))
            .px(px(16.))
            .py(px(12.))
            .child(div().w(px(20.)).pt(px(6.)).flex().justify_center().child(icon("align-left", 16., t.text_secondary)))
            .child(
                div()
                    .flex_1()
                    .min_h(px(96.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(t.border)
                    .bg(t.canvas)
                    .text_size(px(14.))
                    .child(Textarea::new(&self.event_body_input).appearance(false)),
            );
        let left = v_flex().flex_1().min_w_0().gap(px(12.)).child(form).child(details);
        let right = self.render_event_preview(draft, t, cx);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                div().id("ev-details-scroll").flex_1().min_h_0().overflow_y_scroll().px(px(16.)).pb(px(16.)).child(
                    h_flex().items_stretch().gap(px(14.)).child(left).child(right),
                ),
            )
            .into_any_element()
    }

    /// The day beside the form: its hours, what is on it, and the event
    /// where it would go (red when someone invited isn't free), with the
    /// stretches when someone is busy tinted. A click on a half hour moves
    /// the start there.
    fn render_event_preview(&self, draft: &NewEventDraft, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let day = draft.start.date();
        let nav = |id: &'static str, glyph: &'static str, forward: bool| {
            div()
                .id(id)
                .p(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(icon(glyph, 14., t.text_secondary))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(start) = this.new_event.as_ref().map(|d| d.start + chrono::Duration::days(if forward { 1 } else { -1 })) else { return };
                    this.move_event_start(start, cx);
                }))
        };
        let header = h_flex()
            .h(px(40.))
            .px(px(8.))
            .items_center()
            .gap(px(4.))
            .child(nav("ev-prev-day", "chevron-left", false))
            .child(icon("calendar", 14., t.text_secondary))
            .child(nav("ev-next-day", "chevron-right", true))
            .child(
                h_flex()
                    .id("ev-preview-day")
                    .ml(px(8.))
                    .gap(px(6.))
                    .items_center()
                    .cursor_pointer()
                    .child(div().text_size(px(14.)).text_color(t.text).child(day.format("%a, %b %-d, %Y").to_string()))
                    .child(icon("chevron-down", 12., t.text_tertiary))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_event_picker(EventPicker::StartDate, e.position, cx);
                        }),
                    ),
            );

        // The invited who aren't free, per half hour of the day.
        let unavailable_at = |slot: usize| -> usize {
            let Some(from) = draft.schedule_from else { return 0 };
            let base = (day - from).num_days();
            if !(0..SCHEDULE_DAYS).contains(&base) {
                return 0;
            }
            let ix = (base * 48) as usize + slot;
            draft
                .required
                .iter()
                .chain(draft.optional.iter())
                .filter(|p| {
                    p.email.as_ref().and_then(|e| draft.schedule.iter().find(|s| s.email.eq_ignore_ascii_case(e))).and_then(|s| s.view.chars().nth(ix)).is_some_and(|c| c != '0')
                })
                .count()
        };
        let invited = draft.required.len() + draft.optional.len();
        let mut column = div().relative().w_full().h(px(48. * PREVIEW_SLOT_H));
        // The hours down the side, the half hours as rows.
        for slot in 0..48usize {
            let top = slot as f32 * PREVIEW_SLOT_H;
            let tinted = unavailable_at(slot) > 0;
            let at = day.and_hms_opt(slot as u32 / 2, (slot as u32 % 2) * 30, 0).unwrap_or(draft.start);
            column = column.child(
                div()
                    .id(SharedString::from(format!("ev-prev-{slot}")))
                    .absolute()
                    .top(px(top))
                    .left(px(48.))
                    .right_0()
                    .h(px(PREVIEW_SLOT_H))
                    .border_t_1()
                    .border_color(if slot % 2 == 0 { t.border } else { t.border.opacity(0.4) })
                    .when(tinted, |d| d.bg(t.danger.opacity(0.18)))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .on_click(cx.listener(move |this, _, _, cx| this.move_event_start(at, cx))),
            );
            if slot % 2 == 0 {
                column = column.child(
                    div()
                        .absolute()
                        .top(px(top - 7.))
                        .left(px(4.))
                        .text_size(px(10.5))
                        .text_color(t.text_tertiary)
                        .child(format_hour((slot / 2) as u32)),
                );
            }
        }
        // What is already on the day, laid out as the grid lays it:
        // meetings at one time side by side, a cancelled one set aside
        // where another is on (struck through where it has the time to
        // itself), each name on one line inside its own bounds.
        let mut timed: Vec<(f32, f32, &EventVm)> = self
            .events_on(day)
            .into_iter()
            .filter(|e| !e.all_day)
            .filter_map(|e| {
                let (s, en) = (e.start?.naive_local(), e.end?.naive_local());
                let from = minutes_into(day, s) as f32 / 60.;
                Some((from, (minutes_into(day, en) as f32 / 60.).max(from + 0.25), e))
            })
            .collect();
        timed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let (timed, _) = super::calendar::set_aside_cancelled(timed);
        // The event itself.
        let clash = (0..48usize)
            .filter(|slot| {
                let at = day.and_hms_opt(*slot as u32 / 2, (*slot as u32 % 2) * 30, 0).unwrap_or(draft.start);
                at >= draft.start && at < draft.end
            })
            .map(unavailable_at)
            .max()
            .unwrap_or(0);
        // Everything on the day in lanes together, the event being made
        // among them: a meeting it runs into stands beside it at its whole
        // length, not under it.
        let mut items: Vec<(f32, f32, Option<&EventVm>)> = timed.iter().map(|(from, to, e)| (*from, *to, Some(*e))).collect();
        if !draft.all_day && draft.start.date() == day {
            let from = minutes_into(day, draft.start) as f32 / 60.;
            items.push((from, (minutes_into(day, draft.end) as f32 / 60.).max(from + 0.25), None));
        }
        items.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        for (lane, lanes, (from, to, item)) in super::calendar::lay_out_lanes(&items) {
            let lanes = lanes.max(1) as f32;
            let block: AnyElement = match item {
                Some(e) => {
                    let hue = if e.calendar.is_some() { t.success } else { t.calendar_own() };
                    // As the grid draws it: filled with its calendar's
                    // edge once accepted or yours; else hollow in a
                    // hairline (dashed when declined) with its answer's
                    // mark; a step back once it has ended.
                    let answer = super::calendar::drawn_response(e);
                    let settled = e.cancelled || matches!(answer, Some("Accepted") | Some("Organizer"));
                    let declined = answer == Some("Declined");
                    let past = e.end.is_some_and(|end| end < super::calendar::cal_now());
                    let mark: Option<AnyElement> = match answer {
                        _ if settled => None,
                        Some("TentativelyAccepted") => Some(icon("circle-help", 10., t.text_secondary).into_any_element()),
                        Some("Declined") => Some(icon("ban", 10., t.text_tertiary).into_any_element()),
                        _ => Some(div().size(px(8.)).rounded_full().border_1().border_color(t.text_secondary).into_any_element()),
                    };
                    h_flex()
                        .size_full()
                        .px(px(6.))
                        .gap(px(4.))
                        .items_start()
                        .rounded(px(4.))
                        .map(|d| {
                            if settled {
                                d.bg(t.overlay_strong).border_l_2().border_color(hue.opacity(if e.cancelled { 0.35 } else { 0.9 }))
                            } else {
                                d.border_1().border_color(crate::theme::mix(t.canvas, t.text, 0.24)).when(declined, |d| d.border_dashed())
                            }
                        })
                        .when(past, |d| d.opacity(0.6))
                        .overflow_hidden()
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(if e.cancelled || declined { t.text_tertiary } else { t.text_secondary })
                        .when(e.cancelled, |d| d.line_through())
                        .children(mark.map(|mark| div().flex_none().h(px(14.)).flex().items_center().child(mark)))
                        .child(div().min_w_0().truncate().child(super::calendar::shown_subject(e).to_string()))
                        .into_any_element()
                }
                None => {
                    // (The accent, as what is being edited is everywhere;
                    // red only when someone invited isn't free then.)
                    let color = if clash > 0 { t.danger } else { t.accent };
                    h_flex()
                        .size_full()
                        .px(px(6.))
                        .gap(px(8.))
                        .items_start()
                        .rounded(px(4.))
                        .bg(color.opacity(0.85))
                        .overflow_hidden()
                        .text_size(px(12.))
                        .text_color(gpui::white())
                        .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(format!("{} – {}", draft.start.format("%-I:%M"), draft.end.format("%-I:%M %p"))))
                        .when(clash > 0, |d| d.child(div().min_w_0().truncate().text_size(px(11.)).child(format!("{clash} {} available", if clash == 1 { "person isn't" } else { "people aren't" }))))
                        .into_any_element()
                }
            };
            let min_h = if item.is_none() { 18. } else { 14. };
            column = column.child(
                div()
                    .absolute()
                    .top(px(from * 2. * PREVIEW_SLOT_H))
                    .left(px(50.))
                    .right(px(4.))
                    .h(px(((to - from) * 2. * PREVIEW_SLOT_H).max(min_h)))
                    .child(div().absolute().top_0().bottom_0().left(gpui::relative(lane as f32 / lanes)).w(gpui::relative(1. / lanes)).pr(px(2.)).pb(px(1.)).child(block)),
            );
        }
        // Everyone invited, with how they stand.
        let mut faces = h_flex().items_center();
        let people: Vec<(Option<String>, String, String)> = self
            .my_email
            .iter()
            .map(|e| (Some(e.clone()), self.my_id.clone(), self.my_name.clone()))
            .chain(draft.required.iter().chain(draft.optional.iter()).map(|p| (p.email.clone(), p.object_id.clone(), p.display_name.clone())))
            .collect();
        for (i, (email, id, name)) in people.iter().enumerate() {
            let standing = self.standing(draft, email.as_deref());
            let badge = match standing {
                Standing::Available => Some(("check", t.success)),
                Standing::Unavailable => Some(("x", t.danger)),
                Standing::Unknown => None,
            };
            faces = faces.child(
                div()
                    .when(i > 0, |d| d.ml(px(-6.)))
                    .relative()
                    .child(self.look().avatar_el(&self.shown_name(name), id, Some(id), 32.))
                    .when_some(badge, |d, (glyph, color)| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-2.))
                                .bottom(px(-2.))
                                .size(px(14.))
                                .rounded_full()
                                .bg(color)
                                .border_2()
                                .border_color(t.canvas)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(glyph, 8., gpui::white())),
                        )
                    }),
            );
        }
        let footer = h_flex().h(px(56.)).items_center().justify_center().when(invited > 0, |d| {
            d.child(div().px(px(10.)).py(px(6.)).rounded_full().bg(t.inset).border_1().border_color(t.border).child(faces))
        });
        v_flex()
            .w(px(360.))
            .flex_none()
            .rounded(px(8.))
            .bg(t.canvas)
            .child(header)
            .child(
                div()
                    .id("ev-preview-scroll")
                    .h(px(PREVIEW_H))
                    .overflow_y_scroll()
                    .track_scroll(&self.event_preview_scroll)
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        this.event_preview_smooth.on_wheel(&ScrollTarget::from(&this.event_preview_scroll), e, window.viewport_size(), true);
                        cx.notify();
                    }))
                    .child(column),
            )
            .child(footer)
            .into_any_element()
    }

    /// The Scheduler: the time controls, then everyone's free/busy over the
    /// days from the start, the event's window across them, Exchange's
    /// time suggestions, and a legend.
    fn render_event_scheduler(&self, draft: &NewEventDraft, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let toolbar = h_flex()
            .px(px(16.))
            .h(px(48.))
            .items_center()
            .gap(px(4.))
            .child(
                h_flex()
                    .id("ev-back")
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(6.))
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("arrow-left", 15., t.text_secondary))
                    .child(div().text_size(px(13.)).text_color(t.text).child("Back"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(d) = this.new_event.as_mut() {
                            d.view = EventView::Details;
                            d.picker = None;
                        }
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(px(20.)).bg(t.border))
            .child(self.event_menu_button("ev-options", "sliders", Some("Options".into()), EventPicker::Options, t, cx))
            .child(div().flex_1())
;

        let field = |id: &'static str, text: String, which: EventPicker, glyph: Option<&'static str>| {
            h_flex()
                .id(id)
                .h(px(32.))
                .px(px(10.))
                .gap(px(8.))
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(div().text_size(px(13.5)).text_color(t.text).child(text))
                .children(glyph.map(|g| icon(g, 14., t.text_tertiary)))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_event_picker(which, e.position, cx);
                    }),
                )
        };
        let all_day = draft.all_day;
        let mut controls = h_flex()
            .px(px(16.))
            .h(px(44.))
            .items_center()
            .gap(px(8.))
            .child(field("ev-s-date", draft.start.format("%-m/%-d/%Y").to_string(), EventPicker::StartDate, Some("calendar")));
        if !all_day {
            controls = controls
                .child(field("ev-s-time", draft.start.format("%-I:%M %p").to_string(), EventPicker::StartTime, Some("chevron-down")))
                .child(div().text_size(px(13.)).text_color(t.text_secondary).child("to"))
                .child(field("ev-e-time", draft.end.format("%-I:%M %p").to_string(), EventPicker::EndTime, Some("chevron-down")));
        }
        controls = controls.child(div().p(px(6.)).child(icon("globe", 14., t.text_secondary))).child(
            h_flex()
                .id("ev-s-allday")
                .ml(px(8.))
                .gap(px(8.))
                .items_center()
                .cursor_pointer()
                .child(div().text_size(px(13.)).text_color(t.text).child("All day"))
                .child(
                    div()
                        .w(px(34.))
                        .h(px(18.))
                        .rounded_full()
                        .bg(if all_day { t.accent } else { t.overlay_strong })
                        .relative()
                        .child(div().absolute().top(px(2.)).left(px(if all_day { 18. } else { 2. })).size(px(14.)).rounded_full().bg(gpui::white())),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.all_day = !d.all_day;
                    }
                    cx.notify();
                })),
        );

        // The grid: days across, half hours within each, people down.
        let from = draft.start.date();
        let slots_per_day = ((SCHEDULE_LAST_HOUR - SCHEDULE_FIRST_HOUR) * 2) as usize;
        let day_w = slots_per_day as f32 * SLOT_W;
        let grid_w = day_w * SCHEDULE_DAYS as f32;
        let view_for = |email: Option<&str>| -> Option<&str> {
            let e = email?;
            draft.schedule.iter().find(|s| s.email.eq_ignore_ascii_case(e)).map(|s| s.view.as_str())
        };
        let digit_at = |view: Option<&str>, day_ix: i64, slot: usize| -> Option<char> {
            let view = view?;
            if draft.schedule_from != Some(from) {
                return None;
            }
            let hour_slot = (SCHEDULE_FIRST_HOUR as usize) * 2 + slot;
            view.chars().nth((day_ix * 48) as usize + hour_slot)
        };
        let fill = |digit: Option<char>| -> Option<Hsla> {
            match digit {
                Some('0') => None,
                Some('1') => Some(busy_color(t).opacity(0.45)),
                Some('2') => Some(busy_color(t)),
                Some('3') => Some(t.favorite.opacity(0.8)),
                Some('4') => Some(t.text_tertiary.opacity(0.35)),
                _ => Some(t.overlay_strong),
            }
        };
        let cells = |view: Option<&str>, cx: &mut Context<Self>| -> AnyElement {
            let mut track = div().relative().w(px(grid_w)).h_full();
            for day_ix in 0..SCHEDULE_DAYS {
                for slot in 0..slots_per_day {
                    let x = day_ix as f32 * day_w + slot as f32 * SLOT_W;
                    let at = (from + chrono::Duration::days(day_ix))
                        .and_hms_opt(SCHEDULE_FIRST_HOUR + slot as u32 / 2, (slot as u32 % 2) * 30, 0)
                        .unwrap_or(draft.start);
                    let color = fill(digit_at(view, day_ix, slot));
                    track = track.child(
                        div()
                            .id(SharedString::from(format!("ev-cell-{day_ix}-{slot}")))
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(x))
                            .w(px(SLOT_W))
                            .border_l_1()
                            .border_color(if slot % 2 == 0 { t.border } else { t.border.opacity(0.35) })
                            .when_some(color, |d, c| d.bg(c))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, _, cx| this.move_event_start(at, cx))),
                    );
                }
            }
            track.into_any_element()
        };
        let label_w = 290.;
        let row = |left: AnyElement, cells: Option<AnyElement>, height: f32, strong: bool| {
            h_flex()
                .h(px(height))
                .border_b_1()
                .border_color(t.border)
                .when(strong, |d| d.bg(t.canvas))
                .child(div().w(px(label_w)).flex_none().h_full().flex().items_center().px(px(12.)).border_r_1().border_color(t.border).child(left))
                .child(div().flex_1().h_full().min_w_0().children(cells))
        };
        let header_row = |title: &'static str| {
            row(
                h_flex().gap(px(8.)).items_center().child(icon("chevron-down", 12., t.text_secondary)).child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(title)).into_any_element(),
                None,
                34.,
                true,
            )
        };
        // "Add required attendee": the same field as the form's, typed into
        // here; its placeholder names the row.
        let adder = |id: &'static str, input: &Entity<InputState>, zone: &Zone| {
            row(
                h_flex()
                    .id(id)
                    .gap(px(8.))
                    .items_center()
                    .relative()
                    .child(icon("circle-plus", 14., t.accent))
                    .child(div().w(px(230.)).text_size(px(13.)).text_color(t.link()).child(Input::new(input).appearance(false)))
                    .child(zone_recorder(zone))
                    .into_any_element(),
                None,
                40.,
                false,
            )
        };
        let person_row = |email: Option<&str>, id: &str, name: &str, removable: bool, cx: &mut Context<Self>| {
            let standing = self.standing(draft, email);
            let (label, color) = match standing {
                Standing::Available => ("Available", t.success),
                Standing::Unavailable => ("Unavailable", t.danger),
                Standing::Unknown => ("Unknown", t.text_tertiary),
            };
            let rid = id.to_string();
            let left = h_flex()
                .gap(px(10.))
                .items_center()
                .w_full()
                .child(self.look().avatar_el(&self.shown_name(name), id, Some(id), 28.))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().min_w_0().truncate().text_size(px(13.)).text_color(t.text).child(self.name_el(name)))
                        .child(div().text_size(px(11.)).text_color(color).child(label)),
                )
                .when(removable, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("ev-srm-{rid}")))
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 13., t.text_secondary))
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_event_attendee(&rid, cx))),
                    )
                });
            let view = view_for(email);
            row(left.into_any_element(), Some(cells(view, cx)), 44., false)
        };

        // Days and hours across the top.
        let mut days = h_flex().w(px(grid_w));
        let mut hours = h_flex().w(px(grid_w));
        for day_ix in 0..SCHEDULE_DAYS {
            let d = from + chrono::Duration::days(day_ix);
            days = days.child(
                div()
                    .w(px(day_w))
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .border_l_1()
                    .border_color(t.border)
                    .text_size(px(13.))
                    .text_color(if day_ix == 0 { t.link() } else { t.text })
                    .child(d.format("%A, %B %-d, %Y").to_string()),
            );
            for h in SCHEDULE_FIRST_HOUR..SCHEDULE_LAST_HOUR {
                hours = hours.child(
                    div().w(px(SLOT_W * 2.)).h(px(26.)).pl(px(4.)).flex().items_center().text_size(px(11.)).text_color(t.text_tertiary).child(format_hour(h)),
                );
            }
        }
        // Everyone at once.
        let combined: Option<String> = draft.schedule_from.filter(|f| *f == from).map(|_| {
            let views: Vec<&str> = draft
                .required
                .iter()
                .chain(draft.optional.iter())
                .filter_map(|p| view_for(p.email.as_deref()))
                .chain(view_for(self.my_email.as_deref()))
                .collect();
            let len = views.iter().map(|v| v.len()).max().unwrap_or(0);
            (0..len)
                .map(|i| views.iter().filter_map(|v| v.chars().nth(i)).max().unwrap_or('0'))
                .collect()
        });
        let mut rows = v_flex().w(px(label_w + grid_w));
        rows = rows.child(row(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Availability").into_any_element(), Some(cells(combined.as_deref(), cx)), 36., false));
        rows = rows.child(header_row("Required attendees"));
        rows = rows.child(person_row(self.my_email.as_deref(), &self.my_id, &self.my_name, false, cx));
        for p in &draft.required {
            rows = rows.child(person_row(p.email.as_deref(), &p.object_id, &p.display_name, true, cx));
        }
        rows = rows.child(adder("ev-s-add-req", &self.event_attendee_input, &self.attendee_zone));
        rows = rows.child(header_row("Optional attendees"));
        for p in &draft.optional {
            rows = rows.child(person_row(p.email.as_deref(), &p.object_id, &p.display_name, true, cx));
        }
        rows = rows.child(adder("ev-s-add-opt", &self.event_optional_input, &self.optional_zone));

        // The event's window, drawn over the grid.
        let window_x = |at: chrono::NaiveDateTime| -> Option<f32> {
            let day_ix = (at.date() - from).num_days();
            if !(0..SCHEDULE_DAYS).contains(&day_ix) {
                return None;
            }
            let minutes = at.time().num_seconds_from_midnight() as f32 / 60. - (SCHEDULE_FIRST_HOUR * 60) as f32;
            Some(day_ix as f32 * day_w + minutes / 30. * SLOT_W)
        };
        let selection = match (window_x(draft.start), draft.all_day) {
            (Some(x0), false) => {
                let x1 = window_x(draft.end).unwrap_or(x0 + day_w);
                Some(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(label_w + x0))
                        .w(px((x1 - x0).max(SLOT_W / 2.)))
                        .border_l_2()
                        .border_r_2()
                        .border_color(t.accent)
                        .bg(t.accent.opacity(0.12)),
                )
            }
            _ => None,
        };
        let sheet = div()
            .relative()
            .w(px(label_w + grid_w))
            .child(
                h_flex()
                    .child(div().w(px(label_w)).flex_none().h(px(56.)).border_r_1().border_b_1().border_color(t.border))
                    .child(v_flex().border_b_1().border_color(t.border).child(days).child(hours)),
            )
            .child(rows)
            .children(selection);
        let grid = div()
            .id("ev-sched-scroll")
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .track_scroll(&self.event_sched_scroll)
            .child(sheet);

        // Suggestions and the legend.
        let has = !draft.suggestions.is_empty();
        let arrow = |id: &'static str, glyph: &'static str, forward: bool| {
            div()
                .id(id)
                .p(px(3.))
                .rounded(px(5.))
                .when(has, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                .child(icon(glyph, 12., if has { t.text_secondary } else { t.text_ghost }))
                .when(has, |d| d.on_click(cx.listener(move |this, _, _, cx| this.step_suggestion(forward, cx))))
        };
        let suggestion_text = match draft.suggestion_ix {
            Some(i) if has => format!("Time suggestions ({} of {})", i + 1, draft.suggestions.len()),
            _ if has => format!("Time suggestions ({})", draft.suggestions.len()),
            _ => "Time suggestions".into(),
        };
        let legend_item = |color: Hsla, label: &'static str| {
            h_flex().gap(px(6.)).items_center().child(div().w(px(6.)).h(px(14.)).rounded(px(2.)).bg(color)).child(div().text_size(px(12.)).text_color(t.text_secondary).child(label))
        };
        let bottom = v_flex()
            .child(
                h_flex().h(px(40.)).px(px(16.)).items_center().justify_end().child(
                    h_flex()
                        .px(px(10.))
                        .py(px(5.))
                        .gap(px(8.))
                        .items_center()
                        .rounded(px(6.))
                        .bg(t.canvas)
                        .border_1()
                        .border_color(t.border)
                        .child(icon("calendar", 13., t.text_secondary))
                        .child(div().text_size(px(12.5)).text_color(t.text).child(suggestion_text))
                        .child(arrow("ev-sug-prev", "chevron-left", false))
                        .child(arrow("ev-sug-next", "chevron-right", true)),
                ),
            )
            .child(
                h_flex()
                    .h(px(36.))
                    .px(px(16.))
                    .items_center()
                    .gap(px(28.))
                    .border_t_1()
                    .border_color(t.border)
                    .child(legend_item(busy_color(t), "Busy"))
                    .child(legend_item(busy_color(t).opacity(0.45), "Tentative"))
                    .child(legend_item(t.favorite.opacity(0.8), "Out of office"))
                    .child(legend_item(t.overlay_strong, "Unknown"))
                    .child(legend_item(t.text_tertiary.opacity(0.35), "Working elsewhere")),
            );
        v_flex().flex_1().min_h_0().child(toolbar).child(controls).child(grid).child(bottom).into_any_element()
    }

    /// People matching what is typed, under the attendee field in use.
    fn render_attendee_suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.attendee_results.is_empty() {
            return None;
        }
        let zone = if self.attendee_results_for_optional { self.optional_zone.get()? } else { self.attendee_zone.get()? };
        let optional = self.attendee_results_for_optional;
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let mut list = v_flex().w(px(360.)).p(px(4.)).map(|d| t.glass(d)).rounded(px(10.)).occlude();
        for p in &self.attendee_results {
            let pick = p.clone();
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("ev-sug-{}", p.object_id)))
                    .px(px(8.))
                    .py(px(6.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(self.look().avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 28.))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().min_w_0().truncate().text_size(px(13.5)).text_color(t.text).child(self.name_el(&p.display_name)))
                            .children(p.email.clone().map(|e| div().min_w_0().truncate().text_size(px(11.5)).text_color(t.text_tertiary).child(e))),
                    )
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.add_event_attendee(pick.clone(), optional, cx);
                        }),
                    ),
            );
        }
        let at = gpui::point(zone.origin.x, zone.origin.y + zone.size.height + px(4.));
        Some(overlay::Overlay::hover_card("attendee-suggest", at, 70).render(list.into_any_element(), overlay::Layer::EventPicker, cx))
    }

    /// A picker or menu, by the control that opened it.
    fn render_event_picker(&self, draft: &NewEventDraft, which: EventPicker, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        type Act = Box<dyn Fn(&mut AppRoot, &mut Context<AppRoot>) + 'static>;
        let item = |id: SharedString, label: String, on: bool, cx: &mut Context<Self>, act: Act| {
            h_flex()
                .id(id)
                .px(px(10.))
                .py(px(6.))
                .gap(px(8.))
                .items_center()
                .rounded(px(6.))
                .text_size(px(13.))
                .text_color(if on { t.link() } else { t.text })
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(div().w(px(14.)).children(on.then(|| icon("check", 12., t.accent))))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this, cx);
                    this.close_event_picker(cx);
                }))
        };
        let toggle = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>, act: Box<dyn Fn(&mut Self) + 'static>| {
            h_flex()
                .id(id)
                .px(px(10.))
                .py(px(6.))
                .gap(px(10.))
                .items_center()
                .justify_between()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(div().text_size(px(13.)).text_color(t.text).child(label))
                .child(
                    div()
                        .w(px(30.))
                        .h(px(16.))
                        .rounded_full()
                        .bg(if on { t.accent } else { t.overlay_strong })
                        .relative()
                        .child(div().absolute().top(px(2.)).left(px(if on { 16. } else { 2. })).size(px(12.)).rounded_full().bg(gpui::white())),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    act(this);
                    cx.notify();
                }))
        };
        let panel: AnyElement = match which {
            EventPicker::StartDate | EventPicker::EndDate => {
                let month = draft.picker_month;
                let selected = if which == EventPicker::EndDate { draft.end.date() } else { draft.start.date() };
                let today = chrono::Local::now().date_naive();
                let nav = |id: &'static str, glyph: &'static str, forward: bool| {
                    div()
                        .id(id)
                        .p(px(4.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .child(icon(glyph, 14., t.text_secondary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(d) = this.new_event.as_mut() {
                                d.picker_month = shift_month(d.picker_month, forward);
                            }
                            cx.notify();
                        }))
                };
                let mut grid = v_flex().gap(px(2.));
                grid = grid.child(
                    h_flex().children(["S", "M", "T", "W", "T", "F", "S"].into_iter().map(|d| {
                        div().w(px(34.)).h(px(22.)).flex().items_center().justify_center().text_size(px(11.)).text_color(t.text_tertiary).child(d)
                    })),
                );
                let lead = month.weekday().num_days_from_sunday() as i64;
                let mut day = month - chrono::Duration::days(lead);
                for _ in 0..6 {
                    let mut week = h_flex();
                    for _ in 0..7 {
                        let in_month = day.month() == month.month();
                        let is_selected = day == selected;
                        let is_today = day == today;
                        let pick = day;
                        week = week.child(
                            div()
                                .id(SharedString::from(format!("ev-day-{day}")))
                                .w(px(34.))
                                .h(px(30.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(13.))
                                .cursor_pointer()
                                .text_color(if is_selected { gpui::white() } else if in_month { t.text } else { t.text_ghost })
                                .when(is_selected, |d| d.bg(t.accent))
                                .when(!is_selected, |d| d.hover(move |d| d.bg(hover_bg)))
                                .when(is_today && !is_selected, |d| d.border_1().border_color(t.accent))
                                .child(format!("{}", day.day()))
                                .on_click(cx.listener(move |this, _, _, cx| this.set_event_day(which, pick, cx))),
                        );
                        day = day.succ_opt().unwrap_or(day);
                    }
                    grid = grid.child(week);
                }
                v_flex()
                    .p(px(10.))
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(nav("ev-cal-prev", "chevron-left", false))
                            .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(month.format("%B %Y").to_string()))
                            .child(nav("ev-cal-next", "chevron-right", true)),
                    )
                    .child(grid)
                    .into_any_element()
            }
            EventPicker::StartTime | EventPicker::EndTime => {
                let (from, current) = (draft.start.time(), if which == EventPicker::EndTime { draft.end.time() } else { draft.start.time() });
                let base = chrono::NaiveDate::from_ymd_opt(2000, 1, 1).unwrap().and_time(from);
                let mut list = v_flex().p(px(4.));
                let steps: Vec<chrono::NaiveDateTime> = if which == EventPicker::EndTime {
                    (1..=48).map(|i| base + chrono::Duration::minutes(30 * i)).collect()
                } else {
                    (0..48).map(|i| base + chrono::Duration::minutes(30 * i)).collect()
                };
                for at in steps {
                    let time = at.time();
                    let label = if which == EventPicker::EndTime {
                        format!("{}  {}", time.format("%-I:%M %p"), length_label(at - base))
                    } else {
                        time.format("%-I:%M %p").to_string()
                    };
                    let on = time == current;
                    list = list.child(
                        div()
                            .id(SharedString::from(format!("ev-time-{}", time.format("%H%M"))))
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .text_color(if on { t.link() } else { t.text })
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_event_time(which, time, cx))),
                    );
                }
                div().id("ev-time-scroll").w(px(190.)).h(px(280.)).overflow_y_scroll().child(list).into_any_element()
            }
            EventPicker::ShowAs => {
                let mut list = v_flex().p(px(4.)).w(px(200.));
                for s in ShowAs::ALL {
                    list = list.child(item(SharedString::from(format!("ev-showas-{}", s.graph())), s.label().into(), draft.show_as == s, cx, Box::new(move |this, _| {
                        if let Some(d) = this.new_event.as_mut() {
                            d.show_as = s;
                        }
                    })));
                }
                list.into_any_element()
            }
            EventPicker::Reminder => {
                let mut list = v_flex().p(px(4.)).w(px(200.));
                for (minutes, label) in REMINDERS {
                    list = list.child(item(SharedString::from(format!("ev-rem-{}", minutes.unwrap_or(-1))), label.into(), draft.reminder == minutes, cx, Box::new(move |this, _| {
                        if let Some(d) = this.new_event.as_mut() {
                            d.reminder = minutes;
                        }
                    })));
                }
                list.into_any_element()
            }
            EventPicker::Category => {
                let mut list = v_flex().p(px(4.)).w(px(220.));
                list = list.child(item("ev-cat-none".into(), "None".into(), draft.category.is_none(), cx, Box::new(|this, _| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.category = None;
                    }
                })));
                match &self.event_categories {
                    Some(cats) => {
                        for (name, preset) in cats {
                            let (n, color) = (name.clone(), category_color(preset));
                            let on = draft.category.as_deref() == Some(name.as_str());
                            list = list.child(
                                h_flex()
                                    .id(SharedString::from(format!("ev-cat-{name}")))
                                    .px(px(10.))
                                    .py(px(6.))
                                    .gap(px(8.))
                                    .items_center()
                                    .rounded(px(6.))
                                    .text_size(px(13.))
                                    .text_color(if on { t.link() } else { t.text })
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(div().w(px(14.)).children(on.then(|| icon("check", 12., t.accent))))
                                    .child(div().size(px(12.)).rounded(px(3.)).bg(color))
                                    .child(name.clone())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(d) = this.new_event.as_mut() {
                                            d.category = Some(n.clone());
                                        }
                                        this.close_event_picker(cx);
                                    })),
                            );
                        }
                    }
                    None => list = list.child(div().px(px(10.)).py(px(6.)).text_size(px(12.5)).text_color(t.text_tertiary).child("Loading categories…")),
                }
                list.into_any_element()
            }
            EventPicker::Sensitivity => v_flex()
                .p(px(4.))
                .w(px(180.))
                .child(item("ev-sens-normal".into(), "Normal".into(), !draft.private, cx, Box::new(|this, _| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.private = false;
                    }
                })))
                .child(item("ev-sens-private".into(), "Private".into(), draft.private, cx, Box::new(|this, _| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.private = true;
                    }
                })))
                .into_any_element(),
            EventPicker::Repeat => {
                let mut list = v_flex().p(px(4.)).w(px(240.));
                for r in Repeat::ALL {
                    list = list.child(item(SharedString::from(format!("ev-rep-{}", r.label(draft.start.date()))), r.label(draft.start.date()), draft.repeat == r, cx, Box::new(move |this, _| {
                        if let Some(d) = this.new_event.as_mut() {
                            d.repeat = r;
                        }
                    })));
                }
                list.into_any_element()
            }
            EventPicker::Calendar => {
                let mut list = v_flex().p(px(4.)).w(px(280.));
                let cals: Vec<_> = self.graph_calendars.iter().map(|c| (c.id.clone(), c.name.clone(), c.is_default_calendar)).collect();
                if cals.is_empty() {
                    list = list.child(div().px(px(10.)).py(px(6.)).text_size(px(12.5)).text_color(t.text_tertiary).child("Loading calendars…"));
                }
                for (id, name, is_default) in cals {
                    let on = match &draft.calendar {
                        Some(c) => *c == id,
                        None => is_default,
                    };
                    let pick = (!is_default).then_some(id.clone());
                    list = list.child(item(SharedString::from(format!("ev-cal-{id}")), name, on, cx, Box::new(move |this, _| {
                        if let Some(d) = this.new_event.as_mut() {
                            d.calendar = pick.clone();
                        }
                    })));
                }
                list.into_any_element()
            }
            EventPicker::Attendance => v_flex()
                .p(px(4.))
                .w(px(250.))
                .child(toggle("ev-opt-optional", "Optional attendees", draft.show_optional, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.show_optional = !d.show_optional;
                    }
                })))
                .child(div().h(px(1.)).my(px(4.)).bg(t.border))
                .child(toggle("ev-opt-responses", "Request responses", draft.request_responses, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.request_responses = !d.request_responses;
                    }
                })))
                .child(toggle("ev-opt-hide", "Hide attendee list", draft.hide_attendees, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.hide_attendees = !d.hide_attendees;
                    }
                })))
                .child(toggle("ev-opt-proposals", "Allow new time proposals", draft.allow_proposals, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.allow_proposals = !d.allow_proposals;
                    }
                })))
                .into_any_element(),
            EventPicker::Options => v_flex()
                .p(px(4.))
                .w(px(250.))
                .child(toggle("ev-o-responses", "Request responses", draft.request_responses, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.request_responses = !d.request_responses;
                    }
                })))
                .child(toggle("ev-o-hide", "Hide attendee list", draft.hide_attendees, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.hide_attendees = !d.hide_attendees;
                    }
                })))
                .child(toggle("ev-o-proposals", "Allow new time proposals", draft.allow_proposals, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.allow_proposals = !d.allow_proposals;
                    }
                })))
                .child(div().h(px(1.)).my(px(4.)).bg(t.border))
                .child(toggle("ev-o-online", "Teams meeting", draft.online, cx, Box::new(|this| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.online = !d.online;
                    }
                })))
                .into_any_element(),
        };
        let panel = div()
            .map(|d| t.glass(d))
            .rounded(px(10.))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(panel);
        overlay::Overlay::popover("event-picker", pos, 70).render(panel.into_any_element(), overlay::Layer::EventPicker, cx)
    }
}

/// The free/busy digits of a window: the half hours from `start` to
/// `end`, within a view that begins at midnight on `from`.
fn slot_digits(view: &str, from: chrono::NaiveDate, start: chrono::NaiveDateTime, end: chrono::NaiveDateTime) -> Vec<char> {
    let base = from.and_hms_opt(0, 0, 0).unwrap();
    let first = (start - base).num_minutes();
    let last = (end - base).num_minutes();
    if first < 0 {
        return Vec::new();
    }
    let chars: Vec<char> = view.chars().collect();
    let mut out = Vec::new();
    let mut m = first;
    while m < last {
        match chars.get((m / 30) as usize) {
            Some(c) => out.push(*c),
            None => return Vec::new(),
        }
        m += 30;
    }
    out
}

/// Minutes into `day` at `at` (a time on another day clamps to its edge).
fn minutes_into(day: chrono::NaiveDate, at: chrono::NaiveDateTime) -> i64 {
    (at - day.and_hms_opt(0, 0, 0).unwrap()).num_minutes().clamp(0, 24 * 60)
}

fn format_hour(h: u32) -> String {
    match h {
        0 => "12 AM".into(),
        1..=11 => format!("{h} AM"),
        12 => "12 PM".into(),
        _ => format!("{} PM", h - 12),
    }
}

/// The colour busy time draws in, near the official client's magenta.
fn busy_color(t: &Theme) -> Hsla {
    let _ = t;
    gpui::hsla(0.86, 0.75, 0.55, 0.9)
}

/// Outlook's category presets as colours.
fn category_color(preset: &str) -> Hsla {
    let hue = match preset {
        "preset0" => 0.0,
        "preset1" => 0.08,
        "preset2" => 0.14,
        "preset3" => 0.33,
        "preset4" => 0.5,
        "preset5" => 0.6,
        "preset6" => 0.75,
        "preset7" => 0.83,
        "preset8" => 0.92,
        _ => 0.0,
    };
    if hue == 0.0 && !matches!(preset, "preset0") {
        return gpui::hsla(0., 0., 0.6, 1.);
    }
    gpui::hsla(hue, 0.7, 0.55, 1.)
}

/// "30 min", "1 hr", "1.5 hr", "2 days".
fn length_label(length: chrono::Duration) -> String {
    let minutes = length.num_minutes();
    if minutes < 60 {
        format!("{minutes} min")
    } else if minutes % (24 * 60) == 0 && minutes >= 24 * 60 {
        let days = minutes / (24 * 60);
        format!("{days} day{}", if days == 1 { "" } else { "s" })
    } else if minutes % 60 == 0 {
        format!("{} hr", minutes / 60)
    } else {
        format!("{:.1} hr", minutes as f64 / 60.)
    }
}

pub(super) fn shift_month(month: chrono::NaiveDate, forward: bool) -> chrono::NaiveDate {
    let (y, m) = (month.year(), month.month() as i32 + if forward { 1 } else { -1 });
    let (y, m) = if m < 1 { (y - 1, 12) } else if m > 12 { (y + 1, 1) } else { (y, m) };
    chrono::NaiveDate::from_ymd_opt(y, m as u32, 1).unwrap_or(month)
}

/// The machine's zone by its IANA name (`/etc/localtime` points into the
/// zoneinfo tree), which Exchange takes as is; UTC when it can't be told.
pub(super) fn local_time_zone() -> String {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str().and_then(|s| s.split("zoneinfo/").nth(1)).map(String::from))
        .unwrap_or_else(|| "UTC".into())
}

#[cfg(test)]
mod tests {
    use super::{length_label, shift_month, slot_digits, Repeat};

    #[test]
    fn lengths_and_months_read_right() {
        let d = |m| chrono::Duration::minutes(m);
        assert_eq!(length_label(d(30)), "30 min");
        assert_eq!(length_label(d(60)), "1 hr");
        assert_eq!(length_label(d(90)), "1.5 hr");
        assert_eq!(length_label(d(24 * 60)), "1 day");
        let jan = chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        assert_eq!(shift_month(jan, false), chrono::NaiveDate::from_ymd_opt(2025, 12, 1).unwrap());
        assert_eq!(shift_month(shift_month(jan, true), true), chrono::NaiveDate::from_ymd_opt(2026, 3, 1).unwrap());
    }

    #[test]
    fn a_window_reads_its_half_hours_from_the_view() {
        let from = chrono::NaiveDate::from_ymd_opt(2026, 9, 8).unwrap();
        let view = "0".repeat(28) + "22" + &"0".repeat(18);
        let at = |h, m| from.and_hms_opt(h, m, 0).unwrap();
        assert_eq!(slot_digits(&view, from, at(13, 0), at(14, 0)), vec!['0', '0']);
        assert_eq!(slot_digits(&view, from, at(14, 0), at(15, 0)), vec!['2', '2']);
        assert_eq!(slot_digits(&view, from, at(13, 30), at(14, 30)), vec!['0', '2']);
        assert!(slot_digits(&view, from, at(23, 30), at(24 - 1, 59) + chrono::Duration::minutes(2)).is_empty());
    }

    #[test]
    fn series_patterns_follow_the_start() {
        let start = chrono::NaiveDate::from_ymd_opt(2026, 9, 8).unwrap();
        assert_eq!(Repeat::Weekly.label(start), "Every week on Tuesday");
        let weekly = Repeat::Weekly.graph(start).unwrap();
        assert_eq!(weekly["pattern"]["daysOfWeek"][0], "tuesday");
        assert_eq!(weekly["range"]["startDate"], "2026-09-08");
        assert_eq!(Repeat::Monthly.graph(start).unwrap()["pattern"]["dayOfMonth"], 8);
        assert!(Repeat::Never.graph(start).is_none());
    }
}
