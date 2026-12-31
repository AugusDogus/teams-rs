//! Scheduling a meeting, as the GPUI app's "New event" dialog
//! (`src/ui/app/new_event.rs`): a toolbar (Event or Series, show as,
//! reminder, category, sensitivity, then Save or Send), the calendar it
//! goes on, a title with its sensitivity, required and optional attendees
//! (suggested as typed, each marked available or not for the time chosen),
//! the time with a Scheduler, a location, the Teams meeting switch, a
//! description, and a preview of the day beside it. The Scheduler shows
//! everyone's free/busy over the days from the start, with Exchange's time
//! suggestions. Looking people and free/busy up only reads; Save or Send
//! goes through the write gate, so an observer's sends nothing, keeps the
//! form as it is and says why.
//!
//! The draft and its moves are `teams_model::new_event`'s; its pickers
//! hang under the control pressed (the draft's `At` is that control's key).

mod details;
mod pickers;
mod scheduler;

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use rune::{El, TextEdit};
use rune_kit::DatePickerState;
use teams_core::api::Change;
use teams_core::api::models::Person;
use teams_model::new_event::{self as ne, EventFields, EventPicker, EventView, NewEventDraft};

pub use pickers::{picker_view, suggestions_view};

use crate::layers::Layer;
use crate::state::Teams;
use crate::timers::Timer;

/// The open form: the draft (its picker hanging under the key of the
/// control that opened it), and whether it is on its way.
#[derive(Clone, Debug)]
pub struct NewEventForm {
    pub draft: NewEventDraft<String>,
    pub sending: bool,
    validate: bool,
    /// The range that opened the compact form, used as its anchor as the draft changes.
    pub compact_at: Option<(NaiveDateTime, NaiveDateTime)>,
}

/// The people suggested for an attendee field, while shown (the GPUI
/// app's `attendee_results`, which open the form's picker layer).
#[derive(Clone, Debug)]
pub struct Suggestions {
    /// For the optional attendees' field.
    pub optional: bool,
    pub people: Vec<Person>,
    /// The lookup they answer (`NewEventUi::attendee_seq`).
    asked: u64,
}

/// The form's fields and lookups, which outlive it.
#[derive(Default)]
pub struct NewEventUi {
    pub title: TextEdit,
    pub attendee: TextEdit,
    pub optional: TextEdit,
    pub location: TextEdit,
    pub body: TextEdit,
    /// The latest people lookup and free/busy lookup: older answers are
    /// stale.
    pub attendee_seq: u64,
    pub schedule_seq: u64,
    /// The day preview opens on the hour before the start at the next poll.
    pub preview_to: Option<f32>,
    /// The window point the press that opened the picker went down on,
    /// where the picker opens (the GPUI app's `open_event_picker(which,
    /// e.position)`); none when the keyboard opened it, under its control.
    pub picker_at: Option<(f32, f32)>,
    pub(super) date_picker: DatePickerState,
}

/// The key of the day preview's scrolling body.
pub const PREVIEW: &str = "ev-preview-scroll";

impl Teams {
    pub fn open_compact_event(&mut self, start: NaiveDateTime, end: NaiveDateTime) {
        if self.ui.layers.new_event_form.is_some() {
            return;
        }
        self.open_new_event_at(Some((start, end)));
        if let Some(form) = &mut self.ui.layers.new_event_form {
            form.compact_at = Some((start, end));
        }
    }

    fn expand_event_form(&mut self) {
        if let Some(form) = &mut self.ui.layers.new_event_form {
            form.compact_at = None;
            form.draft.picker = None;
            self.ui.new_event.title.focused = true;
        }
    }

    /// The form with a fresh draft: the calendar's day (today when the
    /// days shown have it), the next half hour, half an hour long.
    pub fn open_new_event(&mut self) {
        self.open_new_event_at(None);
    }

