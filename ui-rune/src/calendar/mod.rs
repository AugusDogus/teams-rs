//! The calendar, as the GPUI app's (`src/ui/app/calendar.rs`): the Day,
//! Work week, Week and Month views of the user's calendar and the shared
//! ones ticked in the Calendars menu, the arrows and Today, the time grid
//! with its now line on the poll clock and the hours outside the working
//! week hatched, the all-day band, the events' cards, their sheet and
//! menu, and the gestures on the grid. What it changes on the service
//! (an answer to an invitation, an event moved, stretched or deleted, a new
//! one) goes through the write gate, so an observer changes nothing; which
//! calendars show is prefs.json's `shown_calendars`, kept as the settings
//! are (`Teams::prefs_changed`: saved by the live copy, else for the
//! window's life).
//!
//! The days shown are drawn at once when they were seen before and
//! fetched fresh behind, the ranges the arrows lead to fetched ahead one
//! at a time (`fetch.rs`). The grid's geometry, the lanes, the cards'
//! rows and tints, the gestures as minutes and each range's events as
//! last fetched are `teams_model::calendar`'s, which the GPUI app draws
//! from too.

pub mod agenda;
mod card;
pub mod conflict;
pub mod event;
mod fetch;
pub mod find;
mod grid;
pub mod help;
pub(crate) use grid::DRAFT_SLOT;
mod hatch;
mod keys;
mod month;
mod moves;
pub mod toolbar;

use std::collections::{HashMap, HashSet};

use chrono::{Duration, Local, NaiveDate, NaiveDateTime, Utc};
use rune::{Cx, El, Tx};
use teams_core::api::models::{GraphCalendar, GraphEvent, WorkingHours};
use teams_model::EventVm;
use teams_model::activity::MeetingRef;
use teams_model::calendar::{self as cal, CalCache, CalDrag, CalView};
use teams_model::vm::build_event_from_graph;

pub use event::{CalendarsMenu, EventMenu, EventModal};
pub use fetch::Fetched;

use crate::state::Teams;
use crate::timers::Timer;

/// Text at `size` and `weight` on GPUI's default line height (the golden
/// ratio times the size), as the GPUI app's calendar sets its text.
pub(crate) const fn ts(size: f32, weight: f32) -> rune::TextStyle {
    rune::TextStyle::new(size, weight).lh(size * std::f32::consts::GOLDEN_RATIO)
}

/// New event's date picker uses a calendar grid. The other pickers use `menus::kit_menu`.
pub(crate) fn menu_layer(key: &str, place: crate::menus::Place, panel: El, close: fn(&mut Teams)) -> El {
    // A press on the panel itself (its padding) is its own.
    crate::menus::popover(key, place, panel.on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default), None, close)
}

/// The time grid's height in the default window, taken for its height
/// until it is laid out.
const BODY_GUESS: f32 = 600.0;

/// The key of the time grid's scrolling body.
pub const BODY: &str = "cal-body";
/// The key of the row of day columns, whose laid-out rect turns a point
/// into a day and a minute (its left edge is the columns' left).
pub const COLS: &str = "cal-cols";

/// What the window knows of the calendar.
#[derive(Default)]
pub struct CalModel {
    /// The days shown's events: the user's own, then the ticked shared
    /// calendars' that aren't the same meeting again, by start.
    pub events: Vec<EventVm>,
    /// The user's own calendar's (the Teams feed), kept apart so a shared
    /// calendar's load doesn't drop them, and the shared ones'.
    pub own: Vec<EventVm>,
    pub shared: Vec<EventVm>,
    /// Every calendar Graph shows the user (theirs and shared ones).
    pub calendars: Vec<GraphCalendar>,
    /// Events' attendees and full bodies by id, once asked for.
    pub details: HashMap<String, GraphEvent>,
    pub details_asked: HashSet<String>,
    /// The working week from Outlook's settings, asked for once.
    pub work: Option<WorkingHours>,
    pub work_asked: bool,
    /// Each range's events as last fetched, and the range whose events
    /// the grid holds; the newest fetch's generation.
    pub cache: CalCache,
    pub load_gen: u32,
    /// Pending invitation answers by event, including sheets closed and reopened.
    pub responding: HashMap<String, &'static str>,
    /// People's object ids by display name, for the organizers' pictures.
    pub organizer_ids: HashMap<String, String>,
    /// The user's address (free/busy is looked up beside the invited) and
    /// Outlook categories (name and colour preset), for a new event.
    pub my_email: Option<String>,
    pub categories: Option<Vec<(String, String)>>,
}


