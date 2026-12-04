use chrono::{Duration, Local, NaiveDate, NaiveDateTime, Utc};
use rune::{El, Key, ScrollSpec, TextEdit, Tx, col, text, text_input};
use rune_kit::{Button, ButtonVariant};
use teams_model::{AppView, EventVm, calendar::find::{parse_day, parse_quick_add}, vm::build_event_from_graph};

use crate::{chrome::Dialog, look::Look, state::Teams, timers::Timer};

#[derive(Default)]
pub struct Find {
    pub(super) open: bool,
    edit: TextEdit,
    seq: u64,
    selected: usize,
    remote: Option<anyhow::Result<Vec<EventVm>>>,
}

enum Hit {
    Date(NaiveDate),
    Create(String, NaiveDateTime, NaiveDateTime),
    Event(EventVm),
}

impl Teams {
    pub fn open_calendar_find(&mut self) {
        let find = &mut self.ui.cal.find;
        find.open = true;
        find.edit = TextEdit::new("");
        find.edit.focused = true;
        find.seq += 1;
        find.selected = 0;
        find.remote = None;
    }

    pub fn set_calendar_find_text(&mut self, words: &str) {
        self.ui.cal.find.edit = TextEdit::new(words);
        self.ui.cal.find.edit.focused = true;
    }

    fn calendar_words_changed(&mut self, tx: &mut Tx) {
        let find = &mut self.ui.cal.find;
        find.seq += 1;
        find.selected = 0;
        find.remote = None;
        self.ui.timers.arm(self.ui.clock.now() + 0.3, Timer::CalFind(find.seq));
        self.wake_for_timers(tx);
    }

    pub(crate) fn calendar_find_due(&mut self, seq: u64) -> bool {
        let find = &self.ui.cal.find;
        let query = find.edit.text.trim().to_lowercase();
        if !find.open || find.seq != seq || query.chars().count() < 2 {
            return false;
        }
        let (from, to) = bounds(self.ui.cal.today());
        let midnight = |day: NaiveDate| {
            let time = day.and_time(chrono::NaiveTime::MIN);
            time.and_local_timezone(Local).earliest().map_or_else(|| time.and_utc(), |time| time.with_timezone(&Utc)).to_rfc3339()
        };
        let (from, to, now) = (midnight(from), midnight(to), Utc::now().to_rfc3339());
        self.svc.spawn(
            move |client| async move {
                let mut events = client.graph_find_events(&query, &now, &to, false).await?;
                events.extend(client.graph_find_events(&query, &from, &now, true).await?);
                Ok(events.into_iter().map(|event| build_event_from_graph(event, None)).collect())
            },
            move |s, result, _| {
                let find = &mut s.ui.cal.find;
                if find.seq != seq || !find.open {
                    return false;
                }
                if let Err(error) = &result {
                    log::warn!("Calendar search failed: {error:#}");
                }
                find.remote = Some(result);
                true
            },
        )
    }

    fn calendar_hits(&self) -> Vec<Hit> {
        let find = &self.ui.cal.find;
        let query = find.edit.text.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let now = self.ui.cal.now;
        let mut hits = Vec::new();
        if let Some((title, start, end)) = parse_quick_add(&find.edit.text, now) {
            hits.push(Hit::Create(title, start, end));
        }
        if let Some(day) = parse_day(&query, now.date()) {
            hits.push(Hit::Date(day));
        }
        let model = self.m.read();
        let mut seen = std::collections::HashSet::new();
        let mut events: Vec<_> = match find.remote.as_ref() {
            Some(Ok(events)) => events.iter().filter(|event| seen.insert(&event.id)).collect(),
            _ => model.calendar.events.iter()
                .filter(|event| event.subject.to_lowercase().contains(&query) && seen.insert(&event.id))
                .collect(),
        };
        events.sort_by_key(|e| {
            let future = e.end.is_some_and(|end| end.naive_local() >= now);
            let time = e.start.map_or(0, |start| start.timestamp());
            (!future, if future { time } else { -time })
        });
        hits.extend(events.into_iter().take(20).cloned().map(Hit::Event));
        hits
    }