    /// The form for a window blocked out on the grid, or the default one.
    pub fn open_new_event_at(&mut self, at: Option<(NaiveDateTime, NaiveDateTime)>) {
        if self.ui.layers.new_event_form.is_some() {
            return;
        }
        self.ui.cal.notice = None;
        // The clock as the form opens, as the GPUI app reads it: the
        // calendar's moves only while the calendar shows.
        self.set_calendar_clock();
        let today = self.ui.cal.today();
        let (first, end) = self.ui.cal.range();
        let day = if (first..end).contains(&today) { today } else { self.ui.cal.anchor };
        let (start, end) = at.unwrap_or_else(|| ne::default_window(self.ui.cal.now, day));
        let f = &mut self.ui.new_event;
        for field in [&mut f.title, &mut f.attendee, &mut f.optional, &mut f.location, &mut f.body] {
            *field = TextEdit::new("");
        }
        f.title.focused = true;
        f.preview_to = Some((chrono::Timelike::hour(&start.time()).saturating_sub(1)) as f32 * 2.0 * ne::PREVIEW_SLOT_H);
        self.ui.layers.event_picker = None;
        self.ui.layers.new_event_form = Some(NewEventForm { draft: NewEventDraft::new(start, end), sending: false, validate: false, compact_at: None });
        if self.m.read().calendar.my_email.is_none() {
            self.svc.spawn(|client| async move { client.my_email().await }, |s: &mut Teams, result, _| s.on_my_email(result));
        }
        if self.m.read().calendar.categories.is_none() {
            self.svc.spawn(|client| async move { client.master_categories().await }, |s: &mut Teams, result, _| s.on_categories(result));
        }
        if self.m.read().calendar.calendars.is_empty() {
            self.svc.spawn(|client| async move { client.graph_calendars().await }, |s: &mut Teams, result, _| {
                if let Ok(calendars) = result {
                    s.m.write().calendar.calendars = calendars;
                }
                true
            });
        }
        self.refresh_event_schedule();
    }

    /// The form's draft, while open.
    pub fn new_event_draft(&self) -> Option<&NewEventDraft<String>> {
        self.ui.layers.new_event_form.as_ref().map(|f| &f.draft)
    }

    fn draft_mut(&mut self) -> Option<&mut NewEventDraft<String>> {
        self.ui.layers.new_event_form.as_mut().filter(|f| !f.sending).map(|f| &mut f.draft)
    }

    /// Our address: free/busy is looked up beside the people invited.
    pub fn on_my_email(&mut self, result: anyhow::Result<String>) -> bool {
        let Ok(email) = result else { return false };
        self.m.write().calendar.my_email = Some(email);
        self.refresh_event_schedule();
        true
    }

    /// Our Outlook categories: name and colour preset.
    pub fn on_categories(&mut self, result: anyhow::Result<Vec<(String, String)>>) -> bool {
        let Ok(categories) = result else { return false };
        self.m.write().calendar.categories = Some(categories);
        true
    }

    // ---- Attendees ----

    /// An attendee field changed: people are looked up once typing pauses.
    pub fn attendee_query_changed(&mut self, optional: bool) {
        let f = &mut self.ui.new_event;
        f.attendee_seq += 1;
        let q = if optional { &f.optional.text } else { &f.attendee.text };
        if q.trim().chars().count() < 2 {
            self.ui.layers.event_picker = None;
            return;
        }
        let at = self.ui.clock.now() + ne::SUGGEST_DEBOUNCE.as_secs_f64();
        self.ui.timers.arm(at, Timer::AttendeeSearch(f.attendee_seq, optional));
    }

