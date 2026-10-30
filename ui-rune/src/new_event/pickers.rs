//! The form's pickers and menus, each under the control that opened it,
//! as the GPUI app's `render_event_picker`: a month of days for a date,
//! the half hours for a time (the end's with how long the meeting would
//! be), show as, the reminder, the category, the sensitivity, how a series
//! repeats, the calendar, and the attendance and options switches; and
//! the people suggested for an attendee field, under it.

use chrono::Datelike;
use rune::{Align, Color, El, ScrollSpec, Side, Tx, col, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, PopupItem, PopupList};
use teams_model::calendar::{self as cal, WEEKDAY_LETTERS};
use teams_model::new_event::{self as ne, EventPicker, NewEventDraft, Repeat, ShowAs};

use super::Suggestions;
use super::details::{face, switch};
use crate::calendar::{MenuAt, menu_layer};
use crate::chrome;
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// A choice, as a kit menu item draws one (ours: `chrome::menu_row`): its
/// label, and the kit's tick at its end when it is the one in force;
/// pressed, it is taken and the picker closes.
fn item(key: String, label: String, on: bool, t: &Look, act: impl Fn(&mut NewEventDraft<String>) + 'static) -> El {
    item_with(key, None, label, on, t, act)
}

/// [`item`] with a mark before its label (a category's colour).
fn item_with(key: String, lead: Option<El>, label: String, on: bool, t: &Look, act: impl Fn(&mut NewEventDraft<String>) + 'static) -> El {
    let k = &t.kit;
    chrome::menu_row(t, key)
        .label(label.clone())
        .children(lead)
        .child(text(label).font(k.ty.ui_compact).color(k.c.text_base).truncate().grow(1.0).shrink())
        .child(chrome::menu_check(t, on))
        .on_press(move |s: &mut Teams| {
            s.edit_draft(&act);
            s.close_event_picker();
        })
}

/// A row that flips one of the draft's switches, the picker staying open
/// (hokum's whole-row toggle: the row and its kit switch alike).
fn toggle(key: &str, label: &str, on: bool, t: &Look, act: fn(&mut NewEventDraft<String>)) -> El {
    let k = &t.kit;
    chrome::menu_row(t, key)
        .label(label.to_owned())
        .h(32.0)
        .child(text(label.to_owned()).font(k.ty.ui_compact).color(k.c.text_base).grow(1.0).shrink())
        .child(switch(t, &format!("{key}-switch"), label, on, act))
        .on_press(move |s: &mut Teams| s.edit_draft(act))
}