    fn take_calendar_hit(&mut self, index: usize) {
        let hits = self.calendar_hits();
        let Some(hit) = hits.into_iter().nth(index) else { return };
        self.ui.cal.find.open = false;
        let day = match hit {
            Hit::Date(day) => day,
            Hit::Create(title, start, end) => {
                self.open_new_event_at(Some((start, end)));
                self.ui.new_event.title = TextEdit::new(&title);
                self.ui.new_event.title.focused = true;
                start.date()
            }
            Hit::Event(event) => {
                let day = event.start.map_or(self.ui.cal.anchor, |start| start.date_naive());
                self.open_event(event);
                day
            }
        };
        self.cal_go_to(day);
        self.ui.cal.to_morning = true;
    }
}

fn bounds(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    (today - Duration::days(92), today + Duration::days(366))
}

pub fn view(s: &Teams, t: &Look) -> Option<El> {
    let find = &s.ui.cal.find;
    if !find.open || s.ui.shell.view != AppView::Calendar {
        return None;
    }
    let field = text_input(&find.edit, t.kit.ty.ui)
        .key("calendar-find-input")
        .label("Calendar search")
        .placeholder("Search meetings or enter a date", t.tertiary)
        .padding(8.0).w_full()
        .on_edit(|s: &mut Teams| &mut s.ui.cal.find.edit)
        .on_input_change(|s: &mut Teams, tx| s.calendar_words_changed(tx))
        .on_input_key(|s: &mut Teams, event, tx| {
            match event.key {
                Key::Up => s.ui.cal.find.selected = s.ui.cal.find.selected.saturating_sub(1),
                Key::Down => {
                    let n = s.calendar_hits().len();
                    s.ui.cal.find.selected = (s.ui.cal.find.selected + 1).min(n.saturating_sub(1));
                }
                Key::Enter => s.take_calendar_hit(s.ui.cal.find.selected.min(s.calendar_hits().len().saturating_sub(1))),
                Key::Escape => s.ui.cal.find.open = false,
                _ => return false,
            }
            if matches!(event.key, Key::Up | Key::Down) {
                tx.scroll_into_view_in("calendar-find-results", format!("calendar-hit-{}", s.ui.cal.find.selected));
            }
            true
        });
    let hits = s.calendar_hits();
    let scope = match &find.remote {
        Some(Ok(_)) => {
            let (from, to) = bounds(s.ui.cal.today());
            format!("Searched {} through {}.", from.format("%b %-d, %Y"), to.format("%b %-d, %Y"))
        }
        Some(Err(_)) => "The full calendar search failed. Showing matches from the loaded dates.".into(),
        None if s.svc.online() && find.edit.text.trim().chars().count() >= 2 => "Searching the calendar…".into(),
        None => "Search the loaded events, go to a date, or type a new event with its time.".into(),
    };
    let selected = find.selected.min(hits.len().saturating_sub(1));
    let results = col().key("calendar-find-results").w_full().max_h(320.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .children(hits.into_iter().enumerate().map(|(index, hit)| {
            let label = match hit {
                Hit::Date(day) => format!("Go to {}", day.format("%A, %B %-d, %Y")),
                Hit::Create(name, start, _) => format!("Create {} · {}", t.shown(&name), start.format("%b %-d, %-I:%M %p")),
                Hit::Event(event) => match event.start {
                    Some(time) => format!("{} · {}", t.shown(&event.subject), time.format("%b %-d, %-I:%M %p")),
                    None => t.shown(&event.subject).into_owned(),
                },
            };
            Button::new(label).variant(ButtonVariant::GhostMuted)
                .on_press(move |s: &mut Teams| s.take_calendar_hit(index))
                .build(&t.kit).key(format!("calendar-hit-{index}")).w_full()
                .fill(if index == selected { t.row_active } else { rune::Color::TRANSPARENT })
        }));
    Some(Dialog::new("calendar-find", "Find in calendar", |s: &mut Teams| s.ui.cal.find.open = false)
        .width(525.0)
        .child(col().gap(8.0).w_full().px(16.0).pb(16.0).child(field).child(results)
            .child(text(scope).font(t.kit.ty.small).color(t.secondary).wrap()))
        .build(t))
}
