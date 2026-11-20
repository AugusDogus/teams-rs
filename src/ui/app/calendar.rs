use super::*;

impl AppRoot {
    /// The inclusive-start / exclusive-end dates of the currently visible period.
    pub(super) fn cal_range(&self) -> (chrono::NaiveDate, chrono::NaiveDate) {
        Self::range_for(self.cal_view, self.cal_anchor)
    }

    /// The dates `view` shows around `anchor`.
    fn range_for(view: CalView, anchor: chrono::NaiveDate) -> (chrono::NaiveDate, chrono::NaiveDate) {
        use chrono::{Datelike, Duration};
        let a = anchor;
        match view {
            CalView::Day => (a, a + Duration::days(1)),
            CalView::ThreeDays => (a, a + Duration::days(3)),
            CalView::WorkWeek => {
                let monday = a - Duration::days(a.weekday().num_days_from_monday() as i64);
                (monday, monday + Duration::days(5))
            }
            CalView::Week => {
                let sunday = a - Duration::days(a.weekday().num_days_from_sunday() as i64);
                (sunday, sunday + Duration::days(7))
            }
            CalView::Month => {
                let first = a.with_day(1).unwrap_or(a);
                // Grid starts on the Sunday on/before the 1st and spans 6 weeks.
                let grid_start =
                    first - Duration::days(first.weekday().num_days_from_sunday() as i64);
                (grid_start, grid_start + Duration::days(42))
            }
        }
    }