/// The wall clock the calendar reads: the system's in a window, a fixed
/// moment that moves with the poll clock headless (tests, scenes), so a
/// grid draws the same wherever it runs and its now line moves as frames
/// are stepped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wall {
    System,
    Fixed { at: NaiveDateTime, from: f64 },
}

impl Wall {
    /// The fixtures' moment: Wednesday, October 28 2026, at 10:20.
    pub fn fixture() -> Wall {
        let at = NaiveDate::from_ymd_opt(2026, 10, 28).and_then(|d| d.and_hms_opt(10, 20, 0)).unwrap_or_default();
        Wall::Fixed { at, from: 0.0 }
    }

    /// The local time at poll-clock time `clock`.
    pub fn now(&self, clock: f64) -> NaiveDateTime {
        match self {
            Wall::System => Local::now().naive_local(),
            Wall::Fixed { at, from } => *at + Duration::milliseconds(((clock - from) * 1000.0) as i64),
        }
    }

    /// The same instant as UTC, for Exchange's reminders.
    pub fn now_utc(&self, clock: f64) -> chrono::DateTime<Utc> {
        match self {
            Wall::System => Utc::now(),
            Wall::Fixed { .. } => self.now(clock).and_local_timezone(Local).single().map_or_else(Utc::now, |t| t.with_timezone(&Utc)),
        }
    }
}

/// The hour a time grid opens on at its top (the GPUI app's
/// `scroll_cal_to_morning`): the working day whole, from the first
/// meeting of the days shown (`timed`, each a start and an end as hours)
/// or else 8, wherever now is in it; past what the grid's `view` hours
/// hold, now (`now`, when today is among the days) a third of the way
/// down, the view ending by the last meeting or 5 PM. Then up to the
/// start of any meeting that edge would cut through, so no card is shown
/// from its middle.
pub fn opening_hour(timed: &[(f32, f32)], now: Option<f32>, view: f32) -> f32 {
    // From 8 when the days hold nothing timed.
    let earliest = timed.iter().map(|t| t.0).reduce(f32::min).unwrap_or(8.0).floor();
    let latest = timed.iter().map(|t| t.1).fold(17.0_f32, f32::max);
    // In the working day, now a third of the way down; outside it (an
    // evening, another week) the day from its first meeting.
    let hour = match now {
        Some(now) if now > earliest && now < latest => (now - view / 3.0).clamp(earliest, (latest - view).max(earliest)).floor(),
        _ => earliest,
    };
    timed.iter().filter(|(start, end)| *start < hour && *end > hour).map(|(start, _)| *start).fold(hour, f32::min)
}

/// Where the last press on an event landed: the key of what was pressed,
/// and the point in the window, by which a double click's second press
/// is told from a press that closes the event's sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub key: String,
    pub x: f32,
    pub y: f32,
}

