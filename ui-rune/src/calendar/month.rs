//! The Month view, as the GPUI app's `render_month_grid`: the weekdays'
//! names over six weeks of days from the Sunday on or before the month's
//! first, each day with its date (today's a filled circle) and its
//! first three events, the user's own calendar's first (a department
//! calendar's PTO would otherwise fill every cell ahead of their
//! meetings), then "+N more"; days outside the month faint.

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

/// One day of the month.
fn cell(s: &Teams, day: NaiveDate, month: u32, today: NaiveDate, t: &Look) -> El {
    let date = col().key(format!("cal-mday-{day}")).size(22.0, 22.0).radius(11.0).center();
    let date = if day == today {
        date.fill(t.accent).child(text(day.format("%-d").to_string()).font(ts(12.0, 600.0)).color(rune::Color::WHITE))
    } else {
        date.child(text(day.format("%-d").to_string()).font(ts(12.0, 400.0)).color(t.secondary))
    };
    let mut cell = col().key(format!("cal-cell-{day}")).grow(1.0).min_w(0.0).h_full().padding(4.0).gap(2.0).border(1.0, t.border).clip_rounded(0.0).child(date);
    let m = s.m.read();
    let events = cal::month_cell_events(&m.calendar.events, day);
    for e in events.iter().take(MONTH_CELL_EVENTS) {
        cell = cell.child(super::card::month_row(s, e, &format!("evm-{}-{day}", e.id), t));
    }
    if events.len() > MONTH_CELL_EVENTS {
        cell = cell.child(text(format!("+{} more", events.len() - MONTH_CELL_EVENTS)).font(ts(11.0, 400.0)).color(t.tertiary));
    }
    if day.month() != month { cell.opacity(0.45) } else { cell }
}