    /// Typing paused: the people matching what is typed, if it is still
    /// the latest.
    pub fn attendee_search_due(&mut self, seq: u64, optional: bool) -> bool {
        if seq != self.ui.new_event.attendee_seq || self.ui.layers.new_event_form.is_none() {
            return false;
        }
        let f = &self.ui.new_event;
        let q = if optional { f.optional.text.trim().to_owned() } else { f.attendee.text.trim().to_owned() };
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.on_attendee_results(seq, optional, Ok(self.sample_people(&q)));
        }
        self.svc.spawn(move |client| async move { client.search_people(&q).await }, move |s: &mut Teams, result, _| s.on_attendee_results(seq, optional, result));
        false
    }

    /// The people a lookup found (those already invited left out).
    pub fn on_attendee_results(&mut self, seq: u64, optional: bool, result: anyhow::Result<Vec<Person>>) -> bool {
        if seq != self.ui.new_event.attendee_seq {
            return false;
        }
        let Ok(people) = result else { return false };
        let Some(draft) = self.new_event_draft() else { return false };
        let picked: Vec<&str> = draft.invited().map(|p| p.object_id.as_str()).collect();
        let people: Vec<Person> = people.into_iter().filter(|p| !picked.contains(&p.object_id.as_str())).take(ne::SUGGESTIONS).collect();
        self.ui.layers.event_picker = (!people.is_empty()).then_some(Suggestions { optional, people, asked: seq });
        true
    }

    /// Whether the attendee field the suggestions are for (the optional
    /// attendees' when `optional`) has the keyboard.
    pub fn suggestions_field_focused(&self, optional: bool) -> bool {
        let f = &self.ui.new_event;
        if optional { f.optional.focused } else { f.attendee.focused }
    }

    /// The suggestions go once their field has let the keyboard go (a
    /// press elsewhere in the form took it, as a press anywhere else in
    /// the GPUI app's form puts them away): whether they went.
    pub fn suggestions_poll(&mut self) -> bool {
        let gone = self.ui.layers.event_picker.as_ref().is_some_and(|sug| !self.suggestions_field_focused(sug.optional));
        if gone {
            self.ui.layers.event_picker = None;
        }
        gone
    }

    /// Enter in an attendee field takes the first suggestion for what is
    /// typed. (Those for what was typed before show until it is in.)
    pub fn pick_first_attendee(&mut self) {
        let Some(Suggestions { optional, people, asked }) = self.ui.layers.event_picker.clone() else { return };
        if asked != self.ui.new_event.attendee_seq {
            return;
        }
        if let Some(p) = people.into_iter().next() {
            self.add_event_attendee(p, optional);
        }
    }

    /// Invite `person`: the field empties and keeps the keyboard, and
    /// free/busy is looked up again.
    pub fn add_event_attendee(&mut self, person: Person, optional: bool) {
        if let Some(d) = self.draft_mut() {
            d.add(person, optional);
        }
        self.ui.layers.event_picker = None;
        let f = &mut self.ui.new_event;
        f.attendee_seq += 1;
        let field = if optional { &mut f.optional } else { &mut f.attendee };
        *field = TextEdit::new("");
        field.focused = true;
        self.refresh_event_schedule();
    }

    pub fn remove_event_attendee(&mut self, id: &str) {
        if let Some(d) = self.draft_mut() {
            d.remove(id);
        }
        self.refresh_event_schedule();
    }

    // ---- Free/busy and suggestions ----

    /// Everyone's free/busy over the days from the start's day, and
    /// Exchange's suggested times for the week ahead, looked up afresh
    /// (both read only).
    fn refresh_event_schedule(&mut self) {
        let Some(draft) = self.new_event_draft() else { return };
        let from = draft.start.date();
        let mut emails: Vec<String> = self.m.read().calendar.my_email.iter().cloned().collect();
        let attendees: Vec<String> = draft.invited().filter_map(|p| p.email.clone()).collect();
        emails.extend(attendees.iter().cloned());
        let minutes = (draft.end - draft.start).num_minutes().max(15);
        self.ui.new_event.schedule_seq += 1;
        let seq = self.ui.new_event.schedule_seq;
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.sample_schedule(seq, emails, minutes);
        }
        let start = from.and_time(NaiveTime::MIN);
        let end = start + chrono::Duration::days(ne::SCHEDULE_DAYS);
        let tz = ne::local_time_zone();
        self.svc.spawn(
            move |client| async move { client.get_schedule(&emails, start, end, &tz, 30).await },
            move |s: &mut Teams, result, _| s.on_event_schedule(seq, from, result),
        );
        let window_from = self.ui.cal.wall.now_utc(self.ui.clock.now());
        let window_to = window_from + chrono::Duration::days(7);
        self.svc.spawn(
            move |client| async move { client.find_meeting_times(&attendees, window_from, window_to, minutes, 10).await },
            move |s: &mut Teams, result, _| s.on_event_suggestions(seq, result),
        );
    }

    /// Free/busy for the days from `from`, if still the latest asked.
    pub fn on_event_schedule(&mut self, seq: u64, from: NaiveDate, result: anyhow::Result<Vec<teams_core::api::client::ScheduleView>>) -> bool {
        if seq != self.ui.new_event.schedule_seq {
            return false;
        }
        let (Ok(views), Some(d)) = (result, self.draft_mut()) else { return false };
        d.schedule = views;
        d.schedule_from = Some(from);
        true
    }

    /// Exchange's suggested times, if still the latest asked.
    pub fn on_event_suggestions(&mut self, seq: u64, result: anyhow::Result<Vec<(chrono::DateTime<chrono::Utc>, chrono::DateTime<chrono::Utc>)>>) -> bool {
        if seq != self.ui.new_event.schedule_seq {
            return false;
        }
        let (Ok(times), Some(d)) = (result, self.draft_mut()) else { return false };
        d.suggestions = times.into_iter().map(|(s, e)| (s.with_timezone(&chrono::Local).naive_local(), e.with_timezone(&chrono::Local).naive_local())).collect();
        d.suggestion_ix = None;
        true
    }

    // ---- Dates, times and choices ----

    /// Open picker `which` under the control keyed `anchor`.
    pub fn open_event_picker(&mut self, which: EventPicker, anchor: &str) {
        self.open_event_picker_at(which, anchor, None);
    }

    /// Open picker `which` from the control keyed `anchor`: at `at`, the
    /// window point a press on it went down on, else under it.
    pub fn open_event_picker_at(&mut self, which: EventPicker, anchor: &str, at: Option<(f32, f32)>) {
        self.ui.new_event.picker_at = at;
        // A date picker rings today as of now.
        self.set_calendar_clock();
        if let Some(draft) = self.new_event_draft() {
            let date = match which {
                EventPicker::StartDate => Some(draft.start.date()),
                EventPicker::EndDate => Some(draft.end.date()),
                _ => None,
            };
            if let Some(date) = date {
                self.ui.new_event.date_picker = DatePickerState::new(pickers::date_value(date));
            }
        }
        if let Some(d) = self.draft_mut() {
            d.open_picker(which, anchor.to_owned());
        }
        self.ui.layers.event_picker = None;
    }

    pub fn close_event_picker(&mut self) {
        if let Some(d) = self.draft_mut() {
            d.picker = None;
        }
    }

    /// The start moved: the meeting keeps its length.
    pub fn move_event_start(&mut self, start: NaiveDateTime) {
        if self.draft_mut().is_some_and(|d| d.move_start(start)) {
            self.refresh_event_schedule();
        }
    }

    pub fn set_event_day(&mut self, which: EventPicker, day: NaiveDate) {
        if self.draft_mut().is_some_and(|d| d.set_day(which, day)) {
            self.refresh_event_schedule();
        }
    }

    pub fn set_event_time(&mut self, which: EventPicker, time: NaiveTime) {
        if self.draft_mut().is_some_and(|d| d.set_time(which, time)) {
            self.refresh_event_schedule();
        }
    }

    /// The arrows on Time suggestions.
    pub fn step_suggestion(&mut self, forward: bool) {
        if let Some(true) = self.draft_mut().and_then(|d| d.step_suggestion(forward)) {
            self.refresh_event_schedule();
        }
    }

    /// Change the draft with `f` (a choice in a picker, a switch).
    pub fn edit_draft(&mut self, f: impl FnOnce(&mut NewEventDraft<String>)) {
        if let Some(d) = self.draft_mut() {
            f(d);
        }
    }

    pub fn set_event_view(&mut self, view: EventView) {
        self.edit_draft(|d| {
            d.view = view;
            d.picker = None;
        });
    }

    // ---- Sending ----

    /// Save the meeting (or send its invitations): a title and an end
    /// after the start first, said in the notice otherwise; then through
    /// the write gate, so an observer's sends nothing and the form stays
    /// as it was. An attendee picked from a recent chat comes without an
    /// address; the people search supplies it.
    pub fn send_new_event(&mut self) {
        let Some(form) = self.ui.layers.new_event_form.as_mut() else { return };
        if form.sending {
            return;
        }
        let f = &self.ui.new_event;
        let subject = f.title.text.trim().to_owned();
        if let Err(invalid) = form.draft.check(&subject) {
            form.validate = true;
            if invalid == ne::Invalid::NoTitle {
                form.draft.view = EventView::Details;
                self.ui.new_event.title.focused = true;
            }
            self.notify(invalid.message());
            return;
        }
        let draft = form.draft.clone();
        let location = f.location.text.trim().to_owned();
        let details = f.body.text.trim().to_owned();
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.save_sample_event(draft, subject, location, details);
        }
        let body_html = if details.is_empty() { String::new() } else { teams_core::util::compose_html(&details) };
        let preview_draft = draft.clone();
        let preview_subject = subject.clone();
        let preview_location = location.clone();
        let preview_details = details.clone();
        let fields = EventFields { subject, location, body_html, time_zone: ne::local_time_zone() };
        let what = if draft.invites() { "Sending an invitation" } else { "Saving an event" };
        let went = self.write(
            what,
            Change::Other,
            move |client| async move {
                let required = resolve(&client, &draft.required).await?;
                let optional = resolve(&client, &draft.optional).await?;
                client.create_event(&draft.to_new_event(fields, required, optional)).await
            },
            move |s: &mut Teams, result, _| {
                if let Some(f) = s.ui.layers.new_event_form.as_mut() {
                    f.sending = false;
                }
                if let Ok(id) = result {
                    s.insert_created_event(id, &preview_draft, &preview_subject, &preview_location, &preview_details);
                    s.close_layer(Layer::NewEventForm);
                    s.notify("Event saved");
                    s.calendar_changed();
                    s.load_reminders();
                }
                true
            },
        );
        if went && let Some(f) = self.ui.layers.new_event_form.as_mut() {
            f.sending = true;
            f.draft.picker = None;
            self.ui.layers.event_picker = None;
            self.ui.new_event.attendee_seq += 1;
        }
    }

    /// Insert a newly created event locally so the calendar grid updates
    /// immediately while the background refresh catches up.
    fn insert_created_event(&mut self, id: String, draft: &NewEventDraft<String>, subject: &str, location: &str, details: &str) {
        let local_dt = |dt: NaiveDateTime| Local.from_local_datetime(&dt).earliest().or_else(|| Local.from_local_datetime(&dt).latest());
        let (Some(start), Some(end)) = (local_dt(draft.start), local_dt(draft.end)) else { return };
        let organizer = self.m.read().me.name.clone();
        let mut event = teams_model::EventVm {
            id,
            subject: subject.to_owned(),
            location: location.to_owned(),
            organizer,
            online: draft.online,
            start: Some(start),
            end: Some(end),
            all_day: draft.all_day,
            cancelled: false,
            join_url: None,
            series: draft.repeat != ne::Repeat::Never,
            response: Some("Organizer".to_owned()),
            chat_id: None,
            body_preview: details.to_owned(),
            calendar: None,
            calendar_id: None,
        };
        {
            let c = &mut self.m.write().calendar;
            let shared = c.calendars.iter().find(|cal| Some(&cal.id) == draft.calendar.as_ref() && !cal.is_default_calendar).cloned();
            if let Some(cal) = shared {
                event.calendar = Some(cal.name);
                event.calendar_id = Some(cal.id);
                c.shared.push(event);
            } else {
                c.own.push(event);
            }
        }
        self.merge_events();
    }

    /// The form closed: its fields let the keyboard go.
    pub(crate) fn new_event_closed(&mut self) {
        let f = &mut self.ui.new_event;
        for field in [&mut f.title, &mut f.attendee, &mut f.optional, &mut f.location, &mut f.body] {
            field.focused = false;
        }
        f.attendee_seq += 1;
        self.ui.layers.event_picker = None;
    }
}

