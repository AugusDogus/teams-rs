//! The form's pickers and menus, each at the press on the control that
//! opened it (under it from the keyboard), as the GPUI app's
//! `render_event_picker`: a month of days for a date,
//! the half hours for a time (the end's with how long the meeting would
//! be), show as, the reminder, the category, the sensitivity, how a series
//! repeats, the calendar, and the attendance and options switches; and
//! the people suggested for an attendee field, under it.

use chrono::{Datelike, NaiveDate};
use rune::{Align, El, ScrollSpec, Side, Tx, col, el, text};
use rune_kit::{DatePicker, DateValue, MenuEntry, MenuItem};
use teams_model::new_event::{self as ne, EventPicker, NewEventDraft, Repeat, ShowAs};

use super::Suggestions;
use super::details::{face, switch};
use crate::calendar::menu_layer;
use crate::chrome;
use crate::look::{self, Look};
use crate::menus::Place;
use crate::state::Teams;
use crate::suggestions::{Hang, Suggestion};

/// A choice of one of the kit pickers: a kit `MenuItem` labelled `label`,
/// checked when it is the one in force (the menu opening on it from the
/// keyboard, as the kit's does); chosen, it is taken and the picker
/// closes.
fn item(label: String, on: bool, act: impl Fn(&mut NewEventDraft<String>) + 'static) -> MenuItem {
    MenuItem::new(label).checked(on).on_select(move |s: &mut Teams| {
        s.edit_draft(&act);
        s.close_event_picker();
    })
}

/// A row of ours that flips one of the draft's switches, the picker
/// staying open (hokum's whole-row toggle: the row and its kit switch
/// alike). The row is what the keyboard reaches (Space or Enter flips
/// it); the switch in it takes the pointer only, so Up and Down don't
/// stop on it as well.
fn toggle(key: &str, label: &str, on: bool, t: &Look, act: fn(&mut NewEventDraft<String>)) -> El {
    let k = &t.kit;
    chrome::menu_row(t, key)
        .label(label.to_owned())
        .h(32.0)
        .child(text(label.to_owned()).font(k.ty.ui_compact).color(k.c.text_base).grow(1.0).shrink())
        .child(switch(t, &format!("{key}-switch"), label, on, act).focusable(false))
        .on_press(move |s: &mut Teams| s.edit_draft(act))
}

/// The open picker, under the control keyed `anchor`. The lists of
/// choices (show as, the reminder, the category, the sensitivity, how a
/// series repeats, the calendar) are rune_kit's Menu (`menus::kit_menu`,
/// keyed `event-picker`); the time lists (a 280 point list scrolling,
/// which a kit Menu has no height for), the switches (rows of their own,
/// G5) use `calendar::menu_layer`, which also hosts the kit's DatePicker.
pub fn picker_view(s: &Teams, draft: &NewEventDraft<String>, which: EventPicker, anchor: &str) -> El {
    let t = Look::current();
    let k = &t.kit;
    // At the press that opened it, else under its control.
    let place = Place::at_or_under(s.ui.new_event.picker_at, (0.0, 0.0), anchor);
    let kit = |entries: Vec<MenuEntry>, width: f32| {
        crate::menus::kit_menu("event-picker", place.clone(), Teams::dismiss_top_layer, move |menu| {
            entries.into_iter().fold(menu.min_width(width), |menu, entry| match entry {
                MenuEntry::Item(i) => menu.item(*i),
                MenuEntry::Separator => menu.separator(),
                MenuEntry::Label(l) => menu.group_label(l),
                MenuEntry::Custom(row) => menu.custom(row),
            })
        })
    };
    let items = |list: Vec<MenuItem>| list.into_iter().map(MenuEntry::item).collect::<Vec<_>>();
    let panel: El = match which {
        EventPicker::StartDate | EventPicker::EndDate => chrome::floating(&t, col().radius(k.radius.xl)).child(dates(s, which, &t)),
        EventPicker::StartTime | EventPicker::EndTime => {
            let current = if which == EventPicker::EndTime { draft.end.time() } else { draft.start.time() };
            let mut list = col().w_full();
            for (time, label) in ne::time_steps(which, draft.start.time()) {
                let on = time == current;
                let row = chrome::menu_row(&t, format!("ev-time-{}", time.format("%H%M")))
                    .label(label.clone())
                    .child(text(label).font(k.ty.ui_compact.features("'tnum' 1")).color(k.c.text_base).grow(1.0).shrink());
                list = list.child(chrome::menu_choice(&t, row, on).on_press(move |s: &mut Teams| s.set_event_time(which, time)));
            }
            chrome::menu(&t).w(220.0).child(crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::EventTimes), col().key("ev-time-scroll").w_full().h(280.0).scroll(ScrollSpec { stick_bottom: false }).child(list)))
        }
        EventPicker::ShowAs => return kit(items(ShowAs::ALL.into_iter().map(|v| item(v.label().to_owned(), draft.show_as == v, move |d| d.show_as = v)).collect()), 200.0),
        EventPicker::Reminder => {
            let choices = ne::REMINDERS.into_iter().map(|(minutes, label)| item(label.to_owned(), draft.reminder == minutes, move |d| d.reminder = minutes)).collect();
            return kit(items(choices), 200.0);
        }
        EventPicker::Category => {
            let mut entries = vec![MenuEntry::item(item("None".into(), draft.category.is_none(), |d| d.category = None))];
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
                        entries.push(MenuEntry::item(item(name.clone(), on, move |d| d.category = Some(n.clone())).lead(swatch)));
                    }
                }
                // Under None, where the categories come.
                None => entries.push(MenuEntry::Label("Loading categories…".to_owned())),
            }
            return kit(entries, 220.0);
        }
        EventPicker::Sensitivity => {
            return kit(items(vec![item("Normal".into(), !draft.private, |d| d.private = false), item("Private".into(), draft.private, |d| d.private = true)]), 180.0);
        }
        EventPicker::Repeat => {
            let start = draft.start.date();
            return kit(items(Repeat::ALL.into_iter().map(|r| item(r.label(start), draft.repeat == r, move |d| d.repeat = r)).collect()), 240.0);
        }
        // Ours, as the Calendars menu is: a calendar's name is a name,
        // blurred in streamer mode, which a kit item's label can't be
        // (G16); its rows the kit's, the menu opening on the one chosen.
        EventPicker::Calendar => {
            let cals = &s.m.read().calendar.calendars;
            let mut panel = chrome::menu(&t).min_w(280.0);
            if cals.is_empty() {
                panel = panel.child(chrome::menu_heading(&t, "Loading calendars…"));
            }
            for c in cals {
                let on = match &draft.calendar {
                    Some(id) => *id == c.id,
                    None => c.is_default_calendar,
                };
                let pick = (!c.is_default_calendar).then(|| c.id.clone());
                let line = chrome::menu_row(&t, format!("ev-cal-{}", c.id))
                    .role("menuitemcheckbox")
                    .checked(on)
                    // Words, in streamer mode too, as the GPUI app's list.
                    .label(c.name.clone())
                    .child(text(c.name.clone()).font(k.ty.ui_compact).color(k.c.text_base).truncate().grow(1.0).shrink())
                    .on_press(move |s: &mut Teams| {
                        s.edit_draft(|d| d.calendar = pick.clone());
                        s.close_event_picker();
                    });
                panel = panel.child(chrome::menu_choice(&t, line, on));
            }
            panel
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
    menu_layer("event-picker", place, panel, Teams::dismiss_top_layer)
}

