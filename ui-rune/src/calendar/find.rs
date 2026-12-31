//! Find in calendar, as the GPUI app's (`render_cal_find`): a field that
//! takes a date to go to, a line that reads as a new event, or part of a
//! meeting's name; under it what it finds, a row each on two lines (what
//! it is, then when), a series one row with its occurrences folded under
//! it until asked for; and what was looked through, always said.

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveDateTime, Timelike, Utc};
use rune::{El, Key, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, ListRow, TextInput};
use teams_model::{AppView, EventVm, calendar::find::{parse_day, parse_quick_add}, vm::build_event_from_graph};

use super::card::shown_subject;
use crate::{chrome, icons, look::Look, state::Teams, timers::Timer};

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
    /// A meeting. One that heads a series has `more` occurrences folded
    /// under it and the `series` to unfold them by; `nested` is one of
    /// those, listed out.
    Event { event: Box<EventVm>, series: Option<Series>, more: usize, nested: bool },
}

/// A day as the list says one: this year's without its year.
fn day_words(day: NaiveDate, today: NaiveDate) -> String {
    day.format(if day.year() == today.year() { "%a, %b %-d" } else { "%a, %b %-d, %Y" }).to_string()
}

/// When a found meeting is, as its row's second line says it: its day and
/// time; for a series' row which occurrence that is and that it repeats
/// ("Next: Wed, Oct 28 · 10:00 – 10:45 AM · repeats"); for an occurrence
/// called off, listed under its series, that in words too.
fn when_words(e: &EventVm, more: usize, nested: bool, now: NaiveDateTime) -> String {
    let today = now.date();
    let when = match (e.start, e.end) {
        (Some(s), _) if e.all_day => format!("{} · all day", day_words(s.date_naive(), today)),
        (Some(s), Some(en)) => format!("{} · {} – {}", day_words(s.date_naive(), today), s.format(teams_core::clock::compact()), en.format(teams_core::clock::time())),
        (Some(s), None) => format!("{} · {}", day_words(s.date_naive(), today), s.format(teams_core::clock::time())),
        _ => String::new(),
    };
    let upcoming = e.end.is_some_and(|end| end.naive_local() >= now);
    let when = if more > 0 { format!("{} {when} · repeats", if upcoming { "Next:" } else { "Last:" }) } else { when };
    if nested && e.cancelled { format!("{when} · canceled") } else { when }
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
            hits.push(Hit::Event { event: Box::new(event.clone()), series, more, nested: false });
        }
        if open {
            hits.extend(group.take(12).map(|event| Hit::Event { event: Box::new(event.clone()), series: None, more: 0, nested: true }));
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
                self.open_event(*event);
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
    let k = &t.kit;
    let now = s.ui.cal.now;
    let words = find.edit.text.trim();
    let asked = !words.is_empty();
    let searching_remote = asked && find.remote.is_none() && words.chars().count() >= 2 && s.svc.online();
    // What the field looked through, in the GPUI app's words
    // (`cal_find_scope`).
    let scope = match &find.remote {
        Some(Ok(_)) => {
            let (from, to) = bounds(s.ui.cal.today());
            format!("Searched your calendar from {} to {}.", from.format("%b %-d, %Y"), to.format("%b %-d, %Y"))
        }
        Some(Err(_)) => "Only the weeks loaded so far were searched: the search of the whole calendar failed.".to_owned(),
        None if words.chars().count() < 2 => "Only the weeks loaded so far are searched for a single letter.".to_owned(),
        None if s.svc.online() => "Showing loaded weeks".to_owned(),
        // (This window's own: offline, nothing more is asked for.)
        None => "Only the weeks loaded so far are searched: this window is offline.".to_owned(),
    };
    // (A line that only makes an event, or goes to a day, with no meeting
    // found beside it, wasn't a search.)
    let searched = asked && (hits.is_empty() || hits.iter().any(|hit| matches!(hit, Hit::Event { .. })));
    let nothing = asked && hits.is_empty();
    let selected = find.selected.min(hits.len().saturating_sub(1));
    let two_lines = |first: Option<El>, second: String, second_ink: rune::Color, struck: bool| {
        let len = second.len();
        let second = text(second).font(k.ty.text_xsmall).color(second_ink).truncate().min_w(0.0);
        let second = if struck { second.strike(0, len, None) } else { second };
        col().w_full().children(first).child(second)
    };
    let results = col().key("calendar-find-results").w_full().max_h(380.0).gap(1.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .children(hits.into_iter().enumerate().map(|(index, hit)| {
            let lit = index == selected;
            let first_line = |words: El| words.font(k.ty.ui).color(t.text).truncate().min_w(0.0);
            let (label, lead, body, unfold, nested) = match hit {
                Hit::Date(day) => {
                    let words = format!("Go to {}", day.format("%A, %B %-d, %Y"));
                    (words.clone(), Some(icon(&icons::CALENDAR, 15.0).color(t.secondary)), first_line(text(words)), None, false)
                }
                Hit::Create(name, start, end) => {
                    let words = format!("Create \u{201c}{}\u{201d}", t.shown(&name));
                    let when = format!("{} · {} – {}", day_words(start.date(), now.date()), start.format(teams_core::clock::compact()), end.format(teams_core::clock::time()));
                    (format!("{words} · {when}"), Some(icon(&icons::PLUS, 15.0).color(t.secondary)), two_lines(Some(first_line(text(words))), when, t.tertiary, false), None, false)
                }
                Hit::Event { event, series, more, nested } => {
                    let hue = if event.calendar.is_some() { t.success } else { t.accent };
                    let name = shown_subject(&event);
                    let when = when_words(&event, more, nested, now);
                    let open = series.is_some() && find.expanded == series;
                    let unfold = series.filter(|_| more > 0).map(|series| {
                        Button::new(format!("{more} more"))
                            .variant(ButtonVariant::Outline)
                            .control_size(ControlSize::Small)
                            .expanded(open)
                            .trailing_with(move |ink| icon(if open { &icons::CHEVRON_UP } else { &icons::CHEVRON_DOWN }, 12.0).color(ink))
                            .on_press(move |s: &mut Teams| {
                                let find = &mut s.ui.cal.find;
                                find.expanded = (find.expanded.as_ref() != Some(&series)).then(|| series.clone());
                                find.edit.focused = true;
                            })
                            .build(k).key(format!("calendar-series-{index}"))
                    });
                    // (An occurrence under its series is its day and time alone.)
                    let title = (!nested).then(|| {
                        let title = first_line(t.name(name));
                        if event.cancelled { title.color(t.tertiary).strike(0, t.shown(name).len(), None) } else { title }
                    });
                    let dot = (!nested).then(|| el().size(8.0, 8.0).radius(4.0).fill(hue.alpha(if event.cancelled { 0.4 } else { 1.0 })));
                    let ink = if nested && !event.cancelled { t.secondary } else { t.tertiary };
                    (format!("{} · {when}", t.shown(name)), dot, two_lines(title, when, ink, nested && event.cancelled), unfold, nested)
                }
            };
            let mut line = ListRow::new(label)
                .key(format!("calendar-hit-{index}"))
                .control_size(if nested { ControlSize::Mini } else { ControlSize::Regular })
                .title_with(move |_, _| body)
                .selected(lit)
                .on_press(move |s: &mut Teams| s.take_calendar_hit(index));
            if let Some(lead) = lead {
                line = line.leading(lead);
            }
            if lit {
                line = line.trailing_accessory(t.hint("find-open", &["Enter"]));
            }
            // Keep the field in charge of selection. The series button is
            // a separate Tab stop, outside the row's press target.
            let hit = crate::chrome::keeps_focus(line.build(k));
            row().w_full().items_center().pl(if nested { 22.0 } else { 0.0 })
                .child(hit.min_w(0.0).shrink()).children(unfold)
        }));
    let note = |key: &str, words: &str| text(words.to_owned()).key(key).font(k.ty.small).color(t.tertiary).wrap().w_full();
    let mut body = col().gap(8.0).w_full().child(field);
    if !asked {
        body = body.child(note("calendar-find-scope", "Type a date to go to it (nov 20, 11/20, friday, tomorrow), or part of a meeting's name to find it in your calendar, from three months back to a year on."));
    } else if nothing && searching_remote {
        body = body.child(row().key("calendar-find-loading").w_full().py(24.0).center().child(crate::sidebar::loader(s, "calendar-find-spinner", 16.0, t).label("Searching your calendar")));
    } else if nothing {
        body = body.child(anomaly_rune_ui::EmptyState::new("calendar-find-none", k.glyph.search,
            "That isn't a date, and no meeting has that in its name.").build(t.paint()));
    } else {
        body = body.child(results);
    }
    // What was looked through, always said: a meeting not listed is then
    // known to be absent from that, not from everywhere.
    if searched {
        let scope_text = text(scope).key("calendar-find-scope").font(k.ty.text_xsmall).color(t.tertiary).wrap().w_full();
        let foot = if searching_remote {
            row().w_full().gap(6.0).items_center().child(crate::sidebar::loader(s, "calendar-find-scope-spinner", 12.0, t).a11y_hidden()).child(scope_text)
        } else {
            scope_text
        };
        body = body.child(rune_kit::Divider::horizontal().build(&t.kit)).child(foot);
    }
    let panel = anomaly_rune_ui::ModalPanel::new("calendar-find-dialog", "Find in calendar", anomaly_rune_ui::ModalWidth::Medium).body(body);
    Some(chrome::form_with(t, "calendar-find", panel, |s| s.ui.cal.find.open = false))
}