/// The open picker, under the control keyed `anchor`: ours on the Kit's
/// floating surface (`chrome::menu`), its rows as a kit menu's.
pub fn picker_view(s: &Teams, draft: &NewEventDraft<String>, which: EventPicker, anchor: &str) -> El {
    let t = Look::current();
    let k = &t.kit;
    let panel: El = match which {
        EventPicker::StartDate | EventPicker::EndDate => chrome::floating(&t, col().radius(k.radius.xl)).child(dates(s, draft, which, &t)),
        EventPicker::StartTime | EventPicker::EndTime => {
            let current = if which == EventPicker::EndTime { draft.end.time() } else { draft.start.time() };
            let mut list = col().w_full();
            for (time, label) in ne::time_steps(which, draft.start.time()) {
                let on = time == current;
                list = list.child(
                    chrome::menu_row(&t, format!("ev-time-{}", time.format("%H%M")))
                        .label(label.clone())
                        .child(text(label).font(k.ty.ui_compact.features("'tnum' 1")).color(k.c.text_base).grow(1.0).shrink())
                        .child(chrome::menu_check(&t, on))
                        .on_press(move |s: &mut Teams| s.set_event_time(which, time)),
                );
            }
            chrome::menu(&t).w(220.0).child(col().key("ev-time-scroll").w_full().h(280.0).scroll(ScrollSpec { stick_bottom: false }).child(list))
        }
        EventPicker::ShowAs => {
            let mut list = chrome::menu(&t).w(200.0);
            for v in ShowAs::ALL {
                list = list.child(item(format!("ev-showas-{}", v.graph()), v.label().to_owned(), draft.show_as == v, &t, move |d| d.show_as = v));
            }
            list
        }
        EventPicker::Reminder => {
            let mut list = chrome::menu(&t).w(200.0);
            for (minutes, label) in ne::REMINDERS {
                list = list.child(item(format!("ev-rem-{}", minutes.unwrap_or(-1)), label.to_owned(), draft.reminder == minutes, &t, move |d| d.reminder = minutes));
            }
            list
        }
        EventPicker::Category => {
            let mut list = chrome::menu(&t).w(220.0).child(item("ev-cat-none".into(), "None".into(), draft.category.is_none(), &t, |d| d.category = None));
            match &s.m.read().calendar.categories {
                Some(categories) => {
                    for (name, preset) in categories {
                        let color = match ne::category_hue(preset) {
                            Some(hue) => look::color(teams_model::theme::Rgba::hsla(hue, 0.7, 0.55, 1.0)),
                            None => look::color(teams_model::theme::Rgba::hsla(0.0, 0.0, 0.6, 1.0)),
                        };
                        let on = draft.category.as_deref() == Some(name.as_str());
                        let n = name.clone();
                        let swatch = el().size(12.0, 12.0).radius(3.0).fill(color);
                        list = list.child(item_with(format!("ev-cat-{name}"), Some(swatch), name.clone(), on, &t, move |d| d.category = Some(n.clone())));
                    }
                }
                None => list = list.child(chrome::menu_heading(&t, "Loading categories…")),
            }
            list
        }
        EventPicker::Sensitivity => chrome::menu(&t)
            .w(180.0)
            .child(item("ev-sens-normal".into(), "Normal".into(), !draft.private, &t, |d| d.private = false))
            .child(item("ev-sens-private".into(), "Private".into(), draft.private, &t, |d| d.private = true)),
        EventPicker::Repeat => {
            let mut list = chrome::menu(&t).w(240.0);
            let start = draft.start.date();
            for r in Repeat::ALL {
                list = list.child(item(format!("ev-rep-{r:?}"), r.label(start), draft.repeat == r, &t, move |d| d.repeat = r));
            }
            list
        }
        EventPicker::Calendar => {
            let mut list = chrome::menu(&t).w(280.0);
            let cals = &s.m.read().calendar.calendars;
            if cals.is_empty() {
                list = list.child(chrome::menu_heading(&t, "Loading calendars…"));
            }
            for c in cals {
                let on = match &draft.calendar {
                    Some(id) => *id == c.id,
                    None => c.is_default_calendar,
                };
                let pick = (!c.is_default_calendar).then(|| c.id.clone());
                list = list.child(item(format!("ev-cal-{}", c.id), t.shown(&c.name).into_owned(), on, &t, move |d| d.calendar = pick.clone()));
            }
            list
        }
        EventPicker::Attendance => chrome::menu(&t)
            .w(250.0)
            .child(toggle("ev-opt-optional", "Optional attendees", draft.show_optional, &t, |d| d.show_optional = !d.show_optional))
            .child(chrome::menu_separator(&t))
            .child(toggle("ev-opt-responses", "Request responses", draft.request_responses, &t, |d| d.request_responses = !d.request_responses))
            .child(toggle("ev-opt-hide", "Hide attendee list", draft.hide_attendees, &t, |d| d.hide_attendees = !d.hide_attendees))
            .child(toggle("ev-opt-proposals", "Allow new time proposals", draft.allow_proposals, &t, |d| d.allow_proposals = !d.allow_proposals)),
        EventPicker::Options => chrome::menu(&t)
            .w(250.0)
            .child(toggle("ev-o-responses", "Request responses", draft.request_responses, &t, |d| d.request_responses = !d.request_responses))
            .child(toggle("ev-o-hide", "Hide attendee list", draft.hide_attendees, &t, |d| d.hide_attendees = !d.hide_attendees))
            .child(toggle("ev-o-proposals", "Allow new time proposals", draft.allow_proposals, &t, |d| d.allow_proposals = !d.allow_proposals))
            .child(chrome::menu_separator(&t))
            .child(toggle("ev-o-online", "Teams meeting", draft.online, &t, |d| d.online = !d.online)),
    };
    menu_layer("event-picker", MenuAt::Below(anchor.to_owned()), panel, Teams::dismiss_top_layer)
}