pub(super) fn date_value(day: NaiveDate) -> Option<DateValue> {
    DateValue::new(day.year(), day.month() as u8, day.day() as u8)
}

fn dates(s: &Teams, which: EventPicker, t: &Look) -> El {
    let mut picker = DatePicker::new(&s.ui.new_event.date_picker)
        .key("ev")
        .on_edit(|s: &mut Teams| &mut s.ui.new_event.date_picker)
        .on_select(move |s: &mut Teams, day| {
            if let Some(day) = NaiveDate::from_ymd_opt(day.year(), u32::from(day.month()), u32::from(day.day())) {
                s.set_event_day(which, day);
            }
        })
        .on_escape(|s: &mut Teams, _| s.close_event_picker());
    if let Some(today) = date_value(s.ui.cal.today()) {
        picker = picker.today(today);
    }
    col().padding(10.0).child(picker.build(&t.kit)).on_mount(|s: &mut Teams, tx| {
        // The modal would otherwise start on the first month navigation button.
        let day = s.ui.new_event.date_picker.focused();
        tx.focus(format!("ev-day-{:04}-{:02}-{:02}", day.year(), day.month(), day.day()), false);
    })
}

/// The people matching what is typed, under the attendee field in use
/// (`suggestions::list`, rune-kit's PopupList as drawn): it takes no
/// keyboard, so the field keeps the keys (Enter takes the first); each a
/// face, a name and an address, blurred in streamer mode as the GPUI app
/// draws a name. Shown while that field has the keyboard: as a press
/// elsewhere in the GPUI app's form puts the list away and still reaches
/// what it lands on, a press that takes the keyboard from the field puts
/// it away here (`Teams::suggestions_poll` lets it go).
pub fn suggestions_view(s: &Teams, sug: &Suggestions) -> El {
    let t = Look::current();
    let optional = sug.optional;
    let people = sug.people.clone();
    let layer = el().key("ev-suggestions-list").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0));
    if !s.suggestions_field_focused(optional) {
        return layer;
    }
    let items = sug.people.iter().map(|p| Suggestion::person(p.object_id.clone(), &p.display_name, face(s, &p.display_name, &p.object_id, 20.0), p.email.as_deref(), &t)).collect();
    // Under whichever of the form's fields for it is drawn.
    let anchor = match (optional, s.new_event_draft().map(|d| d.view)) {
        (false, Some(ne::EventView::Scheduler)) => "ev-s-add-req-field",
        (true, Some(ne::EventView::Scheduler)) => "ev-s-add-opt-field",
        (false, _) => "ev-att-field",
        (true, _) => "ev-opt-field",
    };
    let hang = Hang { anchor, side: Side::Bottom, align: Align::Start, gap: 4.0, width: 360.0 };
    let choose = move |s: &mut Teams, id: &str, _: &mut Tx| {
        // Once: the press's way down took it and closed the list.
        if s.ui.layers.event_picker.is_none() {
            return;
        }
        if let Some(p) = people.iter().find(|p| p.object_id == id) {
            s.add_event_attendee(p.clone(), optional);
        }
    };
    // No backdrop: the form under it takes presses as ever. No row lit
    // but the pointer's, as the GPUI app's hover card.
    layer.child(crate::suggestions::list("ev-sug", hang, "Suggested people", items, None, choose, &t))
}
