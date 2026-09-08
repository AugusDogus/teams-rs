//! Scheduling a meeting from the calendar, laid out like the official
//! client's New meeting page: it takes the calendar's place, with Send and
//! Close in its header, then a title line, an attendee line that suggests
//! people as you type, the day and times with pickers, an all-day switch,
//! a location and a description. Send puts a Teams meeting on our calendar;
//! Exchange makes the meeting, its join link and the invitations.

use std::time::Duration;

use chrono::{Datelike as _, Timelike as _};

use super::*;
use crate::api::client::NewEvent;

/// The page's draft: what its text fields don't hold.
#[derive(Clone)]
pub(super) struct NewEventDraft {
    pub(super) attendees: Vec<Person>,
    /// Wall-clock, local.
    pub(super) start: chrono::NaiveDateTime,
    pub(super) end: chrono::NaiveDateTime,
    pub(super) all_day: bool,
    /// The open picker and where it opened.
    pub(super) picker: Option<(EventPicker, gpui::Point<Pixels>)>,
    /// The month a date picker shows.
    pub(super) picker_month: chrono::NaiveDate,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EventPicker {
    StartDate,
    EndDate,
    StartTime,
    EndTime,
}

/// How long typing pauses before people are looked up.
const SUGGEST_DEBOUNCE: Duration = Duration::from_millis(300);
const FORM_W: f32 = 880.;

impl AppRoot {
    /// Open the page with a fresh draft: the calendar's day (today when
    /// the week shown has it), the next half hour, and thirty minutes.
    pub(super) fn open_new_event(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_event.is_some() {
            return;
        }
        let today = chrono::Local::now().date_naive();
        let (start_d, end_d) = self.cal_range();
        let day = if (start_d..end_d).contains(&today) { today } else { self.cal_anchor };
        let now = chrono::Local::now().naive_local();
        let next_half = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now)
            + chrono::Duration::minutes(if now.minute() < 30 { 30 } else { 60 });
        let start = day.and_time(next_half.time());
        for input in [&self.event_title_input, &self.event_attendee_input, &self.event_location_input] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.event_body_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.attendee_results.clear();
        self.new_event = Some(NewEventDraft {
            attendees: Vec::new(),
            start,
            end: start + chrono::Duration::minutes(30),
            all_day: false,
            picker: None,
            picker_month: day.with_day(1).unwrap_or(day),
        });
        self.view = AppView::Calendar;
        self.new_event_focus_pending = true;
        cx.notify();
    }

    // ---- Attendees ----

