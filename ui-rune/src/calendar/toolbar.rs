//! The calendar's controls in the top bar and the small month in the
//! sidebar, as the GPUI app draws them (`render_topbar` in shell.rs,
//! `render_mini_month` in sidebar.rs): Today and the arrows ahead of the
//! title, and at the bar's right the views in a segmented control, "+ New",
//! and the Calendars button while
//! there are calendars to tick; under the sidebar's Calendar row while
//! the calendar shows, the month with the days shown marked and today
//! ringed, a day opening the grid there, its arrows walking the months.

use chrono::{Datelike, NaiveDate};
use rune::{El, Tx, col, row, text};
use anomaly_rune_ui::{Button as Action, ButtonSize, ButtonTone, Segmented, StatusPill, Tone};
use rune_kit::{Button, ButtonMetrics, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};
use teams_model::calendar::{self as cal, CalView, WEEKDAY_LETTERS};

use crate::icons;
use crate::look::Look;
use crate::state::Teams;

// Leave room for the date and the window controls before adding toolbar labels.
pub const WIDE: f32 = 1000.0;

/// One of the date arrows: a kit icon button, its label its tooltip.
fn arrow(glyph: &'static rune::Icon, label: &str, size: ControlSize) -> IconButton {
    IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(size).label(label).help(label)
}

fn toolbar_kit(t: &Look) -> Kit {
    let mut kit = t.kit.clone();
    let mut buttons = kit.metrics.button.unwrap_or_else(|| ButtonMetrics::kit(&kit));
    buttons.regular = ButtonMetrics { height: 26.0, padding_x: 7.0, radius: 7.0, icon: 13.0 };
    kit.metrics.button = Some(buttons);
    kit
}

/// The date controls ahead of the calendar's title, as the GPUI app's
/// bar leads with them (f2c70b1): Today and the arrows, so a title of
/// another width ("Oct 26 – 30, 2026", "Nov 2 – 6, 2026") never moves
/// them from under the pointer. Kit buttons.
pub fn lead(t: &Look, title: Button, width: f32) -> El {
    let k = &toolbar_kit(t);
    let go_today = |s: &mut Teams| s.cal_go_to(s.ui.cal.today());
    let today = if width < 500.0 {
        arrow(&icons::CALENDAR, "Today", ControlSize::Regular).on_press(go_today).build(k)
    } else {
        Action::new("Today").size(ButtonSize::Small).on_press(go_today).build(t.paint())
    }.key("cal-today");
    let prev = arrow(&icons::CHEVRON_LEFT, "Previous", ControlSize::Regular).on_press(|s: &mut Teams| s.cal_shift(false)).build(k).key("cal-prev");
    let next = arrow(&icons::CHEVRON_RIGHT, "Next", ControlSize::Regular).on_press(|s: &mut Teams| s.cal_shift(true)).build(k).key("cal-next");
    row().key("cal-dates").min_w(0.0).shrink().gap(if width < 500.0 { 1.0 } else { 4.0 }).items_center()
        .child(today).child(prev).child(next)
        .child(title.build(k).key("cal-title").min_w(0.0).shrink())
}

