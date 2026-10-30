//! The form's pickers and menus, each under the control that opened it,
//! as the GPUI app's `render_event_picker`: a month of days for a date,
//! the half hours for a time (the end's with how long the meeting would
//! be), show as, the reminder, the category, the sensitivity, how a series
//! repeats, the calendar, and the attendance and options switches; and
//! the people suggested for an attendee field, under it.

use chrono::Datelike;
use rune::{Align, Color, Cursor, El, ScrollSpec, Side, col, el, icon, row, text};
use teams_model::calendar::{self as cal, WEEKDAY_LETTERS};
use teams_model::new_event::{self as ne, EventPicker, NewEventDraft, Repeat, ShowAs};

use super::Suggestions;
use super::details::{face, switch};
use crate::calendar::ts;
use crate::icons;
use crate::look::{self, Look};
use crate::menu::{self, Place};
use crate::state::Teams;

/// A choice: a tick when it is the one in force; pressed, it is taken and
/// the picker closes.
fn item(key: String, label: String, on: bool, t: &Look, act: impl Fn(&mut NewEventDraft<String>) + 'static) -> El {
    row()
        .key(key)
        .px(10.0)
        .py(6.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(col().w(14.0).children(on.then(|| icon(&icons::CHECK, 12.0).color(t.accent))))
        .child(text(label).font(ts(13.0, 400.0)).color(if on { t.accent } else { t.text }))
        .on_press(move |s: &mut Teams| {
            s.edit_draft(&act);
            s.close_event_picker();
        })
}

/// A switch row, the picker staying open.
fn toggle(key: &str, label: &str, on: bool, t: &Look, act: fn(&mut NewEventDraft<String>)) -> El {
    row()
        .key(key)
        .px(10.0)
        .py(6.0)
        .gap(10.0)
        .items_center()
        .justify_between()
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(text(label.to_owned()).font(ts(13.0, 400.0)).color(t.text))
        .child(switch(on, 30.0, 16.0, t))
        .on_press(move |s: &mut Teams| s.edit_draft(act))
}

/// The open picker, under the control keyed `anchor`.
pub fn picker_view(s: &Teams, draft: &NewEventDraft<String>, which: EventPicker, anchor: &str) -> El {
    let t = Look::current();
    let panel: El = match which {
        EventPicker::StartDate | EventPicker::EndDate => dates(s, draft, which, &t),
        EventPicker::StartTime | EventPicker::EndTime => {
            let current = if which == EventPicker::EndTime { draft.end.time() } else { draft.start.time() };
            let mut list = col().padding(4.0);
            for (time, label) in ne::time_steps(which, draft.start.time()) {
                let on = time == current;
                list = list.child(
                    col()
                        .key(format!("ev-time-{}", time.format("%H%M")))
                        .px(10.0)
                        .py(5.0)
                        .radius(6.0)
                        .hover(t.overlay)
                        .cursor(Cursor::Pointer)
                        .child(text(label).font(ts(13.0, 400.0)).color(if on { t.accent } else { t.text }))
                        .on_press(move |s: &mut Teams| s.set_event_time(which, time)),
                );
            }
            col().key("ev-time-scroll").w(190.0).h(280.0).scroll(ScrollSpec { stick_bottom: false }).child(list)
        }
        EventPicker::ShowAs => {
            let mut list = col().padding(4.0).w(200.0);
            for v in ShowAs::ALL {
                list = list.child(item(format!("ev-showas-{}", v.graph()), v.label().to_owned(), draft.show_as == v, &t, move |d| d.show_as = v));
            }
            list
        }
        EventPicker::Reminder => {
            let mut list = col().padding(4.0).w(200.0);
            for (minutes, label) in ne::REMINDERS {
                list = list.child(item(format!("ev-rem-{}", minutes.unwrap_or(-1)), label.to_owned(), draft.reminder == minutes, &t, move |d| d.reminder = minutes));
            }
            list
        }
        EventPicker::Category => {
            let mut list = col().padding(4.0).w(220.0).child(item("ev-cat-none".into(), "None".into(), draft.category.is_none(), &t, |d| d.category = None));
            match &s.m.read().calendar.categories {
                Some(categories) => {
                    for (name, preset) in categories {
                        let color = match ne::category_hue(preset) {
                            Some(hue) => look::color(teams_model::theme::Rgba::hsla(hue, 0.7, 0.55, 1.0)),
                            None => look::color(teams_model::theme::Rgba::hsla(0.0, 0.0, 0.6, 1.0)),
                        };
                        let on = draft.category.as_deref() == Some(name.as_str());
                        let n = name.clone();
                        list = list.child(
                            row()
                                .key(format!("ev-cat-{name}"))
                                .px(10.0)
                                .py(6.0)
                                .gap(8.0)
                                .items_center()
                                .radius(6.0)
                                .hover(t.overlay)
                                .cursor(Cursor::Pointer)
                                .child(col().w(14.0).children(on.then(|| icon(&icons::CHECK, 12.0).color(t.accent))))
                                .child(el().size(12.0, 12.0).radius(3.0).fill(color))
                                .child(text(name.clone()).font(ts(13.0, 400.0)).color(if on { t.accent } else { t.text }))
                                .on_press(move |s: &mut Teams| {
                                    let n = n.clone();
                                    s.edit_draft(|d| d.category = Some(n));
                                    s.close_event_picker();
                                }),
                        );
                    }
                }
                None => list = list.child(col().px(10.0).py(6.0).child(text("Loading categories…").font(ts(12.5, 400.0)).color(t.tertiary))),
            }
            list
        }
        EventPicker::Sensitivity => col()
            .padding(4.0)
            .w(180.0)
            .child(item("ev-sens-normal".into(), "Normal".into(), !draft.private, &t, |d| d.private = false))
            .child(item("ev-sens-private".into(), "Private".into(), draft.private, &t, |d| d.private = true)),
        EventPicker::Repeat => {
            let mut list = col().padding(4.0).w(240.0);
            let start = draft.start.date();
            for r in Repeat::ALL {
                list = list.child(item(format!("ev-rep-{r:?}"), r.label(start), draft.repeat == r, &t, move |d| d.repeat = r));
            }
            list
        }
        EventPicker::Calendar => {
            let mut list = col().padding(4.0).w(280.0);
            let cals = &s.m.read().calendar.calendars;
            if cals.is_empty() {
                list = list.child(col().px(10.0).py(6.0).child(text("Loading calendars…").font(ts(12.5, 400.0)).color(t.tertiary)));
            }
            for c in cals {
                let on = match &draft.calendar {
                    Some(id) => *id == c.id,
                    None => c.is_default_calendar,
                };
                let pick = (!c.is_default_calendar).then(|| c.id.clone());
                list = list.child(item(format!("ev-cal-{}", c.id), c.name.clone(), on, &t, move |d| d.calendar = pick.clone()));
            }
            list
        }
        EventPicker::Attendance => col()
            .padding(4.0)
            .w(250.0)
            .child(toggle("ev-opt-optional", "Optional attendees", draft.show_optional, &t, |d| d.show_optional = !d.show_optional))
            .child(el().w_full().h(1.0).my(4.0).fill(t.border))
            .child(toggle("ev-opt-responses", "Request responses", draft.request_responses, &t, |d| d.request_responses = !d.request_responses))
            .child(toggle("ev-opt-hide", "Hide attendee list", draft.hide_attendees, &t, |d| d.hide_attendees = !d.hide_attendees))
            .child(toggle("ev-opt-proposals", "Allow new time proposals", draft.allow_proposals, &t, |d| d.allow_proposals = !d.allow_proposals)),
        EventPicker::Options => col()
            .padding(4.0)
            .w(250.0)
            .child(toggle("ev-o-responses", "Request responses", draft.request_responses, &t, |d| d.request_responses = !d.request_responses))
            .child(toggle("ev-o-hide", "Hide attendee list", draft.hide_attendees, &t, |d| d.hide_attendees = !d.hide_attendees))
            .child(toggle("ev-o-proposals", "Allow new time proposals", draft.allow_proposals, &t, |d| d.allow_proposals = !d.allow_proposals))
            .child(el().w_full().h(1.0).my(4.0).fill(t.border))
            .child(toggle("ev-o-online", "Teams meeting", draft.online, &t, |d| d.online = !d.online)),
    };
    let panel = menu::glass(&t, col().radius(10.0)).child(panel);
    menu::popover("event-picker", Place::By { key: anchor.to_owned(), side: Side::Bottom, align: Align::Start, gap: 4.0 }, panel, None)
}

/// A month of days for a date picker, its arrows walking the months.
fn dates(s: &Teams, draft: &NewEventDraft<String>, which: EventPicker, t: &Look) -> El {
    let month = draft.picker_month;
    let selected = if which == EventPicker::EndDate { draft.end.date() } else { draft.start.date() };
    let today = s.ui.cal.today();
    let nav = |key: &str, glyph: &'static rune::Icon, forward: bool| {
        col().key(key).padding(4.0).radius(6.0).hover(t.overlay).cursor(Cursor::Pointer).child(icon(glyph, 14.0).color(t.secondary)).on_press(move |s: &mut Teams| s.edit_draft(|d| d.picker_month = cal::shift_month(d.picker_month, forward)))
    };
    let mut letters = row();
    for l in WEEKDAY_LETTERS {
        letters = letters.child(col().w(34.0).h(22.0).center().child(text(l).font(ts(11.0, 400.0)).color(t.tertiary)));
    }
    let mut grid = col().gap(2.0).child(letters);
    let days: Vec<_> = cal::month_cells(month).collect();
    for week in days.chunks(7) {
        let mut line = row();
        for &day in week {
            let is_selected = day == selected;
            let color = if is_selected {
                Color::WHITE
            } else if day.month() == month.month() {
                t.text
            } else {
                t.ghost
            };
            let mut cell = col()
                .key(format!("ev-day-{day}"))
                .size(34.0, 30.0)
                .radius(6.0)
                .center()
                .cursor(Cursor::Pointer)
                .child(text(day.day().to_string()).font(ts(13.0, 400.0)).color(color))
                .on_press(move |s: &mut Teams| s.set_event_day(which, day));
            cell = if is_selected { cell.fill(t.accent) } else { cell.hover(t.overlay) };
            if day == today && !is_selected {
                cell = cell.border(1.0, t.accent);
            }
            line = line.child(cell);
        }
        grid = grid.child(line);
    }
    col()
        .padding(10.0)
        .gap(6.0)
        .child(
            row()
                .items_center()
                .justify_between()
                .child(nav("ev-cal-prev", &icons::CHEVRON_LEFT, false))
                .child(text(month.format("%B %Y").to_string()).key("ev-cal-month").font(ts(13.5, 600.0)).color(t.text))
                .child(nav("ev-cal-next", &icons::CHEVRON_RIGHT, true)),
        )
        .child(grid)
}

