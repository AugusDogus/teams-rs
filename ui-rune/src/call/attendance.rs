//! Keep the people we actually saw in a recorded meeting, even if they
//! never spoke or left before we did. The call and library can be in
//! different windows, so both read the shared call model.
use serde::{Deserialize, Serialize};

use super::{ActiveCall, CallStatus, link::Recording};
use crate::{Teams, services::Snapshot};

const FILE: &str = "recorded-meetings.json";
const LIMIT: usize = 30;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Person {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Default)]
pub(super) struct Observation {
    started: Option<i64>,
    confirmed: bool,
    seen: std::collections::HashSet<String>,
    people: Vec<Person>,
}

impl ActiveCall {
    pub(super) fn observe_attendance(&mut self) {
        if !self.is_meeting || self.status != CallStatus::Connected {
            return;
        }
        self.observation.started.get_or_insert_with(|| chrono::Utc::now().timestamp_millis());
        self.observation.confirmed |= self.recording == Recording::Teams;
        for p in &self.roster {
            if !p.active || self.is_me(p) || p.name.trim().is_empty() {
                continue;
            }
            if !self.observation.seen.contains(&p.id) {
                self.observation.seen.insert(p.id.clone());
                self.observation.people.push(Person { id: p.user_id().map(str::to_owned), name: p.name.clone() });
            }
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    thread: String,
    start: i64,
    end: i64,
    people: Vec<Person>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct History {
    account: String,
    sessions: Vec<Session>,
}

impl History {
    pub fn matching(&self, account: &str, thread: &str, at: i64) -> Option<&[Person]> {
        if self.account != account || account.is_empty() {
            return None;
        }
        let mut matches = self.sessions.iter().filter(|s| s.thread == thread && (s.start..=s.end).contains(&at));
        let session = matches.next()?;
        matches.next().is_none().then_some(&session.people)
    }
}

impl Teams {
    pub(crate) fn load_attendance(&mut self) {
        let account = self.m.read().me.id.clone();
        if account.is_empty() || self.m.read().call.history.as_ref().is_some_and(|h| h.account == account) {
            return;
        }
        let history = self.svc.cache.load::<History>(FILE).filter(|h| h.account == account)
            .unwrap_or_else(|| History { account, ..Default::default() });
        self.m.write().call.history = Some(history);
    }

    pub(super) fn remember_attendance(&mut self, call: &ActiveCall) {
        let seen = &call.observation;
        if !seen.confirmed || seen.people.is_empty() {
            return;
        }
        let (Some(start), Some(thread)) = (seen.started, call.link.thread_id().filter(|id| !id.is_empty())) else { return };
        self.load_attendance();
        let history = {
            let mut model = self.m.write();
            let Some(history) = model.call.history.as_mut() else { return };
            history.sessions.insert(0, Session {
                thread, start, end: chrono::Utc::now().timestamp_millis(), people: seen.people.clone(),
            });
            history.sessions.truncate(LIMIT);
            history.clone()
        };
        self.save_cache(FILE, Snapshot::Attendance(history));
    }
}