/// The calendar's own state in the window.
pub struct CalUi {
    pub view: CalView,
    pub(super) moves: moves::History,
    pub find: find::Find,
    /// The sheet of keys and what a card's look means is open.
    pub help: bool,
    pub focus: Option<String>,
    /// Delete was pressed once on the focused event: its id and what the
    /// notice said a second press would do, which does it only while that
    /// is still what the notice says.
    pub delete_asked: Option<(String, String)>,
    /// The event of the Calendar notice last opened, until it is read or
    /// something else is opened.
    pub(crate) notice: Option<String>,
    /// The day the views are around.
    pub anchor: NaiveDate,
    /// The month the sidebar's small calendar shows when it isn't the one
    /// the grid is on.
    pub mini_month: Option<NaiveDate>,
    /// The all-day band shows every lane, not just the first six.
    pub allday_expanded: bool,
    /// A gesture on the time grid.
    pub drag: Option<CalDrag>,
    /// A drag just moved an event: the release's press doesn't open it.
    pub just_dragged: bool,
    /// The last press on an event.
    pub press: Option<Press>,
    /// Where one of the user's events was picked up in the columns' row.
    pub grab: Option<(f32, f32)>,
    /// The time grid opens on its working day at the next poll, and it
    /// did so before its height was known (the poll that knows it scrolls
    /// again).
    pub to_morning: bool,
    pub morning_guessed: bool,
    pub wall: Wall,
    /// The time as of the last minute's tick: the now line, today.
    pub now: NaiveDateTime,
    /// When the minute's tick is due on the poll clock, when armed.
    pub next_tick: Option<f64>,
    /// The day it was when the calendar was last shown: with that day in
    /// view it comes back on today. None once a day was asked for.
    seen_on: Option<NaiveDate>,
}

impl Default for CalUi {
    fn default() -> CalUi {
        let wall = Wall::fixture();
        let now = wall.now(0.0);
        CalUi {
            view: CalView::WorkWeek,
            moves: moves::History::default(),
            find: find::Find::default(),
            help: false,
            focus: None,
            delete_asked: None,
            notice: None,
            anchor: now.date(),
            mini_month: None,
            allday_expanded: false,
            drag: None,
            just_dragged: false,
            press: None,
            grab: None,
            to_morning: false,
            morning_guessed: false,
            wall,
            now,
            next_tick: None,
            seen_on: Some(now.date()),
        }
    }
}

impl CalUi {
    /// The calendar on the system's clock, opening on today.
    pub fn system() -> CalUi {
        let wall = Wall::System;
        let now = wall.now(0.0);
        CalUi { wall, now, anchor: now.date(), seen_on: Some(now.date()), ..CalUi::default() }
    }

    pub fn today(&self) -> NaiveDate {
        self.now.date()
    }

    /// The days shown, the first inclusive and the last not.
    pub fn range(&self) -> (NaiveDate, NaiveDate) {
        self.view.range(self.anchor)
    }
}

impl Teams {
    /// The calendar was just shown: it opens on the morning, its now line
    /// set and kept moving, on today where it was left on what was today
    /// then, and what is drawn is asked for again (nothing says what
    /// changed in Outlook meanwhile).
    pub(crate) fn calendar_shown(&mut self) {
        if self.ui.cal.view != CalView::Month {
            self.ui.cal.to_morning = true;
        }
        self.set_calendar_clock();
        let today = self.ui.cal.today();
        let (first, until) = self.ui.cal.range();
        if self.ui.cal.seen_on.is_some_and(|day| day != today && (first..until).contains(&day)) {
            self.ui.cal.anchor = today;
        }
        self.ui.cal.seen_on = Some(today);
        self.load_calendar();
    }

