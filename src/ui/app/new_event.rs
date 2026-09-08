//! Scheduling a meeting from the calendar, as the official client's New
//! meeting: a title, who to invite, a day and a start and end, sent as a
//! Teams meeting on our calendar; Exchange makes the meeting, its join
//! link, and the invitations.

use chrono::{Datelike as _, Timelike as _};

use super::*;
use crate::api::client::NewEvent;

/// The dialog's draft: what the fields don't hold.
#[derive(Clone, Default)]
pub(super) struct NewEventDraft {
    pub(super) attendees: Vec<Person>,
}

/// Ways to write a day that the dialog reads.
const DAY_FORMATS: [&str; 5] = ["%b %-d, %Y", "%B %-d, %Y", "%Y-%m-%d", "%m/%d/%Y", "%b %-d"];

impl AppRoot {
    /// Open the dialog with a fresh draft: the calendar's day (today when
    /// the week shown has it), the next half hour, and thirty minutes.
    pub(super) fn open_new_event(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.new_event.is_some() {
            return;
        }
        let today = chrono::Local::now().date_naive();
        let (start_d, end_d) = self.cal_range();
        let day = if (start_d..end_d).contains(&today) { today } else { self.cal_anchor };
        let now = chrono::Local::now();
        let minute = if now.minute() < 30 { 30 } else { 60 };
        let start = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now)
            + chrono::Duration::minutes(minute);
        let end = start + chrono::Duration::minutes(30);
        self.event_title_input.update(cx, |s, cx| s.set_value("", window, cx));
        self.event_date_input.update(cx, |s, cx| s.set_value(day.format("%b %-d, %Y").to_string(), window, cx));
        self.event_start_input.update(cx, |s, cx| s.set_value(start.format("%-I:%M %p").to_string(), window, cx));
        self.event_end_input.update(cx, |s, cx| s.set_value(end.format("%-I:%M %p").to_string(), window, cx));
        self.new_event = Some(NewEventDraft::default());
        self.new_event_focus_pending = true;
        cx.notify();
    }

    /// Pick someone to invite: the palette, narrowed to people.
    pub(super) fn pick_event_attendee(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.enter_search_mode(SearchMode::AddAttendee, window, cx);
    }

    pub(super) fn add_event_attendee(&mut self, person: Person, cx: &mut Context<Self>) {
        if let Some(draft) = self.new_event.as_mut() {
            if !draft.attendees.iter().any(|p| p.object_id == person.object_id) {
                draft.attendees.push(person);
            }
        }
        self.new_event_focus_pending = true;
        cx.notify();
    }

    fn remove_event_attendee(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.new_event.as_mut() {
            draft.attendees.retain(|p| p.object_id != id);
        }
        cx.notify();
    }

    /// What the fields say, as a meeting, or why not.
    fn read_new_event(&self, cx: &App) -> Result<(String, chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>), String> {
        let subject = self.event_title_input.read(cx).value().trim().to_string();
        if subject.is_empty() {
            return Err("Give the meeting a title.".into());
        }
        let day_text = self.event_date_input.read(cx).value().trim().to_string();
        let Some(day) = parse_day(&day_text) else {
            return Err(format!("Couldn't read the day \"{day_text}\" (try \"Sep 8, 2026\")."));
        };
        let at = |text: &str, what: &str| -> Result<chrono::DateTime<chrono::Utc>, String> {
            let Some(time) = parse_time(text) else {
                return Err(format!("Couldn't read the {what} time \"{text}\" (try \"1:30 PM\")."));
            };
            day.and_time(time)
                .and_local_timezone(chrono::Local)
                .single()
                .map(|t| t.with_timezone(&chrono::Utc))
                .ok_or_else(|| format!("The {what} time falls in a clock change."))
        };
        let start = at(&self.event_start_input.read(cx).value().trim().to_string(), "start")?;
        let end = at(&self.event_end_input.read(cx).value().trim().to_string(), "end")?;
        if end <= start {
            return Err("The meeting has to end after it starts.".into());
        }
        Ok((subject, start, end))
    }

    /// Send the meeting. An attendee picked from a recent chat comes
    /// without an address; the people search supplies it.
    pub(super) fn send_new_event(&mut self, cx: &mut Context<Self>) {
        if self.new_event_sending {
            return;
        }
        let Some(draft) = self.new_event.clone() else { return };
        let (subject, start, end) = match self.read_new_event(cx) {
            Ok(v) => v,
            Err(why) => {
                self.status = Some(why);
                cx.notify();
                return;
            }
        };
        self.new_event_sending = true;
        cx.notify();
        let client = self.client.clone();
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
                client.create_event(&NewEvent { subject, start, end, attendees }).await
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

    pub(super) fn render_new_event_dialog(&self, draft: NewEventDraft, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let button = move |text: &str, primary: bool| {
            div()
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if primary { t.accent } else { t.border })
                .when(primary, |d| d.bg(t.accent).text_color(gpui::white()))
                .when(!primary, |d| d.hover(move |d| d.bg(hover_bg)))
                .child(text.to_string())
        };
        let field = |label: &'static str, input: AnyElement| {
            v_flex()
                .gap(px(4.))
                .child(div().text_size(px(11.5)).text_color(t.text_tertiary).child(label))
                .child(div().px(px(10.)).py(px(4.)).rounded(px(6.)).border_1().border_color(t.border).bg(t.canvas).child(input))
        };
        let mut chips = h_flex().flex_wrap().gap(px(6.)).items_center();
        for p in &draft.attendees {
            let id = p.object_id.clone();
            chips = chips.child(
                h_flex()
                    .id(SharedString::from(format!("ev-att-{}", p.object_id)))
                    .pl(px(4.))
                    .pr(px(6.))
                    .py(px(3.))
                    .gap(px(6.))
                    .items_center()
                    .rounded_full()
                    .bg(t.inset)
                    .child(self.look().avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 18.))
                    .child(div().text_size(px(12.5)).text_color(t.text).child(self.name_el(&p.display_name)))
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
        chips = chips.child(
            div()
                .id("ev-add-attendee")
                .px(px(8.))
                .py(px(3.))
                .rounded_full()
                .border_1()
                .border_color(t.border)
                .text_size(px(12.5))
                .text_color(t.text_secondary)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(if draft.attendees.is_empty() { "Add people" } else { "Add more" })
                .on_click(cx.listener(|this, _, window, cx| this.pick_event_attendee(window, cx))),
        );
        let sending = self.new_event_sending;
        let panel = v_flex()
            .w(px(460.))
            .max_w_full()
            .bg(t.raised)
            .rounded(px(12.))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(20.))
                    .pt(px(18.))
                    .pb(px(6.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child("New meeting"),
            )
            .child(
                v_flex()
                    .px(px(20.))
                    .gap(px(12.))
                    .child(field("Title", Input::new(&self.event_title_input).appearance(false).into_any_element()))
                    .child(
                        v_flex()
                            .gap(px(4.))
                            .child(div().text_size(px(11.5)).text_color(t.text_tertiary).child("Invite"))
                            .child(chips),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .child(div().flex_1().child(field("Day", Input::new(&self.event_date_input).appearance(false).into_any_element())))
                            .child(div().w(px(100.)).child(field("Start", Input::new(&self.event_start_input).appearance(false).into_any_element())))
                            .child(div().w(px(100.)).child(field("End", Input::new(&self.event_end_input).appearance(false).into_any_element()))),
                    )
                    .child(div().text_size(px(11.5)).text_color(t.text_ghost).child("A Teams meeting; everyone invited gets the link.")),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(16.))
                    .child(button("Cancel", false).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::NewEventDialog, cx)),
                    ))
                    .child(
                        button(if sending { "Sending…" } else { "Send" }, true)
                            .when(sending, |d| d.opacity(0.6))
                            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.send_new_event(cx))),
                    ),
            );
        overlay::Overlay::modal("new-event-dialog").dim(0.45).render(panel.into_any_element(), overlay::Layer::NewEventDialog, cx)
    }
}

