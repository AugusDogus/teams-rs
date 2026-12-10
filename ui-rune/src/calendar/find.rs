use chrono::{Duration, Local, NaiveDate, NaiveDateTime, Timelike, Utc};
use rune::{El, Key, ScrollSpec, TextEdit, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, TextInput};
use teams_model::{AppView, EventVm, calendar::find::{parse_day, parse_quick_add}, vm::build_event_from_graph};

use crate::{chrome::Dialog, look::Look, state::Teams, timers::Timer};

type Series = (String, Option<u32>);

#[derive(Default)]
pub struct Find {
    pub(super) open: bool,
    edit: TextEdit,
    seq: u64,
    selected: usize,
    expanded: Option<Series>,
    remote: Option<anyhow::Result<Vec<EventVm>>>,
}

enum Hit {
    Date(NaiveDate),
    Create(String, NaiveDateTime, NaiveDateTime),
    Event { event: EventVm, series: Option<Series>, more: usize },
}

fn event_hits(events: Vec<&EventVm>, expanded: Option<&Series>) -> Vec<Hit> {
    let mut groups: Vec<(Option<Series>, Vec<&EventVm>)> = Vec::new();
    for event in events {
        let key = event.series.then(|| {
            let subject = event.subject.strip_prefix("Canceled: ")
                .or_else(|| event.subject.strip_prefix("Canceled event: ")).unwrap_or(&event.subject);
            (subject.to_lowercase(), event.start.map(|at| at.num_seconds_from_midnight() / 60))
        });
        match groups.iter_mut().find(|(existing, _)| key.is_some() && *existing == key) {
            Some((_, group)) => group.push(event),
            None => groups.push((key, vec![event])),
        }
    }
    let mut hits = Vec::new();
    for (series, mut group) in groups.into_iter().take(8) {
        if let Some(active) = group.iter().position(|event| !event.cancelled) {
            group[..=active].rotate_right(1);
        }
        let more = group.len() - 1;
        let open = series.is_some() && series.as_ref() == expanded;
        let mut group = group.into_iter();
        if let Some(event) = group.next() {
            hits.push(Hit::Event { event: event.clone(), series, more });
        }
        if open {
            hits.extend(group.take(12).map(|event| Hit::Event { event: event.clone(), series: None, more: 0 }));
        }
    }
    hits
}

impl Teams {
    pub fn open_calendar_find(&mut self) {
        let find = &mut self.ui.cal.find;
        find.open = true;
        find.edit = TextEdit::new("");
        find.edit.focused = true;
        find.seq += 1;
        find.selected = 0;
        find.expanded = None;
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
        find.expanded = None;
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
        hits.extend(event_hits(events, find.expanded.as_ref()));
        hits
    }

    fn take_calendar_hit(&mut self, index: usize) {
        let hits = self.calendar_hits();
        let Some(hit) = hits.into_iter().nth(index) else { return };
        self.ui.cal.find.open = false;
        let day = match hit {
            Hit::Date(day) => day,
            Hit::Create(title, start, end) => {
                self.open_compact_event(start, end);
                self.ui.new_event.title = TextEdit::new(&title);
                self.ui.new_event.title.focused = true;
                start.date()
            }
            Hit::Event { event, .. } => {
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
    let field = TextInput::new(&find.edit)
        .label("Calendar search")
        .placeholder("Search meetings or enter a date")
        .width(None)
        .text_style(t.kit.ty.ui)
        .on_edit(|s: &mut Teams| &mut s.ui.cal.find.edit)
        .on_change(|s: &mut Teams, tx| s.calendar_words_changed(tx))
        .on_key(|s: &mut Teams, event, tx| {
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
        })
        .build(&t.kit)
        .key("calendar-find-input");
    let hits = s.calendar_hits();
    // What the field looked through, for the line under its finds, in
    // the GPUI app's words (`cal_find_scope`); before anything is asked,
    // what can be typed; with nothing found, that.
    let words = find.edit.text.trim();
    let scope = if words.is_empty() {
        "Type a date to go to it (nov 20, 11/20, friday, tomorrow), or part of a meeting's name to find it in your calendar, from three months back to a year on.".to_owned()
    } else if hits.is_empty() {
        "That isn't a date, and no meeting has that in its name.".to_owned()
    } else {
        match &find.remote {
            Some(Ok(_)) => {
                let (from, to) = bounds(s.ui.cal.today());
                format!("Searched your calendar from {} to {}.", from.format("%b %-d, %Y"), to.format("%b %-d, %Y"))
            }
            Some(Err(_)) => "Only the weeks loaded so far were searched: the search of the whole calendar failed.".to_owned(),
            None if words.chars().count() < 2 => "Only the weeks loaded so far are searched for a single letter.".to_owned(),
            None if s.svc.online() => "From the weeks loaded so far; searching the whole calendar…".to_owned(),
            // (This window's own: offline, nothing more is asked for.)
            None => "Only the weeks loaded so far are searched: this window is offline.".to_owned(),
        }
    };
    let selected = find.selected.min(hits.len().saturating_sub(1));
    let results = col().key("calendar-find-results").w_full().max_h(320.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .children(hits.into_iter().enumerate().map(|(index, hit)| {
            let mut expand = None;
            let label = match hit {
                Hit::Date(day) => format!("Go to {}", day.format("%A, %B %-d, %Y")),
                Hit::Create(name, start, _) => format!("Create {} · {}", t.shown(&name), start.format("%b %-d, %-I:%M %p")),
                Hit::Event { event, series, more } => {
                    if let Some(series) = series.filter(|_| more > 0) {
                        let label = if find.expanded.as_ref() == Some(&series) { "Show fewer".to_owned() } else { format!("{more} more") };
                        expand = Some(Button::new(label).variant(ButtonVariant::GhostMuted)
                            .on_press(move |s: &mut Teams| {
                                let expanded = &mut s.ui.cal.find.expanded;
                                *expanded = (expanded.as_ref() != Some(&series)).then(|| series.clone());
                            }).build(&t.kit).key(format!("calendar-series-{index}")));
                    }
                    match event.start {
                        Some(time) => format!("{} · {}", t.shown(&event.subject), time.format("%b %-d, %-I:%M %p")),
                        None => t.shown(&event.subject).into_owned(),
                    }
                }
            };
            let pick = Button::new(label).variant(ButtonVariant::GhostMuted)
                .on_press(move |s: &mut Teams| s.take_calendar_hit(index))
                .build(&t.kit).key(format!("calendar-hit-{index}")).grow(1.0).min_w(0.0)
                .fill(if index == selected { t.row_active } else { rune::Color::TRANSPARENT });
            row().key(format!("calendar-hit-row-{index}")).w_full().child(pick).children(expand)
        }));
    Some(Dialog::new("calendar-find", "Find in calendar", |s: &mut Teams| s.ui.cal.find.open = false)
        .width(525.0)
        .child(col().gap(8.0).w_full().px(16.0).pb(16.0).child(field).child(results)
            .child(text(scope).key("calendar-find-scope").font(t.kit.ty.small).color(t.secondary).wrap()))
        .build(t))
}
