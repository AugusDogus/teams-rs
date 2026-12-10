//! The calendar's sidebar agenda, as the GPUI app's (`today_agenda` in
//! `src/ui/app/shell.rs`, `render_agenda` in `src/ui/sidebar.rs`): every
//! meeting in the days shown, from today on when today is among them (what
//! is behind you is left out), each day in order under its heading, with
//! the whole title and time range a narrow card in the grid can't hold. A
//! row is marked as its card is on the grid: its calendar's colour down
//! its bar once accepted (or yours), a quiet one while an answer is owed,
//! with the answer's own mark before its word; what has ended is dimmed,
//! what is on now is said as "Now", and a meeting that is on or about to
//! be has Join on its row.

use chrono::{Duration, NaiveDate, NaiveDateTime};
use rune::{El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_model::{AppView, EventVm, calendar::events_on};

use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// One meeting in the agenda (the GPUI app's `AgendaItem`).
#[derive(Clone, Debug, PartialEq)]
pub struct AgendaItem {
    /// The event's id; empty for "Nothing left today".
    pub id: String,
    /// Its day's heading, on the day's first meeting ("Today").
    pub heading: Option<String>,
    /// "9:00 – 9:30 AM", or "All day".
    pub when: String,
    pub title: String,
    /// It has ended.
    pub past: bool,
    /// It is on now.
    pub now: bool,
    pub cancelled: bool,
    /// It is on a shared calendar, not the user's own: its bar is that
    /// calendar's colour, as its card's edge is on the grid.
    pub shared: bool,
    /// How you answered it ("Accepted", "Not answered"), beside its time.
    pub response: &'static str,
    /// Its join link, while it is on or within five minutes of starting:
    /// its row has Join.
    pub join: Option<String>,
    /// The meeting's whole name, for the call it joins.
    pub join_name: String,
    /// Its group's heading ("2 overlapping · 9:30 – 10:30 AM"), on the
    /// first of the meetings that overlap; and whether it is one of them.
    pub conflict: Option<String>,
    pub in_conflict: bool,
}

impl Teams {
    pub fn toggle_calendar_agenda(&mut self) {
        let mut model = self.m.write();
        let open = model.prefs.calendar_agenda_open.get_or_insert(false);
        *open = !*open;
        drop(model);
        self.prefs_changed();
    }

    /// The first day the agenda lists: the first the grid shows, or today
    /// where today is among them.
    fn agenda_from(&self) -> NaiveDate {
        let (first, until) = self.ui.cal.range();
        let today = self.ui.cal.today();
        if (first..until).contains(&today) { today } else { first }
    }

    /// The days the agenda covers, beside its name ("from now to Fri, Nov
    /// 13": from today it is what is left, said so).
    pub fn agenda_span(&self) -> String {
        let (_, until) = self.ui.cal.range();
        let (day, last) = (self.agenda_from(), until - Duration::days(1));
        let short = |d: NaiveDate| d.format("%a, %b %-d").to_string();
        if day == self.ui.cal.today() {
            if day == last { "from now, today".to_owned() } else { format!("from now to {}", short(last)) }
        } else if day == last {
            short(day)
        } else {
            format!("{} – {}", short(day), short(last))
        }
    }

    /// The agenda's rows (the GPUI app's `today_agenda`).
    pub fn agenda_items(&self) -> Vec<AgendaItem> {
        let model = self.m.read();
        let now = self.ui.cal.now;
        let today = now.date();
        let (_, until) = self.ui.cal.range();
        let mut items = Vec::new();
        for day in self.agenda_from().iter_days().take_while(|d| *d < until) {
            let offset = (day - today).num_days();
            let mut events = events_on(&model.calendar.events, day);
            // What was cancelled after what is still on: the day's first
            // rows are the ones to act on.
            events.sort_by_key(|e| (e.cancelled, !e.all_day, e.start));
            events.dedup_by(|a, b| a.id == b.id);
            // What has ended today is behind you: the agenda is what's left.
            events.retain(|e| offset != 0 || e.all_day || e.end.is_none_or(|end| end.naive_local() > now));
            let heading = Some(match offset {
                0 => "Today".to_owned(),
                1 => format!("Tomorrow · {}", day.format("%a, %b %-d")),
                _ => day.format("%A, %b %-d").to_string(),
            });
            // Today with nothing left still has its heading, so the list
            // doesn't open on tomorrow as if it were today.
            if offset == 0 && events.is_empty() {
                items.push(AgendaItem {
                    id: String::new(),
                    heading: heading.clone(),
                    when: String::new(),
                    title: "Nothing left today".into(),
                    past: true,
                    now: false,
                    cancelled: false,
                    shared: false,
                    response: "",
                    join: None,
                    join_name: String::new(),
                    conflict: None,
                    in_conflict: false,
                });
            }
            let conflicts = conflicts_of(&events);
            for (ix, e) in events.into_iter().enumerate() {
                let (start, end) = (e.start.map(|s| s.naive_local()), e.end.map(|s| s.naive_local()));
                let when = match (e.all_day, start, end) {
                    (true, _, _) => "All day".to_owned(),
                    (_, Some(s), Some(en)) => span_words(s, en),
                    (_, Some(s), None) => s.format("%-I:%M %p").to_string(),
                    _ => String::new(),
                };
                items.push(AgendaItem {
                    id: e.id.clone(),
                    heading: heading.clone().filter(|_| ix == 0),
                    when,
                    title: shown_subject(e).to_owned(),
                    past: offset < 0 || (!e.all_day && end.is_some_and(|end| end <= now)),
                    now: !e.all_day && !e.cancelled && start.is_some_and(|s| s <= now) && end.is_some_and(|end| end > now),
                    cancelled: e.cancelled,
                    shared: e.calendar.is_some(),
                    response: match e.response.as_deref() {
                        _ if e.cancelled => "Canceled",
                        Some("Accepted") => "Accepted",
                        Some("TentativelyAccepted") => "Tentative",
                        Some("Declined") => "Declined",
                        Some("Organizer") => "Yours",
                        _ => "Not answered",
                    },
                    join: e.join_url.clone().filter(|_| !e.cancelled && start.zip(end).is_some_and(|(s, en)| now >= s - Duration::minutes(5) && now < en)),
                    join_name: e.subject.clone(),
                    conflict: conflicts[ix].0.clone(),
                    in_conflict: conflicts[ix].1,
                });
            }
        }
        items
    }

    /// The event with this id opened, as a click on its card does.
    fn open_event_by_id(&mut self, id: &str) {
        let event = self.m.read().calendar.events.iter().find(|e| e.id == id).cloned();
        if let Some(event) = event {
            self.open_event(event);
        }
    }
}

/// "9:00 – 9:30 AM": the half of the day said once where both ends share it.
fn span_words(from: NaiveDateTime, to: NaiveDateTime) -> String {
    let same_half = from.format("%p").to_string() == to.format("%p").to_string();
    format!("{} – {}", from.format(if same_half { "%-I:%M" } else { "%-I:%M %p" }), to.format("%-I:%M %p"))
}

/// A cancelled meeting's subject without the service's "Canceled: " (its
/// row says so itself).
fn shown_subject(e: &EventVm) -> &str {
    if !e.cancelled {
        return &e.subject;
    }
    e.subject.strip_prefix("Canceled: ").or_else(|| e.subject.strip_prefix("Canceled event: ")).unwrap_or(&e.subject)
}

/// Meetings that overlap are a group, listed together under a line that
/// says so: by index, the group's heading on its first and whether each
/// is in one. A cancelled meeting is at no one's time: no conflict, as on
/// the grid.
fn conflicts_of(events: &[&EventVm]) -> Vec<(Option<String>, bool)> {
    let mut out: Vec<(Option<String>, bool)> = vec![(None, false); events.len()];
    let span = |e: &EventVm| if e.all_day || e.cancelled { None } else { e.start.zip(e.end).map(|(s, en)| (s.naive_local(), en.naive_local())) };
    let mut close = |group: &mut Vec<usize>, span: Option<(NaiveDateTime, NaiveDateTime)>| {
        if let (true, Some((from, to))) = (group.len() > 1, span) {
            let heading = format!("{} overlapping · {}", group.len(), span_words(from, to));
            for (n, ix) in group.iter().enumerate() {
                out[*ix] = ((n == 0).then(|| heading.clone()), true);
            }
        }
        group.clear();
    };
    let mut group: Vec<usize> = Vec::new();
    let mut group_span: Option<(NaiveDateTime, NaiveDateTime)> = None;
    for (ix, e) in events.iter().enumerate() {
        let Some((start, end)) = span(e) else { continue };
        match group_span {
            Some((from, to)) if start < to => group_span = Some((from, to.max(end))),
            _ => {
                close(&mut group, group_span);
                group_span = Some((start, end));
            }
        }
        group.push(ix);
    }
    close(&mut group, group_span);
    out
}

/// The agenda in the list's place, while the calendar shows and it is
/// asked for.
pub fn view(s: &Teams, t: &Look) -> Option<El> {
    if s.ui.shell.view != AppView::Calendar || !s.m.read().prefs.calendar_agenda_open.unwrap_or(false) {
        return None;
    }
    let items = s.agenda_items();
    let upcoming = s.agenda_from() == s.ui.cal.today();
    // What the pane is, and the days it covers.
    let title = row()
        .key("agenda-title")
        .px(18.0)
        .pt(10.0)
        .gap(8.0)
        .items_end()
        .child(text(if upcoming { "Upcoming" } else { "Agenda" }).font(look::LABEL_STRONG).color(t.sidebar_text).shrink_by(0.0))
        .child(text(s.agenda_span()).font(look::XSMALL).color(t.tertiary).truncate().shrink());
    // More than the sidebar has room for: the list fades at its foot.
    let long = items.len() > 5;
    let mut list = col().key("calendar-agenda").role("list").label("Agenda").w_full().grow(1.0).min_h(0.0).px(10.0).pb(24.0).scroll(ScrollSpec { stick_bottom: false });
    if items.is_empty() {
        list = list.child(text("Nothing in the days shown.").key("agenda-empty").font(look::XSMALL).color(t.tertiary).px(8.0).pt(8.0).wrap());
    }
    // An all-day meeting is listed on each day it spans: its rows after
    // the first are keyed by their place among them.
    let mut listed: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for item in &items {
        let again = listed.entry(item.id.as_str()).or_insert(0);
        let key = match *again {
            0 => format!("agenda-event-{}", item.id),
            n => format!("agenda-event-{}-day{n}", item.id),
        };
        *again += 1;
        if let Some(heading) = &item.heading {
            list = list.child(text(heading).font(look::XSMALL_MEDIUM).color(t.sidebar_muted).px(8.0).pt(10.0).pb(4.0));
        }
        // Meetings that overlap, under a line that says so, in the tone
        // their ground has in the grid.
        if let Some(conflict) = &item.conflict {
            list = list.child(text(conflict).font(look::XSMALL_MEDIUM).color(t.warning).px(8.0).pt(6.0).pb(3.0));
        }
        list = list.child(item_row(item, key, t));
    }
    let shade = long.then(|| el().key("agenda-shade").pin(Some(0.0), None, Some(0.0), Some(0.0)).h(28.0).gradient(t.sidebar.alpha(0.0), t.sidebar).inert());
    let framed = el().w_full().grow(1.0).min_h(0.0).child(list.h_full()).children(shade);
    Some(col().key("agenda").w_full().grow(1.0).min_h(0.0).child(title).child(framed))
}

/// One meeting's row: its bar, its whole title (on two lines if it needs
/// them) with Join beside it, then when and how you answered.
fn item_row(item: &AgendaItem, key: String, t: &Look) -> El {
    let k = &t.kit;
    // The meeting's bar: its calendar's colour once accepted (or yours),
    // a quiet one while an answer is owed; called off, none, as it has no
    // card on the grid.
    let answered = matches!(item.response, "Accepted" | "Yours");
    let bar = el().w(3.0).shrink_by(0.0).radius(2.0);
    let bar = if item.cancelled {
        bar
    } else if answered {
        bar.fill(if item.shared { t.success } else { t.accent })
    } else {
        bar.fill(t.border_strong)
    };
    let shown = t.shown(&item.title).into_owned();
    let name = text(shown.clone()).blur(if item.id.is_empty() { 0.0 } else { t.name_blur() }).font(look::LABEL).max_lines(2).grow(1.0).min_w(0.0);
    let name = if item.cancelled { name.color(t.tertiary).strike(0, shown.len(), None) } else { name.color(t.text) };
    // On now, or about to be: the way in, on the row, on the title's line,
    // so the line under it has the row's width.
    let join = item.join.clone().map(|url| {
        let subject = item.join_name.clone();
        Button::new("Join")
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut Teams| s.start_call(&url, Some(subject.clone())))
            .build(k)
            .key(format!("agenda-join-{}", item.id))
            .label(format!("Join {}", t.shown(&item.title)))
            .shrink_by(0.0)
    });
    // When, and how you answered it: set apart by their tones and a gap;
    // where the row is short of room the answer goes to a line of its own.
    let mut second = row().gap(8.0).items_center().flex_wrap();
    if item.now {
        // On now: said, not left to a colour.
        second = second.child(text("Now").key("agenda-now").font(look::XSMALL_MEDIUM).color(t.accent_text).shrink_by(0.0));
    }
    if !item.when.is_empty() {
        second = second.child(text(&item.when).font(look::XSMALL).color(t.secondary).shrink_by(0.0));
    }
    if !item.response.is_empty() {
        // The grid's mark for an answer still owed.
        let mark = match item.response {
            "Not answered" => Some(el().size(8.0, 8.0).radius(4.0).border(1.0, t.text)),
            "Tentative" => Some(icon(&icons::CIRCLE_HELP, 11.0).color(t.text)),
            "Declined" => Some(icon(&icons::BAN, 11.0).color(t.secondary)),
            _ => None,
        };
        second = second.child(row().key("agenda-answer").gap(4.0).items_center().shrink_by(0.0).children(mark).child(text(item.response).font(look::XSMALL).color(t.tertiary)));
    }
    let words = col().grow(1.0).min_w(0.0).gap(1.0).child(row().items_start().gap(8.0).child(name).children(join)).child(second);
    let line = row().w_full().px(8.0).py(5.0).gap(10.0).radius(k.radius.md).child(bar).child(words);
    // One of a group that shares a time: a thin rule in the conflict's
    // tone beside it, its own bar kept.
    let line = if item.in_conflict { line.border_sides([0.0, 0.0, 0.0, 2.0], t.warning.alpha(t.warning.a * 0.7)).corners([0.0, k.radius.md, k.radius.md, 0.0]) } else { line };
    // What has ended stands back.
    let line = if item.past { line.opacity(0.7) } else { line };
    if item.id.is_empty() {
        // "Nothing left today": a line, not a meeting.
        return line.key("agenda-nothing-left");
    }
    let id = item.id.clone();
    k.interactive(line.key(key).role("button").label(format!("{}, {}", t.shown(&item.title), item.when)).focusable(true))
        .on_press(move |s: &mut Teams| s.open_event_by_id(&id))
}
