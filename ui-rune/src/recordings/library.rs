//! Only completed Teams recording messages carry the authenticated recap
//! link. Ordinary video uploads, titles and meeting schedules aren't evidence
//! that a recording exists.
use std::collections::{HashMap, HashSet};

use futures::{StreamExt, stream};
use teams_core::api::client::sharepoint_host;
use teams_core::util::{PreviewIcon, RecordingCard};
use teams_model::sync::{PAGE, PREFETCH_AT_ONCE};
use teams_model::{AppView, MessageVm};

use crate::{Cache, Teams};

const CHECK_INTERVAL: f64 = 30.0;

#[derive(Default)]
pub(super) struct Library {
    pub cards: Vec<Shared>,
    pub loading: bool,
    pub partial: bool,
    next_check: f64,
    recent: Vec<(String, Option<String>)>,
}

pub(super) struct Shared {
    pub card: RecordingCard,
    pub when: String,
    pub thread: String,
}

impl Shared {
    fn from_message(thread: &str, row: &MessageVm) -> Option<Self> {
        let card = row.recording.as_ref()?;
        sharepoint_host(&card.href).ok()?;
        Some(Self { thread: thread.to_owned(), card: card.clone(), when: row.iso.clone() })
    }
}

// Skip deserializing bodies, reactions, image lists and other unrelated data.
#[derive(serde::Deserialize)]
struct Cached {
    recording: Option<RecordingCard>,
    #[serde(default)]
    iso: String,
}

fn cached(cache: &Cache, files: Vec<(String, bool)>) -> Vec<Shared> {
    let mut cards = Vec::new();
    let mut collect = |thread: &str, rows: Vec<Cached>| {
        for row in rows {
            if let Some(card) = row.recording
                && sharepoint_host(&card.href).is_ok()
            {
                cards.push(Shared { thread: thread.to_owned(), card, when: row.iso });
            }
        }
    };
    for (id, channel) in files {
        if let Some(rows) = cache.load(&Cache::messages_file(&id)) {
            collect(&id, rows);
        }
        if channel && let Some(threads) = cache.load::<HashMap<String, Vec<Cached>>>(&Cache::threads_file(&id)) {
            for rows in threads.into_values() {
                collect(&id, rows);
            }
        }
    }
    cards
}

impl Teams {
    /// Read only chats on this account's sidebar. Check one recent page in a
    /// bounded set of meetings, including ones the user hasn't opened yet.
    /// Recheck only after sidebar activity, independently of local polling.
    pub(super) fn refresh_shared_recordings(&mut self, entering: bool) {
        let now = self.ui.clock.now();
        let lib = &self.ui.recordings.shared;
        if lib.loading || (!entering && now < lib.next_check) {
            return;
        }
        let model = self.m.read();
        let sidebar = &model.sidebar;
        let chats = sidebar.folders.iter().flat_map(|f| &f.chats).chain(&sidebar.recent);
        let mut seen = HashSet::new();
        let mut recent: Vec<_> = chats.clone()
            .filter(|c| c.is_meeting() || c.preview_icon == Some(PreviewIcon::Video))
            .filter(|c| seen.insert(&c.id))
            .collect();
        recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        let recent: Vec<_> = recent.into_iter().take(PREFETCH_AT_ONCE)
            .map(|c| (c.id.clone(), c.last_id.clone())).collect();
        if !entering && lib.recent == recent {
            self.ui.recordings.shared.next_check = now + CHECK_INTERVAL;
            return;
        }
        let mut cards = Vec::new();
        for conv in model.panes.iter().filter_map(|p| p.conv.as_ref()) {
            cards.extend(conv.messages().iter().chain(conv.threads.values().flatten()).filter_map(|row| Shared::from_message(&conv.id, row)));
        }
        if self.svc.online() && !lib.partial && lib.recent == recent && now < lib.next_check {
            drop(model);
            // Opening an older chat can expose a new card even when the
            // recent meeting list has not changed. Keep the fetched pages.
            cards.append(&mut self.ui.recordings.shared.cards);
            self.shared_recordings_ready(cards, false);
            return;
        }
        let files: HashSet<_> = chats.map(|c| (c.id.clone(), false))
            .chain(sidebar.teams.iter().flat_map(|t| &t.channels).map(|c| (c.id.clone(), true))).collect();
        let files = files.into_iter().collect();
        let account = model.me.id.clone();
        drop(model);

        let lib = &mut self.ui.recordings.shared;
        lib.next_check = now + CHECK_INTERVAL;
        lib.recent.clone_from(&recent);
        if !self.svc.online() {
            cards.extend(cached(&self.svc.cache, files));
            self.shared_recordings_ready(cards, false);
            return;
        }
        lib.loading = true;
        let cache = self.svc.cache.clone();
        self.svc.spawn(move |client| async move {
            let scan = tokio::task::spawn_blocking(move || cached(&cache, files));
            let mut pages = stream::iter(recent).map(|(id, _)| {
                let client = client.clone();
                async move { (client.get_messages(&id, PAGE).await, id) }
            }).buffer_unordered(2);
            let mut partial = false;
            while let Some((page, id)) = pages.next().await {
                match page {
                    Ok(rows) => {
                        let recordings = rows.into_iter().filter(|m| m.messagetype.as_deref() == Some("RichText/Media_CallRecording")).collect();
                        cards.extend(teams_model::vm::build_message_list(&account, recordings).iter().filter_map(|row| Shared::from_message(&id, row)));
                    }
                    Err(_) => partial = true,
                }
            }
            match scan.await {
                Ok(rows) => cards.extend(rows),
                Err(_) => partial = true,
            }
            (account, cards, partial)
        }, |s, (account, cards, partial), _| {
            s.ui.recordings.shared.loading = false;
            if account != s.m.read().me.id {
                return false;
            }
            s.shared_recordings_ready(cards, partial);
            if s.ui.shell.view == AppView::Recordings {
                s.recording_pictures();
                return true;
            }
            false
        });
    }

    fn shared_recordings_ready(&mut self, mut cards: Vec<Shared>, partial: bool) {
        let lib = &mut self.ui.recordings.shared;
        lib.partial = partial;
        if partial {
            cards.append(&mut lib.cards);
        }
        cards.sort_by_key(|e| e.card.recorded_at.is_none());
        let mut seen = HashSet::new();
        cards.retain(|entry| seen.insert(entry.card.href.clone()));
        lib.cards = cards;
    }
}
