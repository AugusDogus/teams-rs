//! The calendar's grid apart from drawing it: which days a view shows and
//! where its arrows go, its title, which events fall on a day, how the
//! all-day bars and the overlapping timed events share their room, what an
//! event's card has room to say and how strongly it is tinted, the working
//! hours to hatch, the gestures on the time grid (blocking out a window,
//! carrying or stretching an event) as minutes, and each range's events as
//! last fetched with the ranges to fetch ahead. Both apps draw from these.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use teams_core::api::models::{GraphCalendar, GraphEvent, WorkingHours};

use crate::vm::response_group;
use crate::EventVm;

pub mod find;

/// Height of one hour in the time grid as it comes: a half-hour meeting
/// has room for its title and its time.
pub const HOUR_H: f32 = 76.0;
/// The heights an hour can be zoomed to (Ctrl+Shift+, and Ctrl+Shift+.),
/// as the GPUI app's.
pub const HOUR_H_STEPS: [f32; 5] = [52.0, 64.0, HOUR_H, 92.0, 112.0];
/// Width of the hour labels' gutter down the grid's left.
pub const GUTTER_W: f32 = 56.0;
/// Height of one lane of the all-day band.
pub const ALLDAY_ROW_H: f32 = 22.0;
/// Past this many lanes the all-day band would eat the day: the rest fold
/// into a "+N" per day until it is expanded, as the official client does.
pub const ALLDAY_MAX_LANES: usize = 6;
/// The hour the time grid opens on, near its top.
pub const MORNING_HOUR: f32 = 7.0;
/// How many events a month cell lists before "+N more".
pub const MONTH_CELL_EVENTS: usize = 3;
/// The days of a week, as the month grid heads its columns.
pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// The same, one letter each, over a small month.
pub const WEEKDAY_LETTERS: [&str; 7] = ["S", "M", "T", "W", "T", "F", "S"];

/// What the calendar shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CalView {
    Day,
    ThreeDays,
    WorkWeek,
    Week,
    Month,
}

impl CalView {
    /// In the toolbar's order.
    pub const ALL: [CalView; 5] = [CalView::Day, CalView::ThreeDays, CalView::WorkWeek, CalView::Week, CalView::Month];

    pub fn label(self) -> &'static str {
        match self {
            CalView::Day => "Day",
            CalView::ThreeDays => "3 days",
            CalView::WorkWeek => "Work week",
            CalView::Week => "Week",
            CalView::Month => "Month",
        }
    }

    /// The days shown around `anchor`, the first inclusive and the last
    /// exclusive: the day; Monday to Friday; Sunday to Saturday; the six
    /// weeks from the Sunday on or before the month's first.
    pub fn range(self, anchor: NaiveDate) -> (NaiveDate, NaiveDate) {
        match self {
            CalView::Day => (anchor, anchor + Duration::days(1)),
            CalView::ThreeDays => (anchor, anchor + Duration::days(3)),
            CalView::WorkWeek => {
                let monday = anchor - Duration::days(anchor.weekday().num_days_from_monday() as i64);
                (monday, monday + Duration::days(5))
            }
            CalView::Week => {
                let sunday = anchor - Duration::days(anchor.weekday().num_days_from_sunday() as i64);
                (sunday, sunday + Duration::days(7))
            }
            CalView::Month => {
                let grid_start = month_grid_start(anchor.with_day(1).unwrap_or(anchor));
                (grid_start, grid_start + Duration::days(42))
            }
        }
    }

    /// How many day columns the time grid has (the month has none).
    pub fn columns(self) -> i64 {
        match self {
            CalView::Day => 1,
            CalView::ThreeDays => 3,
            CalView::WorkWeek => 5,
            CalView::Week => 7,
            CalView::Month => 0,
        }
    }

    /// Where the previous or next arrow goes from `anchor`: a day, a week,
    /// or about a month (the 15th of the month before or after).
    pub fn shift(self, anchor: NaiveDate, forward: bool) -> NaiveDate {
        let step = match self {
            CalView::Day => Duration::days(1),
            CalView::ThreeDays => Duration::days(3),
            CalView::WorkWeek | CalView::Week => Duration::days(7),
            CalView::Month => {
                let mid = anchor.with_day(15).unwrap_or(anchor);
                let moved = if forward { mid + Duration::days(31) } else { mid - Duration::days(31) };
                return moved.with_day(15).unwrap_or(moved);
            }
        };
        if forward { anchor + step } else { anchor - step }
    }

    /// The toolbar's title: "October 2026", "Wed, Oct 28, 2026", or a
    /// week's dates as briefly as they read.
    pub fn title(self, anchor: NaiveDate) -> String {
        let (start, end) = self.range(anchor);
        match self {
            CalView::Month => anchor.format("%B %Y").to_string(),
            CalView::Day => start.format("%a, %b %-d, %Y").to_string(),
            CalView::ThreeDays | CalView::WorkWeek | CalView::Week => span_title(start, end - Duration::days(1)),
        }
    }
}

/// The Sunday on or before `first`, where a month's grid starts.
pub fn month_grid_start(first: NaiveDate) -> NaiveDate {
    first - Duration::days(first.weekday().num_days_from_sunday() as i64)
}

/// The 42 days a small month shows for `month` (any day of it), from the
/// Sunday on or before its first.
pub fn month_cells(month: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    let start = month_grid_start(month.with_day(1).unwrap_or(month));
    (0..42).map(move |i| start + Duration::days(i))
}

/// The first of the month before or after `month`'s.
pub fn shift_month(month: NaiveDate, forward: bool) -> NaiveDate {
    let (y, m) = (month.year(), month.month() as i32 + if forward { 1 } else { -1 });
    let (y, m) = if m < 1 {
        (y - 1, 12)
    } else if m > 12 {
        (y + 1, 1)
    } else {
        (y, m)
    };
    NaiveDate::from_ymd_opt(y, m as u32, 1).unwrap_or(month)
}

/// A week's dates as briefly as they read: "Oct 26 – 30, 2026", or
/// "Oct 26 – Nov 1, 2026" across a month, "Dec 28, 2026 – Jan 1, 2027"
/// across a year.
pub fn span_title(first: NaiveDate, last: NaiveDate) -> String {
    if first.year() != last.year() {
        format!("{} – {}", first.format("%b %-d, %Y"), last.format("%b %-d, %Y"))
    } else if first.month() != last.month() {
        format!("{} – {}", first.format("%b %-d"), last.format("%b %-d, %Y"))
    } else {
        format!("{} – {}", first.format("%b %-d"), last.format("%-d, %Y"))
    }
}

/// A 0..24 hour as a compact 12-hour label: "9 AM", "12 PM".
pub fn format_hour(h: u32) -> String {
    if teams_core::clock::is_24_hour() {
        return format!("{h:02}:00");
    }
    let (h12, half) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h12} {half}")
}

/// "9:15 AM" for a minute of the day.
pub fn format_minute(m: i64) -> String {
    let m = m.clamp(0, 24 * 60);
    let (h, mi) = ((m / 60) % 24, m % 60);
    if teams_core::clock::is_24_hour() {
        return format!("{h:02}:{mi:02}");
    }
    let (h12, half) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h12}:{mi:02} {half}")
}

/// `day` at minute `m` of it; the 1440th is the next day's midnight.
pub fn at_minute(day: NaiveDate, m: i64) -> NaiveDateTime {
    let m = m.clamp(0, 24 * 60);
    if m >= 24 * 60 {
        return day.succ_opt().unwrap_or(day).and_time(NaiveTime::MIN);
    }
    day.and_time(NaiveTime::from_hms_opt((m / 60) as u32, (m % 60) as u32, 0).unwrap_or(NaiveTime::MIN))
}