    /// Where the arrows take `anchor` in `view`: a day, a week, or about a
    /// month (the 15th to the 15th).
    fn shifted_anchor(view: CalView, anchor: chrono::NaiveDate, forward: bool) -> chrono::NaiveDate {
        use chrono::{Datelike, Duration};
        let step = match view {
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

    /// Draw the range on screen and fetch it fresh. A range seen before is
    /// drawn at once from what it held then, and the fetch replaces it
    /// when in; the range already on screen keeps what it shows (an edit
    /// just made there is newer than any copy).
    pub(super) fn load_calendar(&mut self, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.cal_work_asked, true) {
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.working_hours().await }, |this, result, cx| match result {
                Ok(hours) => {
                    this.cal_work = Some(hours);
                    cx.notify();
                }
                Err(e) => log::warn!("calendar: the working hours: {e:#}"),
            });
        }
        let range = self.cal_range();
        if self.cal_shown != Some(range) {
            self.cal_shown = Some(range);
            if let Some((own, shared)) = self.held_events(range) {
                self.own_events = own;
                self.shared_events = shared;
                self.merge_events(cx);
            }
        }
        self.fetch_calendar(range, Ahead::Both, cx);
    }

    /// What the cache holds for `range`: its own fetch, or failing that
    /// whatever held ranges overlap it (a work week's days within a week,
    /// a week within a month), each event once.
    fn held_events(&self, range: (chrono::NaiveDate, chrono::NaiveDate)) -> Option<(Vec<EventVm>, Vec<EventVm>)> {
        if let Some(held) = self.cal_cache.get(&range) {
            return Some((held.own.clone(), held.shared.clone()));
        }
        let overlapping: Vec<&CalRange> = self.cal_cache.iter().filter(|(k, _)| k.0 < range.1 && range.0 < k.1).map(|(_, held)| held).collect();
        if overlapping.is_empty() {
            return None;
        }
        let once = |events: Vec<&EventVm>| {
            let mut seen = HashSet::new();
            events.into_iter().filter(|e| seen.insert(e.id.clone())).cloned().collect::<Vec<_>>()
        };
        Some((once(overlapping.iter().flat_map(|h| &h.own).collect()), once(overlapping.iter().flat_map(|h| &h.shared).collect())))
    }

    /// The calendar was changed here (an event made, moved or deleted, the
    /// calendars shown) or a new invite came: every range held may be
    /// stale, so they are dropped and the one on screen fetched.
    pub(super) fn calendar_changed(&mut self, cx: &mut Context<Self>) {
        self.cal_cache.clear();
        self.load_calendar(cx);
    }

    /// Fetch a range's events, the user's own calendar and the shared ones
    /// together (so the grid takes both at once rather than the shared ones
    /// landing seconds after), into the cache, and onto the grid if it is
    /// the range on screen; then the ranges `ahead` names (see
    /// `fetch_ahead`). Only a whole fetch is held: one whose calendars did
    /// not all answer is drawn when the range has nothing better.
    fn fetch_calendar(&mut self, range: (chrono::NaiveDate, chrono::NaiveDate), ahead: Ahead, cx: &mut Context<Self>) {
        // The range's days are local: ask from local midnight (as the
        // official client does), not UTC midnight, which is the evening
        // before here and would miss the last evening of the range.
        let local_midnight = |d: chrono::NaiveDate| {
            let midnight = d.and_time(chrono::NaiveTime::MIN);
            midnight
                .and_local_timezone(chrono::Local)
                .single()
                .map(|t| t.with_timezone(&chrono::Utc))
                .unwrap_or_else(|| midnight.and_utc())
                .to_rfc3339()
        };
        let (start, end) = (local_midnight(range.0), local_midnight(range.1));
        self.cal_load_gen = self.cal_load_gen.wrapping_add(1);
        let gen = self.cal_load_gen;
        let client = self.client.clone();
        let known = (!self.graph_calendars.is_empty()).then(|| self.graph_calendars.clone());
        // Every calendar other than the default one is drawn only once
        // ticked (see `calendar_shown`).
        let shown = self.prefs.shown_calendars.clone();
        self.spawn_api(
            cx,
            async move {
                let shared = async {
                    let (cals, listed) = match known {
                        Some(cals) => (cals, None),
                        None => match client.graph_calendars().await {
                            Ok(cals) => (cals.clone(), Some(cals)),
                            Err(e) => {
                                log::warn!("graph calendars: {e:#}");
                                (Vec::new(), None)
                            }
                        },
                    };
                    let fetches = cals.into_iter().filter(|c| !c.is_default_calendar && shown.contains(&c.id)).map(|cal| {
                        let client = client.clone();
                        let (start, end) = (start.clone(), end.clone());
                        async move {
                            match client.graph_calendar_view(&cal.id, &start, &end).await {
                                Ok(events) => Some(events.into_iter().map(|e| build_event_from_graph(e, Some(&cal))).collect::<Vec<_>>()),
                                Err(e) => {
                                    log::warn!("calendar {}: {e:#}", cal.name);
                                    None
                                }
                            }
                        }
                    });
                    let answers = futures::future::join_all(fetches).await;
                    let whole = answers.iter().all(Option::is_some);
                    (answers.into_iter().flatten().flatten().collect::<Vec<_>>(), whole, listed)
                };
                let (own, (shared, whole, listed)) = futures::join!(client.list_calendar(&start, &end), shared);
                Ok::<_, anyhow::Error>((own, shared, whole, listed))
            },
            move |this, result, cx| {
                let Ok((own, shared, whole, listed)) = result else { return };
                if let Some(cals) = listed.filter(|_| this.graph_calendars.is_empty()) {
                    this.graph_calendars = cals;
                }
                // The user's own calendar unread, the range keeps what it
                // had: nothing is cached or drawn from half a fetch.
                let own: Vec<EventVm> = match own {
                    Ok(events) => events.into_iter().map(build_event).collect(),
                    Err(e) => {
                        log::warn!("calendar: {e:#}");
                        return;
                    }
                };
                let held = this.cal_cache.get(&range);
                // A fetch of this range begun later is already in.
                if held.is_some_and(|held| held.gen > gen) {
                    return;
                }
                let draw = this.cal_shown == Some(range) && (whole || held.is_none());
                if whole {
                    this.cal_cache.insert(range, CalRange { gen, own: own.clone(), shared: shared.clone() });
                }
                if draw {
                    this.own_events = own;
                    this.shared_events = shared;
                    this.merge_events(cx);
                }
                // Exchange answers only a few requests at once for a
                // mailbox (429 MailboxConcurrency past that), so nothing
                // more is asked after one that wasn't answered whole.
                if whole {
                    this.fetch_ahead(ahead, cx);
                }
            },
        );
    }

    /// Fetch, one after the other so the mailbox is never asked too much
    /// at once, the ranges the arrows lead to that aren't held: the next
    /// one, then the one before. A step either way is then drawn at once.
    fn fetch_ahead(&mut self, ahead: Ahead, cx: &mut Context<Self>) {
        let steps: &[bool] = match ahead {
            Ahead::Both => &[true, false],
            Ahead::Back => &[false],
            Ahead::Done => &[],
        };
        for (i, &forward) in steps.iter().enumerate() {
            let range = Self::range_for(self.cal_view, Self::shifted_anchor(self.cal_view, self.cal_anchor, forward));
            if !self.cal_cache.contains_key(&range) {
                let rest = if i + 1 < steps.len() { Ahead::Back } else { Ahead::Done };
                self.fetch_calendar(range, rest, cx);
                return;
            }
        }
    }

    /// Whether a Graph calendar is drawn: the default one always; every
    /// other one (holidays, birthdays, a department's, a colleague's shared
    /// calendar) only once ticked in the "Calendars" menu. Graph has no
    /// "selected in Outlook" flag to inherit, and a colleague's shared
    /// calendar drawn by default buries your own.
    pub(super) fn calendar_shown(&self, c: &crate::api::models::GraphCalendar) -> bool {
        c.is_default_calendar || self.prefs.shown_calendars.contains(&c.id)
    }

    pub(super) fn merge_events(&mut self, cx: &mut Context<Self>) {
        let mut events: Vec<EventVm> = self.own_events.to_vec();
        // A shared calendar can hold the same meeting we were invited to;
        // don't draw it twice.
        let extra: Vec<EventVm> = self
            .shared_events
            .iter()
            .filter(|s| !self.own_events.iter().any(|o| o.id == s.id))
            .cloned()
            .collect();
        events.extend(extra);
        // (A test copy's look at the all-day row, on a calendar that has
        // no all-day events to show: two stand-ins this week, one of them
        // two days long. See `cal_debug`.)
        if cal_debug("TEAMS_DEBUG_CAL_ALLDAY") {
            use chrono::Datelike as _;
            let today = cal_now().date_naive();
            let monday = today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday()));
            let midnight = |day: chrono::NaiveDate| day.and_hms_opt(0, 0, 0).and_then(|at| at.and_local_timezone(chrono::Local).single());
            for (ix, (name, from, days)) in [("Conference", 1, 2), ("Office closed", 4, 1)].into_iter().enumerate() {
                let first = monday + chrono::Duration::days(from);
                events.push(EventVm {
                    id: format!("\u{0}allday-{ix}"),
                    subject: name.into(),
                    start: midnight(first),
                    end: midnight(first + chrono::Duration::days(days)),
                    all_day: true,
                    response: Some("Accepted".into()),
                    ..Default::default()
                });
            }
        }
        events.sort_by_key(|e| e.start);
        self.events = events;
        self.debug_open_event(cx);
        cx.notify();
    }

    /// Dev hook: `TEAMS_DEBUG_EVENT=<words>` opens, once, the first event
    /// whose title has them, in a test copy (for a screenshot of an
    /// event's details, which otherwise take a click).
    fn debug_open_event(&mut self, cx: &mut Context<Self>) {
        static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if crate::store::persists() || OPENED.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        // (Underscores stand for spaces.)
        let Ok(words) = std::env::var("TEAMS_DEBUG_EVENT").map(|words| words.replace('_', " ")) else { return };
        if let Some(e) = self.events.iter().find(|e| e.subject.contains(&words)).cloned() {
            OPENED.store(true, std::sync::atomic::Ordering::Relaxed);
            self.open_event(e, cx);
        }
    }

    pub(super) fn toggle_calendar(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(c) = self.graph_calendars.iter().find(|c| c.id == id).cloned() else { return };
        let shown = self.calendar_shown(&c);
        self.prefs.shown_calendars.retain(|x| *x != id);
        if !shown {
            self.prefs.shown_calendars.push(id);
        }
        self.prefs.save();
        self.calendar_changed(cx);
    }

    /// Fetch an event's attendees and full body from Graph, once.
    pub(super) fn ensure_event_detail(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.event_details.contains_key(id) || !self.event_details_pending.insert(id.to_string()) {
            return;
        }
        let client = self.client.clone();
        let key = id.to_string();
        self.spawn_api(cx, async move { client.graph_event(&key).await }, |this, result, cx| match result {
            Ok(detail) => {
                this.event_details_pending.remove(&detail.id);
                this.event_details.insert(detail.id.clone(), detail);
                cx.notify();
            }
            Err(e) => log::warn!("event detail: {e:#}"),
        });
    }

    pub(super) fn cal_shift(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.cal_anchor = Self::shifted_anchor(self.cal_view, self.cal_anchor, forward);
        if self.cal_view != CalView::Month {
            self.cal_mini_month = None;
        }
        self.load_calendar(cx);
        cx.notify();
    }

    pub(in crate::ui) fn show_calendar(&mut self, cx: &mut Context<Self>) {
        self.note_prev_view(AppView::Calendar);
        self.transcript_leaving();
        self.view = AppView::Calendar;
        // The composer leaves with the chat view: keep the keyboard alive
        // by moving focus to the window itself.
        chat!(self).composer_focus_pending = true;
        self.scroll_cal_to_morning(cx);
        cx.notify();
    }

    /// The "Calendars" menu: tick which Graph calendars are drawn.
    /// Open the grid on a day (the week or month with it).
    pub(in crate::ui) fn cal_go_to(&mut self, day: chrono::NaiveDate, cx: &mut Context<Self>) {
        self.cal_anchor = day;
        self.cal_mini_month = None;
        self.view = AppView::Calendar;
        self.load_calendar(cx);
        cx.notify();
    }

    /// The sidebar's month walks without moving the grid.
    pub(in crate::ui) fn cal_mini_shift(&mut self, forward: bool, cx: &mut Context<Self>) {
        use chrono::Datelike as _;
        let current = self.cal_mini_month.unwrap_or_else(|| self.cal_anchor.with_day(1).unwrap_or(self.cal_anchor));
        self.cal_mini_month = Some(super::new_event::shift_month(current, forward));
        cx.notify();
    }

    pub(super) fn mini_month(&self) -> crate::ui::sidebar::MiniMonth {
        use chrono::Datelike as _;
        let (range_start, range_end) = self.cal_range();
        crate::ui::sidebar::MiniMonth {
            month: self.cal_mini_month.unwrap_or_else(|| self.cal_anchor.with_day(1).unwrap_or(self.cal_anchor)),
            today: chrono::Local::now().date_naive(),
            range_start,
            range_end,
            open: true,
        }
    }

    /// The calendar's agenda pane shown or put away (the week then has the
    /// window's width), and kept that way.
    /// How many conflicts the days shown hold: groups of meetings that
    /// share a time (two meetings at once are one conflict).
    pub(super) fn cal_conflicts(&self) -> usize {
        let (first, last) = self.cal_range();
        first.iter_days().take_while(|day| *day < last).map(|day| self.day_conflicts(day)).sum()
    }

    /// The conflicts one day holds.
    fn day_conflicts(&self, day: chrono::NaiveDate) -> usize {
        let mut timed: Vec<(chrono::DateTime<chrono::Local>, chrono::DateTime<chrono::Local>)> =
            self.events_on(day).into_iter().filter(|e| !e.all_day && !e.cancelled).filter_map(|e| e.start.zip(e.end)).collect();
        timed.sort();
        let (mut groups, mut size, mut until) = (0, 0, None);
        for (start, end) in timed {
            match until {
                Some(busy) if start < busy => {
                    size += 1;
                    until = Some(busy.max(end));
                }
                _ => {
                    groups += usize::from(size > 1);
                    size = 1;
                    until = Some(end);
                }
            }
        }
        groups + usize::from(size > 1)
    }

    pub(in crate::ui) fn toggle_calendar_agenda(&mut self, cx: &mut Context<Self>) {
        self.prefs.calendar_agenda_open = !self.prefs.calendar_agenda_open;
        self.prefs.save();
        cx.notify();
    }

    // ---- Gestures on the time grid ----

    /// The minute of the day under `y` in a day column, to the quarter hour.
    fn minute_at(zone: &gpui::Bounds<Pixels>, y: Pixels) -> i64 {
        Self::minute_at_step(zone, y, DRAG_STEP)
    }

    /// The minute of the day under `y` in a day column, to the nearest
    /// `step` minutes.
    fn minute_at_step(zone: &gpui::Bounds<Pixels>, y: Pixels, step: i64) -> i64 {
        let minutes = f32::from(y - zone.origin.y) / hour_h() * 60.;
        snap_minutes(minutes, step).clamp(0, 24 * 60)
    }

    /// A press on empty time starts blocking out a window from there.
    /// (A second press there, a double click, opens the New event dialog
    /// on the half hour under the pointer, as kloq's does; a single click
    /// that draws nothing only gives the calendar the keyboard.)
    fn begin_cal_create(&mut self, col: usize, day: chrono::NaiveDate, y: Pixels, double: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(zone) = self.cal_col_zones.get(col).and_then(|z| z.get()) else { return };
        let minute = Self::minute_at(&zone, y);
        // Not over an event: those take their own clicks. Judged by the
        // block as drawn, not the minutes it spans: a short meeting is drawn
        // at least 18 px tall, and a press in that extra height is on it.
        let offset = f32::from(y - zone.origin.y);
        let covered = self.events_on(day).iter().any(|e| {
            let (Some(s), Some(en)) = (e.start, e.end) else { return false };
            if e.all_day {
                return false;
            }
            let (s, en) = (s.naive_local(), en.naive_local());
            let top = minutes_into(day, s) as f32 / 60. * hour_h();
            let height = ((en - s).num_minutes().max(15) as f32 / 60. * hour_h()).max(18.0);
            offset >= top && offset < top + height
        });
        if covered {
            return;
        }
        let anchor = (minute / 15) * 15;
        if double {
            self.cal_drag = None;
            if let Some(start) = day.and_hms_opt((anchor / 60).min(23) as u32, (anchor % 60) as u32, 0) {
                self.open_quick_event((start, start + chrono::Duration::minutes(30)), None, window, cx);
            }
            return;
        }
        // (A press on empty time lets a focused event go.)
        self.cal_focus = None;
        self.cal_drag = Some(CalDrag::Create { col, day, anchor_min: anchor, cur_min: anchor });
        cx.notify();
    }

    /// A press on an edge of one of our events starts stretching it.
    pub(super) fn begin_cal_resize(&mut self, event: &EventVm, col: usize, top: bool, cx: &mut Context<Self>) {
        let (Some(start), Some(end)) = (event.start, event.end) else { return };
        let (start, end) = (start.naive_local(), end.naive_local());
        self.cal_drag = Some(CalDrag::Resize { event_id: event.id.clone(), col, top, start, end, original: (start, end) });
        cx.notify();
    }

    /// A press on the body of one of our events picks it up; it moves
    /// once the pointer does.
    pub(super) fn begin_cal_move(&mut self, event: &EventVm, col: usize, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(start), Some(end)) = (event.start, event.end) else { return };
        let Some(zone) = self.cal_col_zones.get(col).and_then(|z| z.get()) else { return };
        let (start, end) = (start.naive_local(), end.naive_local());
        // To the minute: the point grabbed stays under the pointer.
        let pressed = Self::minute_at_step(&zone, at.y, 1);
        let grab_min = pressed - (start - start.date().and_hms_opt(0, 0, 0).unwrap()).num_minutes();
        self.cal_drag = Some(CalDrag::Move { event_id: event.id.clone(), grab_min, press: at, start, end, original: (start, end), moved: false });
        cx.notify();
    }

    /// Where a small sheet about `start` opens beside that time on the
    /// grid: against its day column's edge, on the side with the room,
    /// level with it. None where the grid isn't showing that time (the
    /// month, another week) or has room on neither side.
    pub(super) fn cal_anchor_beside(&self, start: chrono::NaiveDateTime, sheet_w: f32) -> Option<(gpui::Point<Pixels>, gpui::Anchor)> {
        if self.view != AppView::Calendar || self.cal_view == CalView::Month {
            return None;
        }
        let (first, last) = self.cal_range();
        if !(first..last).contains(&start.date()) {
            return None;
        }
        let zone = self.cal_col_zones.get((start.date() - first).num_days() as usize).and_then(|z| z.get())?;
        let (left, right) = (f32::from(zone.origin.x), f32::from(zone.origin.x + zone.size.width));
        let grid_top = f32::from(self.cal_scroll.bounds().origin.y);
        let y = f32::from(zone.origin.y) + minutes_into(start.date(), start) as f32 / 60. * hour_h();
        let top = px(y.clamp(grid_top + 8., (self.window_h - 160.).max(grid_top + 8.)));
        let window_w = self.chat_area_w + self.strip_w() + self.sidebar_target_w();
        // (On the column's own line: the cards of the day beside it are
        // then under the sheet whole, not an edge of them beside it.)
        if right + sheet_w <= window_w - 8. {
            Some((gpui::point(px(right), top), gpui::Anchor::TopLeft))
        } else if left - sheet_w >= 8. {
            Some((gpui::point(px(left), top), gpui::Anchor::TopRight))
        } else {
            None
        }
    }

    /// Escape during a gesture: nothing is changed, and the event is back
    /// where it was.
    pub(super) fn cancel_cal_drag(&mut self, cx: &mut Context<Self>) -> bool {
        self.cal_drag_pointer = None;
        let cancelled = self.cal_drag.take().is_some();
        if cancelled {
            cx.notify();
        }
        cancelled
    }

    /// While a gesture is on and the pointer is near the grid's top or
    /// bottom edge, the grid scrolls under it (faster the nearer the
    /// edge), and the gesture follows; frames keep coming until it leaves
    /// the edge or ends.
    pub(super) fn cal_drag_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(_), Some((pos, fine))) = (&self.cal_drag, self.cal_drag_pointer) else { return };
        let grid = self.cal_scroll.bounds();
        let speed = edge_scroll_speed(f32::from(pos.y), f32::from(grid.origin.y), f32::from(grid.origin.y + grid.size.height));
        if speed == 0. {
            return;
        }
        let offset = self.cal_scroll.offset();
        let lowest = -f32::from(self.cal_scroll.max_offset().y);
        let y = (f32::from(offset.y) - speed).clamp(lowest, 0.);
        if y != f32::from(offset.y) {
            self.cal_scroll.set_offset(gpui::point(offset.x, px(y)));
            self.cal_drag_moved(pos, fine, cx);
            window.request_animation_frame();
        }
    }

    /// A key in the calendar with nothing else focused, as kloq binds
    /// them: `t` today, `d` `w` `m` the views (and `x` the work week), `a`
    /// the agenda, `c` a new event at the next hour, the arrows and Page
    /// Up and Down a period back or on. Whether the key was one of them.
    pub(super) fn cal_key(&mut self, ks: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        // `?` (Shift with it) opens the sheet of keys; Ctrl+Z takes the
        // last move or resize back, Ctrl+Shift+Z does it again.
        if ks.key_char.as_deref() == Some("?") || ks.key == "?" {
            self.cal_help = true;
            cx.notify();
            return true;
        }
        if m.control && !m.alt && ks.key == "z" {
            self.cal_undo_last(m.shift, cx);
            return true;
        }
        // Ctrl+Shift with comma and full stop: the hours shorter or taller
        // (kloq's keys), the time at the grid's top staying there.
        // (A shifted comma arrives as "<" with or without its Shift.)
        // (And with 0, back to the height it comes with.)
        if m.control && !m.alt && (matches!(ks.key.as_str(), "<" | ">" | ")") || (m.shift && matches!(ks.key.as_str(), "," | "." | "0"))) {
            let taller = matches!(ks.key.as_str(), "." | ">");
            let reset = matches!(ks.key.as_str(), "0" | ")");
            let now = hour_h();
            let at = HOUR_H_STEPS.iter().position(|step| *step >= now).unwrap_or(HOUR_H_STEPS.len() - 1);
            let to = if reset { HOUR_H } else { HOUR_H_STEPS[if taller { (at + 1).min(HOUR_H_STEPS.len() - 1) } else { at.saturating_sub(1) }] };
            if to != now {
                HOUR_H_NOW.store(to as u32, std::sync::atomic::Ordering::Relaxed);
                self.prefs.calendar_hour_h = to;
                self.prefs.save();
                let top = -f32::from(self.cal_scroll.offset().y);
                self.cal_scroll.set_offset(gpui::point(px(0.), px(-(top * to / now))));
                cx.notify();
            }
            return true;
        }
        // Ctrl+D on a focused event: the small sheet for another like it,
        // its name and time filled in, to change and save (nothing is
        // made until it is saved).
        if m.control && !m.alt && !m.shift && ks.key == "d" {
            let Some(event) = self.cal_focus.clone().and_then(|id| self.events.iter().find(|e| e.id == id).cloned()) else { return false };
            if let Some((start, end)) = event.start.zip(event.end).filter(|_| !event.all_day) {
                self.open_quick_event((start.naive_local(), end.naive_local()), None, window, cx);
                let title = shown_subject(&event).to_string();
                self.event_title_input.update(cx, |input, cx| input.set_value(title, window, cx));
            }
            return true;
        }
        // Alt with the arrows moves the focused event (a quarter hour, or
        // a day); with Shift its end alone, with Ctrl too its start.
        if m.alt && !m.platform && matches!(ks.key.as_str(), "up" | "down" | "left" | "right") {
            return self.cal_nudge(ks.key.as_str(), m.shift, m.control, cx);
        }
        if m.modified() {
            return false;
        }
        let key = ks.key.as_str();
        let view = |this: &mut Self, view: CalView, cx: &mut Context<Self>| {
            this.cal_view = view;
            this.cal_mini_month = None;
            this.load_calendar(cx);
            cx.notify();
        };
        match key {
            "t" => self.cal_go_to(chrono::Local::now().date_naive(), cx),
            "d" => view(self, CalView::Day, cx),
            "3" => view(self, CalView::ThreeDays, cx),
            "x" => view(self, CalView::WorkWeek, cx),
            "w" => view(self, CalView::Week, cx),
            "m" => view(self, CalView::Month, cx),
            "a" => self.toggle_calendar_agenda(cx),
            "g" | "/" => self.open_cal_find(window, cx),
            "n" => self.open_new_event(window, cx),
            "c" => {
                // The next hour on the day shown (today, when it is among them).
                use chrono::Timelike as _;
                let now = cal_now().naive_local();
                let (first, last) = self.cal_range();
                let day = if (first..last).contains(&now.date()) { now.date() } else { self.cal_anchor };
                let hour = (now.time().hour() + 1).min(23);
                if let Some(start) = day.and_hms_opt(hour, 0, 0) {
                    self.open_quick_event((start, start + chrono::Duration::minutes(30)), None, window, cx);
                }
            }
            // With an event focused the arrows walk between events (up
            // and down in time, left and right to the nearest in the days
            // beside it), Enter opens it and Escape lets it go; with none,
            // left and right page, and up or down take the first.
            "up" | "down" => self.cal_walk(key == "down", false, cx),
            "left" | "right" if self.cal_focus.is_some() => self.cal_walk(key == "right", true, cx),
            "enter" => match self.cal_focus.clone().and_then(|id| self.events.iter().find(|e| e.id == id).cloned()) {
                Some(event) => self.open_event(event, cx),
                None => return false,
            },
            "escape" if self.cal_focus.is_some() => {
                self.cal_focus = None;
                cx.notify();
            }
            "delete" | "backspace" => match self.cal_focus.clone().and_then(|id| self.events.iter().find(|e| e.id == id).cloned()) {
                Some(event) => self.cal_delete_key(event, cx),
                None => return false,
            },
            "left" | "pageup" => self.cal_shift(false, cx),
            "right" | "pagedown" => self.cal_shift(true, cx),
            _ => return false,
        }
        true
    }

    /// A day opened from the month: the Day view on it.
    fn open_day(&mut self, day: chrono::NaiveDate, cx: &mut Context<Self>) {
        self.cal_view = CalView::Day;
        self.cal_mini_month = None;
        self.cal_go_to(day, cx);
        self.scroll_cal_to_morning(cx);
    }

    /// The events the keyboard walks, in the order they come: each day of
    /// the days shown, its all-day ones first, then by start (cancelled
    /// ones left out).
    fn cal_walkable(&self) -> Vec<(chrono::NaiveDate, &EventVm)> {
        let (first, last) = self.cal_range();
        let mut seen = std::collections::HashSet::new();
        first
            .iter_days()
            .take_while(|day| *day < last)
            .flat_map(|day| self.events_on(day).into_iter().map(move |e| (day, e)))
            .filter(|(_, e)| !e.cancelled && seen.insert(e.id.clone()))
            .collect()
    }

    /// Move the keyboard's focus to another event: the next or the one
    /// before in time, or (`across`) the nearest in time on the next day
    /// that has one, that way. From nothing: what is on now or next
    /// today, else the first shown.
    fn cal_walk(&mut self, forward: bool, across: bool, cx: &mut Context<Self>) {
        use chrono::Timelike as _;
        let events = self.cal_walkable();
        let at = self.cal_focus.as_ref().and_then(|id| events.iter().position(|(_, e)| e.id == *id));
        let target = match at {
            None => {
                let now = cal_now();
                events.iter().position(|(_, e)| e.end.is_some_and(|end| end > now)).or((!events.is_empty()).then_some(0))
            }
            Some(at) if !across => if forward { (at + 1 < events.len()).then_some(at + 1) } else { at.checked_sub(1) },
            Some(at) => {
                let (day, from) = events[at];
                let minutes = |e: &EventVm| -> i64 { e.start.map_or(0, |s| i64::from(s.time().num_seconds_from_midnight()) / 60) };
                let beside = events.iter().map(|(d, _)| *d).filter(|d| if forward { *d > day } else { *d < day });
                let next_day = if forward { beside.min() } else { beside.max() };
                next_day.and_then(|next_day| {
                    events.iter().enumerate().filter(|(_, (d, _))| *d == next_day).min_by_key(|(_, (_, e))| (minutes(e) - minutes(from)).abs()).map(|(ix, _)| ix)
                })
            }
        };
        let Some((_, event)) = target.and_then(|ix| events.get(ix)) else { return };
        let (id, start, all_day) = (event.id.clone(), event.start, event.all_day);
        self.cal_focus = Some(id);
        // Into view, where the grid scrolls: a third of the way down.
        if self.cal_view != CalView::Month && !all_day {
            if let Some(start) = start {
                let y = start.time().num_seconds_from_midnight() as f32 / 3600. * hour_h();
                let view = f32::from(self.cal_scroll.bounds().size.height);
                let top = -f32::from(self.cal_scroll.offset().y);
                if view > 0. && (y < top + 24. || y > top + view - 72.) {
                    let lowest = f32::from(self.cal_scroll.max_offset().y);
                    self.cal_scroll.set_offset(gpui::point(px(0.), px(-(y - view / 3.).clamp(0., lowest.max(0.)))));
                }
            }
        }
        cx.notify();
    }

    /// The calendar's keys and gestures, and what a card's look means, in
    /// one sheet (`?`, or the calendar's menu).
    pub(super) fn render_cal_help(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let group = |title: &'static str, rows: &[(&'static str, &[&'static str])]| {
            let mut col = v_flex().gap(px(1.)).child(div().pb(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_tertiary).child(title.to_uppercase()));
            for (what, keys) in rows {
                col = col.child(
                    h_flex()
                        .h(px(23.))
                        .gap(px(12.))
                        .items_center()
                        .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(t.text).child(*what))
                        .child(h_flex().flex_none().gap(px(4.)).children(keys.iter().map(|key| key_cap(key, &t)))),
                );
            }
            col
        };
        let look = |mark: AnyElement, label: &'static str| h_flex().h(px(23.)).gap(px(10.)).items_center().child(div().w(px(22.)).flex().justify_center().child(mark)).child(div().text_size(px(13.)).text_color(t.text).child(label));
        let filled = crate::theme::mix(crate::theme::mix(t.canvas, t.text, 0.11), t.calendar_own(), 0.07);
        let left = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(18.))
            .child(group(
                "Go",
                &[
                    ("Open the calendar, from anywhere", &["Ctrl", "4"]),
                    ("Today", &["T"]),
                    ("Find a meeting or go to a date", &["G", "/"]),
                    ("Day, 3 days", &["D", "3"]),
                    ("Work week, week, month", &["X", "W", "M"]),
                    ("Hour height, 0 resets", &["Ctrl", "Shift", ",", ".", "0"]),
                    ("Previous / next period", &["PgUp", "PgDn"]),
                    ("The same, with no event focused", &["←", "→"]),
                    ("Show / hide agenda", &["A"]),
                    ("This sheet", &["?"]),
                ],
            ))
            .child(group(
                "Events",
                &[
                    ("Walk between events", &["↑", "↓", "←", "→"]),
                    ("Open the focused event", &["Enter"]),
                    ("Clear event focus", &["Esc"]),
                    ("Move it 15 minutes, or a day", &["Alt", "arrows"]),
                    ("Change its end", &["Alt", "Shift", "↑↓"]),
                    ("Change its start", &["Alt", "Shift", "Ctrl", "↑↓"]),
                    ("New event at the next hour", &["C"]),
                    ("New event, the whole dialog", &["N"]),
                    ("Save it: sheet, dialog", &["Enter", "Ctrl+Enter"]),
                    ("Delete or cancel it (asks again)", &["Del"]),
                    ("Make another like it", &["Ctrl", "D"]),
                    ("Undo, redo a move", &["Ctrl+Z", "Ctrl+Shift+Z"]),
                ],
            ));
        let right = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(18.))
            .child(group(
                "With the pointer",
                &[
                    ("Open an event", &["click"]),
                    ("New 30-minute event", &["double-click"]),
                    ("Draw a new event", &["drag"]),
                    ("Move an event of yours", &["drag"]),
                    ("Change its start or end", &["drag an edge"]),
                    ("Five-minute steps", &["Alt"]),
                    ("Cancel drag", &["Esc"]),
                    ("Open, cancel or delete", &["right-click"]),
                ],
            ))
            .child(
                v_flex()
                    .gap(px(1.))
                    .child(div().pb(px(4.)).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_tertiary).child("ON A CARD"))
                    .child(look(div().relative().w(px(20.)).h(px(12.)).rounded(px(3.)).overflow_hidden().bg(filled).child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(t.calendar_own())).into_any_element(), "Filled: you accepted, or it is yours"))
                    .child(look(h_flex().gap(px(3.)).items_center().child(div().w(px(12.)).h(px(12.)).rounded(px(3.)).border_1().border_color(crate::theme::mix(t.canvas, t.text, 0.24))).child(div().size(px(9.)).rounded_full().border_2().border_color(t.text)).into_any_element(), "Outlined with a ring: not answered"))
                    .child(look(icon("circle-help", 13., t.text).into_any_element(), "Outlined with a question: tentative"))
                    .child(look(icon("ban", 13., t.text_secondary).into_any_element(), "Outlined with a barred circle: declined"))
                    .child(look(div().w(px(20.)).h(px(12.)).rounded(px(3.)).bg(crate::theme::mix(t.canvas, filled, 0.35)).into_any_element(), "Muted: it has ended"))
                    .child(look(div().text_size(px(11.)).line_through().text_color(t.text_tertiary).child("Abc").into_any_element(), "Struck through: canceled"))
                    .child(look(div().h(px(14.)).px(px(4.)).flex().items_center().rounded(px(4.)).bg(t.accent).text_size(px(9.)).font_weight(FontWeight::SEMIBOLD).text_color(gpui::white()).child("Join").into_any_element(), "Join: on now, or starts within 5 minutes"))
                    .child(look(h_flex().gap(px(4.)).items_center().child(div().w(px(10.)).h(px(2.)).bg(t.warning)).child(div().size(px(6.)).rounded_full().bg(t.warning)).into_any_element(), "Amber (a dot on a month's day): shared time")),
            );
        let panel = v_flex()
            .id("cal-help")
            .w(px(680.))
            .max_w_full()
            // (Clear of the window's edges, top and bottom alike.)
            .max_h(px((self.window_h - 48.).max(320.)))
            .rounded(px(14.))
            .map(|d| t.glass_dialog(d))
            .border_1()
            .border_color(t.border_strong)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .h(px(48.))
                    .pl(px(20.))
                    .pr(px(10.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Calendar shortcuts"))
                    .child(
                        div()
                            .id("cal-help-close")
                            .size(px(28.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|d| d.bg(t.overlay))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::CalHelp, cx))),
                    ),
            )
            .child(div().id("cal-help-body").flex_1().min_h_0().overflow_y_scroll().child(h_flex().items_start().gap(px(32.)).px(px(20.)).pt(px(16.)).pb(px(14.)).child(left).child(right)))
            .child(
                div().px(px(20.)).pt(px(8.)).pb(px(14.)).text_size(px(12.)).line_height(px(18.)).text_color(t.text_tertiary).child(
                    format!(
                        "The keys work while the calendar has the keyboard: it has it when opened ({} from anywhere), and after a click on the grid or an event. Only meetings you organize, or on a calendar you can edit, can be moved.",
                        self.prefs.keybindings.label(crate::ui::keymap::Command::ViewCalendar).unwrap_or_default()
                    ),
                ),
            );
        overlay::Overlay::modal("cal-help").dim(0.5).render(panel.into_any_element(), overlay::Layer::CalHelp, cx)
    }

    /// Take the last move or resize back, or (`redo`) do the last one
    /// taken back again: shown at once, then saved; a refusal puts it
    /// back as it was and says so.
    pub(super) fn cal_undo_last(&mut self, redo: bool, cx: &mut Context<Self>) {
        let Some(change) = (if redo { self.cal_redo.take() } else { self.cal_undo.take() }) else {
            self.status = Some(if redo { "Nothing to redo in the calendar.".into() } else { "Nothing to undo in the calendar.".into() });
            cx.notify();
            return;
        };
        let (go_to, was) = if redo { (change.to, change.from) } else { (change.from, change.to) };
        self.cal_set_times(&change.event_id, go_to);
        // (Its toast offers the way back the other way: Redo after an
        // undo, Undo after a redo.)
        let said = format!("Moved \u{201c}{}\u{201d} {}to {}.", change.subject, if redo { "" } else { "back " }, moved_words(was, go_to));
        self.status = Some(said.clone());
        let change = CalChange { said, ..change };
        let (client, id) = (self.client.clone(), change.event_id.clone());
        let kept = change.clone();
        if redo {
            self.cal_undo = Some(change);
        } else {
            self.cal_redo = Some(change);
        }
        if cal_debug("TEAMS_DEBUG_CAL_PRETEND") {
            cx.notify();
            return;
        }
        self.spawn_api(cx, async move { client.move_event_quietly(&id, go_to.0, go_to.1).await }, move |this, result, cx| {
            if let Err(e) = result {
                this.cal_set_times(&kept.event_id, was);
                this.cal_undo = None;
                this.cal_redo = None;
                this.status = Some(format!("Couldn't move \u{201c}{}\u{201d}. It's back at {}.\n{}", kept.subject, when_words(was), as_sentence(&format!("{e:#}"))));
            }
            this.calendar_changed(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// An event's times as drawn, in every list that holds it.
    fn cal_set_times(&mut self, event_id: &str, (start, end): (chrono::NaiveDateTime, chrono::NaiveDateTime)) {
        for event in self.events.iter_mut().chain(self.own_events.iter_mut()).chain(self.shared_events.iter_mut()).filter(|event| event.id == event_id) {
            event.start = start.and_local_timezone(chrono::Local).single();
            event.end = end.and_local_timezone(chrono::Local).single();
        }
    }

    /// Whether taking an event away cancels it for other people: a meeting
    /// with people invited. (Who is invited comes with its details; until
    /// they are in, a Teams meeting is taken to have people in it.)
    fn event_has_people(&self, event: &EventVm) -> bool {
        match self.event_details.get(&event.id) {
            Some(details) => !details.attendees.is_empty(),
            None => event.online || event.join_url.is_some(),
        }
    }

    /// Delete on the focused event: the first press says what a second
    /// would do, and the second, while that is still said, does it (the
    /// menu's Delete asks twice the same way).
    fn cal_delete_key(&mut self, event: EventVm, cx: &mut Context<Self>) {
        if !self.event_is_ours(&event) {
            self.status = Some(format!("\u{201c}{}\u{201d} isn't yours to delete: only its organizer can.", event.subject));
            cx.notify();
            return;
        }
        let asked = self.cal_delete_asked.take();
        if asked.is_some_and(|(id, said)| id == event.id && self.status.as_deref() == Some(said.as_str())) {
            self.status = None;
            self.cal_focus = None;
            self.delete_event(event.id, cx);
            return;
        }
        self.ensure_event_detail(&event.id, cx);
        let said = if self.event_has_people(&event) {
            format!("Press Delete again to cancel \u{201c}{}\u{201d} for everyone.\nEveryone invited is told, and it leaves every calendar. It can't be undone here.", event.subject)
        } else {
            format!("Press Delete again to delete \u{201c}{}\u{201d}.\nIt is taken off your calendar. It can't be undone here.", event.subject)
        };
        self.cal_delete_asked = Some((event.id, said.clone()));
        self.status = Some(said);
        cx.notify();
    }

    /// The right-click menu on one of our events.
    pub(super) fn open_event_menu(&mut self, event: EventVm, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.event_delete_armed = false;
        // (Who is invited, for what removing it would do.)
        self.ensure_event_detail(&event.id, cx);
        self.event_menu = Some((event, pos));
        cx.notify();
    }

    /// Take one of our events off the calendar; anyone invited is told.
    fn delete_event(&mut self, id: String, cx: &mut Context<Self>) {
        let calendar_id = self.events.iter().find(|e| e.id == id).and_then(|e| e.calendar_id.clone());
        self.events.retain(|e| e.id != id);
        self.own_events.retain(|e| e.id != id);
        self.shared_events.retain(|e| e.id != id);
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.delete_event(calendar_id.as_deref(), &id).await }, |this, result, cx| {
            if let Err(e) = result {
                this.status = Some(format!("Couldn't delete the event. It is still on the calendar.\n{}", as_sentence(&format!("{e:#}"))));
            }
            this.calendar_changed(cx);
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn render_event_menu(&self, event: EventVm, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let id = event.id.clone();
        // A meeting with people invited is cancelled for them all; an
        // appointment of one's own is only taken off the calendar.
        let shared = self.event_has_people(&event);
        let (label, armed, consequence) = if shared {
            ("Cancel meeting…", "Cancel it for everyone? Click again", "Everyone invited is told the meeting is canceled, and it leaves every calendar. It can't be undone here.")
        } else {
            ("Delete event", "Delete it? Click again", "It is taken off your calendar. It can't be undone here.")
        };
        let panel = menu::panel(&t)
            .w(px(250.))
            .child(menu::icon_row(&t, "ev-menu-open", "calendar", "Open").on_click(cx.listener({
                let event = event.clone();
                move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::EventMenu, cx);
                    this.open_event(event.clone(), cx);
                }
            })))
            // Deleting asks once more, and says what it does: it can't be
            // taken back here as a move can.
            .child(menu::danger_row(&t, "ev-menu-delete", Some("x"), if self.event_delete_armed { armed } else { label }).on_click(cx.listener(move |this, _, _, cx| {
                if !std::mem::replace(&mut this.event_delete_armed, true) {
                    cx.notify();
                    return;
                }
                this.event_delete_armed = false;
                this.close_layer(overlay::Layer::EventMenu, cx);
                this.delete_event(id.clone(), cx);
            })))
            .when(self.event_delete_armed, |d| {
                d.child(div().px(px(10.)).pt(px(2.)).pb(px(6.)).text_size(px(11.5)).line_height(px(16.)).text_color(t.text_tertiary).child(consequence))
            });
        overlay::Overlay::popover("event-menu", pos, 60).render(panel.into_any_element(), overlay::Layer::EventMenu, cx)
    }

    /// The pointer moved with a gesture on: the window follows it.
    pub(super) fn cal_drag_moved(&mut self, pos: gpui::Point<Pixels>, fine: bool, cx: &mut Context<Self>) {
        if self.cal_drag.is_some() {
            self.cal_drag_pointer = Some((pos, fine));
        }
        // Quarter hours; fives with Alt held.
        let step = if fine { DRAG_STEP_FINE } else { DRAG_STEP };
        let (start_day, _) = self.cal_range();
        // A move follows the pointer across days; the others stay in their column.
        let col = match &self.cal_drag {
            None => return,
            Some(CalDrag::Create { col, .. } | CalDrag::Resize { col, .. }) => *col,
            Some(CalDrag::Move { .. }) => match self.cal_col_zones.iter().position(|z| z.get().is_some_and(|b| pos.x >= b.origin.x && pos.x < b.origin.x + b.size.width)) {
                Some(c) => c,
                None => return,
            },
        };
        let Some(zone) = self.cal_col_zones.get(col).and_then(|z| z.get()) else { return };
        let minute = Self::minute_at_step(&zone, pos.y, step);
        let to_the_minute = Self::minute_at_step(&zone, pos.y, 1);
        let Some(drag) = self.cal_drag.as_mut() else { return };
        match drag {
            CalDrag::Move { grab_min, press, start, end, moved, .. } => {
                // Four pixels of travel before a press is a drag: a click
                // that wobbles moves nothing.
                if !*moved && (f32::from(pos.x - press.x).abs().max(f32::from(pos.y - press.y).abs())) < DRAG_INTENT {
                    return;
                }
                let day = start_day + chrono::Duration::days(col as i64);
                let length = *end - *start;
                let m = snap_minutes((to_the_minute - *grab_min) as f32, step).clamp(0, 24 * 60 - step);
                let new_start = day.and_hms_opt((m / 60) as u32, (m % 60) as u32, 0).unwrap_or(*start);
                if new_start != *start {
                    *start = new_start;
                    *end = new_start + length;
                    *moved = true;
                    cx.notify();
                }
            }
            CalDrag::Create { cur_min, .. } => {
                if *cur_min != minute {
                    *cur_min = minute;
                    cx.notify();
                }
            }
            CalDrag::Resize { top, start, end, .. } => {
                let day = start.date();
                let at = day.and_hms_opt((minute / 60).min(23) as u32, (minute % 60) as u32, 0).unwrap_or(*start);
                let at = if minute >= 24 * 60 { day.succ_opt().unwrap_or(day).and_hms_opt(0, 0, 0).unwrap_or(*end) } else { at };
                let quarter = chrono::Duration::minutes(15);
                if *top {
                    let new_start = at.min(*end - quarter);
                    if new_start != *start {
                        *start = new_start;
                        cx.notify();
                    }
                } else {
                    let new_end = at.max(*start + quarter);
                    if new_end != *end {
                        *end = new_end;
                        cx.notify();
                    }
                }
            }
        }
    }

    /// The button came up: a blocked-out window opens the New event
    /// dialog for it; a stretched event is saved to Exchange.
    pub(super) fn cal_drag_released(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cal_drag_pointer = None;
        let Some(drag) = self.cal_drag.take() else { return };
        match drag {
            // (A press that drew nothing was a click: nothing is made.)
            CalDrag::Create { anchor_min, cur_min, .. } if anchor_min == cur_min => cx.notify(),
            CalDrag::Create { day, anchor_min, cur_min, .. } => {
                let (a, b) = if cur_min >= anchor_min { (anchor_min, cur_min) } else { (cur_min, anchor_min) };
                let b = b.max(a + 30);
                let at = |m: i64| {
                    if m >= 24 * 60 {
                        day.succ_opt().unwrap_or(day).and_hms_opt(0, 0, 0).unwrap()
                    } else {
                        day.and_hms_opt((m / 60) as u32, (m % 60) as u32, 0).unwrap()
                    }
                };
                self.open_quick_event((at(a), at(b)), None, window, cx);
            }
            CalDrag::Move { moved: false, .. } => {}
            CalDrag::Resize { event_id, start, end, original, .. } | CalDrag::Move { event_id, start, end, original, .. } => {
                if (start, end) == original {
                    cx.notify();
                    return;
                }
                self.cal_just_dragged = true;
                self.cal_commit_change(event_id, original, (start, end), cx);
            }
        }
    }

    /// A move or resize, by a gesture or the keyboard: shown at once and
    /// said in a toast with the way to take it back, then saved; a refusal
    /// puts the event back where it was and says so.
    fn cal_commit_change(
        &mut self,
        event_id: String,
        original: (chrono::NaiveDateTime, chrono::NaiveDateTime),
        (start, end): (chrono::NaiveDateTime, chrono::NaiveDateTime),
        cx: &mut Context<Self>,
    ) {
        self.cal_set_times(&event_id, (start, end));
        let subject = self.events.iter().find(|e| e.id == event_id).map(|e| e.subject.clone()).unwrap_or_default();
        let said = format!("Moved \u{201c}{subject}\u{201d} to {}.", moved_words(original, (start, end)));
        let moved_subject = subject.clone();
        self.cal_undo = Some(CalChange { event_id: event_id.clone(), subject, from: original, to: (start, end), said: said.clone() });
        self.cal_redo = None;
        self.status = Some(said);
        if cal_debug("TEAMS_DEBUG_CAL_PRETEND") {
            cx.notify();
            return;
        }
        let client = self.client.clone();
        let moved_id = event_id.clone();
        self.spawn_api(cx, async move { client.move_event_quietly(&event_id, start, end).await }, move |this, result, cx| {
            if let Err(e) = result {
                // Refused: the event is back where it was at once (the
                // reload under way would put it there later), and there
                // is nothing to undo.
                this.cal_set_times(&moved_id, original);
                this.cal_undo = None;
                // (What happened and where it is now, then the reason on a
                // line of its own.)
                this.status = Some(format!("Couldn't move \u{201c}{moved_subject}\u{201d}. It's back at {}.\n{}", when_words(original), as_sentence(&format!("{e:#}"))));
            }
            this.calendar_changed(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Alt and an arrow on the focused event: up and down a quarter hour,
    /// left and right a day; with Shift its end alone, and with Ctrl too
    /// its start alone. Only an event that is ours to move.
    fn cal_nudge(&mut self, key: &str, one_edge: bool, the_start: bool, cx: &mut Context<Self>) -> bool {
        let Some(event) = self.cal_focus.clone().and_then(|id| self.events.iter().find(|e| e.id == id).cloned()) else { return false };
        let (Some(start), Some(end)) = (event.start.map(|s| s.naive_local()), event.end.map(|e| e.naive_local())) else { return true };
        if !self.event_is_ours(&event) {
            self.status = Some(format!("\u{201c}{}\u{201d} isn't yours to move: only its organizer can.", event.subject));
            cx.notify();
            return true;
        }
        let (step, day) = (chrono::Duration::minutes(DRAG_STEP), chrono::Duration::days(1));
        let to = match (key, one_edge, the_start) {
            ("up", true, true) => (start - step, end),
            ("down", true, true) => ((start + step).min(end - step), end),
            ("up", true, false) => (start, (end - step).max(start + step)),
            ("down", true, false) => (start, end + step),
            ("up", false, _) => (start - step, end - step),
            ("down", false, _) => (start + step, end + step),
            ("left", false, _) => (start - day, end - day),
            ("right", false, _) => (start + day, end + day),
            _ => return true,
        };
        if to != (start, end) {
            self.cal_commit_change(event.id.clone(), (start, end), to, cx);
        }
        true
    }

    /// The field for going to a date or finding a meeting, opened empty.
    pub(super) fn open_cal_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cal_find_input.update(cx, |input, cx| input.set_value("", window, cx));
        self.cal_find_remote = None;
        self.cal_find_open = None;
        self.cal_find = true;
        self.cal_find_focus_pending = true;
        cx.notify();
    }

    /// The span of the calendar the find field searches: three months
    /// back to a year on.
    fn cal_find_span() -> (chrono::NaiveDate, chrono::NaiveDate) {
        let today = chrono::Local::now().date_naive();
        (today - chrono::Duration::days(92), today + chrono::Duration::days(366))
    }

    /// The field's words changed: once typing has paused, the whole
    /// calendar is searched for them (the weeks loaded answer meanwhile).
    pub(super) fn cal_find_soon(&mut self, cx: &mut Context<Self>) {
        self.cal_find_seq += 1;
        self.cal_find_open = None;
        let seq = self.cal_find_seq;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            this.update(cx, |this, cx| {
                let words = this.cal_find_input.read(cx).value().trim().to_lowercase();
                if this.cal_find_seq != seq || !this.cal_find || words.chars().count() < 2 {
                    return;
                }
                let (from, to) = Self::cal_find_span();
                let instant = |day: chrono::NaiveDate| {
                    let midnight = day.and_time(chrono::NaiveTime::MIN);
                    midnight.and_local_timezone(chrono::Local).single().map(|t| t.with_timezone(&chrono::Utc)).unwrap_or_else(|| midnight.and_utc()).to_rfc3339()
                };
                // What is to come, soonest first, then what has been, latest
                // first: a daily meeting's past would else fill the answer.
                let now = chrono::Utc::now().to_rfc3339();
                let (start, end, client, asked) = (instant(from), instant(to), this.client.clone(), words.clone());
                let search = async move {
                    let mut found = client.graph_find_events(&asked, &now, &end, false).await?;
                    found.extend(client.graph_find_events(&asked, &start, &now, true).await?);
                    Ok(found)
                };
                this.spawn_api(cx, search, move |this, result, cx| {
                    if this.cal_find_seq != seq {
                        return;
                    }
                    let found = match result {
                        Ok(events) => Some(events.into_iter().map(|event| build_event_from_graph(event, None)).collect()),
                        Err(e) => {
                            log::warn!("the calendar's search: {e:#}");
                            None
                        }
                    };
                    this.cal_find_remote = Some((words, found));
                    cx.notify();
                });
            })
            .ok();
        })
        .detach();
    }

    /// What the find field looked through, for the line under its finds.
    fn cal_find_scope(&self, cx: &App) -> String {
        let words = self.cal_find_input.read(cx).value().trim().to_lowercase();
        let (from, to) = Self::cal_find_span();
        match &self.cal_find_remote {
            Some((asked, Some(_))) if *asked == words => format!("Searched your calendar from {} to {}.", from.format("%b %-d, %Y"), to.format("%b %-d, %Y")),
            Some((asked, None)) if *asked == words => "Only the weeks loaded so far were searched: the search of the whole calendar failed.".to_string(),
            _ if words.chars().count() < 2 => "Only the weeks loaded so far are searched for a single letter.".to_string(),
            _ => "From the weeks loaded so far; searching the whole calendar…".to_string(),
        }
    }

    /// What the field's words find: the day they name, then the meetings
    /// whose names hold them, in the whole calendar once its search has
    /// answered and in the weeks loaded until then: what is to come
    /// first, soonest first, then what has been, latest first.
    fn cal_find_hits(&self, cx: &App) -> Vec<FindHit> {
        let query = self.cal_find_input.read(cx).value().trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let now = chrono::Local::now();
        // A line that reads as a new event ("lunch tomorrow 1pm") offers
        // to make it, first; a day named offers to go to it.
        let typed = self.cal_find_input.read(cx).value().to_string();
        let mut hits: Vec<FindHit> = parse_quick_add(&typed, now.naive_local()).map(|(title, start, end)| FindHit::Create { title, start, end }).into_iter().collect();
        hits.extend(parse_day(&query, now.date_naive()).map(FindHit::Day));
        let mut seen = HashSet::new();
        let found: Option<&Vec<EventVm>> = self.cal_find_remote.as_ref().filter(|(asked, _)| *asked == query).and_then(|(_, found)| found.as_ref());
        let loaded = self.events.iter().chain(self.cal_cache.values().flat_map(|held| held.own.iter().chain(held.shared.iter())));
        let mut events: Vec<&EventVm> = match found {
            Some(found) => found.iter().filter(|e| seen.insert(e.id.as_str())).collect(),
            None => loaded.filter(|e| e.subject.to_lowercase().contains(&query) && seen.insert(e.id.as_str())).collect(),
        };
        events.sort_by_key(|e| {
            let upcoming = e.end.is_some_and(|end| end >= now);
            let at = e.start.map_or(0, |s| s.timestamp());
            (!upcoming, if upcoming { at } else { -at })
        });
        // A series is one row, its next occurrence (or its latest), the
        // rest folded under it until asked for.
        // (By its name as shown: an occurrence called off is "Canceled:
        // …" to the service and still one of its series here.)
        let key_of = |e: &EventVm| e.series.then(|| format!("{}|{}", shown_subject(e).to_lowercase(), e.start.map(|s| s.format("%H:%M").to_string()).unwrap_or_default()));
        let mut groups: Vec<(Option<String>, Vec<&EventVm>)> = Vec::new();
        for e in events {
            let key = key_of(e);
            match groups.iter_mut().find(|(held_key, _)| key.is_some() && *held_key == key) {
                Some((_, held)) => held.push(e),
                None => groups.push((key, vec![e])),
            }
        }
        for (key, mut held) in groups.into_iter().take(8) {
            let open = key.is_some() && self.cal_find_open == key;
            let more = held.len() - 1;
            // (A series is headed by an occurrence still on, where it has one.)
            if let Some(live) = held.iter().position(|e| !e.cancelled) {
                held[..=live].rotate_right(1);
            }
            let mut held = held.into_iter();
            if let Some(first) = held.next() {
                hits.push(FindHit::Event { event: first.clone(), more, key, nested: false });
            }
            if open {
                hits.extend(held.take(12).map(|e| FindHit::Event { event: e.clone(), more: 0, key: None, nested: true }));
            }
        }
        hits
    }

    /// One of the field's finds taken: the grid goes to the day, a meeting
    /// opening on it.
    pub(super) fn cal_find_pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.cal_find_hits(cx).into_iter().nth(ix) else { return };
        self.close_layer(overlay::Layer::CalFind, cx);
        match hit {
            FindHit::Day(day) => {
                self.cal_go_to(day, cx);
                self.scroll_cal_to_morning(cx);
            }
            FindHit::Event { event, .. } => {
                if let Some(day) = event.start.map(|s| s.date_naive()) {
                    self.cal_go_to(day, cx);
                }
                self.open_event(event, cx);
            }
            // (Its small sheet opens at the next frame, on its day.)
            FindHit::Create { title, start, end } => {
                self.cal_go_to(start.date(), cx);
                self.cal_quick_pending = Some((title, start, end));
            }
        }
        cx.notify();
    }

    pub(super) fn render_cal_find(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hits = self.cal_find_hits(cx);
        let asked = !self.cal_find_input.read(cx).value().trim().is_empty();
        let mut list = v_flex().id("cal-find-list").max_h(px(380.)).overflow_y_scroll().p(px(6.)).gap(px(1.));
        for (ix, hit) in hits.iter().enumerate() {
            let row = h_flex()
                .id(("cal-find", ix))
                .min_h(px(40.))
                .px(px(10.))
                .py(px(4.))
                .gap(px(10.))
                .items_center()
                .rounded(px(7.))
                .cursor_pointer()
                // (The first is the one Enter takes.)
                .when(ix == 0, |d| d.bg(t.overlay))
                .hover(|d| d.bg(t.overlay_strong))
                .on_click(cx.listener(move |this, _, _, cx| this.cal_find_pick(ix, cx)));
            // (A day as the list says one: this year's without its year.)
            let today = chrono::Local::now().date_naive();
            let day_words = |day: chrono::NaiveDate| {
                use chrono::Datelike as _;
                day.format(if day.year() == today.year() { "%a, %b %-d" } else { "%a, %b %-d, %Y" }).to_string()
            };
            list = list.child(match hit {
                FindHit::Day(day) => row
                    .child(Icon::new(IconName::Calendar).size(px(15.)).text_color(t.text_secondary))
                    .child(div().text_size(px(13.5)).text_color(t.text).child(format!("Go to {}", day.format("%A, %B %-d, %Y"))))
                    .when(ix == 0, |d| d.child(div().flex_1()).child(key_cap("Enter", &t))),
                FindHit::Create { title, start, end } => row
                    .child(icon("plus", 15., t.text_secondary))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(13.5)).text_color(t.text).child(format!("Create \u{201c}{title}\u{201d}")))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(format!("{} · {} – {}", day_words(start.date()), start.format("%-I:%M"), end.format("%-I:%M %p")))),
                    )
                    .when(ix == 0, |d| d.child(key_cap("Enter", &t))),
                FindHit::Event { event: e, more, key, nested } => {
                    let hue = if e.calendar.is_some() { t.success } else { t.calendar_own() };
                    let when = match (e.start, e.end) {
                        (Some(s), _) if e.all_day => format!("{} · all day", day_words(s.date_naive())),
                        (Some(s), Some(en)) => format!("{} · {} – {}", day_words(s.date_naive()), s.format("%-I:%M"), en.format("%-I:%M %p")),
                        (Some(s), None) => format!("{} · {}", day_words(s.date_naive()), s.format("%-I:%M %p")),
                        _ => String::new(),
                    };
                    // (A series' row says which occurrence it is.)
                    let upcoming = e.end.is_some_and(|end| end >= chrono::Local::now());
                    let when = if *more > 0 { format!("{} {when} · repeats", if upcoming { "Next:" } else { "Last:" }) } else { when };
                    // (One called off, under its series: said in words too.)
                    let when = if *nested && e.cancelled { format!("{when} · canceled") } else { when };
                    let open = key.is_some() && self.cal_find_open == *key;
                    let unfold = key.clone().filter(|_| *more > 0).map(|key| {
                        div()
                            .id(("cal-find-more", ix))
                            .flex_none()
                            .h(px(22.))
                            .px(px(7.))
                            .gap(px(4.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(t.border_strong)
                            .text_size(px(11.5))
                            .text_color(t.text_secondary)
                            .cursor_pointer()
                            .hover(|d| d.bg(t.overlay_strong).text_color(t.text))
                            .child(format!("{more} more"))
                            .child(icon(if open { "chevron-up" } else { "chevron-down" }, 12., t.text_tertiary))
                            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.cal_find_open = if this.cal_find_open.as_ref() == Some(&key) { None } else { Some(key.clone()) };
                                cx.notify();
                            }))
                    });
                    row.when(*nested, |d| d.min_h(px(26.)).pl(px(28.)))
                        .when(!*nested, |d| d.child(div().flex_none().size(px(8.)).rounded_full().bg(hue.opacity(if e.cancelled { 0.4 } else { 1. }))))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                // (An occurrence under its series is its day and time alone.)
                                .when(!*nested, |d| d.child(div().map(|d| self.name_clip(d)).text_size(px(13.5)).text_color(t.text).when(e.cancelled, |d| d.line_through().text_color(t.text_tertiary)).child(self.name_el(shown_subject(e)))))
                                .child(div().text_size(px(12.)).text_color(if *nested && !e.cancelled { t.text_secondary } else { t.text_tertiary }).when(*nested && e.cancelled, |d| d.line_through()).child(when)),
                        )
                        .children(unfold)
                        .when(ix == 0, |d| d.child(key_cap("Enter", &t)))
                }
            });
        }
        let note = |text: &'static str| div().px(px(16.)).py(px(14.)).text_size(px(12.5)).line_height(px(18.)).text_color(t.text_tertiary).child(text);
        let panel = v_flex()
            .id("cal-find")
            .w(px(520.))
            .max_w_full()
            .rounded(px(12.))
            .map(|d| t.glass_dialog(d))
            .border_1()
            .border_color(t.border_strong)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .h(px(46.))
                    .px(px(14.))
                    .gap(px(10.))
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .child(Icon::new(IconName::Search).size(px(15.)).text_color(t.text_tertiary))
                    .child(div().flex_1().min_w_0().text_size(px(14.)).child(Input::new(&self.cal_find_input).appearance(false)))
                    .child(key_cap("Esc", &t)),
            )
            .map(|d| {
                if !asked {
                    d.child(note("Type a date to go to it (nov 20, 11/20, friday, tomorrow), or part of a meeting's name to find it in your calendar, from three months back to a year on."))
                } else if hits.is_empty() {
                    d.child(note("That isn't a date, and no meeting has that in its name."))
                } else {
                    d.child(list)
                }
            })
            // What was looked through, always said: a meeting not listed
            // is then known to be absent from that, not from everywhere.
            // (A line that only makes an event, or goes to a day, with no
            // meeting found beside it, wasn't a search.)
            .when(asked && (hits.is_empty() || hits.iter().any(|hit| matches!(hit, FindHit::Event { .. }))), |d| d.child(div().px(px(16.)).py(px(8.)).border_t_1().border_color(t.border).text_size(px(11.5)).text_color(t.text_tertiary).child(self.cal_find_scope(cx))));
        overlay::Overlay::modal("cal-find").dim(0.4).render(panel.into_any_element(), overlay::Layer::CalFind, cx)
    }

    /// Whether an event is ours to stretch, move or delete: one we
    /// organised on our own calendar, or any on a shared calendar we have
    /// editor rights to (a department's), as the official client lets
    /// an editor move what anyone put there.
    fn event_is_ours(&self, e: &EventVm) -> bool {
        if e.all_day {
            return false;
        }
        if cal_debug("TEAMS_DEBUG_CAL_OURS") {
            return true;
        }
        match &e.calendar_id {
            Some(cal) => self.graph_calendars.iter().any(|c| c.id == *cal && c.can_edit),
            None => e.response.as_deref().is_some_and(|r| r.eq_ignore_ascii_case("organizer")) || (!e.organizer.is_empty() && e.organizer == self.my_name),
        }
    }

    pub(super) fn render_calendars_menu(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let mut menu = menu::panel(&t).min_w(px(220.));
        // The views, each with its key: beside the sidebar the bar has no
        // button for 3 days, and this is its way by the pointer.
        menu = menu.child(menu::heading(&t, "View"));
        for (id, label, view, key) in [
            ("cal-menu-d", "Day", CalView::Day, "D"),
            ("cal-menu-3", "3 days", CalView::ThreeDays, "3"),
            ("cal-menu-x", "Work week", CalView::WorkWeek, "X"),
            ("cal-menu-w", "Week", CalView::Week, "W"),
            ("cal-menu-m", "Month", CalView::Month, "M"),
        ] {
            let on = self.cal_view == view;
            menu = menu.child(
                h_flex()
                    .id(id)
                    .gap(px(8.))
                    .items_center()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(div().w(px(14.)).flex().justify_center().when(on, |d| d.child(icon("check", 12., t.text))))
                    .child(label)
                    .child(div().flex_1())
                    .child(key_cap(key, &t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_layer(overlay::Layer::CalendarsMenu, cx);
                        this.cal_view = view;
                        this.cal_mini_month = None;
                        this.load_calendar(cx);
                        if view != CalView::Month {
                            this.scroll_cal_to_morning(cx);
                        }
                        cx.notify();
                    })),
            );
        }
        if !self.graph_calendars.is_empty() {
            menu = menu.child(menu::separator(&t)).child(menu::heading(&t, "Calendars"));
        }
        // (A long list of colleagues' calendars scrolls in its own
        // height: the views over it and the sheet's row under it stay.)
        let mut cals = v_flex().id("cal-menu-calendars").max_h(px(264.)).overflow_y_scroll();
        for c in &self.graph_calendars {
            let shown = self.calendar_shown(c);
            let id = c.id.clone();
            let owner = c.owner.as_ref().map(|o| o.name.clone()).unwrap_or_default();
            cals = cals.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .when(c.is_default_calendar, |d| d.text_color(t.text_tertiary))
                    .when(!c.is_default_calendar, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                    .child(
                        div()
                            .size(px(14.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if shown { t.accent } else { t.border_strong })
                            .when(shown, |d| d.bg(t.accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(shown, |d| d.child(icon("check", 10., gpui::white()))),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().map(|d| self.name_clip(d)).child(self.name_el(&c.name)))
                            .when(!owner.is_empty() && owner != c.name, |d| {
                                d.child(div().text_size(px(11.)).text_color(t.text_tertiary).child(self.name_el(&owner)))
                            }),
                    )
                    .when(!c.is_default_calendar, |d| {
                        d.on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.toggle_calendar(id.clone(), cx)),
                        )
                    }),
            );
        }
        // The way to the sheet of keys and gestures.
        let menu = menu.child(cals).child(menu::separator(&t)).child(
            h_flex()
                .id("cal-menu-help")
                .gap(px(8.))
                .items_center()
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child("Shortcuts and legend")
                .child(div().flex_1())
                .child(key_cap("?", &t))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_layer(overlay::Layer::CalendarsMenu, cx);
                    this.cal_help = true;
                    cx.notify();
                })),
        );
        overlay::Overlay::popover("calendars-menu", pos + gpui::point(px(0.), px(12.)), 60).render(
            menu.on_mouse_move(cx.listener(|_, _, _, cx| cx.notify())).into_any_element(),
            overlay::Layer::CalendarsMenu,
            cx,
        )
    }

    pub(super) fn open_event(&mut self, e: EventVm, cx: &mut Context<Self>) {
        // The one opened is the one the keyboard is on: closing its sheet
        // leaves the arrows where they were.
        self.cal_focus = Some(e.id.clone());
        self.ensure_event_detail(&e.id, cx);
        self.event_tracking_open = false;
        self.event_modal = Some(e);
        cx.notify();
    }

    /// A click on a calendar event opens its sheet.
    pub(super) fn event_clicked(&mut self, e: EventVm, click: &gpui::ClickEvent, cx: &mut Context<Self>) {
        // The release that ended a move is not a click on the event.
        if std::mem::take(&mut self.cal_just_dragged) {
            return;
        }
        // One click opens its sheet, as Enter on it and a click in the
        // agenda do: one surface for a meeting's details.
        let _ = click;
        self.open_event(e, cx);
    }

    /// RSVP from the event dialog: sent as the web client sends it, and on
    /// success the event and its attendee list read the new answer.
    pub(super) fn respond_to_event(&mut self, event_id: &str, answer: &'static str, cx: &mut Context<Self>) {
        if self.event_response_pending.is_some() {
            return;
        }
        self.event_response_pending = Some(event_id.to_string());
        let client = self.client.clone();
        let id = event_id.to_string();
        cx.notify();
        self.spawn_api(cx, async move { client.respond_to_event(&id, answer).await.map(|()| id) }, move |this, result, cx| {
            this.event_response_pending = None;
            match result {
                Ok(id) => {
                    let response = match answer {
                        "Accept" => "Accepted",
                        "Tentative" => "TentativelyAccepted",
                        _ => "Declined",
                    };
                    if let Some(e) = this.event_modal.as_mut().filter(|e| e.id == id) {
                        e.response = Some(response.into());
                    }
                    for e in this.own_events.iter_mut().filter(|e| e.id == id) {
                        e.response = Some(response.into());
                    }
                    this.merge_events(cx);
                    // The attendee list is read again for our new answer.
                    this.event_details.remove(&id);
                    this.ensure_event_detail(&id, cx);
                }
                Err(e) => {
                    log::warn!("rsvp: {e:#}");
                    this.status = Some(format!("Couldn't send the response: {e}"));
                }
            }
            cx.notify();
        });
    }

    /// Open the meeting's chat thread from an event.
    pub(super) fn open_event_chat(&mut self, e: &EventVm, cx: &mut Context<Self>) {
        let Some(cid) = e.chat_id.clone() else { return };
        self.event_modal = None;
        self.select_conversation(cid, e.subject.clone(), cx);
    }

    pub(super) fn event_when(e: &EventVm) -> String {
        // "Tue, Nov 10 · 9:30 – 10:30 AM", the year only when it isn't this one.
        use chrono::Datelike as _;
        let day = |s: &chrono::DateTime<chrono::Local>| {
            if s.year() == chrono::Local::now().year() { s.format("%a, %b %-d").to_string() } else { s.format("%a, %b %-d, %Y").to_string() }
        };
        if e.all_day {
            return e.start.map(|s| format!("{} · all day", day(&s))).unwrap_or_default();
        }
        match (e.start, e.end) {
            (Some(s), Some(en)) => {
                let same_half = s.format("%p").to_string() == en.format("%p").to_string();
                format!("{} · {} – {}", day(&s), s.format(if same_half { "%-I:%M" } else { "%-I:%M %p" }), en.format("%-I:%M %p"))
            }
            (Some(s), None) => format!("{} · {}", day(&s), s.format("%-I:%M %p")),
            _ => String::new(),
        }
    }

    /// The single-click flyout: title, Join/Chat, time, place, organizer,
    /// your response, and an expand button for the full dialog.
    /// An event's location, in the flyout and the dialog: selectable, and
    /// a link when it is one (a meeting held elsewhere gives its address
    /// as the location); hidden with the names in streamer mode.
    fn event_location_el(&self, e: &EventVm, view: &str, t: Theme) -> AnyElement {
        if e.location.is_empty() {
            return div().text_color(t.text_tertiary).child("No location added").into_any_element();
        }
        if self.prefs.streamer_mode {
            return div().map(|d| self.name_clip(d)).child(self.name_el(&e.location)).into_any_element();
        }
        let loc = e.location.trim();
        let html = if loc.starts_with("https://") || loc.starts_with("http://") {
            format!("<a href=\"{0}\">{0}</a>", escape_text(loc))
        } else {
            escape_text(loc)
        };
        TextView::html(SharedString::from(format!("ev-where-{view}-{}", e.id)), html).selectable(true).into_any_element()
    }

    /// The double-click dialog: Teams' full event view, as far as the
    /// calendar feed goes (no attendee list: that needs the official
    /// client's per-event API, which we haven't captured yet).
    /// Where an event's sheet opens when the grid is showing its card:
    /// against the card's edge, on the side of the days after it (or
    /// before it, where those haven't the room), level with its top. None where there is no card
    /// to open beside (another view, the month, an all-day event).
    fn event_sheet_anchor(&self, e: &EventVm, viewport: gpui::Size<Pixels>) -> Option<(gpui::Point<Pixels>, gpui::Anchor, f32)> {
        use chrono::Timelike as _;
        if self.view != AppView::Calendar || self.settings_page.is_some() || self.cal_view == CalView::Month || e.all_day {
            return None;
        }
        let start = e.start?;
        let (first, last) = self.cal_range();
        let (days, day) = ((last - first).num_days(), (start.date_naive() - first).num_days());
        if day < 0 || day >= days {
            return None;
        }
        let grid = self.cal_scroll.bounds();
        // (The column as it was laid out: a week's are not all one width.)
        let zone = self.cal_col_zones.get(day as usize).and_then(|z| z.get())?;
        let (col_left, col_w) = (f32::from(zone.origin.x), f32::from(zone.size.width));
        if col_w <= 0. {
            return None;
        }
        let card_top = f32::from(grid.origin.y) + f32::from(self.cal_scroll.offset().y) + (start.hour() as f32 + start.minute() as f32 / 60.) * hour_h();
        let top = px(card_top.clamp(f32::from(grid.origin.y) + 8., (f32::from(viewport.height) - 120.).max(f32::from(grid.origin.y) + 8.)));
        // Against the card's own edge: where it shares its time with
        // another, the card is its lane of the column.
        let hours = |at: chrono::DateTime<chrono::Local>| at.hour() as f32 + at.minute() as f32 / 60.;
        let mut timed: Vec<(f32, f32, &EventVm)> = self
            .events_on(start.date_naive())
            .into_iter()
            .filter(|o| !o.all_day)
            .filter_map(|o| {
                let from = hours(o.start?);
                Some((from, o.end.map(hours).unwrap_or(from + 0.5).max(from + 0.25), o))
            })
            .collect();
        timed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let (timed, _) = set_aside_cancelled(timed);
        let (lane, lanes) = lay_out_lanes(&timed).into_iter().find(|(_, _, (_, _, o))| o.id == e.id).map_or((0, 1), |(lane, lanes, _)| (lane, lanes.max(1)));
        let card_left = col_left + col_w * lane as f32 / lanes as f32;
        let card_right = card_left + col_w / lanes as f32;
        let w = EVENT_SHEET_W;
        if card_right + 6. + w <= f32::from(viewport.width) - 8. {
            Some((gpui::point(px(card_right + 6.), top), gpui::Anchor::TopLeft, w))
        // (Over the sidebar if it must: the card it is about stays in view.)
        } else if card_left - 6. - w >= 8. {
            Some((gpui::point(px(card_left - 6.), top), gpui::Anchor::TopRight, w))
        } else {
            None
        }
    }

    pub(super) fn render_event_modal(&self, e: &EventVm, viewport: gpui::Size<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let (resp, resp_ok) = response_label(e.response.as_deref());
        // The invite body, minus its horizontal rules and the two lines the
        // Join button already stands for.
        let body_lines: Vec<String> = e
            .body_preview
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !l.chars().all(|c| c == '_'))
            .filter(|l| !l.starts_with("Microsoft Teams") && l != "Join the meeting now")
            .collect();
        let e_join = e.clone();
        let e_chat = e.clone();
        let join_url = e.join_url.clone();

        // Join is the filled action when the meeting is on or about to be;
        // before then an invitation still to answer leads with Accept.
        // A meeting that is over asks nothing: no Join, no answer to give.
        // (Nor does one that was cancelled, whenever it was to be.)
        let ended = e.cancelled || e.end.is_some_and(|end| end < cal_now());
        let near = !e.cancelled && e.start.zip(e.end).is_some_and(|(start, end)| {
            let now = cal_now();
            now >= start - chrono::Duration::minutes(15) && now < end
        });
        let join_leads = near;
        let mut toolbar = h_flex().gap(px(8.)).items_center().px(px(16.)).py(px(10.)).border_b_1().border_color(t.border);
        if e.response.as_deref() == Some("Organizer") {
            toolbar = toolbar.child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(t.border)
                    .text_size(px(13.))
                    .text_color(if resp_ok { t.link() } else { t.text_secondary })
                    .when(resp_ok, |d| d.child(icon("check", 13., t.accent)))
                    .child(resp),
            );
        } else {
            // RSVP, as the web client's event view offers it: how you've
            // answered, then the answers, the one given lit; a press sends
            // the response to the organizer.
            let pending = self.event_response_pending.as_deref() == Some(e.id.as_str());
            // Your answer and its choices, one group apart from the
            // meeting's own actions.
            toolbar = toolbar.child(div().mr(px(4.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(match e.response.as_deref() {
                _ if e.cancelled => "This meeting was canceled",
                Some("Accepted") => "You accepted",
                Some("TentativelyAccepted") => "You answered tentative",
                Some("Declined") => "You declined",
                _ => "Not answered",
            }));
            let answered = matches!(e.response.as_deref(), Some("Accepted") | Some("TentativelyAccepted") | Some("Declined"));
            if ended {
                // What you answered is said; there is nothing left to answer.
            } else if answered {
                // Answered, the three are one control with the answer given lit.
                let mut respond = h_flex().gap(px(2.)).items_center().p(px(2.)).rounded(px(8.)).bg(t.overlay).border_1().border_color(t.border);
                for (answer, label, current) in [
                    ("Accept", "Accept", e.response.as_deref() == Some("Accepted")),
                    ("Tentative", "Tentative", e.response.as_deref() == Some("TentativelyAccepted")),
                    ("Decline", "Decline", e.response.as_deref() == Some("Declined")),
                ] {
                    let id = e.id.clone();
                    respond = respond.child(
                        h_flex()
                            .id(SharedString::from(format!("ev-dlg-rsvp-{answer}")))
                            .gap(px(6.))
                            .items_center()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .when(current, |d| d.bg(t.overlay_strong))
                            .text_size(px(13.))
                            .text_color(if current { t.text } else { t.text_secondary })
                            .when(pending, |d| d.opacity(0.5))
                            .when(!pending, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                            .when(current, |d| d.child(icon("check", 13., t.accent)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !current {
                                    this.respond_to_event(&id, answer, cx);
                                }
                            })),
                    );
                }
                toolbar = toolbar.child(respond);
            } else {
                // Not yet answered, they are things to do, not a choice
                // made: buttons apart, Accept the filled one until it is
                // time to join.
                for answer in ["Accept", "Tentative", "Decline"] {
                    let id = e.id.clone();
                    let leads = answer == "Accept" && !join_leads;
                    toolbar = toolbar.child(
                        div()
                            .flex()
                            .id(SharedString::from(format!("ev-dlg-rsvp-{answer}")))
                            .px(px(14.))
                            .py(px(5.))
                            .rounded(px(7.))
                            .text_size(px(13.))
                            .map(|d| {
                                if leads {
                                    d.bg(t.accent).border_1().border_color(t.accent).text_color(gpui::white()).font_weight(FontWeight::SEMIBOLD)
                                } else {
                                    d.border_1().border_color(t.border_strong).text_color(t.text)
                                }
                            })
                            .when(pending, |d| d.opacity(0.5))
                            .when(!pending, |d| d.cursor_pointer().hover(move |d| if leads { d.opacity(0.9) } else { d.bg(hover_bg) }))
                            .child(answer)
                            .on_click(cx.listener(move |this, _, _, cx| this.respond_to_event(&id, answer, cx))),
                    );
                }
            }
        }
        // The meeting's own actions head the sheet beside its title; the
        // row under them is your answer alone.
        let mut actions = h_flex().flex_none().gap(px(4.)).items_center();
        if let Some(url) = join_url.clone().filter(|_| !ended) {
            actions = actions.child(
                h_flex()
                    .id("ev-dlg-join")
                    .a11y_button("Join")
                    .gap(px(6.))
                    .items_center()
                    .px(px(14.))
                    .py(px(6.))
                    .rounded(px(7.))
                    // The thing to press once it is time; before then, on
                    // an invitation not yet answered, the answer is.
                    .map(|d| if join_leads { d.bg(t.accent).text_color(gpui::white()) } else { d.border_1().border_color(t.border_strong).text_color(t.text) })
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .child(icon("video", 14., if join_leads { gpui::white() } else { t.text_secondary }))
                    .child("Join")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_layer(overlay::Layer::EventModal, cx);
                        this.start_call(&url, Some(e_join.subject.clone()), cx);
                    })),
            );
        }
        // The meeting's chat and its link: quiet glyphs beside Join, named
        // under the pointer.
        let quiet = |id: &'static str, glyph: &'static str, label: &'static str| {
            // (A button drawn as one, the settings' secondary shape: bare
            // words with a glyph read as facts about the meeting.)
            h_flex()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .gap(px(6.))
                .items_center()
                .rounded(px(crate::theme::corner::SMALL))
                .bg(t.overlay)
                .text_size(px(12.5))
                .text_color(t.text_secondary)
                .cursor_pointer()
                .hover(move |d| d.bg(t.overlay_strong).text_color(t.text))
                .active(|d| d.opacity(0.65))
                .child(icon(glyph, 14., t.text_secondary))
                .child(label)
        };
        // What else there is to do with it, labelled, in a quiet row under
        // its facts: Join has the header to itself.
        let mut secondary = h_flex().flex_none().gap(px(8.));
        let mut has_secondary = false;
        if e.chat_id.is_some() {
            has_secondary = true;
            secondary = secondary.child(quiet("ev-dlg-chat", "message-square", "Open chat").on_click(cx.listener(move |this, _, _, cx| this.open_event_chat(&e_chat, cx))));
        }
        if let Some(url) = join_url.clone() {
            has_secondary = true;
            secondary = secondary.child(quiet("ev-dlg-copy", "link", "Copy link").on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()))));
        }

        // The meetings it shares its time with.
        let overlaps: Vec<EventVm> = match (e.all_day || e.cancelled, e.start, e.end) {
            (false, Some(start), Some(end)) => self
                .events
                .iter()
                .filter(|o| o.id != e.id && !o.all_day && !o.cancelled)
                .filter(|o| o.start.zip(o.end).is_some_and(|(s, en)| s < end && en > start))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        // One of a series: what an answer given here answers.
        let series_note = (e.series && !ended && e.response.as_deref() != Some("Organizer"))
            .then(|| div().text_size(px(12.)).line_height(px(17.)).text_color(t.text_tertiary).child("This meeting repeats. Your answer here is for this occurrence."));
        // A cancelled meeting at its time, said in words: each a line
        // that opens that meeting's sheet.
        let called_off: Vec<EventVm> = match (e.all_day || e.cancelled, e.start, e.end) {
            (false, Some(start), Some(end)) => self
                .events
                .iter()
                .filter(|o| o.id != e.id && !o.all_day && o.cancelled)
                .filter(|o| o.start.zip(o.end).is_some_and(|(s, en)| s < end && en > start))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let called_off = (!called_off.is_empty()).then(|| {
            v_flex().gap(px(2.)).children(called_off.into_iter().enumerate().map(|(n, o)| {
                let name = o.subject.strip_prefix("Canceled: ").unwrap_or(&o.subject).to_string();
                h_flex()
                    .id(("ev-dlg-called-off", n))
                    .min_w_0()
                    .gap(px(7.))
                    .items_center()
                    // (A row of its own, on a faint plate: it is a way to
                    // another meeting, not a line of this one's text.)
                    .px(px(8.))
                    .h(px(28.))
                    .rounded(px(crate::theme::corner::SMALL))
                    .bg(t.overlay.opacity(0.5))
                    .text_size(px(12.5))
                    .text_color(t.text_tertiary)
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(div().flex_none().child(icon("calendar-x", 13., t.text_tertiary)))
                    .child(div().min_w_0().truncate().child(format!("Also at this time, canceled: {name}")))
                    .child(div().flex_none().child(icon("chevron-right", 13., t.text_tertiary)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_event(o.clone(), cx)))
            }))
        });
        // Who called it, where, and what it runs into: a label and its
        // value to a line, the values down one column.
        let fact = |name: &'static str, body: AnyElement| {
            h_flex()
                .min_w_0()
                .gap(px(12.))
                .items_start()
                .child(div().flex_none().w(px(90.)).text_size(px(12.)).line_height(px(20.)).text_color(t.text_secondary).child(name))
                .child(div().min_w_0().flex_1().text_size(px(13.5)).line_height(px(20.)).child(body))
        };
        let overlap_rows = v_flex().children(overlaps.iter().enumerate().map(|(n, o)| {
            let other = o.clone();
            h_flex()
                .id(("ev-dlg-overlap", n))
                .gap(px(7.))
                .items_start()
                .cursor_pointer()
                .hover(|d| d.underline())
                // The name is a way to that meeting.
                // Its name whole where two lines hold it, its time under it.
                .child(
                    v_flex()
                        .min_w_0()
                        .child(div().min_w_0().line_clamp(2).text_ellipsis().child(o.subject.clone()))
                        .children(o.start.zip(o.end).map(|(s, en)| div().text_size(px(12.)).line_height(px(17.)).text_color(t.text_tertiary).child(format!("{} – {}", s.format("%-I:%M"), en.format("%-I:%M %p"))))),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open_event(other.clone(), cx)))
        }));
        let details = v_flex()
            .gap(px(4.))
            .when(!e.organizer.is_empty(), |d| {
                // Their picture, as the attendees have theirs.
                let id = self.names.iter().find(|(_, name)| **name == e.organizer).map(|(id, _)| id.clone());
                let face = self.look().avatar_el(&self.shown_name(&e.organizer), id.as_deref().unwrap_or(&e.organizer), id.as_deref(), 20.);
                d.child(fact("Organizer", h_flex().gap(px(8.)).items_center().child(face).child(self.name_el(&e.organizer)).into_any_element()))
            })
            // (Not a place that only says it is a Teams meeting: Join says so.)
            .when(!(e.join_url.is_some() && e.location.trim().eq_ignore_ascii_case("Microsoft Teams Meeting")), |d| d.child(fact("Where", self.event_location_el(e, "dlg", t))))
            ;
        // What it runs into, as one block in the warning's tone: its label,
        // then each meeting with its time.
        let conflict = (!overlaps.is_empty()).then(|| {
            v_flex()
                .flex_none()
                .relative()
                .pl(px(12.))
                .pr(px(10.))
                .py(px(8.))
                .gap(px(2.))
                .rounded(px(8.))
                .overflow_hidden()
                .bg(t.warning.opacity(0.1))
                .text_size(px(13.5))
                .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(t.warning))
                .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.warning).child(if overlaps.len() == 1 { "Conflicts with another meeting" } else { "Conflicts with other meetings" }))
                .child(overlap_rows)
        });

        // The invitation's body scrolls within its card, under a scrollbar;
        // the details card above it stays put.
        // The invitation is what the sheet is for reading: as tall as its
        // text, up to a height it scrolls within.
        let mut body = v_flex()
            .id("ev-dlg-body")
            .w_full()
            .max_h(px(340.))
            .overflow_y_scroll()
            .track_scroll(&self.event_body_scroll)
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.event_body_smooth.on_wheel(&crate::ui::scroll_target::ScrollTarget::from(&this.event_body_scroll), e, window.viewport_size(), true);
                cx.notify();
            }))
            .map(|d| self.autoscroll_on_middle_click(d, &crate::ui::scroll_target::ScrollTarget::from(&self.event_body_scroll), cx))
            // (Its text at the sheet's text edge; room for its scrollbar.)
            .pr(px(4.))
            .py(px(2.))
            .gap(px(6.))
            .text_size(px(13.5));
        // Joining is the button's above: the invitation doesn't repeat it.
        let detail = self.event_details.get(&e.id);
        // A test copy opened on an event for a screenshot (see
        // `debug_open_event`) leaves the invitation's text out: it holds
        // the meeting's link and passcode, and the picture goes to a
        // reviewer.
        let for_screenshot = !crate::store::persists() && std::env::var_os("TEAMS_DEBUG_EVENT").is_some();
        match detail.and_then(|d| d.body.as_ref()).filter(|b| b.content_type.eq_ignore_ascii_case("html") && !b.content.trim().is_empty()) {
            _ if for_screenshot => {
                body = body.child(div().text_color(t.text_tertiary).child("The invitation's text is left out of this capture: it holds the meeting's link."));
            }
            // The whole invitation, as Graph hands it over.
            Some(b) => {
                let html = match &self.body_smudge {
                    Some(style) => crate::ui::streamer::redact_mentions(&b.content, style),
                    None => b.content.clone(),
                };
                body = body.child(
                    div()
                        .text_color(t.text_secondary)
                        .child(TextView::html(SharedString::from(format!("ev-{}", e.id)), html).selectable(true)),
                );
            }
            None => {
                for line in &body_lines {
                    let strong = line == "Dial in by phone" || line.starts_with("For organizers");
                    body = body.child(
                        div()
                            .when(strong, |d| d.font_weight(FontWeight::SEMIBOLD).pt(px(6.)))
                            .text_color(t.text_secondary)
                            .child(line.clone()),
                    );
                }
                if body_lines.is_empty() {
                    body = body.child(div().text_color(t.text_tertiary).child("No details in the invitation."));
                }
            }
        }

        // Who else answered how: a line that sums it up, opening to the
        // list. Your own answer is beside its buttons above, the organizer
        // on the line of facts.
        let others = |group: &str| -> Vec<&crate::api::models::GraphAttendee> {
            detail
                .map(|d| d.attendees.iter().filter(|a| response_group(&a.status.response) == group).filter(|a| a.email_address.name != e.organizer && a.email_address.name != self.my_name).collect())
                .unwrap_or_default()
        };
        const GROUPS: [(&str, &str); 4] = [("Accepted", "accepted"), ("Tentative", "tentative"), ("Declined", "declined"), ("Didn't respond", "not answered")];
        // Everyone else invited, those who accepted first; the tally says
        // how many of them have.
        let invited: Vec<&crate::api::models::GraphAttendee> = GROUPS.iter().flat_map(|(group, _)| others(group)).collect();
        let summary = match detail {
            None => "Loading…".to_string(),
            Some(_) if invited.is_empty() => "No one else invited".to_string(),
            // A few people are named with their answers; more are counted.
            Some(_) if invited.len() <= 3 => GROUPS
                .iter()
                .flat_map(|(group, word)| {
                    let said = match *word {
                        "not answered" => "hasn't answered",
                        "tentative" => "is tentative",
                        word => word,
                    };
                    others(group).into_iter().map(move |a| format!("{} {said}", self.shown_name(&a.email_address.name)))
                })
                .collect::<Vec<_>>()
                .join(" · "),
            Some(_) => {
                // (Of the others: your own answer is on the row above.)
                let mut parts = vec![match others("Accepted").len() {
                    0 => format!("{} invited · none accepted yet", invited.len()),
                    accepted => format!("{accepted} of {} accepted", invited.len()),
                }];
                parts.extend(GROUPS[1..3].iter().filter_map(|(group, word)| Some(others(group).len()).filter(|n| *n > 0).map(|n| format!("{n} {word}"))));
                parts.join(" · ")
            }
        };
        let open = self.event_tracking_open;
        let mut tracking_rows = v_flex()
            .id("ev-dlg-tracking")
            .max_h(px(220.))
            .overflow_y_scroll()
            .track_scroll(&self.event_tracking_scroll)
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.event_tracking_smooth.on_wheel(&crate::ui::scroll_target::ScrollTarget::from(&this.event_tracking_scroll), e, window.viewport_size(), true);
                cx.notify();
            }))
            .map(|d| self.autoscroll_on_middle_click(d, &crate::ui::scroll_target::ScrollTarget::from(&self.event_tracking_scroll), cx))
            .px(px(12.))
            .pb(px(10.))
            .gap(px(6.));
        for (group, _) in GROUPS {
            let members = others(group);
            if members.is_empty() {
                continue;
            }
            tracking_rows = tracking_rows.child(div().pt(px(4.)).text_size(px(12.)).text_color(t.text_secondary).child(format!("{group}: {}", members.len())));
            for a in members {
                let name = a.email_address.name.clone();
                tracking_rows = tracking_rows.child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .py(px(2.))
                        .child(self.look().avatar_el(&self.shown_name(&name), &a.email_address.address, None, 24.))
                        .child(div().map(|x| self.name_clip(x)).text_size(px(13.)).child(self.name_el(&name)))
                        .child(div().text_size(px(11.)).text_color(t.text_tertiary).child(if a.kind == "optional" { "Optional" } else { "Required" })),
                );
            }
        }
        // Their faces beside the heading: who is coming is seen before the
        // list is opened.
        let faces: Vec<AnyElement> =
            invited.iter().take(6).map(|a| self.look().avatar_el(&self.shown_name(&a.email_address.name), &a.email_address.address, None, 22.)).collect();
        // A fact like the others: its label in their column, its value
        // the faces, the tally and the way to the list.
        let tracking = v_flex()
            .relative()
            .child(
                h_flex()
                    .min_w_0()
                    .gap(px(12.))
                    .items_center()
                    .child(div().flex_none().w(px(90.)).text_size(px(12.)).line_height(px(20.)).text_color(t.text_secondary).child("Attendees"))
                    .child(
                        h_flex()
                            .id("ev-dlg-tracking-toggle")
                            // (It keeps to the sheet: a long summary is cut, its chevron stays.)
                            .min_w_0()
                            .h(px(28.))
                            .ml(px(-6.))
                            .px(px(6.))
                            .gap(px(8.))
                            .items_center()
                            .rounded(px(7.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .when(!faces.is_empty(), |d| d.child(h_flex().flex_none().gap(px(2.)).children(faces)))
                            .child(div().min_w_0().truncate().text_size(px(13.5)).text_color(t.text).child(summary))
                            // (Where there is more to unfold than the line says.)
                            .when(invited.len() > 1, |d| d.child(div().flex_none().child(icon(if open { "chevron-up" } else { "chevron-down" }, 14., t.text_secondary))))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.event_tracking_open = !this.event_tracking_open;
                                cx.notify();
                            })),
                    ),
            )
            .when(open, |d| {
                d.child(tracking_rows).child(crate::ui::scrollbar::vertical(
                    &crate::ui::scroll_target::ScrollTarget::from(&self.event_tracking_scroll),
                    &self.event_tracking_bar,
                ))
            });
        let body = div()
            .relative()
            .overflow_hidden()
            .child(body)
            .child(crate::ui::scrollbar::vertical(
                &crate::ui::scroll_target::ScrollTarget::from(&self.event_body_scroll),
                &self.event_body_bar,
            ));

        let placed = self.event_sheet_anchor(e, viewport);
        let sheet_w = placed.map_or(EVENT_SHEET_W, |(.., w)| w);
        let panel =
                v_flex()
                    // A sheet as tall as what it says: a short invitation
                    // makes a short one, a long one scrolls within it.
                    .w(px(sheet_w))
                    .max_w_full()
                    .max_h(px((f32::from(viewport.height) - 32.).max(240.)))
                    .map(|d| t.glass_dialog(d))
                    .rounded(px(12.))
                    .border_1()
                    // (A firmer edge than a dialog's: it can lie over the
                    // sidebar, whose ground is close to its own.)
                    .border_color(t.text.opacity(0.24))
                    .overflow_hidden()
                    .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .items_start()
                            .px(px(16.))
                            .min_h(px(62.))
                            .py(px(11.))
                            .border_b_1()
                            .border_color(t.border)
                            .child(
                                // Which meeting this is and when, before
                                // anything it asks of you. Its name whole,
                                // on the lines it needs (a card may have
                                // cut it); Join and close keep to their
                                // own corner.
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .map(|d| if self.prefs.streamer_mode { self.name_clip(d) } else { d.line_height(px(21.)) })
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(t.text)
                                            .child(self.name_el(&e.subject)),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(8.))
                                            .text_size(px(13.))
                                            .text_color(t.text_secondary)
                                            .child(if e.cancelled { format!("Canceled · {}", Self::event_when(e)) } else if ended { format!("Ended · {}", Self::event_when(e)) } else { Self::event_when(e) })
                                            .when(e.series, |d| d.child(div().text_color(t.text_tertiary).child("· Repeats"))),
                                    ),
                            )
                            .child(div().flex_none().w(px(12.)))
                            .child(actions)
                            .child(
                                div()
                                    .id("ev-dlg-close")
                                    .a11y_button("Close")
                                    .ml(px(10.))
                                    // (Its cross's strokes at the sheet's inset, its
                                    // plate past it.)
                                    .mr(px(-10.))
                                    .flex_none()
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(icon("x", 14., t.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.close_layer(overlay::Layer::EventModal, cx);
                                    })),
                            ),
                    )
                    .child(toolbar)
                    .child(v_flex().min_h_0().gap(px(14.)).px(px(16.)).pt(px(14.)).pb(px(16.)).children(series_note).children(conflict).child(v_flex().flex_none().gap(px(4.)).child(details).child(tracking)).children(called_off).child(body).when(has_secondary, |d| d.child(secondary)));
        // A right-click on a link (the location, or one in the invitation)
        // offers to open or copy it.
        let panel = panel.on_mouse_down(
            gpui::MouseButton::Right,
            cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                if let Some(url) = Self::link_at(e.position) {
                    cx.stop_propagation();
                    this.open_link_menu(url, e.position, cx);
                }
            }),
        );
        // Beside its card where the grid shows one (the card stays in
        // view, ringed, and the week round it undimmed); centred over a
        // dimmed window anywhere else.
        match placed {
            Some((at, corner, _)) => overlay::Overlay::popover("event-modal", at, 60).anchor(corner).dim(0.3).render(panel.into_any_element(), overlay::Layer::EventModal, cx),
            None => overlay::Overlay::modal("event-modal").dim(0.55).render(panel.into_any_element(), overlay::Layer::EventModal, cx),
        }
    }

    pub(super) fn render_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (start, _end) = self.cal_range();
        match self.cal_view {
            CalView::Month => div()
                .id("calendar")
                .size_full()
                .overflow_y_scroll()
                .child(self.render_month_grid(start, cx))
                .into_any_element(),
            CalView::Day => self.render_time_grid(start, 1, cx).into_any_element(),
            CalView::ThreeDays => self.render_time_grid(start, 3, cx).into_any_element(),
            CalView::WorkWeek => self.render_time_grid(start, 5, cx).into_any_element(),
            CalView::Week => self.render_time_grid(start, 7, cx).into_any_element(),
        }
    }

    /// Scroll the calendar time grid so the working day is visible on open,
    /// deferred one tick so the grid is laid out first.
    pub(super) fn scroll_cal_to_morning(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            let _ = this.update(cx, |this, cx| {
                // The working day whole, from 7 AM (its label, centred on
                // its line, whole) or else 8, wherever now is in it; past
                // it, now a third of the way down, the view ending by 8 PM.
                // Offsets grow negative as content scrolls up.
                use chrono::Timelike as _;
                let now = cal_now();
                let (first, last) = this.cal_range();
                let today_shown = (first..last).contains(&now.date_naive());
                let now_h = now.hour() as f32 + now.minute() as f32 / 60.;
                let view_h = f32::from(this.cal_scroll.bounds().size.height) / hour_h();
                // The days' timed meetings as hours of the day: where the
                // working day starts and ends for what is shown.
                let hours = |t: chrono::DateTime<chrono::Local>| t.hour() as f32 + t.minute() as f32 / 60.;
                let timed: Vec<(f32, f32)> = first
                    .iter_days()
                    .take_while(|d| *d < last)
                    .flat_map(|d| this.events_on(d))
                    .filter(|e| !e.all_day)
                    .filter_map(|e| Some((hours(e.start?.with_timezone(&chrono::Local)), hours(e.end?.with_timezone(&chrono::Local)))))
                    .collect();
                // From 8 when the days hold nothing timed.
                let earliest = timed.iter().map(|t| t.0).reduce(f32::min).unwrap_or(8.).floor();
                let latest = timed.iter().map(|t| t.1).fold(17.0_f32, f32::max);
                // In the working day, now a third of the way down; outside
                // it (an evening, another week) the day from its first
                // meeting, so what the week holds is what shows.
                let hour = if today_shown && now_h > earliest && now_h < latest {
                    (now_h - view_h / 3.).clamp(earliest, (latest - view_h).max(earliest)).floor()
                } else {
                    earliest
                };
                // On a whole hour, then up to the start of any event that
                // edge would cut through, so no card is shown from its middle.
                let cut = timed.iter().filter(|(start, end)| *start < hour && *end > hour).map(|(start, _)| *start).fold(hour, f32::min);
                let top = cut * hour_h() - 10.;
                this.cal_scroll.set_offset(gpui::point(px(0.), px(-top)));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cal_title(&self) -> String {
        let (start, end) = self.cal_range();
        match self.cal_view {
            CalView::Month => self.cal_anchor.format("%B %Y").to_string(),
            CalView::Day => start.format("%a, %b %-d, %Y").to_string(),
            CalView::ThreeDays | CalView::WorkWeek | CalView::Week => span_title(start, end - chrono::Duration::days(1)),
        }
    }

    /// The events of a day: timed ones by their start, all-day ones on every
    /// day they cover (a three-day PTO is on all three).
    pub(super) fn events_on(&self, day: chrono::NaiveDate) -> Vec<&EventVm> {
        self.events
            .iter()
            .filter(|e| {
                let Some(s) = e.start else { return false };
                if !e.all_day {
                    return s.date_naive() == day;
                }
                let (first, last) = all_day_span(e);
                first <= day && day <= last
            })
            .collect::<Vec<_>>()
            .tap_sort()
    }

    /// A day/week view rendered as a real time grid: an hour axis down the left,
    /// events positioned and sized by their start/end times, all-day events in a
    /// header band, and a live "now" line on today's column.
    pub(super) fn render_time_grid(
        &self,
        start: chrono::NaiveDate,
        days: i64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use chrono::{Duration, Timelike};
        let t = Theme::current(cx);
        let app = cx.entity();
        let now = cal_now();
        let today = now.date_naive();
        let now_frac = now.hour() as f32 + now.minute() as f32 / 60.0;

        // A week's weekend with nothing on it is narrower, as the month's
        // is: its width goes to the working days. Each column's share of
        // the grid's width, and where it starts.
        let weekend = |day: chrono::NaiveDate| {
            use chrono::Datelike as _;
            matches!(day.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun)
        };
        let narrow_weekend = days == 7 && (0..days).map(|i| start + Duration::days(i)).filter(|day| weekend(*day)).all(|day| self.events_on(day).is_empty());
        let weights: Vec<f32> = (0..days).map(|i| if narrow_weekend && weekend(start + Duration::days(i)) { 0.45 } else { 1. }).collect();
        let whole: f32 = weights.iter().sum::<f32>().max(1.);
        let share = |from: i64, to: i64| weights.iter().skip(from.max(0) as usize).take((to - from).max(0) as usize).sum::<f32>() / whole;
        // (A flex child with a column's share of the width.)
        fn weighted<E: Styled>(mut el: E, weight: f32) -> E {
            let style = el.style();
            style.flex_grow = Some(weight);
            style.flex_shrink = Some(1.);
            style.flex_basis = Some(gpui::relative(0.).into());
            el
        }

        // ---- Day header + all-day band ----
        let mut header = h_flex().w_full().border_b_1().border_color(t.border);
        header = header.child(div().w(px(GUTTER_W)).flex_none());
        for i in 0..days {
            let day = start + Duration::days(i);
            let is_today = day == today;
            // Today's cell is tinted under a bar in the accent, as the
            // official client marks it, and days gone by are dimmed.
            header = header.child(
                weighted(v_flex(), weights[i as usize])
                    .relative()
                    .min_w_0()
                    .items_center()
                    .py_2()
                    .gap(px(1.))
                    // Today is its date's filled circle (and the now line),
                    // no tint or bar besides: the events keep the colour.
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(if is_today { t.link() } else { t.text_tertiary })
                            .when(is_today, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(day.format("%a").to_string()),
                    )
                    .child(
                        div()
                            .size(px(30.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if day < today { t.text_tertiary } else { t.text })
                            .when(is_today, |d| d.bg(t.accent).text_color(gpui::white()))
                            .child(day.format("%-d").to_string()),
                    ),
            );
        }
        // All-day events as bars across the days they cover, in lanes so
        // none overlap (the official client's layout): a bar that began
        // before the range or runs past it says so at its edge.
        let range_end = start + Duration::days(days);
        // `(first day, last day, began before the range, runs past it, event)`.
        type Span<'a> = (i64, i64, bool, bool, &'a EventVm);
        let mut spans: Vec<Span> = Vec::new();
        for e in self.events.iter().filter(|e| e.all_day && e.start.is_some()) {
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
        let mut placed: Vec<(usize, Span)> = Vec::new();
        for span in spans {
            let lane = match lane_last.iter().position(|last| *last < span.0) {
                Some(l) => l,
                None => {
                    lane_last.push(-1);
                    lane_last.len() - 1
                }
            };
            lane_last[lane] = span.1;
            placed.push((lane, span));
        }
        const ALLDAY_ROW_H: f32 = 22.;
        // Past six lanes the band would eat the day: the rest fold into a
        // "+N" per day, as the official client does, until expanded.
        const ALLDAY_MAX_LANES: usize = 6;
        let all_lanes = lane_last.len();
        let expanded = self.cal_allday_expanded;
        let folded = !expanded && all_lanes > ALLDAY_MAX_LANES;
        let hidden_per_day: Vec<usize> = (0..days)
            .map(|col| placed.iter().filter(|(lane, (c0, c1, _, _, _))| folded && *lane >= ALLDAY_MAX_LANES && *c0 <= col && col <= *c1).count())
            .collect();
        let allday_row = (!placed.is_empty()).then(|| {
            let lanes = if folded { ALLDAY_MAX_LANES } else { all_lanes };
            let more_row = if folded { ALLDAY_ROW_H } else { 0. };
            let mut band = div().relative().flex_1().min_w_0().h(px(lanes as f32 * ALLDAY_ROW_H + more_row + 4.));
            // Column dividers, under the bars.
            let mut dividers = h_flex().absolute().inset_0();
            for weight in &weights {
                dividers = dividers.child(weighted(div(), *weight).h_full().border_r_1().border_color(t.border));
            }
            band = band.child(dividers);
            for (lane, (c0, c1, before, after, e)) in placed {
                if folded && lane >= ALLDAY_MAX_LANES {
                    continue;
                }
                let ev = e.clone();
                band = band.child(
                    div()
                        .id(SharedString::from(format!("eva-{}-{c0}", e.id)))
                        .a11y_button(event_a11y_name(e, self.prefs.streamer_mode))
                        .aria_description("All day")
                        .absolute()
                        .top(px(2. + lane as f32 * ALLDAY_ROW_H))
                        .left(gpui::relative(share(0, c0)))
                        .w(gpui::relative(share(c0, c1 + 1)))
                        .h(px(ALLDAY_ROW_H - 2.))
                        .px(px(2.))
                        // (The one the keyboard is on.)
                        .when(self.cal_focus.as_deref() == Some(e.id.as_str()), |d| d.rounded(px(5.)).border_2().border_color(t.accent))
                        .cursor_pointer()
                        .on_mouse_down(gpui::MouseButton::Left, {
                            let ev = ev.clone();
                            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                if e.click_count >= 2 {
                                    this.open_event(ev.clone(), cx);
                                }
                            })
                        })
                        .on_click(cx.listener(move |this, c: &gpui::ClickEvent, _, cx| this.event_clicked(ev.clone(), c, cx)))
                        .child(allday_chip(e, before, after, &t, self.prefs.streamer_mode)),
                );
            }
            if folded {
                let mut more = h_flex().absolute().left_0().right_0().top(px(2. + ALLDAY_MAX_LANES as f32 * ALLDAY_ROW_H)).h(px(ALLDAY_ROW_H - 2.));
                for (col, n) in hidden_per_day.iter().enumerate() {
                    more = more.child(
                        weighted(div(), weights[col])
                            .id(SharedString::from(format!("allday-more-{col}")))
                            .min_w_0()
                            .h_full()
                            .px(px(2.))
                            .when(*n > 0, |d| {
                                d.cursor_pointer()
                                    .child(
                                        div()
                                            .size_full()
                                            .rounded(px(4.))
                                            .bg(t.sidebar_item_background)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(11.))
                                            .text_color(t.text_secondary)
                                            .child(format!("+{n}")),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cal_allday_expanded = true;
                                        cx.notify();
                                    }))
                            }),
                    );
                }
                band = band.child(more);
            }
            let can_fold = all_lanes > ALLDAY_MAX_LANES;
            h_flex()
                .w_full()
                .items_start()
                .border_b_1()
                .border_color(t.border)
                .child(
                    div()
                        .id("allday-gutter")
                        .w(px(GUTTER_W))
                        .flex_none()
                        .py(px(4.))
                        .pr_2()
                        .flex()
                        .justify_end()
                        .items_center()
                        .gap(px(3.))
                        .text_size(px(10.))
                        .text_color(t.text_tertiary)
                        .when(can_fold, |d| {
                            d.cursor_pointer()
                                .hover(|d| d.text_color(t.text))
                                .child(icon(if expanded { "chevron-down" } else { "chevron-right" }, 10., t.text_tertiary))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cal_allday_expanded = !this.cal_allday_expanded;
                                    cx.notify();
                                }))
                        })
                        .child("All day"),
                )
                .child(band)
        });

        // ---- Time body ----
        let range_has_today = (0..days).any(|i| start + Duration::days(i) == today);
        // Each hour's label sits on its line (midnight's, at the very top,
        // goes without, as does one the time-now pill would cover).
        let mut gutter = v_flex().w(px(GUTTER_W)).flex_none().relative();
        // What a gesture is changing, as hours of the day: the start of a
        // meeting being carried, the edge being stretched, both ends of a
        // window being drawn. Said on the axis, where the pointer isn't
        // over it.
        let hours = |at: chrono::NaiveDateTime| at.hour() as f32 + at.minute() as f32 / 60.;
        let gesture_at: Vec<f32> = match &self.cal_drag {
            Some(CalDrag::Move { start, moved: true, .. }) => vec![hours(*start)],
            Some(CalDrag::Resize { top: true, start, .. }) => vec![hours(*start)],
            Some(CalDrag::Resize { top: false, start, end, .. }) => vec![if end.date() > start.date() { 24. } else { hours(*end) }],
            Some(CalDrag::Create { anchor_min, cur_min, .. }) if anchor_min != cur_min => {
                let (a, b) = if cur_min >= anchor_min { (*anchor_min, *cur_min) } else { (*cur_min, *anchor_min) };
                vec![a as f32 / 60., b.max(a + 30) as f32 / 60.]
            }
            _ => Vec::new(),
        };
        for h in 0..24u32 {
            let under_now = range_has_today && (h as f32 - now_frac).abs() < 0.25 || gesture_at.iter().any(|at| (h as f32 - at).abs() <= 0.3);
            gutter = gutter.child(
                div().relative().h(px(hour_h())).w_full().when(h > 0 && !under_now, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-7.))
                            .right(px(8.))
                            .text_size(px(10.))
                            .text_color(t.text_tertiary)
                            .child(format_hour(h)),
                    )
                }),
            );
        }

        // The time now, as a pill on the axis where the line crosses.
        if range_has_today {
            gutter = gutter.child(
                div()
                    .absolute()
                    .right(px(4.))
                    .top(px(now_frac * hour_h() - 9.))
                    .px(px(5.))
                    .h(px(18.))
                    .rounded(px(4.))
                    // (Filled in the line's own colour, the hour's label
                    // giving way to it when they would meet.)
                    .bg(t.accent)
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::white())
                    .child(now.format("%-I:%M").to_string()),
            );
        }

        for at in &gesture_at {
            gutter = gutter.child(
                div()
                    .absolute()
                    .right(px(4.))
                    .top(px((at * hour_h() - 9.).min(24. * hour_h() - 18.)))
                    .px(px(5.))
                    .h(px(18.))
                    .rounded(px(4.))
                    // (The text's colour, not the accent's: that one is now.)
                    .bg(t.text)
                    .flex()
                    .items_center()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.canvas)
                    .child(format_minute((at * 60.).round() as i64).trim_end_matches(" AM").trim_end_matches(" PM").to_string()),
            );
        }

        // The organizers' ids by name, for their pictures: looked up once
        // for the names the range's events carry.
        let organizers: std::collections::HashSet<&str> = self.events.iter().filter(|e| !e.all_day && !e.organizer.is_empty()).map(|e| e.organizer.as_str()).collect();
        let organizer_ids: HashMap<&str, &str> =
            self.names.iter().filter(|(_, name)| organizers.contains(name.as_str())).map(|(id, name)| (name.as_str(), id.as_str())).collect();
        let mut grid = h_flex().w_full().items_start().relative().child(gutter);
        // (The now line is today's column's alone, drawn with it; the
        // time on the axis says where it is from any other day.)
        // A day column's width as last laid out (0 before the first
        // layout): what a one-row card has for its title, start and mark.
        let grid_w = (f32::from(self.cal_scroll.bounds().size.width) - GUTTER_W).max(0.);
        for i in 0..days {
            let day = start + Duration::days(i);
            let is_today = day == today;
            let col_ix = i as usize;
            let col_w = grid_w * share(i, i + 1);
            let mut col = weighted(div(), weights[col_ix])
                .id(SharedString::from(format!("cal-col-{i}")))
                .relative()
                .min_w_0()
                .h(px(24.0 * hour_h()))
                .border_r_1()
                .border_color(t.border)
                // Today is its date's circle and the now line: no tint down
                // the column.
                // A press on empty time begins blocking out a window.
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, e: &gpui::MouseDownEvent, window, cx| {
                        if e.click_count <= 2 {
                            // (The window itself has the keyboard, for the
                            // calendar's keys and Escape.)
                            window.focus(&this.focus_handle, cx);
                            this.begin_cal_create(col_ix, day, e.position.y, e.click_count == 2, window, cx);
                        }
                    }),
                );
            if let Some(zone) = self.cal_col_zones.get(col_ix) {
                col = col.child(zone_recorder(zone));
            }
            // Outside the working day, hatched: before and after its
            // hours, and all of a day not worked.
            if let Some(work) = &self.cal_work {
                use chrono::Datelike as _;
                let hatch = gpui::pattern_slash(t.border.opacity(0.35), 1.5, 7.0);
                let spans: Vec<(u32, u32)> =
                    if work.days.contains(&day.weekday()) { vec![(0, work.start_min), (work.end_min, 24 * 60)] } else { vec![(0, 24 * 60)] };
                for (from, to) in spans.into_iter().filter(|(a, b)| a < b) {
                    col = col.child(div().absolute().left_0().right_0().top(px(from as f32 / 60. * hour_h())).h(px((to - from) as f32 / 60. * hour_h())).bg(hatch));
                }
            }
            // Hour gridlines, and a fainter one at each half hour.
            let mut lines = v_flex().absolute().inset_0();
            for _ in 0..24 {
                lines = lines.child(
                    div()
                        .relative()
                        .h(px(hour_h()))
                        .w_full()
                        .border_t_1()
                        .border_color(t.border)
                        .child(div().absolute().left_0().right_0().top(px(hour_h() / 2.)).h(px(1.)).bg(t.border.opacity(0.4))),
                );
            }
            col = col.child(lines);
            // Timed events, overlapping ones side by side: each cluster of
            // mutually overlapping events shares the column's width.
            // An event being stretched or carried shows where it is going,
            // in the day it is going to.
            let stretching = match &self.cal_drag {
                Some(CalDrag::Resize { event_id, start, end, .. }) => Some((event_id.clone(), *start, *end)),
                Some(CalDrag::Move { event_id, start, end, moved: true, .. }) => Some((event_id.clone(), *start, *end)),
                _ => None,
            };
            // The now line, across today alone. A card it crosses draws
            // it again over its own ground and under its words (see
            // `event_block`): a meeting that is on is crossed by it, and
            // its name is still read.
            if is_today {
                col = col.child(div().absolute().left_0().right_0().top(px(now_frac * hour_h())).h(px(2.)).bg(t.accent));
            }
            let mut on_day: Vec<&EventVm> = self.events_on(day);
            // The slot it is leaving holds a ghost of it until it is
            // dropped (kloq's origin ghost, at 40%).
            let ghost = match &self.cal_drag {
                Some(CalDrag::Resize { event_id, original, .. }) | Some(CalDrag::Move { event_id, original, moved: true, .. }) if original.0.date() == day => {
                    self.events.iter().find(|e| e.id == *event_id).map(|e| (e.subject.clone(), if e.calendar.is_some() { t.success } else { t.calendar_own() }, *original))
                }
                _ => None,
            };
            if let Some((subject, hue, (from, to))) = ghost {
                let top = minutes_into(day, from) as f32 / 60. * hour_h();
                let height = (((to - from).num_minutes().max(15)) as f32 / 60. * hour_h()).max(23.);
                col = col.child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .right(px(2.))
                        .top(px(top + 1.5))
                        .h(px(height - 3.))
                        .rounded(px(5.))
                        .overflow_hidden()
                        .opacity(0.4)
                        .bg(crate::theme::mix(crate::theme::mix(t.canvas, t.text, 0.11), hue, 0.07))
                        .border_1()
                        .border_dashed()
                        .border_color(hue)
                        .px(px(7.))
                        .py(px(2.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .child(div().truncate().child(title_el(&subject, self.prefs.streamer_mode))),
                );
            }
            // The one on the move, as it stands now, so its label reads
            // the time it is at.
            let moving: Option<EventVm> = stretching.as_ref().and_then(|(id, s, en)| {
                on_day.retain(|e| e.id != *id);
                if s.date() != day {
                    return None;
                }
                self.events.iter().find(|e| e.id == *id).map(|e| EventVm {
                    start: s.and_local_timezone(chrono::Local).single(),
                    end: en.and_local_timezone(chrono::Local).single(),
                    ..e.clone()
                })
            });
            on_day.extend(moving.iter());
            let mut timed: Vec<(f32, f32, &EventVm)> = on_day
                .into_iter()
                .filter(|e| !e.all_day)
                .filter_map(|e| {
                    let (s, en) = (e.start?.time(), e.end.map(|en| en.time()).filter(|_| e.end.is_some_and(|en| en.date_naive() == day)));
                    let sf = s.hour() as f32 + s.minute() as f32 / 60.0;
                    let ef = en.map(|en| en.hour() as f32 + en.minute() as f32 / 60.0).unwrap_or(if e.end.is_some() { 24.0 } else { sf + 0.5 }).max(sf + 0.25);
                    Some((sf, ef, e))
                })
                .collect();
            timed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            let (timed, _) = set_aside_cancelled(timed);
            // The window being blocked out (once the pointer has drawn
            // something: a press alone shows nothing), held there while
            // its small sheet is open.
            let drawing: Option<(i64, i64)> = match (&self.cal_drag, self.new_event.as_ref()) {
                (Some(CalDrag::Create { col: drag_col, anchor_min, cur_min, .. }), _) if *drag_col == col_ix && cur_min != anchor_min => {
                    let (a, b) = if cur_min >= anchor_min { (*anchor_min, *cur_min) } else { (*cur_min, *anchor_min) };
                    Some((a, b.max(a + 30)))
                }
                (None, Some(draft)) if draft.view == super::new_event::EventView::Quick && !draft.all_day && draft.start.date() == day => {
                    Some((minutes_into(day, draft.start), minutes_into(day, draft.end).max(minutes_into(day, draft.start) + 15)))
                }
                _ => None,
            };
            // It takes a lane among the day's meetings, so a meeting it
            // runs into is still read beside it, in its own half. (While
            // it is being made the day's overlapping meetings stand side
            // by side whatever the column's width, not stacked in a block.)
            let draft = EventVm { id: DRAFT_ID.into(), ..Default::default() };
            let too_narrow = |laid: &[(usize, usize, (f32, f32, &EventVm))]| laid.iter().map(|(_, lanes, _)| *lanes).max().is_some_and(|most| most > 1 && col_w > 0. && col_w / (most as f32) < STACK_BELOW_W);
            let laid = match drawing {
                Some((a, b)) => {
                    let mut all = timed.clone();
                    all.push((a as f32 / 60., b as f32 / 60., &draft));
                    all.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                    lay_out_lanes(&all)
                }
                None => lay_out_lanes(&timed),
            };
            // Meetings that overlap stand on one ground, in the tone the
            // agenda lists them under: a conflict is one thing to settle,
            // not two small cards to read.
            // Where the column has the width, they stand side by side, each
            // a card of its own (solid once accepted, dashed while an answer
            // is owed); only lanes too narrow to read stack in one block.
            let stack = drawing.is_none() && too_narrow(&laid);
            let mut conflicts: Vec<(f32, f32, usize)> = Vec::new();
            for (_, _, (sf, ef, _)) in laid.iter().filter(|(_, lanes, _)| stack && *lanes > 1) {
                match conflicts.last_mut() {
                    Some((_, end, count)) if *sf < *end => {
                        *end = end.max(*ef);
                        *count += 1;
                    }
                    _ => conflicts.push((*sf, *ef, 1)),
                }
            }
            // Its first line says what it is: how many meetings, over what
            // time. The cards under it are the meetings' names (the agenda
            // has each one's own time and how you answered).
            let clock = |hours: f32| {
                let minutes = (hours * 60.).round() as i64;
                let (h, m) = (minutes / 60, minutes % 60);
                let h12 = if h % 12 == 0 { 12 } else { h % 12 };
                if m == 0 { format!("{h12}") } else { format!("{h12}:{m:02}") }
            };
            for (from, to, count) in &conflicts {
                col = col.child(
                    div()
                        .absolute()
                        .left(px(1.))
                        .right(px(1.))
                        .top(px(from * hour_h() - 2.))
                        .h(px((to - from) * hour_h() + 4.))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(crate::theme::mix(t.canvas, t.text, 0.06))
                        // The block's edge in the conflict's tone; its first
                        // line says what it is.
                        .child(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(t.warning.opacity(0.85)))
                        .child(
                            div()
                                .h(px(CONFLICT_HEAD_H))
                                .pl(px(8.))
                                .pr(px(6.))
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.warning.opacity(0.9))
                                .child(if col_w > 190. {
                                    format!("{count} meetings · {} – {} {}", clock(*from), clock(*to), if *to >= 12. { "PM" } else { "AM" })
                                } else {
                                    format!("{count} meetings · {}–{}", clock(*from), clock(*to))
                                }),
                        ),
                );
            }
            // The window being made, in the lane it has.
            let draft_block = |lane: usize, lanes: usize, (a, b): (i64, i64)| {
                let lanes = lanes.max(1) as f32;
                div()
                    .absolute()
                    .left(gpui::relative(lane as f32 / lanes))
                    .w(gpui::relative(1. / lanes))
                    .top(px(a as f32 / 60. * hour_h()))
                    .h(px((b - a) as f32 / 60. * hour_h()))
                    .px(px(2.))
                    .child(
                        div()
                            .size_full()
                            .rounded(px(5.))
                            // (Opaque, so what is under it doesn't read through
                            // its own words.)
                            .bg(crate::theme::mix(t.canvas, t.accent, 0.3))
                            .border_1()
                            .border_color(t.accent)
                            .overflow_hidden()
                            .px_1()
                            .py(px(1.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            // (Its range where that fits, else its start whole:
                            // never a time cut short, as on a saved card.)
                            .child(div().truncate().child({
                                let whole = format!("{} – {}", format_minute(a), format_minute(b));
                                let room = col_w / lanes - 18.;
                                if col_w <= 0. || line_px(&whole) <= room { whole } else { format_minute(a) }
                            })),
                    )
            };
            // (The card the keyboard is on, or whose sheet is open, is
            // drawn last: its ring stands over its neighbours.)
            let mut on_top: Vec<AnyElement> = Vec::new();
            let mut stacked = vec![0usize; conflicts.len()];
            for &(lane, lanes, (sf, ef, e)) in &laid {
                if e.id == DRAFT_ID {
                    if let Some(window) = drawing {
                        col = col.child(draft_block(lane, lanes, window));
                    }
                    continue;
                }
                let ours = self.event_is_ours(e);
                let active = stretching.as_ref().is_some_and(|(id, ..)| *id == e.id);
                let room = match (days >= 7, lanes) {
                    // Side by side with room to read: a card as any other.
                    (_, 2..) if col_w / (lanes as f32) >= SIDE_BY_SIDE_MIN_W => Room::Narrow,
                    (_, 2..) => Room::Cramped,
                    (true, _) => Room::Narrow,
                    _ => Room::Wide,
                };
                // A meeting in a conflict is a label in its block: stacked
                // under the block's line, each the block's width, sharing
                // its height (the block is the time they take together;
                // the agenda has each one's own).
                let slot = (lanes > 1)
                    .then(|| conflicts.iter().position(|(from, to, _)| sf >= *from && sf < *to))
                    .flatten()
                    .map(|ix| {
                        // The lines its name needs at the cards' own size,
                        // and that share of the block; a name that needs
                        // more than the block has for it is cut at a word
                        // (the agenda has it whole).
                        let (from, to, count) = conflicts[ix];
                        let room = (to - from) * hour_h() - CONFLICT_HEAD_H - 2.;
                        // (Less the room each row's own time has at its end.)
                        let need = |subject: &str| ((subject.chars().count() as f32 * 6.4) / (col_w - 32. - 40.).max(40.)).ceil().max(1.);
                        let needs: Vec<f32> = laid.iter().filter(|(_, lanes, (s, _, _))| *lanes > 1 && *s >= from && *s < to).map(|(_, _, (_, _, e))| need(&e.subject)).collect();
                        let nth = stacked[ix];
                        stacked[ix] += 1;
                        // The lines the block holds: one to each name, and
                        // those left over to the names that need more, a
                        // line at a time from the top.
                        let holds = ((room - 3. * count as f32) / CONFLICT_LINE_H).floor();
                        if holds >= needs.len() as f32 {
                            let mut given: Vec<f32> = vec![1.; needs.len()];
                            let mut left = holds - given.len() as f32;
                            while left >= 1. {
                                let mut gave = false;
                                for (have, need) in given.iter_mut().zip(&needs) {
                                    if left >= 1. && *have < *need {
                                        *have += 1.;
                                        left -= 1.;
                                        gave = true;
                                    }
                                }
                                if !gave {
                                    break;
                                }
                            }
                            // A name is whole or it is one line: never a
                            // second line that is cut short too.
                            for (have, need) in given.iter_mut().zip(&needs) {
                                if *have < *need {
                                    *have = 1.;
                                }
                            }
                            let total: f32 = given.iter().sum::<f32>().max(1.);
                            let before: f32 = given.iter().take(nth).sum();
                            let own = given.get(nth).copied().unwrap_or(1.);
                            (from * hour_h() + CONFLICT_HEAD_H + room * before / total + 1.5, room * own / total - 3., own as usize, nth)
                        } else {
                            let each = room / count as f32;
                            (from * hour_h() + CONFLICT_HEAD_H + nth as f32 * each + 1.5, each - 3., 1, nth)
                        }
                    });
                // (Ringed: its sheet is open, or the keyboard is on it.)
                let picked = self.event_modal.as_ref().is_some_and(|open| open.id == e.id) || self.cal_focus.as_deref() == Some(e.id.as_str());
                let shares_time = !e.cancelled && laid.iter().any(|&(_, _, (from, to, other))| other.id != e.id && !other.cancelled && from < ef && sf < to);
                let at = match slot {
                    Some((top, height, lines, row)) => Placement { top, height: height.max(14.), lane: 0, lanes: 1, room: Room::Cramped, width: col_w, in_conflict: true, lines, row, picked, shares_time: false },
                    None => Placement { top: sf * hour_h(), height: ((ef - sf) * hour_h()).max(23.0), lane, lanes, room, width: col_w / lanes.max(1) as f32, in_conflict: false, lines: 0, row: 0, picked, shares_time },
                };
                // A label isn't carried or stretched: where it sits isn't its time.
                let ours = ours && slot.is_none();
                // A shared calendar's own events (the department's PTO) are
                // organized by the calendar itself: its picture says nothing.
                let avatar = (room != Room::Cramped && !e.organizer.is_empty() && e.calendar.as_deref() != Some(e.organizer.as_str())).then(|| {
                    let id = organizer_ids.get(e.organizer.as_str()).copied();
                    self.look().avatar_el(&self.shown_name(&e.organizer), id.unwrap_or(&e.organizer), id, 16.)
                });
                let block = event_block(e, &t, at, &app, self.prefs.streamer_mode, ours.then_some(col_ix), active, avatar);
                if picked {
                    on_top.push(block);
                } else {
                    col = col.child(block);
                }
            }
            col = col.children(on_top);
            // The now line's dot marks today's column; the line itself
            // runs across every day, below.
            if is_today {
                col = col.child(
                    div()
                        .absolute()
                        .top(px(now_frac * hour_h() - 3.))
                        .left(px(-3.))
                        .size(px(8.))
                        .rounded_full()
                        .bg(t.accent),
                );
            }
            grid = grid.child(col);
        }

        v_flex()
            .size_full()
            // (The last day's cards clear of the window's edge, as the
            // first day's are of the hours.)
            .pr(px(10.))
            .child(header)
            .children(allday_row)
            .child(
                div()
                    .id("cal-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.cal_scroll)
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        this.cal_smooth.on_wheel(&ScrollTarget::from(&this.cal_scroll), e, window.viewport_size(), true);
                        cx.notify();
                    }))
                    .map(|d| self.autoscroll_on_middle_click(d, &ScrollTarget::from(&self.cal_scroll), cx))
                    .child(grid),
            )
    }

    pub(super) fn render_month_grid(
        &self,
        grid_start: chrono::NaiveDate,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use chrono::Datelike;
        let t = Theme::current(cx);
        let now = cal_now();
        let today = now.date_naive();
        let month = self.cal_anchor.month();
        let weekdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        // The weeks the month has days in: five for most, not always six.
        let first = self.cal_anchor.with_day(1).unwrap_or(self.cal_anchor);
        let weeks = (((super::new_event::shift_month(first, true) - grid_start).num_days() as f32) / 7.).ceil().clamp(4., 6.) as i64;
        // The entries a cell has the height for, under its date (the
        // last line an overflow's "+N more" when there are more).
        let row_h = (self.window_h - 44. - 26.) / weeks as f32;
        let room = (((row_h - 10. - 24.) / 18.).floor() as usize).max(2);
        // A weekend with nothing on it gives its width to the working days.
        let weekend_empty = (0..weeks).all(|week| [0, 6].iter().all(|dow| self.events_on(grid_start + chrono::Duration::days(week * 7 + dow)).is_empty()));
        let weekend_w = if weekend_empty { 48. } else { self.chat_area_w / 7. };
        let weekday_w = (self.chat_area_w - 2. * weekend_w) / 5.;
        let col_w = |dow: i64| if dow == 0 || dow == 6 { weekend_w } else { weekday_w };
        let mut grid = v_flex().h_full();
        grid = grid.child(
            h_flex().border_b_1().border_color(t.border).children(weekdays.iter().enumerate().map(|(dow, w)| {
                div()
                    .w(px(col_w(dow as i64)))
                    .flex_none()
                    .py_1()
                    .text_size(px(11.))
                    .text_color(t.text_tertiary)
                    .child(*w)
            })),
        );
        for week in 0..weeks {
            let mut row = h_flex().flex_1().min_h_0();
            for dow in 0..7 {
                let day = grid_start + chrono::Duration::days(week * 7 + dow);
                let in_month = day.month() == month;
                let is_today = day == today;
                let mut cell = v_flex()
                    .w(px(col_w(dow)))
                    .flex_none()
                    .min_w_0()
                    .h_full()
                    .py_1()
                    .px(px(2.))
                    .gap_0p5()
                    .border_1()
                    .border_color(t.border)
                    .when(!in_month, |d| d.opacity(0.45));
                // (Its date opens the day.)
                let date = div()
                        .id(SharedString::from(format!("month-day-{day}")))
                        .size(px(22.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(t.text_secondary)
                        .cursor_pointer()
                        .when(!is_today, |d| d.hover(|d| d.bg(t.overlay)))
                        .when(is_today, |d| d.bg(t.accent).font_weight(FontWeight::SEMIBOLD).text_color(gpui::white()))
                        .child(day.format("%-d").to_string())
                        .on_click(cx.listener(move |this, _, _, cx| this.open_day(day, cx)));
                // Our own calendar's first: a department calendar's PTO
                // would otherwise fill every cell ahead of our meetings.
                let mut evs = self.events_on(day);
                // (What was cancelled last: it takes no line from a meeting still on.)
                evs.sort_by_key(|e| (e.cancelled, e.calendar.is_some(), !e.all_day, e.start));
                // The cell's lines go to the meetings still on: one each,
                // then a second to those that need it, and only then to
                // what was cancelled. What doesn't fit is counted beside
                // the date, so it takes no line from a name. Widths are
                // judged by the letters.
                let cell_w = col_w(dow);
                // (Of a row: the cell's padding and its own, its mark and
                // gaps; then its start's.)
                // (Widths by the letters, at the row's sizes: a name's, and
                // its own start's with the gap before it.)
                let row_over = 23.;
                let name_px = |e: &EventVm| line_px(shown_subject(e)) * 0.89;
                let time_px = |e: &EventVm| e.start.map_or(0., |s| line_px(&s.format("%-I:%M").to_string()) * 0.82 + 4.);
                // One line a meeting, its start in quieter text at the
                // row's end: left out only where the name would be left
                // under eight letters' room and doesn't fit beside it
                // (its time is then under the pointer).
                // (And where the name is whole without its start but cut
                // beside it, the name has the row: it is what tells one
                // meeting from another.)
                let timed_row = |e: &EventVm| {
                    let room = cell_w - row_over;
                    !e.all_day && (name_px(e) + time_px(e) <= room || (room - time_px(e) >= 46. && name_px(e) > room - 3.))
                };
                let live_n = evs.iter().filter(|e| !e.cancelled).count();
                let mut plan: Vec<&EventVm> = evs.iter().filter(|e| !e.cancelled).take(room).copied().collect();
                let spare = room.saturating_sub(plan.len());
                plan.extend(evs.iter().filter(|e| e.cancelled).take(spare).copied());
                let more = evs.len() - plan.len();
                // (Only cancelled ones left out: said as that.)
                let more_words = if live_n <= room { format!("+{more} canceled") } else { format!("+{more} more") };
                // Meetings that share a time on it: the conflict's own
                // colour beside its date, as the bar counts them.
                let clashes = self.day_conflicts(day);
                cell = cell.child(
                    h_flex()
                        .items_center()
                        .gap(px(5.))
                        .child(date)
                        .children((clashes > 0).then(|| {
                            let tip = SharedString::from(if clashes == 1 { "Meetings here share a time".to_string() } else { format!("{clashes} groups of meetings here share a time") });
                            div()
                                .id(SharedString::from(format!("month-clash-{day}")))
                                .size(px(7.))
                                .rounded_full()
                                .bg(t.warning)
                                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        }))
                        .child(div().flex_1())
                        .children((more > 0).then(|| {
                            // (The rest are a click away, in the day.)
                            div()
                                .id(SharedString::from(format!("month-more-{day}")))
                                .px_1()
                                .rounded_sm()
                                .text_size(px(10.5))
                                .text_color(t.text_tertiary)
                                .cursor_pointer()
                                .hover(|d| d.bg(t.overlay).text_color(t.text))
                                .child(more_words)
                                .on_click(cx.listener(move |this, _, _, cx| this.open_day(day, cx)))
                        })),
                );
                // As Google's month reads: an all-day event a bar in its
                // calendar's colour, a timed one a mark, its name, then
                // its start. The mark is how you answered, as the grid's
                // cards say it: its calendar's dot once accepted (or
                // yours), a ring while an answer is owed, a question for
                // tentative, a barred circle for declined.
                for e in plan {
                    let ev = e.clone();
                    let hue = if e.calendar.is_some() { t.success } else { t.calendar_own() };
                    let focused = self.cal_focus.as_deref() == Some(e.id.as_str());
                    let name = shown_subject(e);
                    let time = e.start.filter(|_| timed_row(e)).map(|s| s.format("%-I:%M").to_string());
                    let answer = drawn_response(e);
                    let declined = !e.cancelled && answer == Some("Declined");
                    // (What has ended stands back, as its card does on the grid.)
                    let past = e.end.is_some_and(|end| end < now);
                    let mark: AnyElement = match answer {
                        // (Called off: nothing to answer, as in the agenda.)
                        _ if e.cancelled => div().into_any_element(),
                        Some("Accepted") | Some("Organizer") => div().size(px(6.)).rounded_full().bg(hue).into_any_element(),
                        Some("TentativelyAccepted") => icon("circle-help", 10., t.text).into_any_element(),
                        Some("Declined") => icon("ban", 10., t.text_tertiary).into_any_element(),
                        _ => div().size(px(7.)).rounded_full().border_1().border_color(t.text).into_any_element(),
                    };
                    let said = match answer {
                        _ if e.cancelled => "Canceled",
                        Some("Organizer") => "Your meeting",
                        Some("Accepted") => "Accepted",
                        Some("TentativelyAccepted") => "Tentative",
                        Some("Declined") => "Declined",
                        _ => "Not answered",
                    };
                    let detail = match (e.start, e.end) {
                        (Some(s), Some(en)) if !e.all_day => format!("{} – {} · {said}", s.format("%-I:%M"), en.format("%-I:%M %p")),
                        _ => String::new(),
                    };
                    let tip = event_tip(name.to_string(), detail.clone());
                    // An all-day event that runs over days is one bar
                    // across their cells: its name on its first day (or
                    // the week's), its ends square where it goes on.
                    let (first_day, last_day) = if e.all_day { all_day_span(e) } else { (day, day) };
                    let (from_before, runs_on) = (first_day < day && dow > 0, last_day > day && dow < 6);
                    cell = cell.child(
                        h_flex()
                            // (Its day in its id: one that runs over days has a row in each.)
                            .id(SharedString::from(format!("evm-{}-{day}", e.id)))
                            .a11y_button(event_a11y_name(e, self.prefs.streamer_mode))
                            .aria_description(if detail.is_empty() { "All day".to_string() } else { detail })
                            .map(|d| self.name_clip(d))
                            .gap(px(3.))
                            .text_size(px(11.5))
                            .px(px(1.))
                            .rounded_sm()
                            .text_color(if declined { t.text_tertiary } else { t.text })
                            .when(e.all_day, |d| d.bg(hue.opacity(0.18)))
                            .when(past, |d| d.opacity(0.55))
                            .hover(|d| d.bg(hue.opacity(0.26)))
                            // (The one the keyboard is on.)
                            .when(focused, |d| d.bg(t.overlay_strong).border_1().border_color(t.accent))
                            .when(e.cancelled, |d| d.line_through().text_color(t.text_tertiary))
                            .when(!self.prefs.streamer_mode, |d| d.tooltip(tip))
                            // (Out to the cell's own edge, over its padding and rule.)
                            .when(from_before, |d| d.ml(px(-3.)).rounded_l_none())
                            .when(runs_on, |d| d.mr(px(-3.)).rounded_r_none())
                            .when(!e.all_day, |d| d.child(div().flex_none().w(px(9.)).flex().justify_center().child(mark)))
                            .cursor_pointer()
                            .on_mouse_down(gpui::MouseButton::Left, {
                                let ev = ev.clone();
                                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                    if e.click_count >= 2 {
                                        this.open_event(ev.clone(), cx);
                                    }
                                })
                            })
                            .on_click(cx.listener(move |this, c: &gpui::ClickEvent, _, cx| this.event_clicked(ev.clone(), c, cx)))
                            .child(div().flex_1().min_w_0().truncate().child(if from_before { "\u{a0}".into_any_element() } else { self.name_el(name) }))
                            .children(time.map(|time| div().flex_none().text_size(px(10.)).text_color(t.text_tertiary).child(time))),
                    );
                }
                row = row.child(cell);
            }
            grid = grid.child(row);
        }
        grid
    }
}


