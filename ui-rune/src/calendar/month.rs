//! The Month view, as the GPUI app's `render_month_grid`: the weekdays'
//! names over six weeks of days from the Sunday on or before the month's
//! first, each day with its date (today's a filled circle) and its
//! first three events, the user's own calendar's first (a department
//! calendar's PTO would otherwise fill every cell ahead of their
//! meetings) and what was canceled last, then "+N more" ("+N canceled"
//! where only those are left out); a date and that count open the day;
//! days outside the month faint.

use chrono::{Datelike, Duration, NaiveDate};
use rune::{El, col, row, text};
use teams_model::calendar::{self as cal, MONTH_CELL_EVENTS, WEEKDAYS};

use super::ts;
use crate::look::Look;
use crate::state::Teams;

pub fn view(s: &Teams, grid_start: NaiveDate) -> El {
    let t = Look::current();
    let today = s.ui.cal.today();
    let month = s.ui.cal.anchor.month();
    let mut grid = col().key("cal-month").w_full();
    let mut names = row().w_full();
    for name in WEEKDAYS {
        names = names.child(col().grow(1.0).min_w(0.0).py(4.0).child(text(name).font(ts(11.0, 400.0)).color(t.tertiary)));
    }
    grid = grid.child(col().w_full().child(names).child(rune::el().w_full().h(1.0).fill(t.border)));
    for week in 0..6 {
        let mut days = row().w_full().grow(1.0).min_h(0.0);
        for dow in 0..7 {
            let day = grid_start + Duration::days(week * 7 + dow);
            days = days.child(cell(s, day, month, today, &t));
        }
        grid = grid.child(days);
    }
    col().key("calendar").w_full().grow(1.0).min_h(0.0).child(grid.grow(1.0).min_h(0.0))
}

/// What a day's cell lists of `events` in `room` lines, and what it says
/// of the rest (the GPUI app's `render_month_grid`): the meetings still
/// on first, what was canceled only in the lines left over (it takes no
/// line from a meeting still on), and the ones left out counted as
/// "+N more", or "+N canceled" where only canceled ones are.
pub fn cell_plan<'a>(events: &[&'a teams_model::EventVm], room: usize) -> (Vec<&'a teams_model::EventVm>, Option<String>) {
    let live = events.iter().filter(|e| !e.cancelled).count();
    let mut plan: Vec<&teams_model::EventVm> = events.iter().filter(|e| !e.cancelled).take(room).copied().collect();
    let spare = room.saturating_sub(plan.len());
    plan.extend(events.iter().filter(|e| e.cancelled).take(spare).copied());
    let more = events.len() - plan.len();
    let words = (more > 0).then(|| if live <= room { format!("+{more} canceled") } else { format!("+{more} more") });
    (plan, words)
}

impl Teams {
    /// A day opened from the month: the Day view on it, at its morning.
    pub fn open_calendar_day(&mut self, day: NaiveDate) {
        self.set_cal_view(cal::CalView::Day);
        self.cal_go_to(day);
        self.ui.cal.to_morning = true;
    }
}

/// One day of the month. Its date opens the day, and so does the count of
/// what it has no line for (the rest are a press away, in the day).
fn cell(s: &Teams, day: NaiveDate, month: u32, today: NaiveDate, t: &Look) -> El {
    let label = day.format("%A, %B %-d").to_string();
    let date = col().key(format!("cal-mday-{day}")).role("button").label(label).size(22.0, 22.0).radius(11.0).center().on_press(move |s: &mut Teams| s.open_calendar_day(day));
    let date = if day == today {
        date.fill(t.accent).child(text(day.format("%-d").to_string()).font(ts(12.0, 600.0)).color(t.on_accent))
    } else {
        date.hover(t.overlay).child(text(day.format("%-d").to_string()).font(ts(12.0, 400.0)).color(t.secondary))
    };
    let mut cell = col().key(format!("cal-cell-{day}")).grow(1.0).min_w(0.0).h_full().padding(4.0).gap(2.0).border(1.0, t.border).clip_rounded(0.0);
    let m = s.m.read();
    let events = cal::month_cell_events(&m.calendar.events, day);
    let (plan, more) = cell_plan(&events, MONTH_CELL_EVENTS);
    let more = more.map(|words| {
        text(words.clone())
            .key(format!("cal-mmore-{day}"))
            .role("button")
            .label(words)
            .font(ts(11.0, 400.0))
            .color(t.tertiary)
            .px(4.0)
            .radius(4.0)
            .hover(t.overlay)
            .on_press(move |s: &mut Teams| s.open_calendar_day(day))
    });
    cell = cell.child(date);
    for e in plan {
        cell = cell.child(super::card::month_row(s, e, &format!("evm-{}-{day}", e.id), t));
    }
    cell = cell.children(more.map(|more| row().child(more)));
    if day.month() != month { cell.opacity(0.45) } else { cell }
}

#[cfg(test)]
mod tests {
    use super::cell_plan;
    use teams_model::EventVm;

    fn event(id: &str, cancelled: bool) -> EventVm {
        EventVm { id: id.to_owned(), subject: id.to_owned(), cancelled, ..EventVm::default() }
    }

    #[test]
    fn a_cell_gives_its_lines_to_meetings_still_on_and_counts_the_rest() {
        let ids = |plan: Vec<&EventVm>| plan.into_iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        // A canceled one takes no line from a meeting still on.
        let all = [event("off", true), event("a", false), event("b", false), event("c", false)];
        let (plan, more) = cell_plan(&all.iter().collect::<Vec<_>>(), 3);
        assert_eq!(ids(plan), ["a", "b", "c"]);
        assert_eq!(more.as_deref(), Some("+1 canceled"), "only canceled ones left out: said as that");
        // More still on than there are lines: counted as more.
        let all = [event("a", false), event("b", false), event("c", false), event("d", false), event("off", true)];
        let (plan, more) = cell_plan(&all.iter().collect::<Vec<_>>(), 3);
        assert_eq!(ids(plan), ["a", "b", "c"]);
        assert_eq!(more.as_deref(), Some("+2 more"));
        // Lines left over go to what was canceled.
        let all = [event("off", true), event("a", false)];
        let (plan, more) = cell_plan(&all.iter().collect::<Vec<_>>(), 3);
        assert_eq!(ids(plan), ["a", "off"]);
        assert_eq!(more, None);
    }
}
