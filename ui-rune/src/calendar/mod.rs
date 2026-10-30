//! The calendar, as the GPUI app's (`src/ui/app/calendar.rs`): the Day,
//! Work week, Week and Month views of the user's calendar and the shared
//! ones ticked in the Calendars menu, the arrows and Today, the time grid
//! with its now line on the poll clock and the hours outside the working
//! week hatched, the all-day band, the events' cards, their flyout, dialog
//! and menu, and the gestures on the grid. What it changes on the service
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

mod card;
pub mod event;
mod fetch;
mod grid;
mod hatch;
mod month;
pub mod toolbar;

use std::collections::{HashMap, HashSet};

use chrono::{Duration, Local, NaiveDate, NaiveDateTime, Utc};
use rune::{Cx, El, Tx};
use teams_core::api::models::{GraphCalendar, GraphEvent, WorkingHours};
use teams_model::EventVm;
use teams_model::activity::MeetingRef;
use teams_model::calendar::{self as cal, CalCache, CalDrag, CalView};
use teams_model::vm::build_event_from_graph;

pub use event::{CalendarsMenu, EventFlyout, EventMenu, EventModal};
pub use fetch::Fetched;

use crate::state::Teams;
use crate::timers::Timer;

/// Text at `size` and `weight` on GPUI's default line height (the golden
/// ratio times the size), as the GPUI app's calendar sets its text.
pub(crate) const fn ts(size: f32, weight: f32) -> rune::TextStyle {
    rune::TextStyle::new(size, weight).lh(size * 1.618_034)
}

/// Where one of the calendar's menus hangs: from a point (a secondary
/// press), or under the control keyed so.
pub(crate) enum MenuAt {
    Point(f32, f32),
    Below(String),
}

/// One of the calendar's menus (the Calendars menu, an event's, the New
/// event form's pickers): `panel`, keyed `key`, hanging `at`, over a
/// transparent backdrop that takes Escape and closes with `close` on a
/// press of either button off it. As rune_kit::Menu shows its surface
/// (`menu_anchor`, crate-private): there the next frame, no entrance, and
/// a quarter second's fade on the way out. Our menus stay ours on the
/// Kit's tokens (the user's decision; `docs/app.md`'s Rune gaps).
pub(crate) fn menu_layer(key: &str, at: MenuAt, panel: El, close: fn(&mut Teams)) -> El {
    use rune::{Align, Drag, Effect, Phase, Side, Spring, SpringPair, Transition};
    let fade = Transition { insertion: Effect::IDENTITY, removal: Effect::opacity(0.0), springs: SpringPair::new(Spring::NONE, Spring::new(0.25, 0.0)), ..Transition::identity() };
    let mut backdrop = rune::col()
        .key(format!("{key}-backdrop"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(fade)
        .modal(false, close)
        .on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                close(s);
            }
        })
        .on_secondary_press(move |s: &mut Teams, _, _| close(s));
    let (anchor, gap) = match at {
        MenuAt::Point(x, y) => {
            let point = format!("{key}-point");
            backdrop = backdrop.child(rune::el().key(point.clone()).absolute(x, y).size(0.0, 0.0));
            (point, 0.0)
        }
        MenuAt::Below(key) => (key, 4.0),
    };
    // A press on the panel itself (its padding) is its own.
    backdrop.child(panel.key(key).on_press(|_: &mut Teams| {}).anchored_fit(anchor, Side::Bottom, Align::Start, gap))
}

/// How strongly today's column is tinted in the accent (its header cell
/// twice this), as the GPUI app's.
pub(crate) const TODAY_TINT: f32 = 0.07;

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
    /// The event whose answer is on its way.
    pub responding: Option<String>,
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

/// Where the last press on an event landed: the key of what was pressed,
/// and the point in it, which its flyout hangs beside.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub key: String,
    pub x: f32,
    pub y: f32,
}

/// The calendar's own state in the window.
pub struct CalUi {
    pub view: CalView,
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
    /// Where one of the user's events was picked up, in the columns' row,
    /// and a column's width: the carry follows the pointer from there.
    pub grab: Option<(f32, f32, f32)>,
    /// The time grid opens on the morning at the next poll.
    pub to_morning: bool,
    pub wall: Wall,
    /// The time as of the last minute's tick: the now line, today.
    pub now: NaiveDateTime,
    /// When the minute's tick is due on the poll clock, when armed.
    pub next_tick: Option<f64>,
}