/// Each person's address and name, an address looked up by name where
/// the person came without one.
async fn resolve(client: &teams_core::api::TeamsClient, people: &[Person]) -> anyhow::Result<Vec<(String, String)>> {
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
}

/// The form over the window `size` points large.
pub fn view(s: &Teams, form: &NewEventForm, size: [f32; 2], cx: &rune::Cx<Teams>) -> El {
    if form.compact_at.is_none() {
        return details::form(s, form, size);
    }
    let (window_width, window_height) = cx.window_size();
    let width = details::COMPACT_WIDTH.min(window_width - 16.0);
    let slot = crate::calendar::DRAFT_SLOT;
    let mut placement = ("cal-new", rune::Side::Bottom);
    if let Some([x, y, w, h]) = cx.window_layout(slot) {
        // The gap plus Rune's eight-point window margin.
        let margin = 12.0;
        if x.max(window_width - x - w) >= width + margin {
            placement = (slot, rune::Side::Right);
        } else {
            // Use the form's measured height when available. A long or offscreen slot can
            // leave no vertical room. In that case the calendar's New button is the anchor.
            let form_height = cx.layout_size("new-event-dialog").map_or(166.0, |[_, h]| h);
            if y >= 0.0 && y + h <= window_height && y.max(window_height - y - h) >= form_height + margin {
                placement = (slot, rune::Side::Bottom);
            }
        }
    }
    let (anchor, side) = placement;
    details::compact(s, form, width, anchor, side)
}
