//! The calendar's controls in the top bar and the small month in the
//! sidebar, as the GPUI app draws them (`render_topbar` in shell.rs,
//! `render_mini_month` in sidebar.rs): Today and the arrows ahead of the
//! title, and at the bar's right the views as one segmented Day | Work
//! week | Week | Month control, "+ New", and the Calendars button while
//! there are calendars to tick; under the sidebar's Calendar row while
//! the calendar shows, the month with the days shown marked and today
//! ringed, a day opening the grid there, its arrows walking the months.

use chrono::{Datelike, NaiveDate};
use rune::{Cursor, El, col, el, icon, row, text};
use teams_model::calendar::{self as cal, CalView, WEEKDAY_LETTERS};

use super::ts;
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

/// A 26 point arrow button.
fn arrow(key: &str, glyph: &'static rune::Icon, t: &Look) -> El {
    col().key(key).size(26.0, 26.0).radius(6.0).center().hover(t.overlay).cursor(Cursor::Pointer).child(icon(glyph, 16.0).color(t.secondary))
}

/// The date controls ahead of the calendar's title, as the GPUI app's
/// bar leads with them (f2c70b1): Today and the arrows, so a title of
/// another width ("Oct 26 – 30, 2026", "Nov 2 – 6, 2026") never moves
/// them from under the pointer.
pub fn lead(t: &Look) -> El {
    let today = row()
        .key("cal-today")
        .px(10.0)
        .h(26.0)
        .radius(7.0)
        .items_center()
        .border(1.0, t.border)
        .hover(t.sidebar_item)
        .hover_group()
        .cursor(Cursor::Pointer)
        .child(text("Today").font(ts(12.5, 400.0)).color(t.secondary).group_color(t.text))
        .on_press(|s: &mut Teams| {
            let today = s.ui.cal.today();
            s.cal_go_to(today)
        });
    row()
        .key("cal-dates")
        .gap(8.0)
        .items_center()
        .child(today)
        .child(arrow("cal-prev", &icons::CHEVRON_LEFT, t).on_press(|s: &mut Teams| s.cal_shift(false)))
        .child(arrow("cal-next", &icons::CHEVRON_RIGHT, t).on_press(|s: &mut Teams| s.cal_shift(true)))
}

/// The controls at the bar's right, after the space that moves the
/// window, as the official client and Google's have them: the views, New
/// and the Calendars button. Kit overlays they build go into `_floating`,
/// mounted over the window (`chrome`).
pub fn trail(s: &Teams, t: &Look, _floating: &mut Vec<El>) -> El {
    let c = &s.ui.cal;
    // The views as one segmented control, the one shown raised in it.
    let mut views = row().key("cal-views").padding(2.0).gap(2.0).radius(8.0).fill(t.overlay);
    for view in CalView::ALL {
        let on = c.view == view;
        let key = match view {
            CalView::Day => "cal-d",
            CalView::WorkWeek => "cal-ww",
            CalView::Week => "cal-w",
            CalView::Month => "cal-m",
        };
        let item = row().key(key).px(9.0).h(22.0).radius(6.0).items_center().cursor(Cursor::Pointer).on_press(move |s: &mut Teams| s.set_cal_view(view));
        views = views.child(if on {
            item.fill(t.sidebar_item).shadow(1.0, 2.0, rune::Color::BLACK.alpha(0.12)).child(text(view.label()).font(ts(12.0, 400.0)).color(t.text))
        } else {
            // The others brighten their text under the pointer.
            item.hover_group().child(text(view.label()).font(ts(12.0, 400.0)).color(t.secondary).group_color(t.text))
        });
    }
    let new = row()
        .key("cal-new")
        .pl(7.0)
        .pr(10.0)
        .h(26.0)
        .radius(7.0)
        .gap(4.0)
        .items_center()
        .hover(t.sidebar_item)
        .hover_group()
        .cursor(Cursor::Pointer)
        .child(icon(&icons::PLUS, 13.0).color(t.secondary))
        // Its words brighten under the pointer, the glyph as it was.
        .child(text("New").font(ts(12.5, 400.0)).color(t.secondary).group_color(t.text))
        .on_press(|s: &mut Teams| s.open_new_event());
    let list = (!s.m.read().calendar.calendars.is_empty()).then(|| {
        let b = col()
            .key("cal-list")
            .size(26.0, 26.0)
            .radius(7.0)
            .center()
            .hover(t.sidebar_item)
            .cursor(Cursor::Pointer)
            .help("Calendars")
            .child(icon(&icons::SLIDERS, 14.0).color(t.secondary))
            .on_press(|s: &mut Teams| s.open_calendars_menu());
        if s.ui.layers.calendars_menu.is_some() { b.fill(t.sidebar_item) } else { b }
    });
    row().key("cal-controls").gap(8.0).items_center().child(views).child(el().w(8.0)).child(new).children(list)
}

/// The sidebar's month, while the calendar shows.
pub fn mini_month(s: &Teams, t: &Look) -> Option<El> {
    if s.ui.shell.view != teams_model::AppView::Calendar {
        return None;
    }
    let c = &s.ui.cal;
    let month = c.mini_month.unwrap_or_else(|| c.anchor.with_day(1).unwrap_or(c.anchor));
    let (range_start, range_end) = c.range();
    let today = c.today();
    let cell_w = (s.ui.shell.sidebar_w() - 24.0) / 7.0;
    let nav = |key: &str, glyph: &'static rune::Icon| col().key(key).size(26.0, 26.0).radius(6.0).center().hover(t.overlay).cursor(Cursor::Pointer).child(icon(glyph, 14.0).color(t.secondary));
    let header = row()
        .h(26.0)
        .items_center()
        .justify_between()
        .child(text(month.format("%B %Y").to_string()).key("mini-title").font(ts(12.5, 600.0)).color(t.text))
        .child(row().child(nav("mini-prev", &icons::CHEVRON_UP).on_press(|s: &mut Teams| s.cal_mini_shift(false))).child(nav("mini-next", &icons::CHEVRON_DOWN).on_press(|s: &mut Teams| s.cal_mini_shift(true))));
    let mut letters = row();
    for l in WEEKDAY_LETTERS {
        letters = letters.child(col().w(cell_w).h(18.0).center().child(text(l).font(ts(10.0, 400.0)).color(t.tertiary)));
    }
    let mut grid = col().gap(1.0).child(letters);
    let days: Vec<NaiveDate> = cal::month_cells(month).collect();
    for week in days.chunks(7) {
        let mut line = row();
        for &day in week {
            let shown = day >= range_start && day < range_end;
            let is_today = day == today;
            let color = if is_today {
                rune::Color::WHITE
            } else if day.month() == month.month() {
                t.text
            } else {
                t.ghost
            };
            let mut disc = col().size(22.0, 22.0).radius(11.0).center().child(text(day.day().to_string()).font(ts(11.5, 400.0)).color(color));
            disc = if is_today { disc.fill(t.accent) } else { disc.hover(t.overlay) };
            let mut cell = col().key(format!("mini-{day}")).w(cell_w).h(24.0).center().cursor(Cursor::Pointer).child(disc).on_press(move |s: &mut Teams| s.cal_go_to(day));
            if shown {
                cell = cell.fill(t.sidebar_item);
            }
            line = line.child(cell);
        }
        grid = grid.child(line);
    }
    Some(col().key("mini-month").px(12.0).pb(8.0).gap(2.0).child(header).child(grid))
}