/// Format a 0..24 hour as a compact 12-hour label, e.g. `9 AM`, `12 PM`.
fn format_hour(h: u32) -> String {
    let (h12, ap) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{} {}", h12, ap)
}

/// A pill shown in the all-day band above the time grid.
/// A compact event card used inside week-view day columns.
/// The first and last day an all-day event covers: its end is the
/// midnight after its last day, so an end at midnight means "up to but
/// not including" that date.
fn all_day_span(e: &EventVm) -> (chrono::NaiveDate, chrono::NaiveDate) {
    use chrono::Timelike;
    let first = e.start.map(|s| s.date_naive()).unwrap_or_default();
    let last = match e.end {
        Some(en) if en.date_naive() > first => {
            let at_midnight = en.hour() == 0 && en.minute() == 0;
            if at_midnight { en.date_naive() - chrono::Duration::days(1) } else { en.date_naive() }
        }
        _ => first,
    };
    (first, last.max(first))
}

/// An all-day bar: the subject in its calendar's colour (as the timed
/// cards have it), and an edge mark where it continues past the visible
/// days.
fn allday_chip(e: &EventVm, continues_before: bool, continues_after: bool, t: &Theme, streamer: bool) -> AnyElement {
    let hue = if e.calendar.is_some() { t.success } else { t.calendar_own() };
    h_flex()
        .size_full()
        .map(|d| clip_name(d, streamer))
        .relative()
        .overflow_hidden()
        .pl(px(if continues_before { 4. } else { 8. }))
        .pr_1()
        .gap(px(4.))
        .items_center()
        .rounded(px(4.))
        .bg(hue.opacity(if e.cancelled { 0.06 } else { 0.18 }))
        .hover(|d| d.bg(hue.opacity(0.26)))
        .when(!continues_before, |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(hue)))
        .text_size(px(11.))
        .text_color(t.text)
        .when(continues_before, |d| d.child(div().text_color(t.text_tertiary).child("‹")))
        .child(div().min_w_0().truncate().when(e.cancelled, |d| d.line_through().text_color(t.text_tertiary)).child(title_el(&e.subject, streamer)))
        .child(div().flex_1())
        .when(continues_after, |d| d.child(div().text_color(t.text_tertiary).child("›")))
        .into_any_element()
}