    /// The attendee field changed: look people up once typing pauses.
    pub(super) fn attendee_query_changed(&mut self, cx: &mut Context<Self>) {
        let q = self.event_attendee_input.read(cx).value().trim().to_string();
        self.attendee_seq += 1;
        let seq = self.attendee_seq;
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
                        let picked: Vec<String> = this.new_event.as_ref().map(|d| d.attendees.iter().map(|p| p.object_id.clone()).collect()).unwrap_or_default();
                        this.attendee_results = people.into_iter().filter(|p| !picked.contains(&p.object_id)).take(8).collect();
                        cx.notify();
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    /// Enter in the attendee field takes the first suggestion.
    pub(super) fn pick_first_attendee(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.attendee_results.first().cloned() {
            self.attendee_clear_pending = true;
            self.add_event_attendee(p, cx);
        }
    }

    pub(super) fn add_event_attendee(&mut self, person: Person, cx: &mut Context<Self>) {
        if let Some(draft) = self.new_event.as_mut() {
            if !draft.attendees.iter().any(|p| p.object_id == person.object_id) {
                draft.attendees.push(person);
            }
        }
        self.attendee_results.clear();
        self.attendee_seq += 1;
        self.attendee_clear_pending = true;
        self.attendee_focus_pending = true;
        cx.notify();
    }

    fn remove_event_attendee(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.new_event.as_mut() {
            draft.attendees.retain(|p| p.object_id != id);
        }
        cx.notify();
    }

    // ---- Dates and times ----

    fn open_event_picker(&mut self, which: EventPicker, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(d) = self.new_event.as_mut() {
            let day = if which == EventPicker::EndDate { d.end.date() } else { d.start.date() };
            d.picker_month = day.with_day(1).unwrap_or(day);
            d.picker = Some((which, pos));
        }
        cx.notify();
    }

    /// A day was picked: the start keeps its length; the end keeps at
    /// least the start.
    fn set_event_day(&mut self, which: EventPicker, day: chrono::NaiveDate, cx: &mut Context<Self>) {
        if let Some(d) = self.new_event.as_mut() {
            let length = d.end - d.start;
            match which {
                EventPicker::EndDate => {
                    d.end = day.and_time(d.end.time());
                    if d.end <= d.start {
                        d.end = d.start + chrono::Duration::minutes(30);
                    }
                }
                _ => {
                    d.start = day.and_time(d.start.time());
                    d.end = d.start + length;
                }
            }
            d.picker = None;
        }
        cx.notify();
    }

    fn set_event_time(&mut self, which: EventPicker, time: chrono::NaiveTime, cx: &mut Context<Self>) {
        if let Some(d) = self.new_event.as_mut() {
            let length = d.end - d.start;
            match which {
                EventPicker::EndTime => {
                    d.end = d.end.date().and_time(time);
                    if d.end <= d.start {
                        d.end = d.start.date().succ_opt().unwrap_or(d.start.date()).and_time(time);
                    }
                }
                _ => {
                    d.start = d.start.date().and_time(time);
                    d.end = d.start + length;
                }
            }
            d.picker = None;
        }
        cx.notify();
    }

    // ---- Sending ----

    /// Send the meeting. An attendee picked from a recent chat comes
    /// without an address; the people search supplies it.
    pub(super) fn send_new_event(&mut self, cx: &mut Context<Self>) {
        if self.new_event_sending {
            return;
        }
        let Some(draft) = self.new_event.clone() else { return };
        let subject = self.event_title_input.read(cx).value().trim().to_string();
        if subject.is_empty() {
            self.status = Some("Give the meeting a title.".into());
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
            self.status = Some("The meeting has to end after it starts.".into());
            cx.notify();
            return;
        }
        self.new_event_sending = true;
        cx.notify();
        let client = self.client.clone();
        let time_zone = local_time_zone();
        let all_day = draft.all_day;
        self.spawn_api(
            cx,
            async move {
                let mut attendees = Vec::new();
                for p in &draft.attendees {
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
                    attendees.push((email, p.display_name.clone()));
                }
                client.create_event(&NewEvent { subject, start, end, time_zone, all_day, attendees, location, body_html }).await
            },
            |this, result, cx| {
                this.new_event_sending = false;
                match result {
                    Ok(_) => {
                        this.new_event = None;
                        this.status = Some("Meeting sent".into());
                        this.load_calendar(cx);
                    }
                    Err(e) => this.status = Some(format!("Meeting not sent: {e:#}")),
                }
                cx.notify();
            },
        );
    }

    // ---- The page ----

    pub(super) fn render_new_event_form(&self, draft: NewEventDraft, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let sending = self.new_event_sending;
        let button = move |id: &'static str, text: &'static str, primary: bool| {
            div()
                .id(id)
                .px(px(16.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if primary { t.accent } else { t.border_strong })
                .when(primary, |d| d.bg(t.accent).text_color(gpui::white()).hover(|d| d.opacity(0.9)))
                .when(!primary, |d| d.text_color(t.text).hover(move |d| d.bg(hover_bg)))
                .child(text)
        };
        let header = h_flex()
            .px(px(28.))
            .h(px(60.))
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(t.border)
            .child(icon("calendar", 18., t.text_secondary))
            .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("New meeting"))
            .child(div().flex_1())
            .child(button("ev-close", "Close", false).on_click(cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::NewEventForm, cx))))
            .child(
                button("ev-send", if sending { "Sending…" } else { "Send" }, true)
                    .when(sending, |d| d.opacity(0.6))
                    .on_click(cx.listener(|this, _, _, cx| this.send_new_event(cx))),
            );
        let offset = chrono::Local::now().format("%:z").to_string();
        let strip = h_flex()
            .px(px(28.))
            .h(px(36.))
            .items_center()
            .gap(px(18.))
            .text_size(px(12.))
            .text_color(t.text_tertiary)
            .child(h_flex().gap(px(4.)).child("Show as:").child(div().text_color(t.text_secondary).child("Busy")))
            .child(h_flex().gap(px(4.)).child("Time zone:").child(div().text_color(t.text_secondary).child(format!("(UTC{offset}) {}", local_time_zone()))));