/// Minutes into `day` at `at` (a time on another day clamps to its edge).
pub fn minutes_into(day: NaiveDate, at: NaiveDateTime) -> i64 {
    (at - day.and_time(NaiveTime::MIN)).num_minutes().clamp(0, 24 * 60)
}

/// The minute of the day `y` points down a day column, to the quarter
/// hour.
pub fn minute_at(y: f32) -> i64 {
    minute_at_h(y, HOUR_H)
}

/// [`minute_at`] on a grid whose hours are `hour_h` points tall.
pub fn minute_at_h(y: f32, hour_h: f32) -> i64 {
    minute_at_step(y, hour_h, DRAG_STEP)
}

/// A gesture's step in minutes, and its finer one with Alt held (the
/// GPUI app's, kloq's "15-minute steps, Alt for 5").
pub const DRAG_STEP: i64 = 15;
pub const DRAG_STEP_FINE: i64 = 5;

/// The minute of the day `y` points down a day column whose hours are
/// `hour_h` points tall, to the nearest `step` minutes.
pub fn minute_at_step(y: f32, hour_h: f32, step: i64) -> i64 {
    let minutes = y / hour_h * 60.0;
    ((minutes / step as f32).round() as i64 * step).clamp(0, 24 * 60)
}

/// An hour's height as kept in prefs.json, held to the heights the grid
/// zooms between.
pub fn hour_h_kept(kept: Option<f32>) -> f32 {
    kept.unwrap_or(HOUR_H).clamp(HOUR_H_STEPS[0], HOUR_H_STEPS[HOUR_H_STEPS.len() - 1])
}

/// The hour's height a step taller or shorter than `now`, stopping at
/// the ends (the GPUI app's Ctrl+Shift+. and Ctrl+Shift+,).
pub fn hour_h_step(now: f32, taller: bool) -> f32 {
    let last = HOUR_H_STEPS.len() - 1;
    let at = HOUR_H_STEPS.iter().position(|step| *step >= now).unwrap_or(last);
    HOUR_H_STEPS[if taller { (at + 1).min(last) } else { at.saturating_sub(1) }]
}

/// An hour of the day as a fraction (9:30 is 9.5).
pub fn hour_of(t: NaiveTime) -> f32 {
    t.hour() as f32 + t.minute() as f32 / 60.0
}

/// The first and last day an all-day event covers: its end is the
/// midnight after its last day, so an end at midnight means "up to but
/// not including" that date.
pub fn all_day_span(e: &EventVm) -> (NaiveDate, NaiveDate) {
    let first = e.start.map(|s| s.date_naive()).unwrap_or_default();
    let last = match e.end {
        Some(en) if en.date_naive() > first => {
            let at_midnight = en.hour() == 0 && en.minute() == 0;
            if at_midnight { en.date_naive() - Duration::days(1) } else { en.date_naive() }
        }
        _ => first,
    };
    (first, last.max(first))
}

/// The events of a day, by their start: timed ones on the day they start,
/// all-day ones on every day they cover (a three-day PTO is on all three).
pub fn events_on(events: &[EventVm], day: NaiveDate) -> Vec<&EventVm> {
    let mut on: Vec<&EventVm> = events
        .iter()
        .filter(|e| {
            let Some(s) = e.start else { return false };
            if !e.all_day {
                return s.date_naive() == day;
            }
            let (first, last) = all_day_span(e);
            first <= day && day <= last
        })
        .collect();
    on.sort_by_key(|e| e.start);
    on
}

/// The calendar's events from its two halves: the user's own, then the
/// shared calendars' that aren't the same meeting again, by start.
pub fn merge_events(own: &[EventVm], shared: &[EventVm]) -> Vec<EventVm> {
    let mine: HashSet<&str> = own.iter().map(|e| e.id.as_str()).collect();
    let mut events: Vec<EventVm> = own.to_vec();
    events.extend(shared.iter().filter(|s| !mine.contains(s.id.as_str())).cloned());
    events.sort_by_key(|e| e.start);
    events
}

/// Whether a Graph calendar is drawn: the default one always; any other
/// (holidays, a department's, a colleague's) only once ticked in the
/// Calendars menu (`shown`). Graph has no "selected in Outlook" flag, and
/// a colleague's calendar drawn by default buries the user's own.
pub fn calendar_shown(c: &GraphCalendar, shown: &[String]) -> bool {
    c.is_default_calendar || shown.contains(&c.id)
}

/// Tick or untick calendar `c` in `shown`.
pub fn toggle_shown(shown: &mut Vec<String>, c: &GraphCalendar) {
    let was = calendar_shown(c, shown);
    shown.retain(|x| *x != c.id);
    if !was {
        shown.push(c.id.clone());
    }
}

/// Whether an event is the user's to stretch, move or delete: one they
/// organised on their own calendar, or any on a shared calendar they may
/// edit (a department's), as the official client lets an editor move what
/// anyone put there. Never an all-day one.
pub fn event_is_ours(e: &EventVm, calendars: &[GraphCalendar], my_name: &str) -> bool {
    if e.all_day {
        return false;
    }
    match &e.calendar_id {
        Some(cal) => calendars.iter().any(|c| c.id == *cal && c.can_edit),
        None => e.response.as_deref().is_some_and(|r| r.eq_ignore_ascii_case("organizer")) || (!e.organizer.is_empty() && e.organizer == my_name),
    }
}

/// "Accepted 3, Didn't respond 3", from an event's attendees.
pub fn response_summary(detail: &GraphEvent) -> Option<String> {
    let counts: Vec<String> = ["Accepted", "Tentative", "Declined", "Didn't respond"]
        .iter()
        .filter_map(|g| {
            let n = detail.attendees.iter().filter(|a| response_group(&a.status.response) == *g).count();
            (n > 0).then(|| format!("{g} {n}"))
        })
        .collect();
    (!counts.is_empty()).then(|| counts.join(", "))
}

/// When an event is, in a line: "Wed 10/28/2026 9:00 AM – 9:30 AM", or
/// its day and "all day".
pub fn event_when(e: &EventVm) -> String {
    if e.all_day {
        return e.start.map(|s| format!("{} · all day", s.format("%a %-m/%-d/%Y"))).unwrap_or_default();
    }
    match (e.start, e.end) {
        (Some(s), Some(en)) => format!("{} – {}", s.format(teams_core::clock::event()), en.format(teams_core::clock::time())),
        (Some(s), None) => s.format(teams_core::clock::event()).to_string(),
        _ => String::new(),
    }
}

/// The invitation's lines as the event's dialog lists them while its body
/// hasn't come: without its rules and the two lines the Join button stands
/// for, each with whether it heads a part ("Dial in by phone", "For
/// organizers…").
pub fn body_lines(preview: &str) -> Vec<(String, bool)> {
    preview
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.chars().all(|c| c == '_'))
        .filter(|l| !l.starts_with("Microsoft Teams") && l != "Join the meeting now")
        .map(|l| {
            let strong = l == "Dial in by phone" || l.starts_with("For organizers");
            (l, strong)
        })
        .collect()
}

/// The mark before an event's title.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RsvpMark {
    /// Settled: ours, or accepted (a filled tick).
    Settled,
    /// Tentative (a hollow tick).
    Tentative,
    /// Waiting on our answer (a ring).
    Waiting,
}

impl RsvpMark {
    pub fn of(e: &EventVm) -> RsvpMark {
        match e.response.as_deref() {
            Some("Accepted") | Some("Organizer") => RsvpMark::Settled,
            Some("TentativelyAccepted") => RsvpMark::Tentative,
            _ => RsvpMark::Waiting,
        }
    }
}