/// An event positioned within a day column: `top`/`height` are pixel offsets
/// from the top of the 24-hour grid.
/// Assign each (start, end, event) a lane within its cluster of overlapping
/// events, returning `(lane, lanes in cluster, item)`. Input sorted by start.
pub(super) fn lay_out_lanes<T: Copy>(items: &[(f32, f32, T)]) -> Vec<(usize, usize, (f32, f32, T))> {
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

/// Where an event's block sits in its day column: its top and height in
/// pixels, and its lane among the `lanes` of events overlapping it.
struct Placement {
    top: f32,
    height: f32,
    lane: usize,
    lanes: usize,
    room: Room,
    /// The card's width in px, 0 when not yet known.
    width: f32,
    /// It overlaps another: its block's line gives the time, the card
    /// the meeting's name.
    in_conflict: bool,
    /// The lines a conflict's label has for its name.
    lines: usize,
    /// Which of its conflict's rows it is, from the top.
    row: usize,
    /// Its sheet is open beside it.
    picked: bool,
    /// Another meeting that is still on is at its time (a cancelled one
    /// beside it is no conflict).
    shares_time: bool,
}

/// The line height of a name in a conflict's block.
const CONFLICT_LINE_H: f32 = 14.;

/// The height of a conflict block's first line.
const CONFLICT_HEAD_H: f32 = 17.;
/// An event's sheet across.
const EVENT_SHEET_W: f32 = 460.;
/// The narrowest a lane is for meetings to stand side by side as cards.
const SIDE_BY_SIDE_MIN_W: f32 = 92.;
/// The narrowest a lane is before a day's overlapping meetings are
/// stacked in one block instead: two side by side fit a Work week's
/// column, not a Week's.
const STACK_BELOW_W: f32 = 62.;
/// The id the window being made has among a day's meetings, for its lane.
const DRAFT_ID: &str = "\u{0}draft";

/// The time the calendar takes as now: the clock's, or in a test copy
/// `TEAMS_DEBUG_NOW=HH:MM` today, so the now line can be looked at
/// whatever the hour.
pub(super) fn cal_now() -> chrono::DateTime<chrono::Local> {
    let now = chrono::Local::now();
    if crate::store::persists() {
        return now;
    }
    std::env::var("TEAMS_DEBUG_NOW")
        .ok()
        .and_then(|at| chrono::NaiveTime::parse_from_str(&at, "%H:%M").ok())
        .and_then(|at| now.date_naive().and_time(at).and_local_timezone(chrono::Local).single())
        .unwrap_or(now)
}

/// How the user answered a meeting, as the calendar draws it: the
/// service's word, or in a test copy that asks for it one of the answers
/// still owed in turn, so each can be looked at (see `cal_debug`).
pub(super) fn drawn_response(e: &EventVm) -> Option<&str> {
    let answer = e.response.as_deref();
    if !cal_debug("TEAMS_DEBUG_CAL_ANSWERS") {
        return answer;
    }
    // (`=all` turns the accepted ones too, a different answer each day,
    // so a daily meeting's strip shows every mark across a week.)
    if std::env::var("TEAMS_DEBUG_CAL_ANSWERS").is_ok_and(|which| which == "all") {
        use chrono::Datelike as _;
        let day = e.start.map_or(0, |s| s.weekday().num_days_from_monday() as usize);
        return [Some("Accepted"), None, Some("TentativelyAccepted"), Some("Declined")][(e.subject.len() + day) % 4];
    }
    if matches!(answer, Some("Accepted") | Some("Organizer")) {
        return answer;
    }
    [None, Some("TentativelyAccepted"), Some("Declined")][e.subject.len() % 3]
}

/// What a meeting says under the pointer: its whole name, on as many
/// lines as it needs in a narrow column, with its time and your answer
/// under it.
/// An event's name in the accessibility tree, as its card shows it.
fn event_a11y_name(e: &EventVm, streamer: bool) -> String {
    let name = shown_subject(e);
    if streamer { crate::ui::streamer::scramble(&name) } else { name.to_string() }
}

fn event_tip(name: String, detail: String) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |window, cx| {
        let (name, detail) = (name.clone(), detail.clone());
        gpui_component::tooltip::Tooltip::element(move |_, _| {
            v_flex().max_w(px(280.)).gap(px(1.)).child(div().child(name.clone())).when(!detail.is_empty(), |d| d.child(div().opacity(0.7).child(detail.clone())))
        })
        .build(window, cx)
    }
}

