use rune::{El, ScrollSpec, col, text};
use teams_model::{AppView, calendar::events_on};

use crate::{look::Look, state::Teams};

impl Teams {
    pub fn toggle_calendar_agenda(&mut self) {
        let mut model = self.m.write();
        let open = model.prefs.calendar_agenda_open.get_or_insert(false);
        *open = !*open;
        drop(model);
        self.prefs_changed();
    }
}

pub fn view(s: &Teams, t: &Look) -> Option<El> {
    let model = s.m.read();
    if s.ui.shell.view != AppView::Calendar || !model.prefs.calendar_agenda_open.unwrap_or(false) {
        return None;
    }
    let now = s.ui.cal.now;
    let today = now.date();
    let (first, until) = s.ui.cal.range();
    let from = if (first..until).contains(&today) { today } else { first };
    let mut agenda = col().key("calendar-agenda").role("list").label("Calendar agenda")
        .grow(1.0).min_h(0.0).w_full().scroll(ScrollSpec { stick_bottom: false });
    for date in from.iter_days().take_while(|day| *day < until) {
        let mut events = events_on(&model.calendar.events, date);
        events.retain(|event| date != today || event.all_day || event.end.is_none_or(|end| end.naive_local() > now));
        events.sort_by_key(|event| (event.cancelled, !event.all_day, event.start));
        if events.is_empty() && date != today {
            continue;
        }
        let heading = if date == today { "Today".into() } else { date.format("%A, %b %-d").to_string() };
        let mut day = col().key(format!("agenda-{date}")).gap(3.0).px(4.0).py(5.0)
            .child(text(heading).font(t.kit.ty.ui_medium).color(t.text));
        if events.is_empty() {
            day = day.child(text("Nothing left today").font(t.kit.ty.small).color(t.secondary));
        }
        let mut busy_until = None;
        for event in events {
            if !event.cancelled && !event.all_day && let Some((start, end)) = event.start.zip(event.end) {
                if busy_until.is_some_and(|busy| start < busy) {
                    day = day.child(text("Overlapping meetings").font(t.kit.ty.small).color(t.warning));
                }
                busy_until = Some(busy_until.map_or(end, |busy| end.max(busy)));
            }
            let time = match (event.all_day, event.start, event.end) {
                (true, _, _) => "All day".to_owned(),
                (_, Some(start), Some(end)) => format!("{} – {}", start.format("%-I:%M %p"), end.format("%-I:%M %p")),
                (_, Some(start), None) => start.format("%-I:%M %p").to_string(),
                _ => String::new(),
            };
            let event = event.clone();
            let item = t.kit.interactive(col().key(format!("agenda-event-{}", event.id))
                .role("button").label(format!("{} {time}", t.shown(&event.subject)))
                .focusable(true).w_full().radius(t.kit.radius.md).px(6.0).py(3.0)
                .child(t.name(&event.subject).font(t.kit.ty.ui).color(t.text).wrap())
                .child(text(time).font(t.kit.ty.small).color(t.secondary)));
            day = day.child(item.on_press(move |s: &mut Teams| s.open_event(event.clone())));
        }
        agenda = agenda.child(day);
    }
    Some(agenda)
}
