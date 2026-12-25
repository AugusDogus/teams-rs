//! The days shown and their fetches, as the GPUI app's `load_calendar`,
//! `fetch_calendar` and `fetch_ahead`: a range seen before is drawn at
//! once from what it held then (or what held ranges overlapping it have,
//! a work week within a week) and fetched fresh behind; each fetch asks
//! for the user's own calendar and the ticked shared ones together, so the
//! grid takes both at once; and after a whole one the ranges the arrows
//! lead to are fetched one after the other, Exchange answering only a few
//! requests at once for a mailbox (429 MailboxConcurrency past that). Only
//! a whole fetch is held, so a calendar that failed is never drawn as one
//! with no events over what was held. An edit here, a change of the
//! calendars shown or a new invite drops what is held
//! ([`Teams::calendar_changed`]). Which ranges, and what is held, are
//! `teams_model::calendar::CalCache`'s.

use std::sync::Arc;

use chrono::{Local, NaiveDate, NaiveTime, Utc};
use teams_core::api::TeamsClient;
use teams_core::api::models::{GraphCalendar, WorkingHours};
use teams_model::EventVm;
use teams_model::calendar::{Ahead, Range};
use teams_model::vm::{build_event, build_event_from_graph};

use crate::state::Teams;

/// A range's fetch: the user's own calendar (or why it wasn't read), the
/// ticked shared calendars' events, whether every one of them answered,
/// and the calendars Graph listed when none were known yet.
pub struct Fetched {
    pub own: anyhow::Result<Vec<EventVm>>,
    pub shared: Vec<EventVm>,
    pub whole: bool,
    pub listed: Option<Vec<GraphCalendar>>,
}

/// `day`'s local midnight as RFC 3339 in UTC: the range's days are local,
/// asked for from local midnight as the official client does (UTC
/// midnight, the evening before here, would miss the range's last
/// evening).
fn local_midnight(d: NaiveDate) -> String {
    let midnight = d.and_time(NaiveTime::MIN);
    midnight.and_local_timezone(Local).single().map(|t| t.with_timezone(&Utc)).unwrap_or_else(|| midnight.and_utc()).to_rfc3339()
}

impl Teams {
    /// Draw the days shown and fetch them fresh: what is held for them is
    /// drawn at once when the grid comes to them from other days (the
    /// days already on screen keep what they show, an edit just made there
    /// being newer than any copy), and the fetch replaces it when in. The
    /// working hours are asked for once. Offline nothing goes out.
    pub fn load_calendar(&mut self) {
        if !std::mem::replace(&mut self.m.write().calendar.work_asked, true) {
            self.svc.spawn(|client| async move { client.working_hours().await }, |s: &mut Teams, result, _| s.on_working_hours(result));
        }
        let range = self.ui.cal.range();
        let held = self.m.write().calendar.cache.show(range);
        if let Some((own, shared)) = held {
            {
                let c = &mut self.m.write().calendar;
                c.own = own;
                c.shared = shared;
            }
            self.merge_events();
        }
        self.fetch_calendar(range, Ahead::Both);
    }

    /// The calendar was changed here (an event made, moved or deleted, the
    /// calendars shown) or a new invite came: every range held may be
    /// stale, so they are dropped and the days shown fetched.
    pub fn calendar_changed(&mut self) {
        self.drop_held_ranges();
        self.load_calendar();
    }

    pub(super) fn drop_held_ranges(&mut self) {
        let c = &mut self.m.write().calendar;
        c.cache.clear(c.load_gen);
    }

    /// Fetch `range`'s events (both feeds at once), then the ranges
    /// `ahead` names.
    fn fetch_calendar(&mut self, range: Range, ahead: Ahead) {
        let (start, end) = (local_midnight(range.0), local_midnight(range.1));
        let (generation, known, shown) = {
            let mut m = self.m.write();
            let m = &mut *m;
            let c = &mut m.calendar;
            c.load_gen = c.load_gen.wrapping_add(1);
            // Every calendar other than the default one is drawn only once
            // ticked (`calendar::calendar_shown`).
            (c.load_gen, (!c.calendars.is_empty()).then(|| c.calendars.clone()), m.prefs.shown_calendars.clone())
        };
        let went = self.svc.spawn(move |client| fetch_range(client, known, shown, start, end), move |s: &mut Teams, fetched, _| s.on_calendar_fetched(range, generation, ahead, fetched));
        if !went {
            log::debug!("calendar: offline, the days shown stay as they are");
        }
    }