/// How much width an event's card has across.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Room {
    /// A short card has its start beside the title.
    Wide,
    /// A full week's column: the title has the row to itself.
    Narrow,
    /// Events side by side: the time is the start alone, and the
    /// organizer's picture is left to the flyout.
    Cramped,
}


/// An event's card in its day column: its title, then as height allows
/// its time and place and the organizer's picture; how you answered shows
/// in its outline.
/// `ours` names the day column when the event is ours to stretch by its
/// edges (a grip shows on hover); `active` draws it as the one being
/// stretched or carried, its time reading where it is going.
fn event_block(e: &EventVm, t: &Theme, at: Placement, app: &Entity<AppRoot>, streamer: bool, ours: Option<usize>, active: bool, avatar: Option<AnyElement>) -> AnyElement {
    let Placement { top, height, lane, lanes, room, width, in_conflict, lines, row, picked, shares_time } = at;
    // (A test copy's look at every answer: see `drawn_response`.)
    let stand_in;
    let e = if drawn_response(e) != e.response.as_deref() {
        stand_in = EventVm { response: drawn_response(e).map(String::from), ..e.clone() };
        &stand_in
    } else {
        e
    };
    // Shared calendars get the second hue so they read apart from your own.
    let hue = if e.calendar.is_some() { t.success } else { t.calendar_own() };
    // Opaque, the canvas tinted with the hue, so what is under a card (the
    // now line, a gridline) doesn't show through it.
    // A neutral raised card, the calendar's colour in its leading bar
    // alone, so a week of events isn't one colour.
    // How you answered is the card's own treatment: accepted (or yours) a
    // block faintly tinted in its calendar's colour, that colour down its
    // edge, under a semibold title; an answer still owed a faint neutral
    // ground inside a hairline, a ring before its regular title.
    let answered = matches!(e.response.as_deref(), Some("Accepted") | Some("Organizer"));
    // What has ended is told apart from how you answered: the same
    // treatment for its answer, its ground and edge at half strength and
    // its words a step back, still easy to read.
    let past = !active && e.end.is_some_and(|end| end < cal_now());
    let fill = if e.cancelled {
        t.canvas
    } else if active {
        crate::theme::mix(t.raised, hue, 0.3)
    } else {
        // One ground for every card, the faintest tint of its calendar's
        // colour: how you answered is the mark before its name, alone.
        crate::theme::mix(crate::theme::mix(t.canvas, t.text, 0.11), hue, 0.07)
    };
    let fill = if past { crate::theme::mix(t.canvas, fill, 0.35) } else { fill };
    // One still to answer is hollow: the page's ground inside an outline
    // in its calendar's colour, as an invitation is drawn the world over.
    // (No glyph before a name: a ring read as a letter of it.)
    let hollow = !answered && !e.cancelled && !active && !in_conflict;
    // Its answer in words after its time, where the card has the room:
    // the outline is not left to be learned.
    let cue = match e.response.as_deref() {
        _ if !hollow || past => None,
        Some("TentativelyAccepted") => Some("Tentative"),
        Some("Declined") => Some("Declined"),
        _ => Some("Not answered"),
    };
    let fill = if hollow { t.canvas } else { fill };
    // Beside another meeting, a card is half a column: its title has two
    // lines at most, and where it is narrow its time is its start alone,
    // written as every card writes one (the sheet has the range).
    let side = lanes > 1 && !in_conflict && room != Room::Cramped;
    // What is yet to be answered, a tentative yes and a no are told apart
    // by a small mark (after a strip's name, in a card's corner): a dot in
    // the accent for one that waits on you, a question for tentative, a
    // barred circle for declined. (Nothing on what has ended.)
    // (In a conflict's block a row has no outline to be hollow, and
    // keeps its mark. So does what has ended, a step back: which answer
    // it had is still told.)
    let unanswered = !answered && !e.cancelled && !active;
    let mark_tone = if past { t.text_tertiary } else { t.text };
    let mark = |size: f32| -> Option<AnyElement> {
        match e.response.as_deref() {
            _ if !unanswered => None,
            Some("TentativelyAccepted") => Some(icon("circle-help", size, mark_tone).into_any_element()),
            Some("Declined") => Some(icon("ban", size, if past { t.text_tertiary } else { t.text_secondary }).into_any_element()),
            // A ring, as in the month and the agenda: hollow reads as
            // still open, a filled dot as settled. (The text's own colour:
            // the accent is left to today, now and what is pressed.)
            _ => Some(div().size(px(10.)).rounded_full().border_2().border_color(mark_tone).into_any_element()),
        }
    };
    let declined = unanswered && e.response.as_deref() == Some("Declined");
    // Whether a line of the card's 12 px text fits its width (by its
    // letters; a width not yet known fits anything).
    // (Its lane's 3 each side, the card's border and its 7 and 6 of
    // padding, and a little over for letters wider than the estimate.)
    let fits = |text: &str| width <= 0. || line_px(text) <= width - 26.;
    let whole_range = match (e.start, e.end) {
        (Some(s), Some(en)) => {
            let same_half = s.format("%p").to_string() == en.format("%p").to_string();
            format!("{} – {}", s.format(if same_half { "%-I:%M" } else { "%-I:%M %p" }), en.format("%-I:%M %p"))
        }
        (Some(s), None) => s.format("%-I:%M %p").to_string(),
        _ => String::new(),
    };
    // The time is never cut: its whole range where that fits, else the
    // range with its end's half of the day alone ("11:30 – 12:00 PM"),
    // else its two times alone (the grid says which half), else its start.
    let range = match (e.start, e.end) {
        (Some(s), _) if room == Room::Cramped => s.format("%-I:%M %p").to_string(),
        (Some(s), Some(en)) if !fits(&whole_range) => {
            let compact = format!("{} – {}", s.format("%-I:%M"), en.format("%-I:%M %p"));
            let bare = format!("{} – {}", s.format("%-I:%M"), en.format("%-I:%M"));
            if fits(&compact) {
                compact
            } else if fits(&bare) {
                bare
            } else {
                s.format("%-I:%M %p").to_string()
            }
        }
        _ => whole_range.clone(),
    };
    // A link for a place (a meeting's join URL pasted in) says less than
    // its name: a Teams link is "Microsoft Teams", any other is left out.
    // A place only when it's somewhere: "Microsoft Teams Meeting", a join
    // link or a pasted URL says nothing a card needs (the flyout has it).
    let place = if e.location.starts_with("http") || e.location.starts_with("Microsoft Teams") {
        String::new()
    } else {
        e.location.clone()
    };
    // Rows as the card's height has room, read top down as the official
    // client and Google's do: the title alone (its start beside it), then
    // the time under it, then the place.
    // A half-hour meeting has two rows, its title over its time.
    // (A half-hour's card too: two lines in it sat against its edges.)
    // A half-hour's card whose name doesn't fit a line with its start gives
    // both its lines to the name (the grid says when); so does a narrow
    // card beside another, on as many lines as it has.
    // Two forms and no third: a strip too short for two lines is its name
    // with its start at its end; any taller card, a half-hour's included,
    // is its name over its time's range.
    let one_row = height < 34.0 && !in_conflict;
    let cramped = room == Room::Cramped;
    // A meeting that is on, or starts within five minutes, has Join on
    // its card: the pre-join screen, as its sheet's Join opens.
    let joinable = !e.cancelled
        && e.join_url.is_some()
        && e.start.zip(e.end).is_some_and(|(s, en)| {
            let now = cal_now();
            now >= s - chrono::Duration::minutes(5) && now < en
        });
    // Join and the card's time share the line under its name where the
    // time (its start, at the least) fits beside the button; in a
    // narrower card the time keeps its line and Join has one under it.
    let beside_join = |text: &str| width <= 0. || line_px(text) + 44. <= width - 20.;
    let join_under = joinable && !one_row && !in_conflict && !e.start.is_some_and(|s| beside_join(&s.format("%-I:%M %p").to_string()));
    let join_line = if join_under { 20. } else { 0. };
    // The title comes first: it wraps to a second line where there's
    // height, the time and place take the rows left under it, and side by
    // side a card is the title and its start alone, the place and the
    // organizer's picture left to the flyout.
    // A half-hour card is one form: its title on a line, its time under it.
    let wrap_title = (!one_row && height >= 48.0 || in_conflict) && !streamer;
    // A line for its time wherever the card has the height (side by side,
    // the start alone).
    // Side by side, the card's width goes to its title, a third line
    // where the time would be (the flyout has the time).
    // Side by side, a long title takes the line its time would have:
    // the title is what tells the card from its neighbour, and the grid
    // says when it starts.
    let shows_time = !one_row && !in_conflict;
    // Side by side, the title has the lines its height leaves over the
    // time's, and is cut at a word, not through one.
    // A conflict's label has its slot's lines, set close.
    let title_rows = if in_conflict {
        lines.max(1)
    } else if cramped {
        (((height - 8. - join_line - if shows_time { 16. } else { 0. }) / 15.).floor() as usize).max(1)
    } else {
        // The lines its height holds, under its own padding and over its
        // time's row: two in a half hour, a third in an hour.
        let pad = if height < 40. { 4. } else { 8. };
        // (Beside another meeting its lines are set a pixel closer, so an
        // hour's card holds three of its name over its time.)
        let line = if side || height < 48. || join_under { 15. } else { 16. };
        // (With Join on the card the line under the name is taller, and
        // the name has two lines at most: Join and the time are whole.)
        (((height - 2. - pad - join_line - if shows_time { line } else { 0. }) / line).floor() as usize).clamp(1, if joinable { 2 } else { 3 })
    };
    // (What was cancelled is struck through: it needn't say "Canceled:" too.)
    let name = shown_subject(e);
    // In a conflict's block each meeting says its own time at its row's
    // end, as briefly as the block's heading does ("9–9:15"): the block is
    // the time they take together, and one of them may be a quarter of it.
    let own_time = e.start.zip(e.end).filter(|_| in_conflict).map(|(s, en)| {
        let brief = |at: chrono::DateTime<chrono::Local>| at.format(if at.format("%M").to_string() == "00" { "%-I" } else { "%-I:%M" }).to_string();
        format!("{}–{}", brief(s), brief(en))
    });
    // (A conflict's row of one line is cut where its room ends, by the
    // layout: cut at a word it gave up letters the row had room for.)
    let subject = if cramped && wrap_title && width > 0. && !(in_conflict && title_rows <= 1) {
        // (Less the room its answer's mark has in its corner.)
        cut_at_word(name, ((width - if in_conflict { 30. + own_time.as_deref().map_or(0., |time| line_px(time) + 2.) } else if unanswered { 29. } else { 14. }) / if in_conflict { 6.3 } else { 6.9 }).floor() as usize, title_rows)
    } else {
        name.to_string()
    };
    let shows_place = height >= if wrap_title { 74.0 } else { 58.0 } && !place.is_empty() && !cramped;
    // The organizer's picture where the card has a third row's height: on
    // two rows the time line is the time's and the mark's.
    // The organizer's picture only where a card has room to spare (an
    // hour, a column to itself in a day or two's view): in a week the
    // width is the meeting's name's.
    let avatar = avatar.filter(|_| !cramped && height >= 56.0 && width >= 220.);
    let ev = e.clone();
    let grips_app = app.clone();
    let app = app.clone();
    let lanes = lanes.max(1) as f32;
    let group = SharedString::from(format!("evb-{}", e.id));
    // Laid out as Google Calendar's cards are. A one-row card is its
    // title, then its start in lighter text ("9am", "9:30am"); a taller one
    // has the title over a line for its time. How you answered is the fill
    // (your calendar's colour once accepted, a neutral outlined card while
    // an answer is owed) and a small mark at the trailing edge that says
    // the same: a check, or a hollow ring.
    // A strip always says when: its whole range beside a name that leaves
    // the room, else its start alone (the grid says which half of the
    // day), the name cut to make way. Widths are from the letters.
    let start = e.start.filter(|_| one_row && (width <= 0. || width >= if cramped { 58. } else { 76. })).map(|s| {
        let whole = match e.end {
            Some(en) => format!("{} – {}", s.format("%-I:%M"), en.format("%-I:%M %p")),
            None => s.format("%-I:%M %p").to_string(),
        };
        if width <= 0. || line_px(&e.subject) + line_px(&whole) + 10. <= width - 13. { whole } else { s.format("%-I:%M").to_string() }
    });
    // (Its start gives way before the name is left under ten letters'
    // room: the strip's own place on the grid says when.)
    // (Judged with a mark's room kept whatever the answer, so the
    // strips of one meeting down a week read alike; beside another
    // meeting too.)
    let start = start.filter(|time| width <= 0. || width - 13. - line_px(time) - 26. >= line_px(name).min(65.));
    let join_pill = joinable
        .then(|| e.join_url.clone())
        .flatten()
        .map(|url| {
            let (app, subject) = (app.clone(), e.subject.clone());
            div()
                .id(SharedString::from(format!("evj-{}", e.id)))
                .a11y_button("Join")
                .flex_none()
                .h(px(18.))
                .px(px(7.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                // (On one you declined it stands back, outlined: still
                // the way in, no longer the column's loudest thing.)
                .map(|d| if declined { d.border_1().border_color(t.border_strong).text_color(t.text_secondary) } else { d.bg(t.accent).text_color(gpui::white()) })
                .cursor_pointer()
                .hover(|d| d.opacity(0.9))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    app.update(cx, |this, cx| this.start_call(&url, Some(subject.clone()), cx));
                })
                .child("Join")
                .into_any_element()
        });
    let (strip_join, card_join) = if one_row || in_conflict { (join_pill, None) } else { (None, join_pill) };
    // A strip with a day's width to itself has its time beside its name,
    // not a column's width away; in a week's column the starts keep to
    // the trailing edge, where they line up.
    let roomy_strip = one_row && width >= 200.;
    // (A strip with Join on it leaves its start to the grid.)
    let start = start.filter(|_| strip_join.is_none());
    // A card's line under its name: its time (never cut), then its
    // answer in words where the whole line still fits. Beside Join the
    // time is still whole: its range where that fits beside the button,
    // else its two times alone, else its start.
    let time_line = match (&card_join, e.start, e.end) {
        // (Over Join: the card's usual time, where it has the height for
        // the name, the time and the button.)
        (Some(_), ..) if join_under => (height >= 58.).then(|| range.clone()),
        (Some(_), Some(s), Some(en)) => {
            let bare = format!("{} – {}", s.format("%-I:%M"), en.format("%-I:%M"));
            let with_answer = cue.map(|cue| format!("{whole_range} · {cue}")).filter(|line| beside_join(line));
            Some(if let Some(line) = with_answer { line } else if beside_join(&whole_range) { whole_range.clone() } else if beside_join(&bare) { bare } else { s.format("%-I:%M %p").to_string() })
        }
        (Some(_), ..) => Some(range.clone()),
        (None, ..) => Some(cue.map(|cue| format!("{range} · {cue}")).filter(|line| fits(line)).unwrap_or_else(|| range.clone())),
    };
    let (join_beside, join_below) = if join_under { (None, card_join) } else { (card_join, None) };
    let title_row = h_flex()
        .w_full()
        .min_w_0()
        .items_start()
        .gap(px(if one_row { 3. } else { 5. }))
        // (A strip's mark, and a conflict's row's, before its name, as a
        // month's row has it; a card's is in its corner.)
        .children(mark(13.).filter(|_| one_row || in_conflict).map(|mark| div().flex_none().h(px(if in_conflict { CONFLICT_LINE_H } else { 16. })).flex().items_center().child(mark)))
        .child(
            div()
                .min_w_0()
                // Side by side, a size down and a third line: a narrow
                // card's title is what tells it from its neighbour.
                // On one row the title has what the start and the mark
                // leave, and they sit at the trailing edge, card after card.
                .map(|d| if wrap_title { d.flex_1().line_clamp(title_rows).text_ellipsis() } else { clip_name(d, streamer).when(one_row && !roomy_strip, |d| d.flex_1()) })
                .text_size(px(12.))
                .when(cramped, |d| d.line_height(px(if in_conflict { CONFLICT_LINE_H } else { 15. })))
                // A card's lines set close, so a long title has its rows.
                .when(!cramped && !one_row, |d| d.line_height(px(if side || height < 48. || join_under { 15. } else { 16. })))
                .font_weight(FontWeight::MEDIUM)
                // (Ended: its name a little back, still the text's colour
                // in the main; its ground and its time are what dim.)
                // (One you declined stands back.)
                .text_color(if past || declined { t.text_tertiary } else { t.text })
                .when(e.cancelled, |d| d.line_through().text_color(t.text_tertiary))
                .child(title_el(&subject, streamer)),
        )
        .when(unanswered && !one_row && !in_conflict, |d| d.pr(px(15.)))
        // (Its start in a column of its own width at the card's end, so
        // starts line up down a day and a title is cut the same way.)
        .children(own_time.map(|time| div().flex_none().pr(px(4.)).text_size(px(11.)).line_height(px(CONFLICT_LINE_H)).text_color(t.text_secondary).child(time)))
        .children(start.map(|s| div().flex_none().pl(px(if roomy_strip { 6. } else { 2. })).text_size(px(11.)).text_color(if past { t.text_tertiary } else { crate::theme::mix(t.text_secondary, t.text, 0.7) }).child(s)))
        .children(strip_join);
    let detail = |text: String| {
        div().min_w_0().truncate().text_size(px(12.)).when(height < 44. || side || join_under, |d| d.line_height(px(15.))).text_color(if past { t.text_tertiary } else { t.text_secondary }).child(text)
    };
    // The whole title and time under the pointer, whatever the card had
    // room for.
    // (And how you answered, in words: not told by colour alone.)
    let answer = match e.response.as_deref() {
        _ if e.cancelled => "Canceled",
        Some("Organizer") => "Your meeting",
        Some("Accepted") => "Accepted",
        Some("TentativelyAccepted") => "Tentative",
        Some("Declined") => "Declined",
        _ => "Not answered",
    };
    let said = if whole_range.is_empty() { answer.to_string() } else { format!("{whole_range} · {answer}") };
    let tip = event_tip(e.subject.clone(), said.clone());
    let card = v_flex()
        .id(group.clone())
        .a11y_button(event_a11y_name(e, streamer))
        .aria_description(said)
        .group(group.clone())
        .relative()
        .size_full()
        .overflow_hidden()
        .cursor_pointer()
        .rounded(px(5.))
        // In a conflict's block a meeting is a plain row on the block's
        // one surface, not a card of its own: the block is the time they
        // share.
        .when(!in_conflict, |d| d.bg(fill))
        // The time now, where it falls in this card: the day's line
        // carried across it, over its ground and under its words.
        .children(e.start.zip(e.end).filter(|_| !in_conflict && !active).and_then(|(s, en)| {
            let now = cal_now();
            (s <= now && now < en).then(|| {
                let y = (now - s).num_seconds() as f32 / 3600. * hour_h() - 1.5 - if hollow { 1. } else { 0. };
                div().absolute().left_0().right_0().top(px(y)).h(px(2.)).bg(t.accent)
            })
        }))
        // (An outlined card stays hollow under the pointer, its outline
        // brighter: filled, it read as accepted.)
        .hover(|d| if in_conflict { d.bg(t.overlay) } else if hollow { d.border_color(crate::theme::mix(t.canvas, t.text, 0.6)) } else { d.bg(crate::theme::mix(t.canvas, t.text, if e.cancelled { 0.04 } else { 0.14 })) })
        .when(!streamer, |d| d.tooltip(tip))
        .when(e.cancelled && !in_conflict, |d| d.border_1().border_color(hue.opacity(0.35)))
        .pl(px(if in_conflict { 8. } else if cramped { 5. } else { 7. }))
        .pr(px(if cramped { 3. } else if one_row { 5. } else { 6. }))
        .py(px(if in_conflict { 0. } else if one_row || height < 40. { 2. } else { 4. }))
        .when(in_conflict, |d| d.justify_center())
        .gap(px(1.))
        .when(one_row, |d| d.justify_center())
        // (What has ended stands back in its ground and edge alone: see `past`.)
        // A double-click's second press can land before the flyout from the
        // first has painted; take it here as well as at the flyout's scrim.
        // A single press on one of ours picks it up to move.
        .on_mouse_down(gpui::MouseButton::Left, {
            let (app, ev) = (app.clone(), ev.clone());
            move |e: &gpui::MouseDownEvent, _, cx| {
                if e.click_count >= 2 {
                    app.update(cx, |this, cx| this.open_event(ev.clone(), cx));
                } else if let Some(col) = ours {
                    let at = e.position;
                    app.update(cx, |this, cx| this.begin_cal_move(&ev, col, at, cx));
                }
            }
        })
        .when(ours.is_some(), |d| {
            let (app, ev) = (app.clone(), ev.clone());
            d.on_mouse_down(gpui::MouseButton::Right, move |e: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let pos = e.position;
                app.update(cx, |this, cx| this.open_event_menu(ev.clone(), pos, cx));
            })
        })
        .on_click(move |c: &gpui::ClickEvent, _, cx| {
            app.update(cx, |this, cx| this.event_clicked(ev.clone(), c, cx));
        })
        // A shared calendar's colour down its cards' leading edge (faint on
        // one that's cancelled); your own calendar's cards have none, so
        // an edge means something and the accent is left to today and the
        // time now. An answer still owed is the ring before the title.
        // (A hairline: the mark says it needs an answer, not the outline.
        // One you declined is dashed.)
        .when(hollow, |d| d.border_1().border_color(crate::theme::mix(t.canvas, t.text, if past { 0.12 } else if declined { 0.2 } else { 0.24 })).when(declined, |d| d.border_dashed()))
        .when(!in_conflict && !hollow, |d| d.child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(if past && !e.cancelled { t.text_tertiary.opacity(0.5) } else { hue.opacity(if e.cancelled { 0.4 } else { 1.0 }) })))
        // Beside another meeting at its time: the conflict's own colour
        // along the top of each, the toolbar's count in the grid.
        .when(shares_time && !in_conflict, |d| d.child(div().absolute().left_0().right_0().top_0().h(px(2.)).bg(t.warning)))
        // A conflict's row starts at a short tick in the block's tone, so
        // two names don't read as one.
        // A hairline between a conflict's rows: two meetings, not one long name.
        .when(in_conflict && row > 0, |d| d.border_t_1().border_color(t.border_strong))
        .child(title_row)
        .children(mark(13.).filter(|_| !one_row && !in_conflict).map(|mark| div().absolute().top(px(5.)).right(px(5.)).child(mark)))
        .when(shows_time, |d| {
            d.child(
                h_flex()
                    .w_full()
                    .gap(px(4.))
                    .items_center()
                    .children(join_beside)
                    .children(time_line.map(|line| detail(line)))
                    .child(div().flex_1())
                    .children(avatar),
            )
            .children(join_below.map(|join| h_flex().child(join)))
        })
        .when(shows_place, |d| d.child(detail(place)))
        .when_some(ours, |d, col| {
            // Grips along the top and bottom edges: a press on one starts
            // stretching the event, and is the grip's alone. The bottom one
            // shows as a bar while the card is hovered.
            let grip = |id: String, top: bool, ev: EventVm, app: Entity<AppRoot>| {
                div()
                    .id(SharedString::from(id))
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(7.))
                    .when(top, |d| d.top_0())
                    .when(!top, |d| d.bottom_0())
                    .flex()
                    .justify_center()
                    .items_center()
                    .cursor(gpui::CursorStyle::ResizeUpDown)
                    .when(!top, |d| d.child(div().w(px(18.)).h(px(3.)).rounded_full().bg(t.text_secondary.opacity(0.0)).group_hover(group.clone(), |d| d.bg(t.text_secondary.opacity(0.7)))))
                    .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        app.update(cx, |this, cx| this.begin_cal_resize(&ev, col, top, cx));
                    })
            };
            d.child(grip(format!("evg-t-{}", e.id), true, e.clone(), grips_app.clone()))
                .child(grip(format!("evg-b-{}", e.id), false, e.clone(), grips_app.clone()))
        });
    // The lane's box, the card inset in it so neighbours never touch.
    div()
        .absolute()
        .top(px(top + 1.5))
        .left(gpui::relative(lane as f32 / lanes))
        .w(gpui::relative(1.0 / lanes))
        .h(px((height - 3.).max(20.)))
        // Side by side, a wider gap between the cards, taken from their
        // own padding: two meetings, not one block.
        // (And every card 3 clear of its day's edges, the last day's of
        // the window's.)
        .px(px(3.))
        .child(card)
        // The one the keyboard is on, or whose sheet is open: a ring in
        // the accent, a pixel clear of the card.
        .when(picked, |d| {
            let side = if lanes > 1. { 0. } else { -1. };
            // (On a band of the canvas, so that where it crosses the now
            // line the two don't read as one shape.)
            d.child(div().absolute().top(px(-5.)).bottom(px(-5.)).left(px(side - 2.)).right(px(side - 2.)).rounded(px(10.)).border_2().border_color(t.canvas))
                .child(div().absolute().top(px(-3.)).bottom(px(-3.)).left(px(side)).right(px(side)).rounded(px(8.)).border_2().border_color(t.accent))
        })
        .into_any_element()
}