/// The RSVP answers the event's dialog offers: what is sent, its label,
/// and the response the event then reads.
pub const ANSWERS: [(&str, &str, &str); 3] = [("Accept", "Accept", "Accepted"), ("Tentative", "Tentative", "TentativelyAccepted"), ("Decline", "Decline", "Declined")];

/// The response an event reads once `answer` (as sent) has gone.
pub fn response_after(answer: &str) -> &'static str {
    match answer {
        "Accept" => "Accepted",
        "Tentative" => "TentativelyAccepted",
        _ => "Declined",
    }
}

/// The "Attendees" line under the organizer in the event's dialog.
pub fn my_response_line(response: Option<&str>) -> String {
    let (label, _) = crate::vm::response_label(response);
    match response {
        Some("Organizer") => "You're the organizer".to_string(),
        Some("Accepted") | Some("TentativelyAccepted") | Some("Declined") => format!("You responded \"{label}\""),
        _ => "You haven't responded".to_string(),
    }
}

/// The stretches of `day` outside the working week to hatch, in minutes:
/// before and after its hours, or all of a day not worked.
pub fn off_hours(work: &WorkingHours, day: NaiveDate) -> Vec<(u32, u32)> {
    let spans = if work.days.contains(&day.weekday()) { vec![(0, work.start_min), (work.end_min, 24 * 60)] } else { vec![(0, 24 * 60)] };
    spans.into_iter().filter(|(a, b)| a < b).collect()
}

/// An all-day event's bar across the days it covers in the band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AllDayBar<'a> {
    /// The first and last column it covers.
    pub first: i64,
    pub last: i64,
    /// It began before the visible days, or runs past them: its edge says so.
    pub before: bool,
    pub after: bool,
    /// Its lane in the band, from the top.
    pub lane: usize,
    pub event: &'a EventVm,
}

/// The all-day band over `days` columns from `start`: each all-day event's
/// bar, in lanes so none overlap (the official client's layout), and how
/// many lanes there are.
pub fn all_day_bars(events: &[EventVm], start: NaiveDate, days: i64) -> (Vec<AllDayBar<'_>>, usize) {
    let range_end = start + Duration::days(days);
    let mut spans: Vec<(i64, i64, bool, bool, &EventVm)> = Vec::new();
    for e in events.iter().filter(|e| e.all_day && e.start.is_some()) {
        let (first, last) = all_day_span(e);
        if last < start || first >= range_end {
            continue;
        }
        let c0 = (first.max(start) - start).num_days();
        let c1 = (last.min(range_end - Duration::days(1)) - start).num_days();
        spans.push((c0, c1, first < start, last >= range_end, e));
    }
    spans.sort_by(|a, b| a.0.cmp(&b.0).then((b.1 - b.0).cmp(&(a.1 - a.0))).then(a.4.subject.cmp(&b.4.subject)));
    let mut lane_last: Vec<i64> = Vec::new();
    let mut bars = Vec::with_capacity(spans.len());
    for (first, last, before, after, event) in spans {
        let lane = match lane_last.iter().position(|end| *end < first) {
            Some(l) => l,
            None => {
                lane_last.push(-1);
                lane_last.len() - 1
            }
        };
        lane_last[lane] = last;
        bars.push(AllDayBar { first, last, before, after, lane, event });
    }
    (bars, lane_last.len())
}

/// Whether the band folds: more lanes than fit, and not expanded.
pub fn all_day_folded(lanes: usize, expanded: bool) -> bool {
    !expanded && lanes > ALLDAY_MAX_LANES
}

/// Per column, how many bars the folded band hides there ("+N").
pub fn all_day_hidden(bars: &[AllDayBar<'_>], days: i64, folded: bool) -> Vec<usize> {
    (0..days)
        .map(|col| bars.iter().filter(|b| folded && b.lane >= ALLDAY_MAX_LANES && b.first <= col && col <= b.last).count())
        .collect()
}

/// The all-day band's height for `lanes` lanes, folded or not.
pub fn all_day_band_h(lanes: usize, folded: bool) -> f32 {
    let shown = if folded { ALLDAY_MAX_LANES } else { lanes };
    shown as f32 * ALLDAY_ROW_H + if folded { ALLDAY_ROW_H } else { 0.0 } + 4.0
}

/// Assign each `(start, end, item)` a lane within its cluster of
/// overlapping events, returning `(lane, lanes in its cluster, item)`.
/// The input is sorted by start; an event that starts as another ends
/// doesn't overlap it.
pub fn lay_out_lanes<T: Copy>(items: &[(f32, f32, T)]) -> Vec<(usize, usize, (f32, f32, T))> {
    let mut out: Vec<(usize, usize, (f32, f32, T))> = Vec::with_capacity(items.len());
    let mut cluster_start = 0;
    let mut lane_ends: Vec<f32> = Vec::new();
    for (i, &(s, e, item)) in items.iter().enumerate() {
        // No lane still busy at this start: the previous cluster is done.
        if !lane_ends.is_empty() && lane_ends.iter().all(|end| *end <= s) {
            let lanes = lane_ends.len();
            for entry in &mut out[cluster_start..] {
                entry.1 = lanes;
            }
            cluster_start = i;
            lane_ends.clear();
        }
        let lane = match lane_ends.iter().position(|end| *end <= s) {
            Some(l) => {
                lane_ends[l] = e;
                l
            }
            None => {
                lane_ends.push(e);
                lane_ends.len() - 1
            }
        };
        out.push((lane, 1, (s, e, item)));
    }
    let lanes = lane_ends.len().max(1);
    for entry in &mut out[cluster_start..] {
        entry.1 = lanes;
    }
    out
}

/// The timed events of `day` as hours (start, end), by start: an event
/// running past midnight ends at the day's end, one with no end is half
/// an hour, and none is shorter than a quarter.
pub fn timed_hours<'a>(on_day: &[&'a EventVm], day: NaiveDate) -> Vec<(f32, f32, &'a EventVm)> {
    let mut timed: Vec<(f32, f32, &EventVm)> = on_day
        .iter()
        .filter(|e| !e.all_day)
        .filter_map(|&e| {
            let s = e.start?.time();
            let sf = hour_of(s);
            let ef = match e.end {
                Some(en) if en.date_naive() == day => hour_of(en.time()),
                Some(_) => 24.0,
                None => sf + 0.5,
            }
            .max(sf + 0.25);
            Some((sf, ef, e))
        })
        .collect();
    timed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    timed
}

/// Where an event's card sits in its day column: its top and height in
/// points, its lane among the `lanes` of events overlapping it, and how
/// much width it has across.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub top: f32,
    pub height: f32,
    pub lane: usize,
    pub lanes: usize,
    pub room: Room,
}

/// The least height an event has in its column, however short it is: a
/// line of its name.
pub const CARD_MIN_H: f32 = 23.0;

/// How much width an event's card has across.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// A short card has its start beside the title.
    Wide,
    /// A full week's column: the title has the row to itself.
    Narrow,
    /// Events side by side: the time is the start alone, and the
    /// organizer's picture is left to the flyout.
    Cramped,
}

impl Placement {
    /// An event from hour `sf` to `ef` in lane `lane` of `lanes`, in a
    /// grid of `days` columns.
    pub fn of(sf: f32, ef: f32, lane: usize, lanes: usize, days: i64) -> Placement {
        Placement::at(sf, ef, lane, lanes, days, HOUR_H)
    }