/// A month of days for a date picker (ours: rune-kit has no date picker,
/// G12), its arrows kit icon buttons walking the months.
fn dates(s: &Teams, draft: &NewEventDraft<String>, which: EventPicker, t: &Look) -> El {
    let k = &t.kit;
    let month = draft.picker_month;
    let selected = if which == EventPicker::EndDate { draft.end.date() } else { draft.start.date() };
    let today = s.ui.cal.today();
    let nav = |key: &str, glyph: &'static rune::Icon, label: &str, forward: bool| {
        IconButton::new(glyph)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .label(label)
            .help(label)
            .on_press(move |s: &mut Teams| s.edit_draft(|d| d.picker_month = cal::shift_month(d.picker_month, forward)))
            .build(k)
            .key(key.to_owned())
    };
    let mut letters = row();
    for l in WEEKDAY_LETTERS {
        letters = letters.child(col().w(34.0).h(22.0).center().child(text(l).font(k.ty.small).color(k.c.text_faint)));
    }
    let mut grid = col().gap(2.0).child(letters);
    let days: Vec<_> = cal::month_cells(month).collect();
    let day_font = k.ty.ui.features("'tnum' 1");
    for week in days.chunks(7) {
        let mut line = row();
        for &day in week {
            let is_selected = day == selected;
            let color = if is_selected {
                Color::WHITE
            } else if day.month() == month.month() {
                k.c.text_base
            } else {
                k.c.text_faint
            };
            let mut cell = col()
                .key(format!("ev-day-{day}"))
                .size(34.0, 30.0)
                .radius(k.radius.md)
                .center()
                .child(text(day.day().to_string()).font(day_font).color(color))
                .on_press(move |s: &mut Teams| s.set_event_day(which, day));
            cell = if is_selected { cell.fill(t.accent) } else { k.interactive(cell) };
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
                .child(nav("ev-cal-prev", &icons::CHEVRON_LEFT, "Previous month", false))
                .child(text(month.format("%B %Y").to_string()).key("ev-cal-month").font(k.ty.ui_medium).color(k.c.text_base))
                .child(nav("ev-cal-next", &icons::CHEVRON_RIGHT, "Next month", true)),
        )
        .child(grid)
}

/// The people matching what is typed, under the attendee field in use: a
/// kit popup list, which takes no keyboard, so the field keeps the keys
/// (Enter takes the first); each a face, a name and an address, scrambled
/// in streamer mode (the kit's labels are text, G16).
pub fn suggestions_view(s: &Teams, sug: &Suggestions) -> El {
    let t = Look::current();
    let optional = sug.optional;
    let people = sug.people.clone();
    let items: Vec<PopupItem> = sug
        .people
        .iter()
        .map(|p| {
            let mut item = PopupItem::new(p.object_id.clone(), t.shown(&p.display_name).into_owned()).leading(face(s, &p.display_name, &p.object_id, 20.0));
            if let Some(email) = &p.email {
                item = item.description(t.shown(email).into_owned());
            }
            item
        })
        .collect();
    // Under whichever of the form's fields for it is drawn.
    let anchor = match (optional, s.new_event_draft().map(|d| d.view)) {
        (false, Some(ne::EventView::Scheduler)) => "ev-s-add-req-field",
        (true, Some(ne::EventView::Scheduler)) => "ev-s-add-opt-field",
        (false, _) => "ev-att-field",
        (true, _) => "ev-opt-field",
    };
    let mut layer = Vec::new();
    PopupList::new("ev-sug", anchor)
        .anchored(anchor, Side::Bottom, Align::Start, 4.0)
        .width(360.0)
        .label("Suggested people")
        .items(items)
        .active(sug.active)
        .on_active(|s: &mut Teams, i: usize| {
            if let Some(sug) = s.ui.layers.event_picker.as_mut() {
                sug.active = Some(i);
            }
        })
        .on_choose(move |s: &mut Teams, id: &str, _: &mut Tx| {
            if let Some(p) = people.iter().find(|p| p.object_id == id) {
                s.add_event_attendee(p.clone(), optional);
            }
        })
        .build(&t.kit, &mut layer);
    // No backdrop: the form under it takes presses as ever.
    el().key("ev-suggestions-list").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).children(layer)
}