/// A day's timed meetings as the grid lays them: those that stand in
/// lanes, and the cancelled ones at the time of a meeting still on, which
/// are set aside so that they take no room from it: the sheet of the
/// meeting still on names them. (A cancelled meeting with the time to
/// itself keeps its card.)
pub(super) fn set_aside_cancelled<'a>(timed: Vec<(f32, f32, &'a EventVm)>) -> (Vec<(f32, f32, &'a EventVm)>, Vec<(f32, f32, &'a EventVm)>) {
    let (aside, kept): (Vec<_>, Vec<_>) = timed
        .iter()
        .copied()
        .partition(|(sf, ef, e)| e.cancelled && timed.iter().any(|(from, to, other)| !other.cancelled && *from < *ef && *sf < *to));
    (kept, aside)
}

#[cfg(test)]
mod set_aside_tests {
    use super::*;

    fn event(id: &str, cancelled: bool) -> EventVm {
        EventVm { id: id.into(), cancelled, ..Default::default() }
    }

    /// A cancelled meeting gives up its lane only to a meeting still on at
    /// its time.
    #[test]
    fn a_cancelled_meeting_is_set_aside_only_beside_one_still_on() {
        let (hold, interview, alone) = (event("hold", true), event("interview", false), event("alone", true));
        let (kept, aside) = set_aside_cancelled(vec![(9.5, 10.5, &hold), (9.5, 10.5, &interview), (13., 14., &alone)]);
        assert_eq!(kept.iter().map(|(_, _, e)| e.id.as_str()).collect::<Vec<_>>(), ["interview", "alone"]);
        assert_eq!(aside.iter().map(|(_, _, e)| e.id.as_str()).collect::<Vec<_>>(), ["hold"]);
    }
}