    /// [`Placement::of`] on a grid whose hours are `hour_h` points tall.
    pub fn at(sf: f32, ef: f32, lane: usize, lanes: usize, days: i64, hour_h: f32) -> Placement {
        let room = match (days >= 7, lanes) {
            (_, 2..) => Room::Cramped,
            (true, _) => Room::Narrow,
            _ => Room::Wide,
        };
        Placement { top: sf * hour_h, height: ((ef - sf) * hour_h).max(CARD_MIN_H), lane, lanes, room }
    }

    /// The lane's left edge and width as fractions of the column.
    pub fn lane_frac(&self) -> (f32, f32) {
        let lanes = self.lanes.max(1) as f32;
        (self.lane as f32 / lanes, 1.0 / lanes)
    }

    /// The card's rows as its height has room, read top down as the
    /// official client and Google's do: the title alone (its start beside
    /// it in a wide column), then the time under it, then the place.
    pub fn rows(&self, has_place: bool) -> CardRows {
        let one_row = self.height < 40.0;
        CardRows { one_row, start_beside: one_row && self.room == Room::Wide, time: !one_row, place: self.height >= 58.0 && has_place }
    }

    /// Whether the card shows the organizer's picture beside its time: not
    /// side by side, and not for an event a shared calendar organizes
    /// itself (the department's PTO), whose picture says nothing.
    pub fn shows_organizer(&self, e: &EventVm) -> bool {
        self.room != Room::Cramped && !e.organizer.is_empty() && e.calendar.as_deref() != Some(e.organizer.as_str())
    }
}

/// What an event's card has room to show, top down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardRows {
    /// The title alone.
    pub one_row: bool,
    /// The start beside the title (a one-row card in a wide column).
    pub start_beside: bool,
    /// The time under the title (`card_range`).
    pub time: bool,
    /// The place under that (`card_place`).
    pub place: bool,
}

/// The time under an event card's title: the start alone with events side
/// by side, else the range ("9:00 – 9:30 AM", the first half-day mark left
/// out when both ends share it).
pub fn card_range(e: &EventVm, room: Room) -> String {
    match (e.start, e.end) {
        (Some(s), _) if room == Room::Cramped => s.format(teams_core::clock::time()).to_string(),
        (Some(s), Some(en)) => {
            let same_half = s.format("%p").to_string() == en.format("%p").to_string();
            format!("{} – {}", s.format(if same_half { teams_core::clock::compact() } else { teams_core::clock::time() }), en.format(teams_core::clock::time()))
        }
        (Some(s), None) => s.format(teams_core::clock::time()).to_string(),
        _ => String::new(),
    }
}

/// An event card's place: its location, or "Microsoft Teams" for an
/// online meeting with none.
pub fn card_place(e: &EventVm) -> String {
    if e.online && e.location.is_empty() { "Microsoft Teams".to_string() } else { e.location.clone() }
}

/// How strongly an event is drawn in its calendar's colour, as opacities
/// of that colour: its fill, its fill under the pointer, the bar down its
/// leading edge, and the outline a cancelled one has. A cancelled event
/// (called off by its organizer, still on the calendar) is struck through
/// over no fill (an all-day one over a faint one).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardTint {
    pub fill: f32,
    pub hover: f32,
    pub bar: f32,
    pub outline: Option<f32>,
}

impl CardTint {
    /// A timed event's card; `active` while it is stretched or carried.
    pub fn timed(e: &EventVm, active: bool) -> CardTint {
        CardTint {
            fill: if active {
                0.32
            } else if e.cancelled {
                0.0
            } else {
                0.18
            },
            hover: if e.cancelled { 0.08 } else { 0.26 },
            bar: if e.cancelled { 0.4 } else { 1.0 },
            outline: e.cancelled.then_some(0.35),
        }
    }

    /// An all-day event's bar.
    pub fn all_day(e: &EventVm) -> CardTint {
        CardTint { fill: if e.cancelled { 0.06 } else { 0.18 }, hover: 0.26, bar: 1.0, outline: None }
    }
}

/// A month cell's events: the user's own calendar's first (a department
/// calendar's PTO would otherwise fill every cell ahead of their
/// meetings), all-day ones before timed ones, then by start.
pub fn month_cell_events(events: &[EventVm], day: NaiveDate) -> Vec<&EventVm> {
    let mut on = events_on(events, day);
    on.sort_by_key(|e| (e.calendar.is_some(), !e.all_day, e.start));
    on
}

/// The dates a range covers, the first inclusive and the last not.
pub type Range = (NaiveDate, NaiveDate);

/// A range's events as last fetched: the fetch's generation (a later one
/// of the same range replaces it, an earlier one landing late does not),
/// and each feed's events (the user's own calendar, the shared ones).
#[derive(Clone, Debug, PartialEq)]
pub struct CalRange {
    pub generation: u32,
    pub own: Vec<EventVm>,
    pub shared: Vec<EventVm>,
}

/// Each range's events as last fetched, so a range seen before is drawn
/// at once when the grid comes back to it and fetched fresh behind, and
/// the range whose events the grid holds. Only a whole fetch is held
/// (both feeds, every shared calendar answering); an edit here, a change
/// of the calendars shown or a new invite drops what is held (`clear`).
#[derive(Clone, Debug, Default)]
pub struct CalCache {
    held: HashMap<Range, CalRange>,
    shown: Option<Range>,
    /// The last fetch begun before the calendar last changed: it and those
    /// before it may not have the change.
    stale: u32,
}

/// The ranges a calendar fetch leads on to (see `CalCache::ahead`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ahead {
    /// The next range and then the one before.
    Both,
    /// The one before.
    Back,
    Done,
}

/// What a fetch that landed asks of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Landed {
    /// The grid takes the fetch's events.
    pub draw: bool,
    /// The ranges the arrows lead to are fetched next (`CalCache::ahead`).
    pub fetch_ahead: bool,
}

impl CalCache {
    /// The grid moves to `range`: what is held for it to draw at once, when
    /// it is a range other than the one the grid holds (the range already
    /// on screen keeps what it shows, an edit just made there being newer
    /// than any copy).
    pub fn show(&mut self, range: Range) -> Option<(Vec<EventVm>, Vec<EventVm>)> {
        if self.shown == Some(range) {
            return None;
        }
        self.shown = Some(range);
        self.held(range)
    }

    /// The range whose events the grid holds.
    pub fn shown(&self) -> Option<Range> {
        self.shown
    }

    /// What is held for `range`: its own fetch, or failing that whatever
    /// held ranges overlap it (a work week's days within a week, a week
    /// within a month), each event once.
    pub fn held(&self, range: Range) -> Option<(Vec<EventVm>, Vec<EventVm>)> {
        if let Some(held) = self.held.get(&range) {
            return Some((held.own.clone(), held.shared.clone()));
        }
        let overlapping: Vec<&CalRange> = self.held.iter().filter(|(k, _)| k.0 < range.1 && range.0 < k.1).map(|(_, held)| held).collect();
        if overlapping.is_empty() {
            return None;
        }
        let once = |events: Vec<&EventVm>| {
            let mut seen = HashSet::new();
            events.into_iter().filter(|e| seen.insert(e.id.clone())).cloned().collect::<Vec<_>>()
        };
        Some((once(overlapping.iter().flat_map(|h| &h.own).collect()), once(overlapping.iter().flat_map(|h| &h.shared).collect())))
    }

    /// Whether `range`'s own fetch is held.
    pub fn holds(&self, range: Range) -> bool {
        self.held.contains_key(&range)
    }

    /// The calendar changed (an event made, moved or deleted here, the
    /// calendars shown, a new invite): every range held may be stale, and
    /// so may the fetches under way (`begun` the last of them).
    pub fn clear(&mut self, begun: u32) {
        self.held.clear();
        self.stale = begun;
    }

