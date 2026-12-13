use chrono::{Duration, Timelike};
use rune::{Key, KeyEvent, Tx};
use teams_model::{AppView, EventVm, calendar::{CalView, event_is_ours}};

use crate::{scrollbar::Surface, state::Teams};

impl Teams {
    pub(crate) fn calendar_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.ui.shell.view != AppView::Calendar || self.ui.cal.find.open || self.ui.cal.help || self.ui.layers.top().is_some()
            || self.search_open() || self.ui.shell.filter.focused
        {
            return false;
        }
        let focused = self.ui.cal.focus.as_deref().and_then(|id| {
            self.m.read().calendar.events.iter().find(|event| event.id == id).cloned()
        });
        let key = &event.key;
        if event.mods.alt {
            return focused.is_some_and(|meeting| self.nudge_calendar_event(meeting, event));
        }
        if event.mods.ctrl || event.mods.cmd {
            if matches!(key, Key::Command('z' | 'Z')) {
                self.repeat_calendar_move(event.mods.shift);
                return true;
            }
            // Ctrl+Shift with comma and full stop: the hours shorter or
            // taller; with 0, back to the height they come with. (A shifted
            // comma may arrive as "<".)
            if event.mods.shift
                && let Key::Command(c @ (',' | '<' | '.' | '>' | '0' | ')')) = key
            {
                self.zoom_hours(match c {
                    '.' | '>' => Some(true),
                    ',' | '<' => Some(false),
                    _ => None,
                }, tx);
                return true;
            }
            if matches!(key, Key::Command('d')) && !event.mods.shift
                && let Some(meeting) = focused
                && let Some((start, end)) = meeting.start.zip(meeting.end).filter(|_| !meeting.all_day)
            {
                self.open_compact_event(start.naive_local(), end.naive_local());
                self.ui.new_event.title = rune::TextEdit::new(&meeting.subject);
                self.ui.new_event.title.focused = true;
                return true;
            }
            return false;
        }
        match key {
            Key::Left | Key::Right if focused.is_some() => self.walk_calendar(*key == Key::Right, true, tx),
            Key::Left | Key::PageUp => self.cal_shift(false),
            Key::Right | Key::PageDown => self.cal_shift(true),
            Key::Down | Key::Up => self.walk_calendar(*key == Key::Down, false, tx),
            Key::Enter => match focused {
                Some(event) => self.open_event(event),
                None => return false,
            },
            Key::Escape if focused.is_some() => self.ui.cal.focus = None,
            // Delete on the focused event asks once, then does it.
            Key::Delete | Key::Backspace => match focused {
                Some(meeting) => self.calendar_delete_key(meeting),
                None => return false,
            },
            Key::Text(letter) => match letter.as_str() {
                "t" => self.cal_go_to(self.ui.cal.today()),
                "d" => self.set_cal_view(CalView::Day),
                "3" => self.set_cal_view(CalView::ThreeDays),
                "x" => self.set_cal_view(CalView::WorkWeek),
                "w" => self.set_cal_view(CalView::Week),
                "m" => self.set_cal_view(CalView::Month),
                "a" => self.toggle_calendar_agenda(),
                "g" | "/" => self.open_calendar_find(),
                // The sheet of keys and what a card's look means.
                "?" => self.open_calendar_help(),
                "n" => self.open_new_event(),
                "c" => {
                    let now = self.ui.cal.now;
                    let (first, last) = self.ui.cal.range();
                    let day = if (first..last).contains(&now.date()) { now.date() } else { self.ui.cal.anchor };
                    if let Some(start) = day.and_hms_opt((now.hour() + 1).min(23), 0, 0) {
                        self.open_compact_event(start, start + Duration::minutes(30));
                    }
                }
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    fn walk_calendar(&mut self, forward: bool, across_day: bool, tx: &mut Tx) {
        let model = self.m.read();
        let (first, until) = self.ui.cal.range();
        let mut events: Vec<_> = model.calendar.events.iter().filter(|event| {
            !event.cancelled && event.start.is_some_and(|start| (first..until).contains(&start.date_naive()))
        }).collect();
        events.sort_by_key(|event| (event.start.map(|start| start.date_naive()), !event.all_day, event.start));
        let at = events.iter().position(|event| self.ui.cal.focus.as_deref() == Some(event.id.as_str()));
        let target = match at {
            None => events.iter().copied().find(|event| event.end.is_some_and(|end| end.naive_local() > self.ui.cal.now))
                .or_else(|| events.first().copied()),
            Some(i) if across_day => {
                let Some(start) = events[i].start else { return };
                let days = events.iter().filter_map(|e| e.start.map(|start| start.date_naive()))
                    .filter(|day| if forward { *day > start.date_naive() } else { *day < start.date_naive() });
                let next = if forward { days.min() } else { days.max() };
                events.iter().copied().filter(|event| event.start.map(|at| at.date_naive()) == next).min_by_key(|event| {
                    event.start.map_or(0, |at| (i64::from(at.num_seconds_from_midnight()) - i64::from(start.num_seconds_from_midnight())).abs())
                })
            }
            Some(i) => (if forward { Some(i + 1) } else { i.checked_sub(1) }).and_then(|n| events.get(n).copied()),
        };
        let Some(target) = target else { return };
        self.ui.cal.focus = Some(target.id.clone());
        if !target.all_day && self.ui.cal.view != CalView::Month
            && let Some((start, pos)) = target.start.zip(self.scroll_pos(Surface::CalendarGrid))
        {
            let y = start.num_seconds_from_midnight() as f32 * self.hour_h() / 3600.0;
            let top = pos.offset[1];
            let height = pos.viewport[1];
            if y < top + 24.0 || y > top + height - 72.0 {
                self.ui.scrollbars.stop(Surface::CalendarGrid);
                tx.scroll_to_y(super::BODY, (y - height / 3.0).max(0.0));
            }
        }
    }

    fn nudge_calendar_event(&mut self, meeting: EventVm, event: &KeyEvent) -> bool {
        let model = self.m.read();
        // Physical Control adjusts the start. Rune also sets cmd for it on Windows and Linux.
        if meeting.all_day || event.mods.logo || !event_is_ours(&meeting, &model.calendar.calendars, &model.me.name) {
            return false;
        }
        drop(model);
        let Some((start, end)) = meeting.start.zip(meeting.end) else { return false };
        let delta = match event.key {
            Key::Up => Duration::minutes(-15),
            Key::Down => Duration::minutes(15),
            Key::Left => Duration::days(-1),
            Key::Right => Duration::days(1),
            _ => return false,
        };
        let (mut start, mut end) = (start.naive_local(), end.naive_local());
        if !event.mods.shift || event.mods.ctrl {
            start += delta;
        }
        if !event.mods.shift || !event.mods.ctrl {
            end += delta;
        }
        if start < end {
            self.move_event(meeting.id, start, end, "Changing an event's time");
        }
        true
    }
}