/// A week's dates as briefly as they read: "Oct 26 – 30, 2026", or
/// "Oct 26 – Nov 1, 2026" across a month, "Dec 28, 2026 – Jan 1, 2027"
/// across a year.
fn span_title(first: chrono::NaiveDate, last: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    if first.year() != last.year() {
        format!("{} – {}", first.format("%b %-d, %Y"), last.format("%b %-d, %Y"))
    } else if first.month() != last.month() {
        format!("{} – {}", first.format("%b %-d"), last.format("%b %-d, %Y"))
    } else {
        format!("{} – {}", first.format("%b %-d"), last.format("%-d, %Y"))
    }
}

/// `text` as it fits `rows` lines of `per_line` letters when wrapped at
/// its spaces: whole when it fits, else its words up to the last that
/// does (a lone separator at the end left off), then an ellipsis (a word
/// longer than a line is left to the renderer's own clipping).
fn cut_at_word(text: &str, per_line: usize, rows: usize) -> String {
    let per_line = per_line.max(4);
    let words: Vec<&str> = text.split_whitespace().collect();
    // The words as they wrap: how many each line holds.
    let mut lines: Vec<Vec<&str>> = Vec::new();
    let mut used = 0;
    for word in &words {
        let len = word.chars().count();
        // A word longer than a line is cut there, after what came before
        // it: never left to break across lines.
        if len > per_line {
            let kept = lines.concat().join(" ");
            if lines.len() >= rows.max(1) {
                return format!("{kept}…");
            }
            let head: String = word.chars().take(per_line - 1).collect();
            return format!("{kept}{}{head}…", if kept.is_empty() { "" } else { " " });
        }
        match lines.last_mut() {
            Some(line) if used + 1 + len <= per_line => {
                line.push(word);
                used += 1 + len;
            }
            _ => {
                lines.push(vec![word]);
                used = len;
            }
        }
    }
    if lines.len() <= rows.max(1) {
        return text.to_string();
    }
    lines.truncate(rows.max(1));
    let mut kept: Vec<&str> = lines.concat();
    // The last line shares its width with the ellipsis.
    if let Some(last) = lines.last() {
        let width: usize = last.iter().map(|w| w.chars().count() + 1).sum();
        if width > per_line && last.len() > 1 {
            kept.pop();
        }
    }
    // Not ending on a separator left hanging ("Schedule |…").
    while kept.len() > 1 && kept.last().is_some_and(|w| w.chars().count() == 1) {
        kept.pop();
    }
    format!("{}…", kept.join(" "))
}