    /// Fetch `generation` of `range` landed with the user's own events and
    /// the shared calendars', `whole` when every shared calendar answered
    /// (one that failed is not drawn as one with no events). A whole fetch
    /// is held, unless a fetch of the range begun later is already in or the
    /// calendar has changed since it began; the
    /// grid takes it when the range is on screen and the fetch is whole or
    /// nothing is held for it; and only after a whole one are the ranges
    /// ahead fetched, Exchange answering only a few requests at once for a
    /// mailbox (429 MailboxConcurrency past that).
    pub fn land(&mut self, range: Range, generation: u32, own: &[EventVm], shared: &[EventVm], whole: bool) -> Landed {
        let held = self.held.get(&range);
        if generation <= self.stale || held.is_some_and(|held| held.generation > generation) {
            return Landed { draw: false, fetch_ahead: false };
        }
        let draw = self.shown == Some(range) && (whole || held.is_none());
        if whole {
            self.held.insert(range, CalRange { generation, own: own.to_vec(), shared: shared.to_vec() });
        }
        Landed { draw, fetch_ahead: whole }
    }

    /// The range to fetch next of those the arrows lead to from `anchor`
    /// in `view` (the next one, then the one before), skipping the ones
    /// held, and what is left to fetch after it; one at a time, so the
    /// mailbox is never asked too much at once.
    pub fn ahead(&self, view: CalView, anchor: NaiveDate, ahead: Ahead) -> Option<(Range, Ahead)> {
        let steps: &[bool] = match ahead {
            Ahead::Both => &[true, false],
            Ahead::Back => &[false],
            Ahead::Done => &[],
        };
        for (i, &forward) in steps.iter().enumerate() {
            let range = view.range(view.shift(anchor, forward));
            if !self.holds(range) {
                let rest = if i + 1 < steps.len() { Ahead::Back } else { Ahead::Done };
                return Some((range, rest));
            }
        }
        None
    }
}

/// A gesture on the time grid.
#[derive(Clone, Debug, PartialEq)]
pub enum CalDrag {
    /// Blocking out a window in a day column, from the minute pressed to
    /// the minute under the pointer.
    Create { col: usize, day: NaiveDate, anchor_min: i64, cur_min: i64 },
    /// Stretching one of our events by its top or bottom edge.
    Resize { event_id: String, col: usize, top: bool, start: NaiveDateTime, end: NaiveDateTime, original: (NaiveDateTime, NaiveDateTime) },
    /// Carrying one of our events to another time, by the minute of it
    /// that was grabbed. Nothing moves until the pointer has.
    Move { event_id: String, grab_min: i64, start: NaiveDateTime, end: NaiveDateTime, original: (NaiveDateTime, NaiveDateTime), moved: bool },
}

/// What a gesture's release asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Released {
    /// A window was blocked out: a new event for it.
    NewEvent(NaiveDateTime, NaiveDateTime),
    /// An event was carried or stretched to a new time.
    Moved { event_id: String, start: NaiveDateTime, end: NaiveDateTime },
    /// Nothing changed (an event picked up and put back, a stretch undone).
    Nothing,
}

impl CalDrag {
    /// A press at minute `minute` of `day` (column `col`) on empty time.
    pub fn create(col: usize, day: NaiveDate, minute: i64) -> CalDrag {
        let anchor = (minute / 15) * 15;
        CalDrag::Create { col, day, anchor_min: anchor, cur_min: anchor }
    }

    /// A press on an edge of event `e` (its top or bottom), in column `col`.
    pub fn resize(e: &EventVm, col: usize, top: bool) -> Option<CalDrag> {
        let (start, end) = (e.start?.naive_local(), e.end?.naive_local());
        Some(CalDrag::Resize { event_id: e.id.clone(), col, top, start, end, original: (start, end) })
    }

    /// A press on the body of event `e` at minute `pressed` of its day.
    pub fn carry(e: &EventVm, pressed: i64) -> Option<CalDrag> {
        let (start, end) = (e.start?.naive_local(), e.end?.naive_local());
        let grab_min = pressed - minutes_into(start.date(), start);
        Some(CalDrag::Move { event_id: e.id.clone(), grab_min, start, end, original: (start, end), moved: false })
    }

    /// The column a gesture keeps to (a carry follows the pointer across
    /// days instead).
    pub fn column(&self) -> Option<usize> {
        match self {
            CalDrag::Create { col, .. } | CalDrag::Resize { col, .. } => Some(*col),
            CalDrag::Move { .. } => None,
        }
    }

    /// The pointer is over minute `minute` of column `col` (the grid
    /// starting on `start_day`): the gesture follows. Whether anything
    /// changed.
    pub fn follow(&mut self, start_day: NaiveDate, col: usize, minute: i64) -> bool {
        self.follow_by(start_day, col, minute, DRAG_STEP)
    }

    /// [`CalDrag::follow`] by steps of `step` minutes (`minute` is to that
    /// step): a carried event's start keeps to them.
    pub fn follow_by(&mut self, start_day: NaiveDate, col: usize, minute: i64, step: i64) -> bool {
        match self {
            CalDrag::Move { grab_min, start, end, moved, .. } => {
                let day = start_day + Duration::days(col as i64);
                let length = *end - *start;
                // (Off the quarter hour, a start would step to one as soon
                // as the pointer trembled.)
                if !*moved && day == start.date() && minute == *grab_min + minutes_into(day, *start) {
                    return false;
                }
                let m = ((minute - *grab_min) / step * step).clamp(0, 24 * 60 - step);
                let new_start = at_minute(day, m);
                if new_start == *start {
                    return false;
                }
                *start = new_start;
                *end = new_start + length;
                *moved = true;
                true
            }
            CalDrag::Create { cur_min, .. } => {
                let changed = *cur_min != minute;
                *cur_min = minute;
                changed
            }
            CalDrag::Resize { top, start, end, .. } => {
                let at = at_minute(start.date(), minute);
                let quarter = Duration::minutes(15);
                if *top {
                    let new_start = at.min(*end - quarter);
                    let changed = new_start != *start;
                    *start = new_start;
                    changed
                } else {
                    let new_end = at.max(*start + quarter);
                    let changed = new_end != *end;
                    *end = new_end;
                    changed
                }
            }
        }
    }

    /// The window being blocked out, in minutes of its day (at least half
    /// an hour), and its column.
    pub fn blocked_out(&self) -> Option<(usize, i64, i64)> {
        let CalDrag::Create { col, anchor_min, cur_min, .. } = self else { return None };
        let end = (*anchor_min).max(*cur_min).max((*anchor_min).min(*cur_min) + 30).min(24 * 60);
        Some((*col, (*anchor_min).min(*cur_min).min(end - 30), end))
    }

    /// The event being stretched or carried, where it is going.
    pub fn in_flight(&self) -> Option<(&str, NaiveDateTime, NaiveDateTime)> {
        match self {
            CalDrag::Resize { event_id, start, end, .. } | CalDrag::Move { event_id, start, end, moved: true, .. } => Some((event_id, *start, *end)),
            _ => None,
        }
    }

    /// The button came up.
    pub fn release(self) -> Released {
        let window = self.blocked_out();
        match self {
            CalDrag::Create { day, anchor_min, cur_min, .. } => {
                let (_, a, b) = window.unwrap_or((0, anchor_min, cur_min));
                Released::NewEvent(at_minute(day, a), at_minute(day, b))
            }
            CalDrag::Move { moved: false, .. } => Released::Nothing,
            CalDrag::Resize { event_id, start, end, original, .. } | CalDrag::Move { event_id, start, end, original, .. } => {
                if (start, end) == original { Released::Nothing } else { Released::Moved { event_id, start, end } }
            }
        }
    }
}