    /// The poll's part: scroll a time grid just shown to its working day.
    /// How much of the day shows is its laid-out height; before its first
    /// layout that is taken for the default window's, so the first frame
    /// is drawn there, and the scroll is made again once it is known.
    /// Whether anything changed.
    pub fn calendar_poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        let seen = self.scroll_pos(crate::scrollbar::Surface::CalendarGrid).map(|pos| pos.viewport[1]).filter(|h| *h > 0.0);
        if self.ui.cal.to_morning || (self.ui.cal.morning_guessed && seen.is_some()) {
            self.ui.cal.morning_guessed = seen.is_none();
            let view = seen.unwrap_or(BODY_GUESS);
            self.ui.cal.to_morning = false;
            let hour_h = self.hour_h();
            let (first, last) = self.ui.cal.range();
            let now = self.ui.cal.now;
            let timed: Vec<(f32, f32)> = {
                let m = self.m.read();
                first
                    .iter_days()
                    .take_while(|day| *day < last)
                    .flat_map(|day| cal::events_on(&m.calendar.events, day))
                    .filter(|e| !e.all_day)
                    .filter_map(|e| Some((cal::hour_of(e.start?.time()), cal::hour_of(e.end?.time()))))
                    .collect()
            };
            let hour = opening_hour(&timed, (first..last).contains(&now.date()).then(|| cal::hour_of(now.time())), view / hour_h);
            self.ui.scrollbars.stop(crate::scrollbar::Surface::CalendarGrid);
            tx.scroll_to_instant(BODY, 0.0, (hour * hour_h - 10.0).max(0.0));
            changed = true;
        }
        // A new event's day preview opens on the hour before its start.
        if let Some(y) = self.ui.new_event.preview_to.take() {
            self.ui.scrollbars.stop(crate::scrollbar::Surface::EventPreview);
            tx.scroll_to_instant(crate::new_event::PREVIEW, 0.0, y);
            changed = true;
        }
        changed |= self.suggestions_poll();
        changed
    }

    /// The height of an hour on the time grid: prefs.json's, as the GPUI
    /// app keeps it, held to the heights the grid zooms between.
    pub fn hour_h(&self) -> f32 {
        cal::hour_h_kept(self.m.read().prefs.calendar_hour_h)
    }

    /// Ctrl+Shift+. and Ctrl+Shift+, (the GPUI app's, kloq's keys): the
    /// hours a step taller or shorter, or with 0 back to the height they
    /// come with, the time at the grid's top staying there; kept as a
    /// setting is.
    pub(super) fn zoom_hours(&mut self, to: Option<bool>, tx: &mut Tx) {
        let now = self.hour_h();
        let to = to.map_or(cal::HOUR_H, |taller| cal::hour_h_step(now, taller));
        if to == now {
            return;
        }
        self.m.write().prefs.calendar_hour_h = Some(to);
        self.prefs_changed();
        if let Some(pos) = self.scroll_pos(crate::scrollbar::Surface::CalendarGrid) {
            self.ui.scrollbars.stop(crate::scrollbar::Surface::CalendarGrid);
            tx.scroll_to_instant(BODY, 0.0, pos.offset[1] * to / now);
        }
    }

    /// The minute's tick (its timer): the now line moves to the clock.
    pub fn tick_calendar_clock(&mut self) -> bool {
        // A timer an earlier tick replaced is no tick.
        if self.ui.cal.next_tick.is_some_and(|next| next > self.ui.clock.now() + 0.001) {
            return false;
        }
        self.ui.cal.next_tick = None;
        self.set_calendar_clock()
    }

    /// The now line to the clock, and the next tick armed at the next
    /// minute while something drawn goes by it: the calendar, or the chat
    /// of a meeting, whose header says when it is and offers its Join.
    /// Whether the time moved.
    pub(crate) fn set_calendar_clock(&mut self) -> bool {
        let clock = self.ui.clock.now();
        let now = self.ui.cal.wall.now(clock);
        let changed = now != self.ui.cal.now;
        self.ui.cal.now = now;
        let shown = self.ui.shell.view == teams_model::AppView::Calendar || {
            let m = self.m.read();
            m.open_id(crate::state::Pane::Main).and_then(|id| m.sidebar.find(id)).is_some_and(|chat| chat.is_meeting())
        };
        if shown && self.ui.cal.next_tick.is_none() {
            let into_minute = f64::from(chrono::Timelike::second(&now)) + f64::from(chrono::Timelike::nanosecond(&now)) / 1e9;
            let at = clock + (60.0 - into_minute).max(0.5);
            self.ui.cal.next_tick = Some(at);
            self.ui.timers.arm(at, Timer::CalNow);
        }
        changed
    }

    /// Show `view` (the toolbar's segmented control): its days load, and
    /// a time grid opens on the morning.
    pub fn set_cal_view(&mut self, view: CalView) {
        if self.ui.cal.view == view {
            return;
        }
        self.ui.cal.view = view;
        self.ui.cal.focus = None;
        self.load_calendar();
        self.ui.cal.to_morning = view != CalView::Month;
    }

    /// The arrows: the previous or next day, week or month.
    pub fn cal_shift(&mut self, forward: bool) {
        let c = &mut self.ui.cal;
        c.focus = None;
        c.anchor = c.view.shift(c.anchor, forward);
        if c.view != CalView::Month {
            c.mini_month = None;
        }
        self.load_calendar();
    }

    /// Open the grid on `day` (Today, or a day of the sidebar's month).
    pub fn cal_go_to(&mut self, day: NaiveDate) {
        self.ui.cal.focus = None;
        self.ui.cal.anchor = day;
        self.ui.cal.mini_month = None;
        if self.ui.shell.view != teams_model::AppView::Calendar {
            // (Showing it loads the day.)
            self.ui.cal.seen_on = None;
            return self.show_view(teams_model::AppView::Calendar);
        }
        self.load_calendar();
    }

    /// A Calendar notice opened from the Activity feed (the GPUI app's
    /// `open_meeting_notice`): the grid goes to the meeting's day, fetched
    /// afresh so an invite that arrived since the last load is drawn, on
    /// the morning, and the meeting's dialog opens once Graph has read it,
    /// as the web client's deep link does. A notice naming no meeting
    /// shows the calendar.
    pub fn open_meeting_notice(&mut self, meeting: Option<MeetingRef>) {
        let Some(m) = meeting else { return self.show_view(teams_model::AppView::Calendar) };
        self.leave_settings();
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            let event = self.m.read().calendar.own.iter().find(|e| e.id == m.event_id).cloned();
            if let Some(event) = event && let Some(at) = event.start {
                self.cal_go_to(at.date_naive());
                return self.open_event(event);
            }
            return self.show_view(teams_model::AppView::Calendar);
        }
        let day = m.start.map(|t| t.with_timezone(&Local).date_naive()).unwrap_or_else(|| self.ui.cal.today());
        self.cal_go_to(day);
        if self.ui.cal.view != CalView::Month {
            self.ui.cal.to_morning = true;
        }
        let id = m.event_id;
        let asked = id.clone();
        self.ui.cal.notice = Some(id.clone());
        self.svc.spawn(move |client| async move { client.graph_event(&id).await }, move |s: &mut Teams, result, _| s.on_meeting_notice_event(&asked, result));
    }

    /// The event a Calendar notice names (`asked`), read: its dialog opens,
    /// unless another notice was opened since or the calendar was left.
    pub fn on_meeting_notice_event(&mut self, asked: &str, result: anyhow::Result<GraphEvent>) -> bool {
        if self.ui.cal.notice.as_deref() != Some(asked) || self.ui.shell.view != teams_model::AppView::Calendar || self.ui.settings.page.is_some() {
            return false;
        }
        self.ui.cal.notice = None;
        match result {
            Ok(event) => {
                self.open_event(build_event_from_graph(event, None));
                true
            }
            Err(e) => {
                log::warn!("a meeting notice's event wasn't read (the calendar shows its day): {e:#}");
                false
            }
        }
    }

    /// The sidebar's month walks without moving the grid.
    pub fn cal_mini_shift(&mut self, forward: bool) {
        let c = &mut self.ui.cal;
        let current = c.mini_month.unwrap_or_else(|| chrono::Datelike::with_day(&c.anchor, 1).unwrap_or(c.anchor));
        c.mini_month = Some(cal::shift_month(current, forward));
    }

    /// The events drawn: the user's and the shared calendars' merged, and
    /// the organizers' pictures asked for.
    pub fn merge_events(&mut self) {
        let pics: Vec<crate::media::Pic> = {
            let mut m = self.m.write();
            let m = &mut *m;
            let c = &mut m.calendar;
            c.events = cal::merge_events(&c.own, &c.shared);
            #[cfg(target_arch = "wasm32")]
            if !self.svc.online() {
                c.events.retain(|e| e.calendar_id.as_ref().is_none_or(|id| m.prefs.shown_calendars.contains(id)));
            }
            let organizers: HashSet<&str> = m.calendar.events.iter().filter(|e| !e.all_day && !e.organizer.is_empty()).map(|e| e.organizer.as_str()).collect();
            let ids = organizers.into_iter().filter_map(|name| Some((name.to_owned(), m.person_named(name)?.to_owned()))).collect();
            m.calendar.organizer_ids = ids;
            m.calendar.organizer_ids.values().map(|id| crate::media::Pic::Avatar(id.clone())).collect()
        };
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(crate::media::Region::Calendar, pics);
    }

    /// Show or hide shared calendar `id` (the Calendars menu), kept as a
    /// setting is (the GPUI app's saves prefs.json): what is held is
    /// dropped and the days shown load again.
    pub fn toggle_calendar(&mut self, id: &str) {
        let Some(c) = self.m.read().calendar.calendars.iter().find(|c| c.id == id).cloned() else { return };
        if c.is_default_calendar {
            return;
        }
        cal::toggle_shown(&mut self.m.write().prefs.shown_calendars, &c);
        self.prefs_changed();
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.merge_events();
        }
        self.calendar_changed();
    }

    /// The events of `day`, by start.
    pub fn events_on(&self, day: NaiveDate) -> Vec<EventVm> {
        cal::events_on(&self.m.read().calendar.events, day).into_iter().cloned().collect()
    }

    /// Whether an event is the user's to stretch, move or delete.
    pub fn event_is_ours(&self, e: &EventVm) -> bool {
        cal::event_is_ours(e, &self.m.read().calendar.calendars, &self.m.read().me.name)
    }

    /// Fetch an event's attendees and full body from Graph, one request
    /// at a time; what was read before is drawn until it is in.
    pub fn ensure_event_detail(&mut self, id: &str) {
        if !self.m.write().calendar.details_asked.insert(id.to_owned()) {
            return;
        }
        let key = id.to_owned();
        let request = key.clone();
        self.svc.spawn(move |client| async move { client.graph_event(&request).await }, move |s: &mut Teams, result, _| {
            if result.is_err() {
                s.m.write().calendar.details_asked.remove(&key);
            }
            s.on_event_detail(result)
        });
    }

    /// An event's details came.
    pub fn on_event_detail(&mut self, result: anyhow::Result<GraphEvent>) -> bool {
        match result {
            Ok(detail) => {
                self.m.write().calendar.details_asked.remove(&detail.id);
                self.m.write().calendar.details.insert(detail.id.clone(), detail);
                true
            }
            Err(e) => {
                log::warn!("event detail: {e:#}");
                true
            }
        }
    }
}