        // A row: its glyph, then its content, on a rule.
        let row = |glyph: &'static str, content: AnyElement| {
            h_flex()
                .items_start()
                .gap(px(16.))
                .child(div().w(px(20.)).pt(px(10.)).flex().justify_center().child(icon(glyph, 17., t.text_secondary)))
                .child(div().flex_1().min_w_0().child(content))
        };
        let lined = |el: gpui::Div| el.border_b_1().border_color(t.border).pb(px(6.));

        // Title.
        let title = lined(div().text_size(px(20.)).pt(px(4.))).child(Input::new(&self.event_title_input).appearance(false));

        // Attendees: chips, then the field that suggests people.
        let mut people = h_flex().flex_wrap().items_center().gap(px(6.)).pt(px(4.));
        for p in &draft.attendees {
            let id = p.object_id.clone();
            people = people.child(
                h_flex()
                    .id(SharedString::from(format!("ev-att-{}", p.object_id)))
                    .pl(px(3.))
                    .pr(px(6.))
                    .py(px(2.))
                    .gap(px(6.))
                    .items_center()
                    .rounded_full()
                    .bg(t.inset)
                    .border_1()
                    .border_color(t.border)
                    .child(self.look().avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 20.))
                    .child(div().text_size(px(13.)).text_color(t.text).child(self.name_el(&p.display_name)))
                    .child(
                        div()
                            .id(SharedString::from(format!("ev-att-x-{}", p.object_id)))
                            .p(px(2.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 11., t.text_tertiary))
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_event_attendee(&id, cx))),
                    ),
            );
        }
        people = people.child(div().min_w(px(200.)).flex_1().child(Input::new(&self.event_attendee_input).appearance(false)));
        let attendees = lined(div().relative()).child(people).child(zone_recorder(&self.attendee_zone));

        // Day and times.
        let picker_button = |id: &'static str, text: String, which: EventPicker, wide: bool| {
            div()
                .id(id)
                .px(px(12.))
                .h(px(32.))
                .when(wide, |d| d.min_w(px(150.)))
                .rounded(px(6.))
                .border_1()
                .border_color(t.border_strong)
                .flex()
                .items_center()
                .text_size(px(13.5))
                .text_color(t.text)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(text)
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.open_event_picker(which, e.position, cx);
                    }),
                )
        };
        let day_text = |d: chrono::NaiveDate| d.format("%a, %b %-d, %Y").to_string();
        let time_text = |t: chrono::NaiveTime| t.format("%-I:%M %p").to_string();
        let length = draft.end - draft.start;
        let mut when = h_flex().flex_wrap().items_center().gap(px(8.)).pt(px(4.));
        when = when.child(picker_button("ev-start-day", day_text(draft.start.date()), EventPicker::StartDate, true));
        if !draft.all_day {
            when = when.child(picker_button("ev-start-time", time_text(draft.start.time()), EventPicker::StartTime, false));
        }
        when = when.child(icon("arrow-right", 14., t.text_tertiary));
        when = when.child(picker_button("ev-end-day", day_text(draft.end.date()), EventPicker::EndDate, true));
        if !draft.all_day {
            when = when
                .child(picker_button("ev-end-time", time_text(draft.end.time()), EventPicker::EndTime, false))
                .child(div().text_size(px(12.5)).text_color(t.text_tertiary).child(length_label(length)));
        }
        let all_day = draft.all_day;
        when = when.child(
            h_flex()
                .id("ev-all-day")
                .ml(px(12.))
                .gap(px(8.))
                .items_center()
                .cursor_pointer()
                .child(
                    div()
                        .w(px(34.))
                        .h(px(18.))
                        .rounded_full()
                        .bg(if all_day { t.accent } else { t.overlay_strong })
                        .relative()
                        .child(div().absolute().top(px(2.)).left(px(if all_day { 18. } else { 2. })).size(px(14.)).rounded_full().bg(gpui::white())),
                )
                .child(div().text_size(px(13.)).text_color(t.text).child("All day"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(d) = this.new_event.as_mut() {
                        d.all_day = !d.all_day;
                    }
                    cx.notify();
                })),
        );
        let when = v_flex()
            .gap(px(8.))
            .child(when)
            .child(div().text_size(px(12.5)).text_color(t.text_tertiary).child("Does not repeat"));

        // Location and details.
        let location = lined(div().text_size(px(14.)).pt(px(4.))).child(Input::new(&self.event_location_input).appearance(false));
        let details = div()
            .mt(px(4.))
            .min_h(px(140.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.canvas)
            .text_size(px(14.))
            .child(Textarea::new(&self.event_body_input).appearance(false));

        let form = v_flex()
            .w_full()
            .max_w(px(FORM_W))
            .px(px(28.))
            .pt(px(8.))
            .pb(px(40.))
            .gap(px(22.))
            .child(row("pencil", title.into_any_element()))
            .child(row("users", attendees.into_any_element()))
            .child(row("clock", when.into_any_element()))
            .child(row("map-pin", location.into_any_element()))
            .child(row("align-left", details.into_any_element()));

        let mut page = v_flex()
            .id("new-event-page")
            .size_full()
            .bg(t.canvas)
            .child(header)
            .child(strip)
            .child(div().id("new-event-scroll").flex_1().min_h_0().overflow_y_scroll().child(form))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    // A click elsewhere on the page dismisses the suggestions.
                    if !this.attendee_results.is_empty() {
                        this.attendee_results.clear();
                        cx.notify();
                    }
                }),
            );
        if let Some(popover) = self.render_attendee_suggestions(cx) {
            page = page.child(popover);
        }
        if let Some((which, pos)) = draft.picker {
            page = page.child(self.render_event_picker(&draft, which, pos, cx));
        }
        page.into_any_element()
    }

    /// People matching what is typed, under the attendee field.
    fn render_attendee_suggestions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.attendee_results.is_empty() {
            return None;
        }
        let zone = self.attendee_zone.get()?;
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let mut list = v_flex().w(px(360.)).p(px(4.)).bg(t.raised).rounded(px(10.)).border_1().border_color(t.border_strong).occlude();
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
                            this.add_event_attendee(pick.clone(), cx);
                        }),
                    ),
            );
        }
        let at = gpui::point(zone.origin.x, zone.origin.y + zone.size.height + px(4.));
        Some(overlay::Overlay::hover_card("attendee-suggest", at, 60).render(list.into_any_element(), overlay::Layer::EventPicker, cx))
    }

    /// A day or a time picker, by the button that opened it.
    fn render_event_picker(&self, draft: &NewEventDraft, which: EventPicker, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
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
                // Six weeks from the Sunday on or before the first.
                let first = month;
                let lead = first.weekday().num_days_from_sunday() as i64;
                let mut day = first - chrono::Duration::days(lead);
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
                // Half hours round the clock from the current choice (the
                // end's from just after the start, each with its length).
                let (from, current) = if which == EventPicker::EndTime {
                    (draft.start.time(), draft.end.time())
                } else {
                    (draft.start.time(), draft.start.time())
                };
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
                            .text_color(if on { t.accent } else { t.text })
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| this.set_event_time(which, time, cx))),
                    );
                }
                div().id("ev-time-scroll").w(px(190.)).h(px(280.)).overflow_y_scroll().child(list).into_any_element()
            }
        };
        let panel = div()
            .bg(t.raised)
            .rounded(px(10.))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(panel);
        overlay::Overlay::popover("event-picker", pos, 60).render(panel.into_any_element(), overlay::Layer::EventPicker, cx)
    }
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

fn shift_month(month: chrono::NaiveDate, forward: bool) -> chrono::NaiveDate {
    let (y, m) = (month.year(), month.month() as i32 + if forward { 1 } else { -1 });
    let (y, m) = if m < 1 { (y - 1, 12) } else if m > 12 { (y + 1, 1) } else { (y, m) };
    chrono::NaiveDate::from_ymd_opt(y, m as u32, 1).unwrap_or(month)
}

/// The machine's zone by its IANA name (`/etc/localtime` points into the
/// zoneinfo tree), which Exchange takes as is; UTC when it can't be told.
fn local_time_zone() -> String {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str().and_then(|s| s.split("zoneinfo/").nth(1)).map(String::from))
        .unwrap_or_else(|| "UTC".into())
}

#[cfg(test)]
mod tests {
    use super::{length_label, shift_month};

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
}