/// The controls at the bar's right, after the space that moves the
/// window, as the official client and Google's have them: the views as
/// a kit segmented control (Left and Right walk them once it has the
/// keyboard), New, and the Calendars button while there are calendars
/// to tick. Kit overlays they build go into `_floating`, mounted over
/// the window (`chrome`).
pub fn trail(s: &Teams, t: &Look, width: f32, _floating: &mut Vec<El>) -> El {
    let k = &toolbar_kit(t);
    let c = &s.ui.cal;
    let choices: Vec<_> = CalView::ALL.into_iter()
        .filter(|view| width >= 860.0 || *view != CalView::ThreeDays || *view == c.view)
        .collect();
    // When the segments would cover the date arrows, the Calendars menu
    // shows the active view and still offers all five choices.
    let five_views = choices.len() == 5;
    let show_views = width >= 800.0 && (!five_views || width >= 860.0);
    let labels: Vec<&str> = choices.iter().map(|v| v.label()).collect();
    let shown = choices.iter().position(|v| *v == c.view);
    let views = Segmented::new("cal-views", &labels, shown).label("Calendar view").compact(true)
        .width(Some(if five_views { 280.0 } else { 224.0 }))
        .on_pick(move |s: &mut Teams, i: usize, tx: &mut Tx| {
            // A view is the hand's choice: drawn at once.
            tx.instant();
            if let Some(view) = choices.get(i) {
                s.set_cal_view(*view);
            }
        })
        .build(t.paint());
    let new = if width >= 720.0 {
        Action::new("New").icon(&icons::PLUS).tone(ButtonTone::GhostMuted).size(ButtonSize::Small)
            .label("New event").help("New event").on_press(Teams::open_new_event).build(t.paint())
    } else {
        arrow(&icons::PLUS, "New event", ControlSize::Regular).on_press(Teams::open_new_event).build(k)
    }.key("cal-new");
    let find = arrow(k.glyph.search, "Find in calendar", ControlSize::Regular)
        .on_press(|s: &mut Teams| s.open_calendar_find())
        .build(k)
        .key("cal-find-open");
    // What needs settling in the days shown: the meetings that share a
    // time, counted beside the way to the agenda, which groups them (the
    // GPUI app's `cal-conflicts`). Where the bar is short of room the
    // agenda's own button says the count.
    let open = s.m.read().prefs.calendar_agenda_open.unwrap_or(false);
    let conflicts = s.calendar_conflicts();
    let said = if conflicts == 1 { "1 conflict".to_owned() } else { format!("{conflicts} conflicts") };
    let roomy = width >= WIDE;
    let conflict = (conflicts > 0 && roomy).then(|| {
        let warning = t.warning;
        Button::new(if width >= WIDE + 100.0 { said.clone() } else { conflicts.to_string() })
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .icon(&icons::INFO)
            .skin_with(move |skin| skin.ink(warning))
            .help("Meetings that share a time: see them in the agenda")
            .on_press(|s: &mut Teams| {
                if !s.m.read().prefs.calendar_agenda_open.unwrap_or(false) {
                    s.toggle_calendar_agenda();
                }
            })
            .build(k).key("cal-conflicts").label(said.clone())
    });
    let agenda_tip = match (open, conflicts) {
        (true, _) => "Hide agenda (A)".to_owned(),
        (false, 0) => "Show agenda (A)".to_owned(),
        (false, 1) => "Open agenda (A) \u{b7} 1 scheduling conflict".to_owned(),
        (false, n) => format!("Open agenda (A) \u{b7} {n} scheduling conflicts"),
    };
    let agenda = Button::new(if roomy { "Agenda" } else { "" })
        .icon(&icons::LAYOUT_LIST).help(agenda_tip)
        .variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular)
        .expanded(open)
        .on_press(|s: &mut Teams| s.toggle_calendar_agenda()).build(k).key("cal-agenda-toggle").label("Calendar agenda");
    let agenda = row().items_center().gap(4.0).child(agenda)
        .children((!roomy && conflicts > 0).then(|| StatusPill::new(conflicts.to_string())
            .tone(Tone::Warning).tabular(true).compact(true).build(t.paint()).key("cal-agenda-conflicts").role("status").label(said.clone()).help(said)));
    let list = {
        let open = s.ui.layers.calendars_menu.is_some();
        let button = if !show_views && width >= 620.0 {
            Button::new(c.view.label()).icon(&icons::SLIDERS).variant(ButtonVariant::GhostMuted).expanded(open).build(k)
        } else {
            IconButton::new(&icons::SLIDERS).variant(IconButtonVariant::GhostMuted).expanded(open).build(k)
        }.label("Calendars").help("Calendars").key("cal-list");
        // Open as the press goes down, at the press (the GPUI app's).
        crate::menus::opens_on_press_down(button, |s: &mut Teams, at| s.open_calendars_menu_at(at), |s: &Teams| s.ui.layers.calendars_menu.is_some())
    };
    // (The count leads the group, which hangs from the bar's right end:
    // a week with conflicts then moves none of the controls after it. The
    // GPUI app's stands after its views, which shift with it.)
    // Recover space for the date when the view switch first fits.
    let gap = if show_views && width < 900.0 { 2.0 } else { 4.0 };
    row().key("cal-controls").gap(gap).items_center().children(conflict).children(show_views.then_some(views))
        .child(find).child(agenda).child(new).child(list)
}

/// The grid follows the sidebar width. Its highlighted range follows
/// the main calendar independently of the day chosen for navigation.
pub fn mini_month(s: &Teams, t: &Look) -> Option<El> {
    if s.ui.shell.view != teams_model::AppView::Calendar {
        return None;
    }
    let k = &t.kit;
    let c = &s.ui.cal;
    let month = c.mini_month.unwrap_or_else(|| c.anchor.with_day(1).unwrap_or(c.anchor));
    let (range_start, range_end) = c.range();
    let today = c.today();
    let cell_w = (s.ui.shell.sidebar_w() - 24.0) / 7.0;
    let header = row()
        .h(26.0)
        .items_center()
        .justify_between()
        .child(text(month.format("%B %Y").to_string()).key("mini-title").font(k.ty.ui_medium).color(k.c.text_base))
        .child(
            row()
                .child(arrow(&icons::CHEVRON_UP, "Previous month", ControlSize::Regular).on_press(|s: &mut Teams| s.cal_mini_shift(false)).build(k).key("mini-prev"))
                .child(arrow(&icons::CHEVRON_DOWN, "Next month", ControlSize::Regular).on_press(|s: &mut Teams| s.cal_mini_shift(true)).build(k).key("mini-next")),
        );
    let mut letters = row();
    for l in WEEKDAY_LETTERS {
        letters = letters.child(col().w(cell_w).h(18.0).center().child(text(l).font(k.ty.small).color(k.c.text_faint)));
    }
    let mut grid = col().gap(1.0).child(letters);
    let days: Vec<NaiveDate> = cal::month_cells(month).collect();
    let day_font = k.ty.small.features("'tnum' 1");
    for week in days.chunks(7) {
        let mut line = row();
        for &day in week {
            let shown = day >= range_start && day < range_end;
            let is_today = day == today;
            let color = if is_today {
                t.on_accent
            } else if day.month() == month.month() {
                k.c.text_base
            } else {
                k.c.text_faint
            };
            let number = text(day.day().to_string()).font(day_font).color(color);
            let disc = if is_today {
                col().size(22.0, 22.0).radius(11.0).center().fill(t.accent).child(number)
            } else {
                number
            };
            let cell = Button::new(day.format("%A, %B %-d, %Y").to_string())
                .variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label_with(move |_, _| disc)
                .on_press(move |s: &mut Teams| s.cal_go_to(day))
                .build(k).key(format!("mini-{day}")).size(cell_w, 24.0).px(0.0).radius(0.0);
            let cell = if shown { cell.fill(k.c.pressed) } else { cell };
            line = line.child(crate::chrome::keeps_focus(cell));
        }
        grid = grid.child(line);
    }
    Some(col().key("mini-month").px(12.0).pb(8.0).gap(2.0).child(header).child(grid))
}