#[cfg(test)]
mod cut_tests {
    use super::cut_at_word;

    /// A title too long for its lines ends at a word; one that fits is
    /// left as it is.
    #[test]
    fn a_word_longer_than_a_line_is_cut_and_not_broken() {
        assert_eq!(cut_at_word("Interview Schedule", 6, 2), "Inter…");
        assert_eq!(cut_at_word("Ask Contributions today", 8, 2), "Ask Contrib…");
    }

    #[test]
    fn a_long_title_is_cut_at_a_word() {
        let title = "Interview Schedule l Shahezad Chaudhari l Web Engineer";
        assert_eq!(cut_at_word(title, 11, 4), "Interview Schedule l Shahezad Chaudhari…");
        assert_eq!(cut_at_word(title, 11, 2), "Interview Schedule…");
        assert_eq!(cut_at_word("[Hold] EXO Edge Interview", 11, 4), "[Hold] EXO Edge Interview");
        assert_eq!(cut_at_word("Supercalifragilistic meeting", 8, 2), "Superca…");
    }
}

/// "9:15 AM" for a minute of the day.
fn format_minute(m: i64) -> String {
    let m = m.clamp(0, 24 * 60);
    let (h, mi) = ((m / 60) % 24, m % 60);
    let (h12, half) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h12}:{mi:02} {half}")
}

/// A range's events as last fetched: the fetch's generation (a later
/// one of the same range replaces it, an earlier one landing late does
/// not), and each feed's events.
pub(super) struct CalRange {
    gen: u32,
    own: Vec<EventVm>,
    shared: Vec<EventVm>,
}

/// The ranges a calendar fetch leads on to (see `AppRoot::fetch_ahead`).
#[derive(Clone, Copy)]
enum Ahead {
    /// The next range and then the one before.
    Both,
    /// The one before.
    Back,
    Done,
}

/// A gesture on the time grid.
#[derive(Clone, Debug)]
pub(super) enum CalDrag {
    /// Blocking out a window in a day column, from the minute pressed to
    /// the minute under the pointer.
    Create { col: usize, day: chrono::NaiveDate, anchor_min: i64, cur_min: i64 },
    /// Stretching one of our events by its top or bottom edge.
    Resize { event_id: String, col: usize, top: bool, start: chrono::NaiveDateTime, end: chrono::NaiveDateTime, original: (chrono::NaiveDateTime, chrono::NaiveDateTime) },
    /// Carrying one of our events to another time, by the minute of it
    /// that was grabbed. Nothing moves until the pointer has.
    Move { event_id: String, grab_min: i64, press: gpui::Point<Pixels>, start: chrono::NaiveDateTime, end: chrono::NaiveDateTime, original: (chrono::NaiveDateTime, chrono::NaiveDateTime), moved: bool },
}

/// A switch for trying the calendar in a test copy that can write nothing
/// (`TEAMS_NO_PERSIST=1` with `TEAMS_OBSERVER=1`): on only there.
/// `TEAMS_DEBUG_CAL_OURS` lets any timed meeting be picked up,
/// `TEAMS_DEBUG_CAL_PRETEND` takes a move as saved without asking the
/// service, and `TEAMS_DEBUG_CAL_ANSWERS` draws the meetings not accepted
/// as not answered, tentative and declined in turn.
fn cal_debug(flag: &'static str) -> bool {
    !crate::store::persists() && std::env::var_os("TEAMS_OBSERVER").is_some() && std::env::var_os(flag).is_some()
}

/// What the calendar's field found.
enum FindHit {
    Day(chrono::NaiveDate),
    /// A new event the line describes ("lunch tomorrow 1pm").
    Create { title: String, start: chrono::NaiveDateTime, end: chrono::NaiveDateTime },
    /// A meeting. One that heads a series has `more` occurrences folded
    /// under it and the series' `key` to unfold them by; `nested` is one
    /// of those, listed out.
    Event { event: EventVm, more: usize, key: Option<String>, nested: bool },
}

/// A time of day at the head of `words`: "1pm", "1:30pm", "1 pm",
/// "13:00", "noon", or a bare hour after "at" (`after_at`). With it, how
/// many of the words it took. Without am or pm, one to seven is the
/// afternoon: a working day's.
fn clock_at(words: &[&str], after_at: bool) -> Option<(chrono::NaiveTime, usize)> {
    let first = words.first()?.to_lowercase();
    match first.as_str() {
        "noon" => return chrono::NaiveTime::from_hms_opt(12, 0, 0).map(|time| (time, 1)),
        "midnight" => return chrono::NaiveTime::from_hms_opt(0, 0, 0).map(|time| (time, 1)),
        _ => {}
    }
    let (digits, pm, used) = if let Some(digits) = first.strip_suffix("am") {
        (digits.to_string(), Some(false), 1)
    } else if let Some(digits) = first.strip_suffix("pm") {
        (digits.to_string(), Some(true), 1)
    } else {
        match words.get(1).map(|word| word.to_lowercase()).as_deref() {
            Some("am") => (first.clone(), Some(false), 2),
            Some("pm") => (first.clone(), Some(true), 2),
            _ => (first.clone(), None, 1),
        }
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit() || c == ':') {
        return None;
    }
    let (hour, minute) = match digits.split_once(':') {
        Some((hour, minute)) => (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?),
        None => (digits.parse::<u32>().ok()?, 0),
    };
    let hour = match pm {
        Some(pm) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if digits.contains(':') || after_at => {
            if (1..=7).contains(&hour) { hour + 12 } else { hour }
        }
        None => return None,
    };
    chrono::NaiveTime::from_hms_opt(hour, minute, 0).map(|time| (time, used))
}

/// A length of time at the head of `words` ("45m", "1.5h", "90
/// minutes"), in minutes, and how many of the words it took.
fn length_at(words: &[&str]) -> Option<(i64, usize)> {
    let first = words.first()?.to_lowercase();
    let split = first.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(first.len());
    let (number, unit) = first.split_at(split);
    let number: f32 = number.parse().ok()?;
    let (unit, used) = if unit.is_empty() { (words.get(1)?.to_lowercase(), 2) } else { (unit.to_string(), 1) };
    let minutes = match unit.as_str() {
        "m" | "min" | "mins" | "minute" | "minutes" => number,
        "h" | "hr" | "hrs" | "hour" | "hours" => number * 60.,
        _ => return None,
    };
    (5. ..=24. * 60.).contains(&minutes).then(|| (minutes.round() as i64, used))
}

/// A new event written as a line ("lunch with Sam tomorrow 1pm",
/// "standup fri 9:30 for 15m"): its title, start and end. It must give a
/// time of day and leave words for a title; its day is today unless it
/// names one (as `parse_day` reads them), and it runs thirty minutes
/// unless it says how long.
fn parse_quick_add(line: &str, now: chrono::NaiveDateTime) -> Option<(String, chrono::NaiveDateTime, chrono::NaiveDateTime)> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let mut used = vec![false; words.len()];
    let take = |used: &mut Vec<bool>, at: usize, n: usize, lead: &str| {
        for slot in used.iter_mut().skip(at).take(n) {
            *slot = true;
        }
        // (The little word before it goes with it: "at 3", "for 1h", "on friday".)
        if at > 0 && !used[at - 1] && words[at - 1].eq_ignore_ascii_case(lead) {
            used[at - 1] = true;
        }
    };
    let time = (0..words.len()).find_map(|at| {
        let after_at = at > 0 && words[at - 1].eq_ignore_ascii_case("at");
        clock_at(&words[at..], after_at).map(|(time, n)| (at, time, n))
    });
    let (at, time, n) = time?;
    take(&mut used, at, n, "at");
    let mut length = chrono::Duration::minutes(30);
    if let Some((at, minutes, n)) = (0..words.len()).filter(|at| !used[*at]).find_map(|at| length_at(&words[at..]).map(|(minutes, n)| (at, minutes, n))) {
        length = chrono::Duration::minutes(minutes);
        take(&mut used, at, n, "for");
    }
    // The day: the longest run of words left that names one.
    let mut day = now.date();
    'named: for n in (1..=3usize).rev() {
        for at in 0..(words.len() + 1).saturating_sub(n) {
            if used[at..at + n].iter().any(|used| *used) {
                continue;
            }
            if let Some(found) = parse_day(&words[at..at + n].join(" "), now.date()) {
                day = found;
                take(&mut used, at, n, "on");
                break 'named;
            }
        }
    }
    let title = words.iter().zip(&used).filter(|(_, used)| !**used).map(|(word, _)| *word).collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        return None;
    }
    let start = day.and_time(time);
    Some((title, start, start + length))
}

/// The day some words name, from `today`: "today", "tomorrow", a weekday
/// (the next one), "nov 20" or "20 nov" (with a year or without),
/// "11/20", "11/20/2027", "2027-11-20".
fn parse_day(query: &str, today: chrono::NaiveDate) -> Option<chrono::NaiveDate> {
    use chrono::Datelike as _;
    const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let words: Vec<String> = query.to_lowercase().replace(',', " ").split_whitespace().map(String::from).collect();
    let q = words.join(" ");
    match q.as_str() {
        "today" => return Some(today),
        "tomorrow" => return today.succ_opt(),
        "yesterday" => return today.pred_opt(),
        "next week" => return Some(today + chrono::Duration::days(7)),
        "last week" => return Some(today - chrono::Duration::days(7)),
        _ => {}
    }
    let word = q.strip_prefix("next ").unwrap_or(&q);
    if word.len() >= 3 {
        if let Some(ix) = DAYS.iter().position(|day| day.starts_with(word)) {
            let ahead = (ix as i64 - i64::from(today.weekday().num_days_from_monday())).rem_euclid(7);
            return Some(today + chrono::Duration::days(if ahead == 0 { 7 } else { ahead }));
        }
    }
    if let Ok(day) = chrono::NaiveDate::parse_from_str(&q, "%Y-%m-%d") {
        return Some(day);
    }
    let parts: Vec<&str> = q.split('/').collect();
    if (2..=3).contains(&parts.len()) && parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())) {
        let year = match parts.get(2) {
            Some(year) => year.parse::<i32>().ok().map(|year| if year < 100 { 2000 + year } else { year })?,
            None => today.year(),
        };
        return chrono::NaiveDate::from_ymd_opt(year, parts[0].parse().ok()?, parts[1].parse().ok()?);
    }
    let month_of = |word: &str| (word.len() >= 3).then(|| MONTHS.iter().position(|month| month.starts_with(word))).flatten().map(|ix| ix as u32 + 1);
    let (month, day, rest) = match words.as_slice() {
        [a, b, rest @ ..] => match (month_of(a), b.parse::<u32>().ok(), a.parse::<u32>().ok(), month_of(b)) {
            (Some(month), Some(day), _, _) => (month, day, rest),
            (_, _, Some(day), Some(month)) => (month, day, rest),
            _ => return None,
        },
        _ => return None,
    };
    let year = match rest {
        [] => today.year(),
        [year] => year.parse().ok()?,
        _ => return None,
    };
    chrono::NaiveDate::from_ymd_opt(year, month, day)
}

/// A move or resize that was saved: what to put back, and what to do
/// again once it has been taken back.
#[derive(Clone)]
pub(super) struct CalChange {
    pub(super) event_id: String,
    pub(super) subject: String,
    pub(super) from: (chrono::NaiveDateTime, chrono::NaiveDateTime),
    pub(super) to: (chrono::NaiveDateTime, chrono::NaiveDateTime),
    /// The toast's words for it: the toast that says them offers Undo.
    pub(super) said: String,
}

/// About how wide a line of a card's 12 px text is, from its letters
/// (figures, capitals and punctuation differ enough to matter in a card a
/// hundred pixels wide).
pub(super) fn line_px(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            ' ' | ':' | '·' | '.' | ',' => 3.4,
            '0'..='9' => 6.8,
            '–' => 7.,
            c if c.is_uppercase() => 9.,
            _ => 6.5,
        })
        .sum()
}

/// A meeting's name as a card or a month's row shows it: one that was
/// cancelled is struck through there, so its "Canceled: " is left off.
pub(super) fn shown_subject(e: &EventVm) -> &str {
    if !e.cancelled {
        return &e.subject;
    }
    e.subject.strip_prefix("Canceled: ").or_else(|| e.subject.strip_prefix("Canceled event: ")).unwrap_or(&e.subject)
}

/// A key's cap, as the sheet of shortcuts and the menu draw one.
fn key_cap(key: &str, t: &Theme) -> gpui::Div {
    div()
        .h(px(20.))
        .min_w(px(20.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(t.border_strong)
        .bg(t.overlay)
        .text_size(px(11.))
        .text_color(t.text_secondary)
        .child(key.to_string())
}

/// A span of time as a toast says it: "Tue, Nov 10, 2:30 – 3:00 PM".
fn when_words((start, end): (chrono::NaiveDateTime, chrono::NaiveDateTime)) -> String {
    format!("{}, {} – {}", start.format("%a, %b %-d"), start.format("%-I:%M"), end.format("%-I:%M %p"))
}

/// Where a move went, as its toast says it: the time alone when it stayed
/// in its day ("12:00 – 12:30 PM"), its day too when it changed.
fn moved_words(from: (chrono::NaiveDateTime, chrono::NaiveDateTime), to: (chrono::NaiveDateTime, chrono::NaiveDateTime)) -> String {
    if from.0.date() == to.0.date() { format!("{} – {}", to.0.format("%-I:%M"), to.1.format("%-I:%M %p")) } else { when_words(to) }
}

/// A reason as a toast's second line says it, whatever its source: its
/// first letter a capital, a full stop at its end.
fn as_sentence(reason: &str) -> String {
    let reason = reason.trim();
    let mut letters = reason.chars();
    let Some(first) = letters.next() else { return String::new() };
    let mut sentence: String = first.to_uppercase().chain(letters).collect();
    if !sentence.ends_with(['.', '!', '?']) {
        sentence.push('.');
    }
    sentence
}

/// A gesture's step in minutes, and its finer one with Alt held (kloq's
/// "15-minute steps, Alt for 5").
const DRAG_STEP: i64 = 15;
const DRAG_STEP_FINE: i64 = 5;
/// The pointer's travel, in pixels, before a press on an event is a drag.
const DRAG_INTENT: f32 = 4.;
/// How near the grid's top or bottom edge, in pixels, a gesture starts
/// the grid scrolling, and the most it scrolls a frame (right at the edge).
const EDGE_ZONE: f32 = 48.;
const EDGE_SPEED: f32 = 14.;

/// Minutes to the nearest `step`.
fn snap_minutes(minutes: f32, step: i64) -> i64 {
    (minutes / step as f32).round() as i64 * step
}

/// How far the grid scrolls this frame with a gesture's pointer at `y`
/// between its `top` and `bottom` edges: nothing in the middle, up
/// (negative) near the top and down near the bottom, ramping with the
/// square of how far into the edge zone the pointer is.
fn edge_scroll_speed(y: f32, top: f32, bottom: f32) -> f32 {
    let ramp = |into: f32| (into.clamp(0., EDGE_ZONE) / EDGE_ZONE).powi(2) * EDGE_SPEED;
    if y < top + EDGE_ZONE {
        -ramp(top + EDGE_ZONE - y)
    } else if y > bottom - EDGE_ZONE {
        ramp(y - (bottom - EDGE_ZONE))
    } else {
        0.
    }
}

#[cfg(test)]
mod drag_tests {
    use super::{edge_scroll_speed, snap_minutes, EDGE_SPEED};

    #[test]
    fn a_line_reads_as_a_new_event() {
        let d = |y, m, d, h, min| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap().and_hms_opt(h, min, 0).unwrap();
        // A Tuesday morning.
        let now = d(2026, 11, 10, 9, 20);
        let read = |line: &str| super::parse_quick_add(line, now);
        assert_eq!(read("lunch with Sam tomorrow 1pm"), Some(("lunch with Sam".to_string(), d(2026, 11, 11, 13, 0), d(2026, 11, 11, 13, 30))));
        assert_eq!(read("Standup fri 9:30 for 15m"), Some(("Standup".to_string(), d(2026, 11, 13, 9, 30), d(2026, 11, 13, 9, 45))));
        assert_eq!(read("Design review at 3 on nov 20 1.5h"), Some(("Design review".to_string(), d(2026, 11, 20, 15, 0), d(2026, 11, 20, 16, 30))));
        assert_eq!(read("retro 2 pm"), Some(("retro".to_string(), d(2026, 11, 10, 14, 0), d(2026, 11, 10, 14, 30))));
        assert_eq!(read("Planning 11/20 noon"), Some(("Planning".to_string(), d(2026, 11, 20, 12, 0), d(2026, 11, 20, 12, 30))));
        // No time of day, or nothing left for a title: not a new event.
        assert_eq!(read("scrum"), None);
        assert_eq!(read("friday"), None);
        assert_eq!(read("tomorrow 1pm"), None);
        assert_eq!(read("Q3 planning"), None);
    }

    #[test]
    fn words_name_a_day() {
        let d = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
        // A Tuesday.
        let today = d(2026, 11, 10);
        assert_eq!(super::parse_day("tomorrow", today), Some(d(2026, 11, 11)));
        assert_eq!(super::parse_day("Friday", today), Some(d(2026, 11, 13)));
        assert_eq!(super::parse_day("tue", today), Some(d(2026, 11, 17)));
        assert_eq!(super::parse_day("nov 20", today), Some(d(2026, 11, 20)));
        assert_eq!(super::parse_day("20 November, 2027", today), Some(d(2027, 11, 20)));
        assert_eq!(super::parse_day("11/20", today), Some(d(2026, 11, 20)));
        assert_eq!(super::parse_day("1/5/27", today), Some(d(2027, 1, 5)));
        assert_eq!(super::parse_day("2027-01-05", today), Some(d(2027, 1, 5)));
        assert_eq!(super::parse_day("scrum", today), None);
        assert_eq!(super::parse_day("feb 30", today), None);
    }

    /// A week's hundred-pixel card has room for a range's two times, not
    /// for its half of the day after them; a work week's has room for both.
    #[test]
    fn a_range_is_measured_by_its_letters() {
        assert!(super::line_px("10:30 – 11:30") <= 100. - 20.);
        assert!(super::line_px("2:00 – 3:00 PM") > 100. - 20.);
        assert!(super::line_px("9:30 – 10:30 AM") <= 140. - 20.);
    }

    #[test]
    fn a_reason_reads_as_a_sentence_and_a_move_in_its_day_says_the_time_alone() {
        assert_eq!(super::as_sentence("write gate: refused"), "Write gate: refused.");
        assert_eq!(super::as_sentence("Already one. "), "Already one.");
        assert_eq!(super::as_sentence(""), "");
        let at = |day: u32, h: u32, m: u32| chrono::NaiveDate::from_ymd_opt(2026, 11, day).unwrap().and_hms_opt(h, m, 0).unwrap();
        assert_eq!(super::moved_words((at(10, 13, 0), at(10, 13, 30)), (at(10, 12, 0), at(10, 12, 30))), "12:00 – 12:30 PM");
        assert_eq!(super::moved_words((at(10, 13, 0), at(10, 13, 30)), (at(11, 12, 0), at(11, 12, 30))), "Wed, Nov 11, 12:00 – 12:30 PM");
    }

    #[test]
    fn a_gesture_steps_by_quarter_hours_and_by_fives() {
        assert_eq!(snap_minutes(547., 15), 540);
        assert_eq!(snap_minutes(553., 15), 555);
        assert_eq!(snap_minutes(547., 5), 545);
        assert_eq!(snap_minutes(-8., 15), -15);
    }

    #[test]
    fn the_grid_scrolls_only_near_its_edges_and_fastest_at_them() {
        // The grid from 100 to 700: still in the middle.
        assert_eq!(edge_scroll_speed(400., 100., 700.), 0.);
        assert_eq!(edge_scroll_speed(148., 100., 700.), 0.);
        // Up near the top, down near the bottom, full speed at (and past) the edge.
        assert!(edge_scroll_speed(124., 100., 700.) < 0.);
        assert!(edge_scroll_speed(676., 100., 700.) > 0.);
        assert_eq!(edge_scroll_speed(100., 100., 700.), -EDGE_SPEED);
        assert_eq!(edge_scroll_speed(760., 100., 700.), EDGE_SPEED);
        // Halfway into the zone is a quarter of the speed.
        assert_eq!(edge_scroll_speed(676., 100., 700.), EDGE_SPEED / 4.);
    }
}

/// Helper to sort a borrowed event list by start time.
trait TapSort {
    fn tap_sort(self) -> Self;
}
impl TapSort for Vec<&EventVm> {
    fn tap_sort(mut self) -> Self {
        self.sort_by_key(|e| e.start);
        self
    }
}

/// Minutes into `day` at `at` (a time on another day clamps to its edge).
fn minutes_into(day: chrono::NaiveDate, at: chrono::NaiveDateTime) -> i64 {
    (at - day.and_hms_opt(0, 0, 0).unwrap()).num_minutes().clamp(0, 24 * 60)
}

#[cfg(test)]
mod lane_tests {
    use super::lay_out_lanes;

    #[test]
    fn a_week_is_titled_as_briefly_as_it_reads() {
        let d = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).expect("date");
        assert_eq!(super::span_title(d(2026, 10, 26), d(2026, 10, 30)), "Oct 26 – 30, 2026");
        assert_eq!(super::span_title(d(2026, 10, 26), d(2026, 11, 1)), "Oct 26 – Nov 1, 2026");
        assert_eq!(super::span_title(d(2026, 12, 28), d(2027, 1, 1)), "Dec 28, 2026 – Jan 1, 2027");
    }

    #[test]
    fn the_arrows_step_a_range_and_the_month_from_its_middle() {
        use super::{AppRoot, CalView};
        let d = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).expect("date");
        let friday = d(2026, 10, 30);
        assert_eq!(AppRoot::range_for(CalView::WorkWeek, friday), (d(2026, 10, 26), d(2026, 10, 31)));
        assert_eq!(AppRoot::range_for(CalView::Week, friday), (d(2026, 10, 25), d(2026, 11, 1)));
        let next = AppRoot::shifted_anchor(CalView::WorkWeek, friday, true);
        assert_eq!(AppRoot::range_for(CalView::WorkWeek, next), (d(2026, 11, 2), d(2026, 11, 7)));
        // From the 31st, a month on is November, not December.
        assert_eq!(AppRoot::shifted_anchor(CalView::Month, d(2026, 10, 31), true), d(2026, 11, 15));
        assert_eq!(AppRoot::shifted_anchor(CalView::Month, d(2026, 3, 1), false), d(2026, 2, 15));
        assert_eq!(AppRoot::range_for(CalView::Month, d(2026, 11, 15)), (d(2026, 11, 1), d(2026, 12, 13)));
    }

    #[test]
    fn overlapping_events_share_lanes_and_clusters_reset() {
        // A 9-10, B 9:30-10:30, C 10-11 (touches A's end, overlaps B), D 13-14 alone.
        let items = [(9.0, 10.0, "A"), (9.5, 10.5, "B"), (10.0, 11.0, "C"), (13.0, 14.0, "D")];
        let out = lay_out_lanes(&items);
        let get = |name: &str| out.iter().find(|(_, _, (_, _, n))| *n == name).map(|(l, n, _)| (*l, *n)).unwrap();
        assert_eq!(get("A"), (0, 2));
        assert_eq!(get("B"), (1, 2));
        assert_eq!(get("C"), (0, 2), "reuses A's lane, still in the 2-lane cluster with B");
        assert_eq!(get("D"), (0, 1), "its own cluster, full width");
    }
}