/// A day as people write one; a form without a year means this year.
fn parse_day(text: &str) -> Option<chrono::NaiveDate> {
    let text = text.trim();
    for f in DAY_FORMATS {
        if let Ok(d) = chrono::NaiveDate::parse_from_str(text, f) {
            return Some(d);
        }
        if !f.contains("%Y") {
            let year = chrono::Local::now().year();
            if let Ok(d) = chrono::NaiveDate::parse_from_str(&format!("{text} {year}"), &format!("{f} %Y")) {
                return Some(d);
            }
        }
    }
    None
}

/// A time as people write one: "1:30 PM", "1 pm", "13:30". Spaces go,
/// a bare hour gets its minutes, then it is either a 12-hour time with
/// its half of the day or a 24-hour one.
fn parse_time(text: &str) -> Option<chrono::NaiveTime> {
    let text = text.trim().to_uppercase().replace(' ', "");
    let (clock, half) = match text.strip_suffix("AM").or_else(|| text.strip_suffix("PM")) {
        Some(clock) => (clock, &text[text.len() - 2..]),
        None => (text.as_str(), ""),
    };
    let clock = if clock.contains(':') { clock.to_string() } else { format!("{clock}:00") };
    let format = if half.is_empty() { "%H:%M" } else { "%I:%M%p" };
    chrono::NaiveTime::parse_from_str(&format!("{clock}{half}"), format).ok()
}

#[cfg(test)]
mod tests {
    use super::{parse_day, parse_time};
    use chrono::Datelike as _;

    #[test]
    fn days_and_times_read_as_people_write_them() {
        let d = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(parse_day("Sep 8, 2026"), Some(d(2026, 9, 8)));
        assert_eq!(parse_day("September 8, 2026"), Some(d(2026, 9, 8)));
        assert_eq!(parse_day("2026-09-08"), Some(d(2026, 9, 8)));
        assert_eq!(parse_day("9/8/2026"), Some(d(2026, 9, 8)));
        assert_eq!(parse_day("Sep 8").map(|d| (d.month(), d.day())), Some((9, 8)));
        assert_eq!(parse_day("someday"), None);
        let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0).unwrap();
        assert_eq!(parse_time("1:30 PM"), Some(t(13, 30)));
        assert_eq!(parse_time("1:30pm"), Some(t(13, 30)));
        assert_eq!(parse_time("1 pm"), Some(t(13, 0)));
        assert_eq!(parse_time("13:30"), Some(t(13, 30)));
        assert_eq!(parse_time("noonish"), None);
    }
}
