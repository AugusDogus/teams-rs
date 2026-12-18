//! Only fetch evidence for visible cards. Keep names, never transcript
//! bodies, when the only consumer is the library.
use std::collections::{HashMap, HashSet};

use rune::El;
use teams_core::api::attendance::Attendee;
use teams_core::util::{VttCue, parse_vtt};
use teams_model::AppView;

use super::item::Item;
use crate::call::attendance::Person;
use crate::state::{Model, Teams};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Evidence {
    Speakers,
    Observed,
    Report,
}

impl Evidence {
    pub fn summary(self, count: usize) -> String {
        let suffix = if count == 1 { "" } else { "s" };
        match self {
            Self::Speakers => format!("{count} speaker{suffix}"),
            Self::Observed => format!("{count} seen in call"),
            Self::Report => format!("{count} attendee{suffix}"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Speakers => "Speakers",
            Self::Observed => "Seen in call",
            Self::Report => "Attendees",
        }
    }
}

pub(super) struct Group {
    pub source: Evidence,
    pub people: Vec<Person>,
}

#[derive(Default)]
pub(super) struct People {
    account: String,
    visible: HashSet<String>,
    pending: HashSet<String>,
    retry: HashMap<String, f64>,
    groups: HashMap<String, Group>,
}

impl People {
    pub fn get(&self, account: &str, href: &str) -> Option<&Group> {
        if self.account != account { return None }
        self.groups.get(href)
    }

    fn remember(&mut self, href: &str, source: Evidence, people: Vec<Person>) {
        if !people.is_empty() && self.groups.get(href).is_none_or(|g| g.source <= source) {
            self.groups.insert(href.to_owned(), Group { source, people });
        }
    }
}

fn speakers(cues: &[VttCue]) -> Vec<String> {
    let mut seen = HashSet::new();
    cues.iter().filter_map(|cue| cue.speaker.as_deref()).map(str::trim)
        .filter(|name| !name.is_empty() && seen.insert(name.to_lowercase()))
        .map(str::to_owned).collect()
}

fn named(model: &Model, names: Vec<String>) -> Vec<Person> {
    names.into_iter().filter(|name| name != &model.me.name).map(|name| {
        // A transcript has no stable identity. Don't guess between namesakes.
        let mut ids = model.sidebar.names.iter().filter(|(_, known)| **known == name);
        let id = ids.next().map(|(id, _)| id.clone()).filter(|_| ids.next().is_none());
        Person { id, name }
    }).collect()
}

fn attendees(model: &Model, records: Vec<Attendee>) -> Vec<Person> {
    let mut seen = HashSet::new();
    records.into_iter().filter_map(|record| {
        let id = record.id.filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        if id.as_ref() == Some(&model.me.id) { return None }
        let name = record.display_name.filter(|n| !n.trim().is_empty())
            .or_else(|| model.sidebar.names.get(id.as_ref()?).cloned())?;
        let key = (id.is_some(), id.as_ref().unwrap_or(&name).to_lowercase());
        seen.insert(key).then_some(Person { id, name })
    }).collect()
}

impl Item<'_> {
    pub(super) fn watch(self, el: El) -> El {
        let Self::Teams(e) = self else { return el };
        let href = e.card.href.clone();
        el.on_visible(move |s: &mut Teams, visible, _| {
            let people = &mut s.ui.recordings.people;
            if visible {
                people.visible.insert(href.clone());
                s.lookup_people();
            } else {
                people.visible.remove(&href);
            }
        })
    }
}