/// The calendar view under the top bar: the month grid, or the time grid
/// of its day columns.
pub fn view(s: &Teams, cx: &mut Cx<Teams>) -> El {
    let (start, _) = s.ui.cal.range();
    match s.ui.cal.view {
        CalView::Month => month::view(s, start, cx),
        view => grid::view(s, start, view.columns(), cx),
    }
}

#[cfg(test)]
mod tests {
    use super::opening_hour;

    #[test]
    fn a_time_grid_opens_on_the_working_day() {
        // Nothing timed: from 8.
        assert_eq!(opening_hour(&[], Some(10.0), 8.0), 8.0);
        // From the first meeting where the view holds the day to its last.
        let week = [(9.0, 9.25), (10.0, 11.0), (16.0, 17.5)];
        assert_eq!(opening_hour(&week, Some(10.3), 8.5), 9.0);
        // A short view late in the day: now a third of the way down, the
        // view ending by the last meeting.
        assert_eq!(opening_hour(&week, Some(15.0), 4.0), 13.0);
        assert_eq!(opening_hour(&week, Some(17.0), 4.0), 13.0, "ending by 5:30");
        // Another week, or an evening: from its first meeting.
        assert_eq!(opening_hour(&week, None, 4.0), 9.0);
        assert_eq!(opening_hour(&week, Some(20.0), 4.0), 9.0);
        // Never from the middle of a meeting that edge would cut through.
        assert_eq!(opening_hour(&[(8.0, 9.0), (12.5, 14.0), (16.0, 18.0)], Some(15.2), 4.0), 12.5);
    }
}