/// The people matching what is typed, under the attendee field in use.
pub fn suggestions_view(s: &Teams, sug: &Suggestions) -> El {
    let t = Look::current();
    let optional = sug.optional;
    let mut list = menu::glass(&t, col().key("ev-suggestions-list").w(360.0).padding(4.0).radius(10.0));
    for p in &sug.people {
        let pick = p.clone();
        let mut who = col().min_w(0.0).shrink().child(t.name(&p.display_name).font(ts(13.5, 400.0)).color(t.text).truncate());
        if let Some(email) = &p.email {
            who = who.child(text(t.shown(email).into_owned()).font(ts(11.5, 400.0)).color(t.tertiary).truncate());
        }
        list = list.child(
            row()
                .key(format!("ev-sug-{}", p.object_id))
                .px(8.0)
                .py(6.0)
                .gap(10.0)
                .items_center()
                .radius(6.0)
                .hover(t.overlay)
                .cursor(Cursor::Pointer)
                .child(face(s, &p.display_name, &p.object_id, 28.0))
                .child(who)
                .on_press(move |s: &mut Teams| s.add_event_attendee(pick.clone(), optional)),
        );
    }
    // Under whichever of the form's fields for it is drawn.
    let anchor = match (optional, s.new_event_draft().map(|d| d.view)) {
        (false, Some(ne::EventView::Scheduler)) => "ev-s-add-req-field",
        (true, Some(ne::EventView::Scheduler)) => "ev-s-add-opt-field",
        (false, _) => "ev-att-field",
        (true, _) => "ev-opt-field",
    };
    // A hover card: no backdrop, so the field keeps taking keys.
    list.on_press(|_: &mut Teams| {}).anchored_fit(anchor, Side::Bottom, Align::Start, 4.0)
}