/// Whether a press `y` points down `day`'s column lands on one of its
/// timed events as drawn (a short one is drawn at least a line tall, and
/// a press in that extra height is on it).
pub fn covered(on_day: &[&EventVm], day: NaiveDate, y: f32) -> bool {
    on_day.iter().any(|e| {
        let (Some(s), Some(en)) = (e.start, e.end) else { return false };
        if e.all_day {
            return false;
        }
        let (s, en) = (s.naive_local(), en.naive_local());
        let top = minutes_into(day, s) as f32 / 60.0 * HOUR_H;
        let height = ((en - s).num_minutes().max(15) as f32 / 60.0 * HOUR_H).max(CARD_MIN_H);
        y >= top && y < top + height
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap_or_default()
    }

    #[test]
    fn a_week_is_titled_as_briefly_as_it_reads() {
        assert_eq!(span_title(d(2026, 10, 26), d(2026, 10, 30)), "Oct 26 – 30, 2026");
        assert_eq!(span_title(d(2026, 10, 26), d(2026, 11, 1)), "Oct 26 – Nov 1, 2026");
        assert_eq!(span_title(d(2026, 12, 28), d(2027, 1, 1)), "Dec 28, 2026 – Jan 1, 2027");
    }

    #[test]
    fn overlapping_events_share_lanes_and_clusters_reset() {
        // A 9-10, B 9:30-10:30, C 10-11 (touches A's end, overlaps B), D 13-14 alone.
        let items = [(9.0, 10.0, "A"), (9.5, 10.5, "B"), (10.0, 11.0, "C"), (13.0, 14.0, "D")];
        let out = lay_out_lanes(&items);
        let get = |name: &str| out.iter().find(|(_, _, (_, _, n))| *n == name).map(|(l, n, _)| (*l, *n));
        assert_eq!(get("A"), Some((0, 2)));
        assert_eq!(get("B"), Some((1, 2)));
        assert_eq!(get("C"), Some((0, 2)), "reuses A's lane, still in the 2-lane cluster with B");
        assert_eq!(get("D"), Some((0, 1)), "its own cluster, full width");
    }

    #[test]
    fn views_cover_their_days_and_step_by_them() {
        let wed = d(2026, 10, 28);
        assert_eq!(CalView::Day.range(wed), (wed, d(2026, 10, 29)));
        assert_eq!(CalView::WorkWeek.range(wed), (d(2026, 10, 26), d(2026, 10, 31)));
        assert_eq!(CalView::Week.range(wed), (d(2026, 10, 25), d(2026, 11, 1)));
        // October 2026 begins on a Thursday: the grid from Sunday Sep 27.
        assert_eq!(CalView::Month.range(wed), (d(2026, 9, 27), d(2026, 11, 8)));
        assert_eq!(CalView::Day.shift(wed, false), d(2026, 10, 27));
        assert_eq!(CalView::WorkWeek.shift(wed, true), d(2026, 11, 4));
        assert_eq!(CalView::Month.shift(d(2026, 1, 31), true), d(2026, 2, 15));
        assert_eq!(CalView::Month.shift(d(2026, 1, 3), false), d(2025, 12, 15));
        assert_eq!(CalView::WorkWeek.title(wed), "Oct 26 – 30, 2026");
        assert_eq!(CalView::Day.title(wed), "Wed, Oct 28, 2026");
        assert_eq!(CalView::Month.title(wed), "October 2026");
        assert_eq!(month_cells(wed).next(), Some(d(2026, 9, 27)));
        assert_eq!(month_cells(wed).count(), 42);
    }

    #[test]
    fn lengths_of_hours_and_minutes_read_right() {
        assert_eq!(format_hour(0), "12 AM");
        assert_eq!(format_hour(13), "1 PM");
        assert_eq!(format_minute(9 * 60 + 15), "9:15 AM");
        assert_eq!(format_minute(24 * 60), "12:00 AM");
        assert_eq!(minute_at(HOUR_H * 9.0 + 10.0), 9 * 60 + 15, "rounds to the nearest quarter");
        assert_eq!(minute_at_h(52.0 * 9.0 + 10.0, 52.0), 9 * 60 + 15, "on a shorter hour too");
        assert_eq!(minute_at_step(HOUR_H * 9.0 + 10.0, HOUR_H, DRAG_STEP_FINE), 9 * 60 + 10, "by fives with Alt held");
        // The hours step between five heights and stop at the ends.
        assert_eq!((hour_h_step(HOUR_H, true), hour_h_step(HOUR_H, false)), (92.0, 64.0));
        assert_eq!((hour_h_step(112.0, true), hour_h_step(52.0, false)), (112.0, 52.0));
        assert_eq!((hour_h_kept(None), hour_h_kept(Some(20.0)), hour_h_kept(Some(92.0))), (HOUR_H, 52.0, 92.0));
        assert_eq!(at_minute(d(2026, 10, 28), 24 * 60), d(2026, 10, 29).and_time(NaiveTime::MIN));
        assert_eq!(shift_month(d(2026, 1, 1), false), d(2025, 12, 1));
        assert_eq!(shift_month(shift_month(d(2026, 1, 1), true), true), d(2026, 3, 1));
    }

    fn event(id: &str, start: NaiveDateTime, end: NaiveDateTime, all_day: bool) -> EventVm {
        let local = |t: NaiveDateTime| t.and_local_timezone(chrono::Local).single();
        EventVm {
            id: id.into(),
            subject: id.into(),
            location: String::new(),
            organizer: String::new(),
            online: false,
            start: local(start),
            end: local(end),
            all_day,
            cancelled: false,
            join_url: None,
            series: false,
            response: None,
            chat_id: None,
            body_preview: String::new(),
            calendar: None,
            calendar_id: None,
        }
    }

    fn at(day: NaiveDate, h: u32, m: u32) -> NaiveDateTime {
        day.and_hms_opt(h, m, 0).unwrap_or_default()
    }

    #[test]
    fn all_day_bars_take_lanes_and_mark_their_edges() {
        let mon = d(2026, 10, 26);
        let events = vec![
            // Fri before to Tue: begins before the week.
            event("trip", at(d(2026, 10, 23), 0, 0), at(d(2026, 10, 28), 0, 0), true),
            event("tue", at(d(2026, 10, 27), 0, 0), at(d(2026, 10, 28), 0, 0), true),
            // Thu into next week: runs past it.
            event("long", at(d(2026, 10, 29), 0, 0), at(d(2026, 11, 3), 0, 0), true),
            event("timed", at(mon, 9, 0), at(mon, 10, 0), false),
        ];
        let (bars, lanes) = all_day_bars(&events, mon, 5);
        let bar = |id: &str| bars.iter().find(|b| b.event.id == id).map(|b| (b.first, b.last, b.before, b.after, b.lane));
        assert_eq!(bar("trip"), Some((0, 1, true, false, 0)));
        assert_eq!(bar("tue"), Some((1, 1, false, false, 1)), "under the trip, which has Tuesday");
        assert_eq!(bar("long"), Some((3, 4, false, true, 0)), "back in the first lane");
        assert_eq!(bar("timed"), None);
        assert_eq!(lanes, 2);
        assert!(!all_day_folded(lanes, false));
        assert_eq!(all_day_band_h(lanes, false), 2.0 * ALLDAY_ROW_H + 4.0);
    }

    #[test]
    fn a_crowded_band_folds_into_counts_per_day() {
        let mon = d(2026, 10, 26);
        let events: Vec<EventVm> = (0..8).map(|i| event(&format!("e{i}"), at(mon, 0, 0), at(mon + Duration::days(1), 0, 0), true)).collect();
        let (bars, lanes) = all_day_bars(&events, mon, 5);
        assert_eq!(lanes, 8);
        assert!(all_day_folded(lanes, false));
        assert!(!all_day_folded(lanes, true));
        assert_eq!(all_day_hidden(&bars, 5, true), vec![2, 0, 0, 0, 0]);
        assert_eq!(all_day_band_h(lanes, true), 7.0 * ALLDAY_ROW_H + 4.0);
    }

    #[test]
    fn timed_events_end_at_the_day_and_keep_a_quarter() {
        let day = d(2026, 10, 28);
        let late = event("late", at(day, 23, 0), at(day + Duration::days(1), 1, 0), false);
        let blip = event("blip", at(day, 9, 0), at(day, 9, 5), false);
        let on: Vec<&EventVm> = vec![&late, &blip];
        let hours: Vec<(f32, f32, &str)> = timed_hours(&on, day).into_iter().map(|(s, e, ev)| (s, e, ev.id.as_str())).collect();
        assert_eq!(hours, vec![(9.0, 9.25, "blip"), (23.0, 24.0, "late")]);
        let p = Placement::of(9.0, 9.25, 0, 1, 5);
        assert_eq!((p.top, p.height, p.room), (9.0 * HOUR_H, CARD_MIN_H, Room::Wide));
        assert_eq!(p.rows(true), CardRows { one_row: true, start_beside: true, time: false, place: false });
        let p = Placement::of(9.0, 10.0, 1, 2, 5);
        assert_eq!(p.room, Room::Cramped, "side by side");
        assert_eq!(p.lane_frac(), (0.5, 0.5));
        assert_eq!(p.rows(true), CardRows { one_row: false, start_beside: false, time: true, place: true });
        assert_eq!(Placement::of(9.0, 9.25, 0, 1, 7).rows(false), CardRows { one_row: true, start_beside: false, time: false, place: false }, "a week's column has no room for the start");
    }

    #[test]
    fn cards_read_top_down_and_side_by_side_give_the_start_alone() {
        let day = d(2026, 10, 28);
        let mut e = event("standup", at(day, 9, 0), at(day, 9, 30), false);
        e.organizer = "Theo Fixture".into();
        // A week's column has the room for the range, only events side by
        // side give the start alone.
        let week = Placement::of(9.0, 10.0, 0, 1, 7);
        assert_eq!(week.room, Room::Narrow);
        assert_eq!(card_range(&e, week.room), "9:00 – 9:30 AM");
        assert_eq!(card_range(&e, Room::Cramped), "9:00 AM");
        // Place under the time once the card is a little under an hour.
        assert!(!Placement::of(9.0, 9.75, 0, 1, 5).rows(true).place);
        assert!(Placement::of(9.0, 9.78, 0, 1, 5).rows(true).place);
        assert!(!Placement::of(9.0, 11.0, 0, 1, 5).rows(false).place, "no place, no row for it");
        // The organizer's picture: not side by side, not a shared
        // calendar's own event.
        assert!(week.shows_organizer(&e));
        assert!(!Placement::of(9.0, 10.0, 0, 2, 5).shows_organizer(&e));
        let mut pto = e.clone();
        pto.calendar = Some("Theo Fixture".into());
        assert!(!week.shows_organizer(&pto));
        e.organizer.clear();
        assert!(!week.shows_organizer(&e));
    }

    #[test]
    fn a_cancelled_event_is_drawn_over_no_fill() {
        let day = d(2026, 10, 28);
        let mut e = event("e", at(day, 9, 0), at(day, 10, 0), false);
        assert_eq!(CardTint::timed(&e, false), CardTint { fill: 0.18, hover: 0.26, bar: 1.0, outline: None });
        assert_eq!(CardTint::timed(&e, true).fill, 0.32, "carried or stretched");
        assert_eq!(CardTint::all_day(&e).fill, 0.18);
        e.cancelled = true;
        assert_eq!(CardTint::timed(&e, false), CardTint { fill: 0.0, hover: 0.08, bar: 0.4, outline: Some(0.35) });
        assert_eq!(CardTint::all_day(&e).fill, 0.06);
    }

    #[test]
    fn a_month_cell_leads_with_our_own_calendar() {
        let day = d(2026, 10, 28);
        let mut pto = event("pto", at(day, 0, 0), at(day + Duration::days(1), 0, 0), true);
        pto.calendar = Some("Department".into());
        let mut dept = event("dept", at(day, 8, 0), at(day, 9, 0), false);
        dept.calendar = Some("Department".into());
        let events = vec![pto, dept, event("late", at(day, 15, 0), at(day, 16, 0), false), event("trip", at(day, 0, 0), at(day + Duration::days(1), 0, 0), true), event("early", at(day, 9, 0), at(day, 10, 0), false)];
        let ids: Vec<&str> = month_cell_events(&events, day).into_iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["trip", "early", "late", "pto", "dept"]);
    }

    #[test]
    fn the_arrows_step_a_range_and_the_month_from_its_middle() {
        let friday = d(2026, 10, 30);
        assert_eq!(CalView::WorkWeek.range(friday), (d(2026, 10, 26), d(2026, 10, 31)));
        assert_eq!(CalView::Week.range(friday), (d(2026, 10, 25), d(2026, 11, 1)));
        let next = CalView::WorkWeek.shift(friday, true);
        assert_eq!(CalView::WorkWeek.range(next), (d(2026, 11, 2), d(2026, 11, 7)));
        // From the 31st, a month on is November, not December.
        assert_eq!(CalView::Month.shift(d(2026, 10, 31), true), d(2026, 11, 15));
        assert_eq!(CalView::Month.shift(d(2026, 3, 1), false), d(2026, 2, 15));
        assert_eq!(CalView::Month.range(d(2026, 11, 15)), (d(2026, 11, 1), d(2026, 12, 13)));
    }

    #[test]
    fn a_range_seen_is_held_and_drawn_at_once() {
        let mon = d(2026, 10, 26);
        let week = CalView::WorkWeek.range(mon);
        let own = vec![event("standup", at(mon, 9, 0), at(mon, 9, 30), false)];
        let shared = vec![event("dept", at(mon, 11, 0), at(mon, 12, 0), false)];
        let mut cache = CalCache::default();
        // Nothing held: nothing to draw until the fetch is in, which is.
        assert_eq!(cache.show(week), None);
        assert_eq!(cache.land(week, 1, &own, &shared, true), Landed { draw: true, fetch_ahead: true });
        assert!(cache.holds(week));
        // Away and back: drawn at once from what is held.
        let next = CalView::WorkWeek.range(CalView::WorkWeek.shift(mon, true));
        assert_eq!(cache.show(next), None);
        assert_eq!(cache.show(week), Some((own.clone(), shared.clone())));
        // The range on screen keeps what it shows: an edit just made is
        // newer than any copy.
        assert_eq!(cache.show(week), None);
        // A day of the week is drawn from the week held.
        let (day_own, _) = cache.held(CalView::Day.range(mon)).unwrap_or_default();
        assert_eq!(day_own.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["standup"]);
        // A fetch begun earlier landing late changes nothing.
        assert_eq!(cache.land(week, 3, &own, &[], true), Landed { draw: true, fetch_ahead: true });
        assert_eq!(cache.land(week, 2, &[], &[], true), Landed { draw: false, fetch_ahead: false });
        assert_eq!(cache.held(week).map(|(o, _)| o.len()), Some(1));
        // An edit drops what is held, the range on screen still shown.
        cache.clear(3);
        assert!(!cache.holds(week));
        assert_eq!(cache.shown(), Some(week));
    }

    #[test]
    fn a_fetch_some_calendar_failed_is_not_held_nor_drawn_over_a_whole_one() {
        let mon = d(2026, 10, 26);
        let week = CalView::WorkWeek.range(mon);
        let own = vec![event("standup", at(mon, 9, 0), at(mon, 9, 30), false)];
        let shared = vec![event("dept", at(mon, 11, 0), at(mon, 12, 0), false)];
        let mut cache = CalCache::default();
        cache.show(week);
        // Nothing better held: drawn, but not held, and nothing fetched
        // after it.
        assert_eq!(cache.land(week, 1, &own, &[], false), Landed { draw: true, fetch_ahead: false });
        assert!(!cache.holds(week));
        assert_eq!(cache.land(week, 2, &own, &shared, true), Landed { draw: true, fetch_ahead: true });
        // A whole one held: the failed calendar isn't drawn as empty.
        assert_eq!(cache.land(week, 3, &own, &[], false), Landed { draw: false, fetch_ahead: false });
        assert_eq!(cache.held(week), Some((own, shared)));
        // A range off screen is held but not drawn.
        let next = CalView::WorkWeek.range(CalView::WorkWeek.shift(mon, true));
        assert_eq!(cache.land(next, 4, &[], &[], true), Landed { draw: false, fetch_ahead: true });
    }

    #[test]
    fn the_ranges_ahead_are_fetched_one_at_a_time_next_first() {
        let mon = d(2026, 10, 26);
        let view = CalView::WorkWeek;
        let (before, next) = (view.range(view.shift(mon, false)), view.range(view.shift(mon, true)));
        let mut cache = CalCache::default();
        assert_eq!(cache.ahead(view, mon, Ahead::Both), Some((next, Ahead::Back)));
        assert_eq!(cache.ahead(view, mon, Ahead::Back), Some((before, Ahead::Done)));
        assert_eq!(cache.ahead(view, mon, Ahead::Done), None);
        // The next one held: the one before, and nothing after it.
        cache.land(next, 1, &[], &[], true);
        assert_eq!(cache.ahead(view, mon, Ahead::Both), Some((before, Ahead::Done)));
        cache.land(before, 2, &[], &[], true);
        assert_eq!(cache.ahead(view, mon, Ahead::Both), None);
    }

    #[test]
    fn gestures_follow_the_pointer_by_quarters_and_release_as_asked() {
        let day = d(2026, 10, 28);
        let mut create = CalDrag::create(2, day, 9 * 60 + 15);
        assert!(create.follow(day, 2, 10 * 60));
        assert_eq!(create.blocked_out(), Some((2, 9 * 60 + 15, 10 * 60)));
        assert_eq!(create.clone().release(), Released::NewEvent(at(day, 9, 15), at(day, 10, 0)));
        // A press alone blocks out half an hour.
        assert_eq!(CalDrag::create(0, day, 14 * 60).release(), Released::NewEvent(at(day, 14, 0), at(day, 14, 30)));

        let e = event("ours", at(day, 9, 0), at(day, 10, 0), false);
        // Grabbed a quarter in, carried to the next day at 13:00.
        let mut carry = CalDrag::carry(&e, 9 * 60 + 15).expect("a timed event carries");
        assert_eq!(carry.in_flight(), None, "nothing moves until the pointer has");
        assert!(carry.follow(day - Duration::days(2), 3, 13 * 60 + 15));
        assert_eq!(carry.in_flight(), Some(("ours", at(day + Duration::days(1), 13, 0), at(day + Duration::days(1), 14, 0))));
        assert!(matches!(carry.release(), Released::Moved { start, .. } if start == at(day + Duration::days(1), 13, 0)));

        // A stretch keeps a quarter hour, and one undone is nothing.
        let mut stretch = CalDrag::resize(&e, 0, false).expect("a timed event stretches");
        assert!(stretch.follow(day, 0, 8 * 60));
        assert_eq!(stretch.in_flight(), Some(("ours", at(day, 9, 0), at(day, 9, 15))));
        assert!(stretch.follow(day, 0, 10 * 60));
        assert_eq!(stretch.release(), Released::Nothing);
    }

    #[test]
    fn working_hours_hatch_around_the_day_and_all_of_a_day_off() {
        let work = WorkingHours { days: vec![chrono::Weekday::Mon, chrono::Weekday::Tue, chrono::Weekday::Wed, chrono::Weekday::Thu, chrono::Weekday::Fri], start_min: 8 * 60, end_min: 17 * 60 };
        assert_eq!(off_hours(&work, d(2026, 10, 28)), vec![(0, 480), (1020, 1440)]);
        assert_eq!(off_hours(&work, d(2026, 10, 31)), vec![(0, 1440)]);
    }

    #[test]
    fn a_shared_copy_of_our_meeting_shows_once_and_ours_are_ours() {
        let day = d(2026, 10, 28);
        let own = vec![event("b", at(day, 11, 0), at(day, 12, 0), false), event("a", at(day, 9, 0), at(day, 10, 0), false)];
        let mut copy = event("a", at(day, 9, 0), at(day, 10, 0), false);
        copy.calendar_id = Some("dept".into());
        let shared = vec![copy, event("c", at(day, 10, 0), at(day, 11, 0), false)];
        let ids: Vec<String> = merge_events(&own, &shared).into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["a", "c", "b"]);
        let mut mine = event("m", at(day, 9, 0), at(day, 10, 0), false);
        mine.organizer = "Theo Fixture".into();
        assert!(event_is_ours(&mine, &[], "Theo Fixture"));
        assert!(!event_is_ours(&mine, &[], "Someone Else"));
        mine.response = Some("Organizer".into());
        assert!(event_is_ours(&mine, &[], "Someone Else"));
        mine.all_day = true;
        assert!(!event_is_ours(&mine, &[], "Theo Fixture"), "never an all-day one");
    }

    #[test]
    fn a_press_that_goes_nowhere_moves_nothing_off_the_quarter_too() {
        let day = d(2026, 10, 28);
        let e = event("ours", at(day, 9, 10), at(day, 9, 40), false);
        let mut carry = CalDrag::carry(&e, 9 * 60 + 15).expect("a timed event carries");
        assert!(!carry.follow(day, 0, 9 * 60 + 15), "the pointer is where it was pressed");
        assert_eq!(carry.clone().release(), Released::Nothing);
        assert!(carry.follow(day, 0, 9 * 60 + 30), "a step down is a move");
        assert!(carry.follow(day, 0, 9 * 60 + 15), "and back");
    }

    #[test]
    fn a_window_at_the_end_of_the_day_is_half_an_hour_of_it() {
        let day = d(2026, 10, 28);
        let next = at(day + Duration::days(1), 0, 0);
        let last = CalDrag::create(0, day, 24 * 60);
        assert_eq!(last.blocked_out(), Some((0, 23 * 60 + 30, 24 * 60)));
        assert_eq!(last.release(), Released::NewEvent(at(day, 23, 30), next));
        assert_eq!(CalDrag::create(0, day, 23 * 60 + 45).release(), Released::NewEvent(at(day, 23, 30), next));
    }

    #[test]
    fn a_fetch_begun_before_an_edit_does_not_undo_it() {
        let week = CalView::WorkWeek.range(d(2026, 10, 26));
        let mut cache = CalCache::default();
        cache.show(week);
        // Fetch 1 was under way when the event was deleted here.
        cache.clear(1);
        assert_eq!(cache.land(week, 1, &[], &[], true), Landed { draw: false, fetch_ahead: false });
        assert!(!cache.holds(week));
        assert!(cache.land(week, 2, &[], &[], true).draw);
    }
}
