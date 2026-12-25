//! A new meeting's draft, as the official client's "New event" dialog
//! keeps it, apart from drawing it: the time and its pickers' moves, the
//! toolbar's choices (show as, reminder, category, sensitivity, series),
//! who is invited and how each stands for the time chosen from their
//! free/busy, Exchange's suggested times, and the meeting it makes once
//! sent. An app's own fields (the title, the attendee boxes, the location,
//! the description) are its own; `At` is where its open picker hangs.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use teams_core::api::client::{NewEvent, ScheduleView};
use teams_core::api::models::Person;

/// The dialog's draft: what its text fields don't hold.
#[derive(Clone, Debug)]
pub struct NewEventDraft<At> {
    pub required: Vec<Person>,
    pub optional: Vec<Person>,
    /// Wall-clock, local.
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    pub online: bool,
    pub show_as: ShowAs,
    pub reminder: Option<i64>,
    pub category: Option<String>,
    pub private: bool,
    pub repeat: Repeat,
    pub request_responses: bool,
    pub hide_attendees: bool,
    pub allow_proposals: bool,
    /// Which of our calendars (its id); the default when `None`.
    pub calendar: Option<String>,
    pub view: EventView,
    pub show_optional: bool,
    /// The open picker or menu and where it opened.
    pub picker: Option<(EventPicker, At)>,
    /// The month a date picker shows.
    pub picker_month: NaiveDate,
    /// Everyone's free/busy over the days from `schedule_from`, a digit per
    /// half hour, once looked up.
    pub schedule: Vec<ScheduleView>,
    pub schedule_from: Option<NaiveDate>,
    /// Exchange's suggested times, and which one the arrows are on.
    pub suggestions: Vec<(NaiveDateTime, NaiveDateTime)>,
    pub suggestion_ix: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventView {
    Details,
    Scheduler,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EventPicker {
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShowAs {
    Free,
    Tentative,
    Busy,
    Away,
    WorkingElsewhere,
}

impl ShowAs {
    pub const ALL: [ShowAs; 5] = [ShowAs::Free, ShowAs::Tentative, ShowAs::Busy, ShowAs::Away, ShowAs::WorkingElsewhere];

    pub fn label(self) -> &'static str {
        match self {
            ShowAs::Free => "Free",
            ShowAs::Tentative => "Tentative",
            ShowAs::Busy => "Busy",
            ShowAs::Away => "Away",
            ShowAs::WorkingElsewhere => "Working elsewhere",
        }
    }

    /// As Graph's `showAs` names it.
    pub fn graph(self) -> &'static str {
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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Repeat {
    Never,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Yearly,
}

impl Repeat {
    pub const ALL: [Repeat; 6] = [Repeat::Never, Repeat::Daily, Repeat::Weekdays, Repeat::Weekly, Repeat::Monthly, Repeat::Yearly];

    pub fn label(self, start: NaiveDate) -> String {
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
    pub fn graph(self, start: NaiveDate) -> Option<serde_json::Value> {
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
pub const REMINDERS: [(Option<i64>, &str); 8] = [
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
pub const SUGGEST_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(300);
/// How many people a lookup suggests.
pub const SUGGESTIONS: usize = 8;
/// The Scheduler shows this many days from the start's day.
pub const SCHEDULE_DAYS: i64 = 3;
/// The Scheduler's hours, and the width of each half hour.
pub const SCHEDULE_FIRST_HOUR: u32 = 7;
pub const SCHEDULE_LAST_HOUR: u32 = 19;
pub const SLOT_W: f32 = 26.0;
/// The day preview's half-hour height.
pub const PREVIEW_SLOT_H: f32 = 22.0;

/// One person's standing for a window: from their free/busy digits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Standing {
    Available,
    Unavailable,
    Unknown,
}

/// What a free/busy digit says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Busy {
    Free,
    Tentative,
    Busy,
    Away,
    Elsewhere,
    /// No digit (no view yet, or past its end).
    Unknown,
}

impl Busy {
    pub fn of(digit: Option<char>) -> Busy {
        match digit {
            Some('0') => Busy::Free,
            Some('1') => Busy::Tentative,
            Some('2') => Busy::Busy,
            Some('3') => Busy::Away,
            Some('4') => Busy::Elsewhere,
            _ => Busy::Unknown,
        }
    }
}

/// Why a draft can't go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Invalid {
    NoTitle,
    EndsBeforeStart,
}

impl Invalid {
    /// What the status says.
    pub fn message(self) -> &'static str {
        match self {
            Invalid::NoTitle => "Give the event a title.",
            Invalid::EndsBeforeStart => "The event has to end after it starts.",
        }
    }
}

/// The window a fresh draft opens on: `day` at the next half hour after
/// `now`, for thirty minutes.
pub fn default_window(now: NaiveDateTime, day: NaiveDate) -> (NaiveDateTime, NaiveDateTime) {
    let hour = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now);
    let next_half = hour + Duration::minutes(if now.minute() < 30 { 30 } else { 60 });
    let start = day.and_time(next_half.time());
    (start, start + Duration::minutes(30))
}

impl<At> NewEventDraft<At> {
    /// A fresh draft for `start` to `end`: a Teams meeting, busy, a
    /// reminder 15 minutes before, responses asked for.
    pub fn new(start: NaiveDateTime, end: NaiveDateTime) -> NewEventDraft<At> {
        let day = start.date();
        NewEventDraft {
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
            show_optional: false,
            picker: None,
            picker_month: day.with_day(1).unwrap_or(day),
            schedule: Vec::new(),
            schedule_from: None,
            suggestions: Vec::new(),
            suggestion_ix: None,
        }
    }

    /// Open picker `which` at `at`, its month the date it picks.
    pub fn open_picker(&mut self, which: EventPicker, at: At) {
        let day = if which == EventPicker::EndDate { self.end.date() } else { self.start.date() };
        self.picker_month = day.with_day(1).unwrap_or(day);
        self.picker = Some((which, at));
    }

    /// Everyone invited, required first.
    pub fn invited(&self) -> impl Iterator<Item = &Person> {
        self.required.iter().chain(self.optional.iter())
    }

    /// Invite `person` (once), as required or optional.
    pub fn add(&mut self, person: Person, optional: bool) {
        let list = if optional { &mut self.optional } else { &mut self.required };
        if !list.iter().any(|p| p.object_id == person.object_id) {
            list.push(person);
        }
    }

    /// Take the person with object id `id` off the invitation.
    pub fn remove(&mut self, id: &str) {
        self.required.retain(|p| p.object_id != id);
        self.optional.retain(|p| p.object_id != id);
    }

    /// The start moved: the meeting keeps its length and the picker
    /// closes. Whether the day changed (free/busy is looked up afresh).
    pub fn move_start(&mut self, start: NaiveDateTime) -> bool {
        let length = self.end - self.start;
        let changed = self.start.date() != start.date();
        self.start = start;
        self.end = start + length;
        self.picker = None;
        changed
    }

    /// Picker `which` picked `day`: the end's day for the end date (half
    /// an hour after the start if that would end it first), else the
    /// start's. Whether free/busy is to be looked up afresh.
    pub fn set_day(&mut self, which: EventPicker, day: NaiveDate) -> bool {
        if which == EventPicker::EndDate {
            self.end = day.and_time(self.end.time());
            if self.end <= self.start {
                self.end = self.start + Duration::minutes(30);
            }
            self.picker = None;
            return false;
        }
        self.move_start(day.and_time(self.start.time()))
    }

    /// Picker `which` picked `time`: the end (within a day of the start, as
    /// the picker names its length, unless the meeting already runs for
    /// longer), else the start. Whether free/busy is to be
    /// looked up afresh.
    pub fn set_time(&mut self, which: EventPicker, time: NaiveTime) -> bool {
        if which == EventPicker::EndTime {
            let day = if self.end - self.start <= Duration::days(1) { self.start.date() } else { self.end.date() };
            self.end = day.and_time(time);
            if self.end <= self.start {
                self.end = self.start.date().succ_opt().unwrap_or(self.start.date()).and_time(time);
            }
            self.picker = None;
            return true;
        }
        self.move_start(self.start.date().and_time(time))
    }

    /// The arrows on Time suggestions: the next (or previous) one becomes
    /// the meeting's time. `None` with none to step to, else whether the
    /// day changed.
    pub fn step_suggestion(&mut self, forward: bool) -> Option<bool> {
        let n = self.suggestions.len();
        if n == 0 {
            return None;
        }
        let ix = match self.suggestion_ix {
            None => 0,
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
        };
        let (s, e) = self.suggestions[ix];
        let day_changed = self.start.date() != s.date();
        self.start = s;
        self.end = e;
        self.suggestion_ix = Some(ix);
        Some(day_changed)
    }

    /// The free/busy view of the person at `email`, when looked up.
    pub fn view_of(&self, email: Option<&str>) -> Option<&str> {
        let e = email?;
        self.schedule.iter().find(|s| s.email.eq_ignore_ascii_case(e)).map(|s| s.view.as_str())
    }

    /// Someone's standing for the draft's window, from the free/busy looked
    /// up (unknown before it arrives, or without an address).
    pub fn standing(&self, email: Option<&str>) -> Standing {
        let (Some(view), Some(from)) = (self.view_of(email), self.schedule_from) else { return Standing::Unknown };
        let digits = slot_digits(view, from, self.start, self.end);
        if digits.is_empty() {
            Standing::Unknown
        } else if digits.iter().all(|d| *d == '0') {
            Standing::Available
        } else {
            Standing::Unavailable
        }
    }

    /// How many of those invited aren't free in half hour `slot` of `day`.
    pub fn unavailable_at(&self, day: NaiveDate, slot: usize) -> usize {
        let Some(from) = self.schedule_from else { return 0 };
        let base = (day - from).num_days();
        if !(0..SCHEDULE_DAYS).contains(&base) {
            return 0;
        }
        let ix = (base * 48) as usize + slot;
        self.invited().filter(|p| self.view_of(p.email.as_deref()).and_then(|v| v.chars().nth(ix)).is_some_and(|c| c != '0')).count()
    }

    /// The most of those invited that aren't free at once in the draft's
    /// window on its day.
    pub fn clash(&self) -> usize {
        let day = self.start.date();
        (0..48usize)
            .filter(|slot| {
                let at = day.and_hms_opt(*slot as u32 / 2, (*slot as u32 % 2) * 30, 0).unwrap_or(self.start);
                at + Duration::minutes(30) > self.start && at < self.end
            })
            .map(|slot| self.unavailable_at(day, slot))
            .max()
            .unwrap_or(0)
    }

    /// Everyone's free/busy at once (the busiest digit per step), for the
    /// Scheduler's Availability row; `None` until it is in for the days
    /// shown.
    pub fn combined_view(&self, my_email: Option<&str>) -> Option<String> {
        if self.schedule_from != Some(self.start.date()) {
            return None;
        }
        let views: Vec<&str> = self.invited().filter_map(|p| self.view_of(p.email.as_deref())).chain(self.view_of(my_email)).collect();
        let len = views.iter().map(|v| v.len()).max().unwrap_or(0);
        Some((0..len).map(|i| views.iter().filter_map(|v| v.chars().nth(i)).max().unwrap_or('0')).collect())
    }

    /// The window the meeting is sent for: an all-day one from midnight
    /// on its first day to midnight after its last.
    pub fn window(&self) -> (NaiveDateTime, NaiveDateTime) {
        if !self.all_day {
            return (self.start, self.end);
        }
        let first = self.start.date().and_time(NaiveTime::MIN);
        let last = self.end.date().max(self.start.date());
        (first, last.succ_opt().unwrap_or(last).and_time(NaiveTime::MIN))
    }

    /// Whether the draft can go with `subject` as its title.
    pub fn check(&self, subject: &str) -> Result<(), Invalid> {
        if subject.trim().is_empty() {
            return Err(Invalid::NoTitle);
        }
        let (start, end) = self.window();
        if end <= start {
            return Err(Invalid::EndsBeforeStart);
        }
        Ok(())
    }

    /// Whether anyone is invited: the button sends invitations rather than
    /// saving.
    pub fn invites(&self) -> bool {
        !self.required.is_empty() || !self.optional.is_empty()
    }

    /// The meeting to make, the attendees' addresses resolved.
    pub fn to_new_event(&self, fields: EventFields, required: Vec<(String, String)>, optional: Vec<(String, String)>) -> NewEvent {
        let (start, end) = self.window();
        NewEvent {
            subject: fields.subject,
            start,
            end,
            time_zone: fields.time_zone,
            all_day: self.all_day,
            required,
            optional,
            location: fields.location,
            body_html: fields.body_html,
            online: self.online,
            show_as: self.show_as.graph().into(),
            reminder: self.reminder,
            categories: self.category.iter().cloned().collect(),
            private: self.private,
            recurrence: self.repeat.graph(self.start.date()),
            response_requested: self.request_responses,
            hide_attendees: self.hide_attendees,
            allow_new_time_proposals: self.allow_proposals,
            calendar_id: self.calendar.clone(),
        }
    }
}

/// What a new event's text fields hold, as it is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventFields {
    pub subject: String,
    pub location: String,
    pub body_html: String,
    /// The machine's zone ([`local_time_zone`]).
    pub time_zone: String,
}

/// The when line on the form: "Wed 10/28/2026 9:00 AM - 9:30 AM", a span of
/// days, or the days "All day".
pub fn when_line(start: NaiveDateTime, end: NaiveDateTime, all_day: bool) -> String {
    if all_day {
        format!("{} - {}  All day", start.format("%a %-m/%-d/%Y"), end.format("%a %-m/%-d/%Y"))
    } else if start.date() == end.date() {
        format!("{} {} - {}", start.format("%a %-m/%-d/%Y"), start.format(teams_core::clock::time()), end.format(teams_core::clock::time()))
    } else {
        format!("{} - {}", start.format(teams_core::clock::event()), end.format(teams_core::clock::event()))
    }
}

/// The free/busy digits of a window: the half hours any of it is in, from
/// `start` to `end`, within a view that begins at midnight on `from`.
pub fn slot_digits(view: &str, from: NaiveDate, start: NaiveDateTime, end: NaiveDateTime) -> Vec<char> {
    let base = from.and_time(NaiveTime::MIN);
    let first = (start - base).num_minutes();
    let last = (end - base).num_minutes();
    if first < 0 || last <= first {
        return Vec::new();
    }
    let (first, last) = ((first / 30) as usize, ((last - 1) / 30) as usize);
    let chars: Vec<char> = view.chars().collect();
    chars.get(first..=last).unwrap_or_default().to_vec()
}

/// The times a time picker lists: every half hour of the day from the
/// start's time, or for the end the 48 after it, each with how long the
/// meeting would be.
pub fn time_steps(which: EventPicker, start: NaiveTime) -> Vec<(NaiveTime, String)> {
    let base = NaiveDate::default().and_time(start);
    let end = which == EventPicker::EndTime;
    let range = if end { 1..=48 } else { 0..=47 };
    range
        .map(|i| {
            let at = base + Duration::minutes(30 * i);
            let label = if end { format!("{}  {}", at.time().format(teams_core::clock::time()), length_label(at - base)) } else { at.time().format(teams_core::clock::time()).to_string() };
            (at.time(), label)
        })
        .collect()
}

/// "30 min", "1 hr", "1.5 hr", "2 days".
pub fn length_label(length: Duration) -> String {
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

/// Outlook's category presets as hues, `None` for one with no colour.
pub fn category_hue(preset: &str) -> Option<f32> {
    Some(match preset {
        "preset0" => 0.0,
        "preset1" => 0.08,
        "preset2" => 0.14,
        "preset3" => 0.33,
        "preset4" => 0.5,
        "preset5" => 0.6,
        "preset6" => 0.75,
        "preset7" => 0.83,
        "preset8" => 0.92,
        _ => return None,
    })
}

/// The machine's zone by its IANA name (`/etc/localtime` points into the
/// zoneinfo tree), which Exchange takes as is; UTC when it can't be told.
pub fn local_time_zone() -> String {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.to_str().and_then(|s| s.split("zoneinfo/").nth(1)).map(String::from))
        .unwrap_or_else(|| "UTC".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap_or_default()
    }

    fn at(day: NaiveDate, h: u32, m: u32) -> NaiveDateTime {
        day.and_hms_opt(h, m, 0).unwrap_or_default()
    }

    fn person(id: &str, email: Option<&str>) -> Person {
        Person { object_id: id.into(), display_name: id.into(), email: email.map(String::from) }
    }

    #[test]
    fn lengths_read_right() {
        let m = Duration::minutes;
        assert_eq!(length_label(m(30)), "30 min");
        assert_eq!(length_label(m(60)), "1 hr");
        assert_eq!(length_label(m(90)), "1.5 hr");
        assert_eq!(length_label(m(24 * 60)), "1 day");
    }

    #[test]
    fn a_window_reads_its_half_hours_from_the_view() {
        let from = d(2026, 9, 8);
        let view = "0".repeat(28) + "22" + &"0".repeat(18);
        assert_eq!(slot_digits(&view, from, at(from, 13, 0), at(from, 14, 0)), vec!['0', '0']);
        assert_eq!(slot_digits(&view, from, at(from, 14, 0), at(from, 15, 0)), vec!['2', '2']);
        assert_eq!(slot_digits(&view, from, at(from, 13, 30), at(from, 14, 30)), vec!['0', '2']);
        assert!(slot_digits(&view, from, at(from, 23, 30), at(from, 23, 59) + Duration::minutes(2)).is_empty());
    }

    #[test]
    fn series_patterns_follow_the_start() {
        let start = d(2026, 9, 8);
        assert_eq!(Repeat::Weekly.label(start), "Every week on Tuesday");
        let weekly = Repeat::Weekly.graph(start).unwrap_or_default();
        assert_eq!(weekly["pattern"]["daysOfWeek"][0], "tuesday");
        assert_eq!(weekly["range"]["startDate"], "2026-09-08");
        assert_eq!(Repeat::Monthly.graph(start).unwrap_or_default()["pattern"]["dayOfMonth"], 8);
        assert!(Repeat::Never.graph(start).is_none());
    }

    #[test]
    fn a_fresh_draft_opens_on_the_next_half_hour() {
        let day = d(2026, 10, 28);
        assert_eq!(default_window(at(day, 10, 20), day), (at(day, 10, 30), at(day, 11, 0)));
        assert_eq!(default_window(at(day, 10, 40), d(2026, 10, 30)), (at(d(2026, 10, 30), 11, 0), at(d(2026, 10, 30), 11, 30)));
    }

    #[test]
    fn moving_the_time_keeps_the_length_and_an_end_before_the_start_moves_on() {
        let day = d(2026, 10, 28);
        let mut draft: NewEventDraft<()> = NewEventDraft::new(at(day, 9, 0), at(day, 10, 0));
        assert!(!draft.set_time(EventPicker::StartTime, NaiveTime::from_hms_opt(13, 30, 0).unwrap_or_default()));
        assert_eq!((draft.start, draft.end), (at(day, 13, 30), at(day, 14, 30)));
        assert!(draft.set_day(EventPicker::StartDate, d(2026, 10, 29)), "a new day looks free/busy up again");
        assert_eq!(draft.end, at(d(2026, 10, 29), 14, 30));
        draft.set_time(EventPicker::EndTime, NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default());
        assert_eq!(draft.end, at(d(2026, 10, 30), 9, 0), "an end before the start is the next day's");
        assert!(!draft.set_day(EventPicker::EndDate, d(2026, 10, 1)));
        assert_eq!(draft.end, at(d(2026, 10, 29), 14, 0), "half an hour after the start");
    }

    #[test]
    fn a_draft_goes_only_titled_and_ending_after_it_starts() {
        let day = d(2026, 10, 28);
        let mut draft: NewEventDraft<()> = NewEventDraft::new(at(day, 9, 0), at(day, 9, 30));
        assert_eq!(draft.check("  "), Err(Invalid::NoTitle));
        assert_eq!(draft.check("Planning"), Ok(()));
        draft.end = draft.start;
        assert_eq!(draft.check("Planning"), Err(Invalid::EndsBeforeStart));
        draft.all_day = true;
        assert_eq!(draft.check("Planning"), Ok(()), "all day runs to the next midnight");
        assert_eq!(draft.window(), (at(day, 0, 0), at(d(2026, 10, 29), 0, 0)));
        let ev = draft.to_new_event(
            EventFields { subject: "Planning".into(), location: String::new(), body_html: String::new(), time_zone: "UTC".into() },
            Vec::new(),
            Vec::new(),
        );
        assert_eq!((ev.all_day, ev.show_as.as_str(), ev.reminder, ev.online), (true, "busy", Some(15), true));
    }

    #[test]
    fn standing_comes_from_the_free_busy_of_the_window() {
        let day = d(2026, 10, 28);
        let mut draft: NewEventDraft<()> = NewEventDraft::new(at(day, 14, 0), at(day, 15, 0));
        draft.add(person("a", Some("a@example.com")), false);
        draft.add(person("b", Some("b@example.com")), true);
        draft.add(person("a", Some("a@example.com")), false);
        assert_eq!(draft.required.len(), 1, "once");
        assert_eq!(draft.standing(Some("a@example.com")), Standing::Unknown, "before the lookup");
        let free = "0".repeat(48 * 3);
        let busy = "0".repeat(28) + "22" + &"0".repeat(48 * 3 - 30);
        draft.schedule = vec![ScheduleView { email: "A@example.com".into(), view: free }, ScheduleView { email: "b@example.com".into(), view: busy }];
        draft.schedule_from = Some(day);
        assert_eq!(draft.standing(Some("a@example.com")), Standing::Available);
        assert_eq!(draft.standing(Some("b@example.com")), Standing::Unavailable);
        assert_eq!(draft.standing(None), Standing::Unknown);
        assert_eq!(draft.clash(), 1);
        assert_eq!(draft.unavailable_at(day, 28), 1);
        assert_eq!(draft.combined_view(None).map(|v| v.chars().nth(29)), Some(Some('2')));
        draft.remove("b");
        assert_eq!(draft.clash(), 0);
    }

    #[test]
    fn suggestions_step_round() {
        let day = d(2026, 10, 28);
        let mut draft: NewEventDraft<()> = NewEventDraft::new(at(day, 9, 0), at(day, 9, 30));
        assert_eq!(draft.step_suggestion(true), None);
        draft.suggestions = vec![(at(day, 11, 0), at(day, 11, 30)), (at(d(2026, 10, 29), 9, 0), at(d(2026, 10, 29), 9, 30))];
        assert_eq!(draft.step_suggestion(true), Some(false));
        assert_eq!(draft.start, at(day, 11, 0));
        assert_eq!(draft.step_suggestion(false), Some(true), "back round to the last, the next day");
        assert_eq!(draft.suggestion_ix, Some(1));
    }

    #[test]
    fn time_pickers_list_half_hours_and_the_end_its_lengths() {
        let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default();
        let starts = time_steps(EventPicker::StartTime, nine);
        assert_eq!((starts.len(), starts[0].1.as_str()), (48, "9:00 AM"));
        let ends = time_steps(EventPicker::EndTime, nine);
        assert_eq!(ends[0].1, "9:30 AM  30 min");
        assert_eq!(ends[2].1, "10:30 AM  1.5 hr");
        assert_eq!(category_hue("preset3"), Some(0.33));
        assert_eq!(category_hue("none"), None);
    }

    #[test]
    fn an_end_picked_twice_is_as_long_as_its_label() {
        let day = d(2026, 10, 28);
        let t = |h| NaiveTime::from_hms_opt(h, 0, 0).unwrap_or_default();
        let mut draft: NewEventDraft<()> = NewEventDraft::new(at(day, 22, 0), at(day, 22, 30));
        draft.set_time(EventPicker::EndTime, t(1));
        assert_eq!(draft.end, at(d(2026, 10, 29), 1, 0));
        draft.set_time(EventPicker::EndTime, t(23));
        assert_eq!(draft.end, at(day, 23, 0));
        // A meeting of days keeps its last day.
        draft.set_day(EventPicker::EndDate, d(2026, 10, 30));
        draft.set_time(EventPicker::EndTime, t(9));
        assert_eq!(draft.end, at(d(2026, 10, 30), 9, 0));
    }

    #[test]
    fn a_window_across_two_half_hours_reads_both() {
        let day = d(2026, 10, 28);
        let view = |busy: usize| (0..144).map(|i| if i == busy { '2' } else { '0' }).collect::<String>();
        let mut draft: NewEventDraft<()> = NewEventDraft::new(at(day, 9, 15), at(day, 9, 45));
        draft.add(person("a", Some("a@larkspur.example")), false);
        draft.schedule_from = Some(day);
        for (busy, standing, clash) in [(17, Standing::Available, 0), (18, Standing::Unavailable, 1), (19, Standing::Unavailable, 1), (20, Standing::Available, 0)] {
            draft.schedule = vec![ScheduleView { email: "a@larkspur.example".into(), view: view(busy) }];
            assert_eq!((draft.standing(Some("a@larkspur.example")), draft.clash()), (standing, clash), "slot {busy}");
        }
    }
}