impl Teams {
    pub(super) fn refresh_people(&mut self) {
        let model = self.m.read();
        let r = &mut self.ui.recordings;
        let p = &mut r.people;
        if p.account != model.me.id {
            *p = People { account: model.me.id.clone(), ..Default::default() };
        }
        let cards: HashSet<_> = r.shared.cards.iter().map(|e| &e.card.href).collect();
        p.groups.retain(|href, _| cards.contains(href));
        p.retry.retain(|href, _| cards.contains(href));
        p.visible.retain(|href| cards.contains(href));
        for e in &r.shared.cards {
            let href = &e.card.href;
            if let Some(at) = e.card.recorded_at
                && let Some(roster) = model.call.history.as_ref().and_then(|h| h.matching(&model.me.id, &e.thread, at))
            {
                p.remember(href, Evidence::Observed, roster.to_vec());
            }
            if !p.groups.contains_key(href) && let Some(cues) = self.ui.recaps.transcripts.get(href) {
                p.remember(href, Evidence::Speakers, named(&model, speakers(cues)));
            }
        }
    }

    pub(super) fn lookup_people(&mut self) {
        if !self.svc.online() || self.ui.shell.view != AppView::Recordings || self.ui.recordings.open.is_some() {
            return;
        }
        let model = self.m.read();
        if model.prefs.streamer_mode || model.me.id.is_empty() { return }
        let now = self.ui.clock.now();
        let r = &mut self.ui.recordings;
        let p = &mut r.people;
        for e in &r.shared.cards {
            if p.pending.len() >= 2 { break }
            let href = &e.card.href;
            if !p.visible.contains(href) || p.pending.contains(href) || p.retry.get(href).is_some_and(|until| now < *until) {
                continue;
            }
            let join = model.sidebar.find(&e.thread).and_then(|c| c.meeting_join_url.clone()).zip(e.card.recorded_at);
            let fallback = !p.groups.contains_key(href) && !self.ui.recaps.transcripts.contains_key(href);
            if p.groups.get(href).is_some_and(|g| g.source == Evidence::Report) || (join.is_none() && !fallback) {
                continue;
            }
            p.pending.insert(href.clone());
            let link = href.clone();
            let account = model.me.id.clone();
            self.svc.spawn(move |client| async move {
                let records = if let Some((url, at)) = join {
                    client.recording_attendance(&url, at).await.unwrap_or_default()
                } else { Vec::new() };
                (account, link, records, fallback)
            }, |s, (account, link, records, fallback), _| {
                if account != s.m.read().me.id { return false }
                let people = attendees(&s.m.read(), records);
                if !people.is_empty() || !fallback {
                    return s.people_ready(link, Evidence::Report, people);
                }
                s.lookup_speakers(account, link);
                false
            });
        }
    }

    fn lookup_speakers(&mut self, account: String, link: String) {
        if self.ui.shell.view != AppView::Recordings || self.ui.recordings.open.is_some()
            || self.m.read().prefs.streamer_mode || !self.ui.recordings.people.visible.contains(&link)
            || self.ui.recaps.transcripts.contains_key(&link)
        {
            // A discarded request must not delay a later visit.
            self.ui.recordings.people.pending.remove(&link);
            self.lookup_people();
            return;
        }
        self.svc.spawn(move |client| async move {
            let names = client.recording_transcript(&link).await.ok().map(|v| speakers(&parse_vtt(&v))).unwrap_or_default();
            (account, link, names)
        }, |s, (account, link, names), _| {
            if account != s.m.read().me.id { return false }
            let people = named(&s.m.read(), names);
            s.people_ready(link, Evidence::Speakers, people)
        });
    }

    fn people_ready(&mut self, link: String, source: Evidence, people: Vec<Person>) -> bool {
        let p = &mut self.ui.recordings.people;
        p.pending.remove(&link);
        if self.ui.recordings.shared.cards.iter().any(|e| e.card.href == link) {
            p.retry.insert(link.clone(), self.ui.clock.now() + 600.0);
            p.remember(&link, source, people);
        }
        self.lookup_people();
        if self.ui.shell.view != AppView::Recordings { return false }
        self.recording_pictures();
        true
    }
}

#[cfg(test)]
#[path = "people_tests.rs"]
mod tests;
