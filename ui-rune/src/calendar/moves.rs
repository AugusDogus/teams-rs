use chrono::{DateTime, Local, NaiveDateTime};
use teams_core::api::Change;
use teams_model::AppView;

use crate::state::Teams;

type Span = (DateTime<Local>, DateTime<Local>);

#[derive(Clone)]
struct Move {
    id: String,
    subject: String,
    before: Span,
    after: Span,
}

#[derive(Clone)]
enum Settled {
    Moved(Move),
    Undone(Move),
}

#[derive(Default)]
pub struct History {
    settled: Option<Settled>,
    pending: bool,
    notice: Option<String>,
}

impl History {
    fn repeat(&self, redo: bool) -> Option<(Move, Span, Span)> {
        match (&self.settled, redo) {
            (Some(Settled::Moved(movement)), false) => Some((movement.clone(), movement.after, movement.before)),
            (Some(Settled::Undone(movement)), true) => Some((movement.clone(), movement.before, movement.after)),
            _ => None,
        }
    }
}

impl Teams {
    pub(super) fn move_event(&mut self, id: String, start: NaiveDateTime, end: NaiveDateTime, what: &'static str) {
        let Some((subject, before)) = self.m.read().calendar.events.iter()
            .find(|event| event.id == id)
            .and_then(|event| event.start.zip(event.end).map(|span| (event.subject.clone(), span))) else { return };
        let Some(after) = start.and_local_timezone(Local).single().zip(end.and_local_timezone(Local).single()) else {
            self.notify("Choose an unambiguous start and end time.");
            return;
        };
        if after == before || after.0 >= after.1 {
            return;
        }
        self.save_event_time(Settled::Moved(Move { id, subject, before, after }), before, after, what);
    }

    pub(crate) fn calendar_history_action(&self) -> Option<bool> {
        let history = &self.ui.cal.moves;
        if self.ui.shell.view != AppView::Calendar || history.pending || self.notice_text() != history.notice.as_deref() || history.notice.is_none() {
            return None;
        }
        history.settled.as_ref().map(|movement| matches!(movement, Settled::Undone(_)))
    }

    pub(crate) fn repeat_calendar_move(&mut self, redo: bool) {
        let Some((movement, before, after)) = self.ui.cal.moves.repeat(redo) else {
            self.notify(if redo { "Nothing to redo in the calendar." } else { "Nothing to undo in the calendar." });
            return;
        };
        let (next, what) = if redo { (Settled::Moved(movement), "Redoing the calendar move") } else { (Settled::Undone(movement), "Undoing the calendar move") };
        self.save_event_time(next, before, after, what);
    }

    fn save_event_time(&mut self, next: Settled, before: Span, after: Span, what: &'static str) {
        if self.ui.cal.moves.pending {
            self.notify("The calendar is still saving the previous move.");
            return;
        }
        let movement = match &next {
            Settled::Moved(movement) | Settled::Undone(movement) => movement,
        };
        let id = movement.id.clone();
        let request_id = id.clone();
        let drawn_id = id.clone();
        let subject = movement.subject.clone();
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.set_calendar_times(&id, after);
            self.drop_held_ranges();
            let notice = "Moved in this demo.".to_owned();
            self.ui.cal.moves.settled = Some(next);
            self.ui.cal.moves.notice = Some(notice.clone());
            self.notify(notice);
            return;
        }
        let wrote = self.write(
            what,
            Change::Other,
            move |client| async move { client.move_event_quietly(&request_id, after.0.naive_local(), after.1.naive_local()).await },
            move |s, result, _| {
                s.ui.cal.moves.pending = false;
                if result.is_ok() {
                    if before.0 != after.0 {
                        s.m.write().reminders.alerts.event_moved(&id);
                    }
                    let when = after.0.format(if teams_core::clock::is_24_hour() { "%a, %b %-d at %H:%M" } else { "%a, %b %-d at %-I:%M %p" });
                    let notice = format!("Moved “{subject}” to {when}.");
                    s.ui.cal.moves.settled = Some(next);
                    s.ui.cal.moves.notice = Some(notice.clone());
                    s.notify_private(notice, format!("Event moved to {when}."));
                } else {
                    s.set_calendar_times(&id, before);
                }
                s.calendar_changed();
                s.load_reminders();
                true
            },
        );
        if wrote {
            self.ui.cal.moves.pending = true;
            self.set_calendar_times(&drawn_id, after);
        }
    }

    fn set_calendar_times(&mut self, id: &str, (start, end): Span) {
        let calendar = &mut self.m.write().calendar;
        for event in calendar.events.iter_mut().chain(&mut calendar.own).chain(&mut calendar.shared).filter(|event| event.id == id) {
            event.start = Some(start);
            event.end = Some(end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_targets_the_original_times_and_redo_targets_the_new_times() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-10-28T16:00:00Z")
            .expect("valid time").with_timezone(&Local);
        let hour = chrono::Duration::hours(1);
        let movement = Move { id: "event".into(), subject: "Review".into(), before: (now, now + hour), after: (now + hour, now + hour * 2) };
        let mut history = History { settled: Some(Settled::Moved(movement.clone())), ..History::default() };
        assert!(history.repeat(true).is_none());
        assert_eq!(history.repeat(false).map(|(_, from, to)| (from, to)), Some((movement.after, movement.before)));
        history.settled = Some(Settled::Undone(movement.clone()));
        assert!(history.repeat(false).is_none());
        assert_eq!(history.repeat(true).map(|(_, from, to)| (from, to)), Some((movement.before, movement.after)));
    }
}
