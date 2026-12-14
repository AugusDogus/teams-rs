//! The Month view, as the GPUI app's `render_month_grid`: the weekdays'
//! names over the weeks the month has days in (five for most, not always
//! six), from the Sunday on or before its first; a weekend with nothing on
//! it narrow, its width given to the working days. Each day has its date
//! (today's a filled circle), a dot in the conflict's colour beside it
//! when meetings there share a time, and as many events as its height has
//! lines for: the user's own calendar's first (a department calendar's
//! PTO would otherwise fill every cell ahead of their meetings) and what
//! was canceled last, the rest counted beside the date as "+N more" ("+N
//! canceled" where only those are left out). A date and that count open
//! the day; days outside the month are faint.

use chrono::{Datelike, Duration, NaiveDate};
use rune::{Cx, El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_model::calendar::{self as cal, WEEKDAYS};

use super::{conflict, ts};
use crate::look::Look;
use crate::state::Teams;

/// The key of the month's grid, whose laid-out size says how many lines
/// a day has and how wide it is.
const MONTH: &str = "cal-month";
/// The grid's size in the default window, taken for it until it is laid
/// out.
const GUESS: [f32; 2] = [820.0, 712.0];
/// A weekend day's width when no weekend of the month has anything on it.
const NARROW_WEEKEND_W: f32 = 48.0;
/// The weekdays' names' row.
const NAMES_H: f32 = 26.0;

/// The weeks `month` (its first day) has days in, from `grid_start`: five
/// for most months, four for a February that starts on a Sunday, six for
/// one that starts late in a week.
pub fn weeks_shown(first: NaiveDate, grid_start: NaiveDate) -> i64 {
    (((cal::shift_month(first, true) - grid_start).num_days() as f32) / 7.0).ceil().clamp(4.0, 6.0) as i64
}

/// The entries a day's cell has the height for under its date, in a grid
/// `height` points tall of `weeks` weeks: a line each, two at the least.
pub fn cell_room(height: f32, weeks: i64) -> usize {
    let row_h = (height - NAMES_H) / weeks.max(1) as f32;
    (((row_h - 10.0 - 24.0) / 18.0).floor().max(0.0) as usize).max(2)
}

pub fn view(s: &Teams, grid_start: NaiveDate, cx: &mut Cx<Teams>) -> El {
    let t = Look::current();
    let today = s.ui.cal.today();
    let anchor = s.ui.cal.anchor;
    let weeks = weeks_shown(anchor.with_day(1).unwrap_or(anchor), grid_start);
    let [width, height] = cx.layout_size(MONTH).filter(|[w, h]| *w > 0.0 && *h > 0.0).unwrap_or(GUESS);
    let room = cell_room(height, weeks);
    // A weekend with nothing on it gives its width to the working days.
    let weekend_empty = {
        let m = s.m.read();
        (0..weeks).all(|week| [0, 6].iter().all(|dow| cal::events_on(&m.calendar.events, grid_start + Duration::days(week * 7 + dow)).is_empty()))
    };
    let weekend_w = if weekend_empty { NARROW_WEEKEND_W } else { width / 7.0 };
    let weekday_w = (width - 2.0 * weekend_w) / 5.0;
    let col_w = |dow: i64| if dow == 0 || dow == 6 { weekend_w } else { weekday_w };
    // (A weekend's column is as wide as said; the working days share the rest.)
    let sized = |cell: El, dow: i64| if weekend_empty && (dow == 0 || dow == 6) { cell.w(NARROW_WEEKEND_W) } else { cell.grow(1.0).min_w(0.0) };
    let mut grid = col().key(MONTH).w_full();
    let mut names = row().w_full().h(NAMES_H - 1.0).items_center();
    for (dow, name) in WEEKDAYS.into_iter().enumerate() {
        names = names.child(sized(col(), dow as i64).child(text(name).font(ts(11.0, 400.0)).color(t.tertiary).truncate()));
    }
    grid = grid.child(col().w_full().child(names).child(el().w_full().h(1.0).fill(t.border)));
    for week in 0..weeks {
        let mut days = row().w_full().grow(1.0).min_h(0.0);
        for dow in 0..7 {
            let day = grid_start + Duration::days(week * 7 + dow);
            days = days.child(sized(cell(s, day, dow, col_w(dow), room, anchor.month(), today, &t), dow));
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

/// One day of the month, `dow` of its week, `width` points wide, with
/// `room` lines under its date. Its date opens the day, and so does the
/// count of what it has no line for (the rest are a press away, in the
/// day), which stands beside the date so that it takes no line from a
/// name.
#[allow(clippy::too_many_arguments)]
fn cell(s: &Teams, day: NaiveDate, dow: i64, width: f32, room: usize, month: u32, today: NaiveDate, t: &Look) -> El {
    let number = day.day().to_string();
    let date = Button::new(day.format("%A, %B %-d, %Y").to_string())
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label_with(move |font, ink| text(number).font(font).color(ink))
        .on_press(move |s: &mut Teams| s.open_calendar_day(day));
    let date = if day == today {
        date.skin(crate::chrome::filled_skin(&t.kit, t.accent).ink(t.on_accent))
    } else {
        date
    };
    let date = date.build(&t.kit).key(format!("cal-mday-{day}")).size(22.0, 22.0).px(0.0).radius(11.0);
    let date = crate::chrome::keeps_focus(date);
    let mut cell = col().key(format!("cal-cell-{day}")).h_full().py(4.0).px(2.0).gap(2.0).border(1.0, t.border).clip_rounded(0.0);
    let m = s.m.read();
    let events = cal::month_cell_events(&m.calendar.events, day);
    let (plan, more) = cell_plan(&events, room);
    let more = more.map(|words| {
        Button::new(words.clone())
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label_with(move |font, ink| text(words).font(font).color(ink).truncate().shrink().min_w(0.0))
            .on_press(move |s: &mut Teams| s.open_calendar_day(day))
            .build(&t.kit).key(format!("cal-mmore-{day}")).shrink().min_w(0.0)
    });
    // Meetings that share a time on it: the conflict's own colour beside
    // its date, as the toolbar counts them.
    let clashes = conflict::day_conflicts(&m.calendar.events, day);
    let clash = (clashes > 0).then(|| {
        let tip = if clashes == 1 { "Meetings here share a time".to_string() } else { format!("{clashes} groups of meetings here share a time") };
        el().key(format!("cal-mclash-{day}")).role("image").label(tip.clone()).size(7.0, 7.0).radius(3.5).fill(t.warning).help(tip)
    });
    cell = cell.child(row().w_full().items_center().gap(5.0).child(date).children(clash).child(el().grow(1.0)).children(more));
    for e in plan {
        cell = cell.child(super::card::month_row(s, e, day, dow, width, t));
    }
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

    #[test]
    fn a_month_shows_the_weeks_it_has_days_in_and_a_cell_the_lines_it_has_room_for() {
        use super::{cell_room, weeks_shown};
        use chrono::NaiveDate;
        use teams_model::calendar::month_grid_start;
        let weeks = |y: i32, m: u32| {
            let first = NaiveDate::from_ymd_opt(y, m, 1).unwrap_or_default();
            weeks_shown(first, month_grid_start(first))
        };
        assert_eq!(weeks(2026, 10), 5, "October 2026: Thursday the 1st to Saturday the 31st");
        assert_eq!(weeks(2026, 8), 6, "August 2026 starts on a Saturday");
        assert_eq!(weeks(2026, 2), 4, "February 2026 starts on a Sunday");
        // Five weeks in the default window have five lines a day, six have four.
        assert_eq!(cell_room(712.0, 5), 5);
        assert_eq!(cell_room(712.0, 6), 4);
        assert_eq!(cell_room(200.0, 6), 2, "two at the least");
    }
}