impl Default for CalUi {
    fn default() -> CalUi {
        let wall = Wall::fixture();
        let now = wall.now(0.0);
        CalUi {
            view: CalView::WorkWeek,
            anchor: now.date(),
            mini_month: None,
            allday_expanded: false,
            drag: None,
            just_dragged: false,
            press: None,
            grab: None,
            to_morning: false,
            wall,
            now,
            next_tick: None,
        }
    }
}

impl CalUi {
    /// The calendar on the system's clock, opening on today.
    pub fn system() -> CalUi {
        let wall = Wall::System;
        let now = wall.now(0.0);
        CalUi { wall, now, anchor: now.date(), ..CalUi::default() }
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
    /// set and kept moving.
    pub(crate) fn calendar_shown(&mut self) {
        if self.ui.cal.view != CalView::Month {
            self.ui.cal.to_morning = true;
        }
        self.set_calendar_clock();
    }

    /// The poll's part: scroll a time grid just shown to the morning, once
    /// it is laid out. Whether anything changed.
    pub fn calendar_poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        if std::mem::take(&mut self.ui.cal.to_morning) {
            tx.scroll_to_instant(BODY, 0.0, cal::MORNING_HOUR * cal::HOUR_H);
            changed = true;
        }
        // A new event's day preview opens on the hour before its start.
        if let Some(y) = self.ui.new_event.preview_to.take() {
            tx.scroll_to_instant(crate::new_event::PREVIEW, 0.0, y);
            changed = true;
        }
        changed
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
    /// minute while the calendar shows. Whether the time moved.
    pub(crate) fn set_calendar_clock(&mut self) -> bool {
        let clock = self.ui.clock.now();
        let now = self.ui.cal.wall.now(clock);
        let changed = now != self.ui.cal.now;
        self.ui.cal.now = now;
        if self.ui.shell.view == teams_model::AppView::Calendar && self.ui.cal.next_tick.is_none() {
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
        self.load_calendar();
        self.ui.cal.to_morning = view != CalView::Month;
    }

    /// The arrows: the previous or next day, week or month.
    pub fn cal_shift(&mut self, forward: bool) {
        let c = &mut self.ui.cal;
        c.anchor = c.view.shift(c.anchor, forward);
        if c.view != CalView::Month {
            c.mini_month = None;
        }
        self.load_calendar();
    }

    /// Open the grid on `day` (Today, or a day of the sidebar's month).
    pub fn cal_go_to(&mut self, day: NaiveDate) {
        self.ui.cal.anchor = day;
        self.ui.cal.mini_month = None;
        if self.ui.shell.view != teams_model::AppView::Calendar {
            self.show_view(teams_model::AppView::Calendar);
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
        let day = m.start.map(|t| t.with_timezone(&Local).date_naive()).unwrap_or_else(|| self.ui.cal.today());
        self.cal_go_to(day);
        if self.ui.cal.view != CalView::Month {
            self.ui.cal.to_morning = true;
        }
        let id = m.event_id;
        self.svc.spawn(move |client| async move { client.graph_event(&id).await }, |s: &mut Teams, result, _| s.on_meeting_notice_event(result));
    }

    /// The event a Calendar notice names, read: its dialog opens.
    pub fn on_meeting_notice_event(&mut self, result: anyhow::Result<GraphEvent>) -> bool {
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
            let names = &m.sidebar.names;
            let organizers: HashSet<&str> = c.events.iter().filter(|e| !e.all_day && !e.organizer.is_empty()).map(|e| e.organizer.as_str()).collect();
            c.organizer_ids = names.iter().filter(|(_, n)| organizers.contains(n.as_str())).map(|(id, n)| (n.clone(), id.clone())).collect();
            c.organizer_ids.values().map(|id| crate::media::Pic::Avatar(id.clone())).collect()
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

    /// Fetch an event's attendees and full body from Graph, once.
    pub fn ensure_event_detail(&mut self, id: &str) {
        if self.m.read().calendar.details.contains_key(id) || !self.m.write().calendar.details_asked.insert(id.to_owned()) {
            return;
        }
        let key = id.to_owned();
        self.svc.spawn(move |client| async move { client.graph_event(&key).await }, |s: &mut Teams, result, _| s.on_event_detail(result));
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
                false
            }
        }
    }
}

/// The calendar view under the top bar: the month grid, or the time grid
/// of its day columns.
pub fn view(s: &Teams, cx: &mut Cx<Teams>) -> El {
    let (start, _) = s.ui.cal.range();
    match s.ui.cal.view {
        CalView::Month => month::view(s, start),
        view => grid::view(s, start, view.columns(), cx),
    }
}