    /// Fetch `generation` of `range` landed, the ranges `ahead` to fetch
    /// after it: the calendars Graph listed are kept when none were; with
    /// the user's own calendar unread nothing is held or drawn from half a
    /// fetch; else it is held when whole, drawn when the range is on screen
    /// and nothing better is held for it, and after a whole one the next
    /// range ahead is fetched. Whether anything changed.
    pub fn on_calendar_fetched(&mut self, range: Range, generation: u32, ahead: Ahead, fetched: Fetched) -> bool {
        let Fetched { own, shared, whole, listed } = fetched;
        let mut changed = false;
        let none_known = self.m.read().calendar.calendars.is_empty();
        if let Some(calendars) = listed.filter(|_| none_known) {
            self.m.write().calendar.calendars = calendars;
            changed = true;
        }
        let own = match own {
            Ok(own) => own,
            Err(e) => {
                log::warn!("calendar: {e:#}");
                return changed;
            }
        };
        let landed = self.m.write().calendar.cache.land(range, generation, &own, &shared, whole);
        if landed.draw {
            {
                let c = &mut self.m.write().calendar;
                c.own = own;
                c.shared = shared;
            }
            self.merge_events();
            changed = true;
        }
        if landed.fetch_ahead {
            self.fetch_ahead(ahead);
        }
        changed
    }

    /// Fetch the next of the ranges the arrows lead to that isn't held,
    /// as `ahead` says (the next one, then the one before).
    fn fetch_ahead(&mut self, ahead: Ahead) {
        let next = self.m.read().calendar.cache.ahead(self.ui.cal.view, self.ui.cal.anchor, ahead);
        if let Some((range, rest)) = next {
            self.fetch_calendar(range, rest);
        }
    }

    /// The working week: the grid hatches the hours outside it.
    pub fn on_working_hours(&mut self, result: anyhow::Result<WorkingHours>) -> bool {
        match result {
            Ok(hours) => {
                self.m.write().calendar.work = Some(hours);
                true
            }
            Err(e) => {
                log::warn!("calendar: the working hours: {e:#}");
                false
            }
        }
    }
}

/// A range's events between `start` and `end`, the user's own calendar and
/// the ticked shared ones asked for at once (the calendars listed first
/// when none are `known`); a shared calendar that fails is left out,
/// logged, and the fetch isn't whole.
async fn fetch_range(client: Arc<TeamsClient>, known: Option<Vec<GraphCalendar>>, shown: Vec<String>, start: String, end: String) -> Fetched {
    let shared = async {
        let (calendars, listed) = match known {
            Some(calendars) => (calendars, None),
            None => match client.graph_calendars().await {
                Ok(calendars) => (calendars.clone(), Some(calendars)),
                Err(e) => {
                    log::warn!("calendar: the calendars: {e:#}");
                    (Vec::new(), None)
                }
            },
        };
        let fetches = calendars.into_iter().filter(|c| !c.is_default_calendar && shown.contains(&c.id)).map(|c| {
            let (client, start, end) = (client.clone(), start.clone(), end.clone());
            async move {
                match client.graph_calendar_view(&c.id, &start, &end).await {
                    Ok(events) => Some(events.into_iter().map(|e| build_event_from_graph(e, Some(&c))).collect::<Vec<_>>()),
                    Err(e) => {
                        log::warn!("calendar {}: {e:#}", c.id);
                        None
                    }
                }
            }
        });
        let answers = futures::future::join_all(fetches).await;
        let whole = answers.iter().all(Option::is_some);
        (answers.into_iter().flatten().flatten().collect::<Vec<_>>(), whole, listed)
    };
    let own = async { client.list_calendar(&start, &end).await.map(|events| events.into_iter().map(build_event).collect::<Vec<_>>()) };
    let (own, (shared, whole, listed)) = futures::join!(own, shared);
    Fetched { own, shared, whole, listed }
}
