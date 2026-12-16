//! After each `/updates`, as the GPUI app's `backfill_previews` and
//! `prefetch_stale_chats`: a chat whose preview came empty (the notes
//! chat, which `/updates` never gives a last message; one whose last
//! message was deleted) has its newest page read once per last message,
//! its preview and time taken from the newest message still there; and
//! the live copy fetches ahead the folder and top Recent chats whose
//! cached transcript trails the sidebar, so opening one shows what is
//! there rather than a stale cache that then jumps. The backfill reads
//! only, so an observer's runs too; the prefetch exists to write the
//! cache, so only the live copy's does (teams-model's `sync` rules
//! choose for both).

use teams_core::api::models::Message;
use teams_model::sync::{PAGE, PREFETCH_AT_ONCE, backfill_wanted, prefetch_candidates, preview_of_message, preview_source, stale_chats, take_preview};
use teams_model::vm::build_message_list;

use crate::services::{Cache, Snapshot};
use crate::state::{History, Model, OpenConv, Pane, Teams};

impl super::SyncState {
    fn start_prefetches(&mut self, mut candidates: Vec<(String, String)>) -> Vec<(String, String)> {
        candidates.retain(|(chat, expected)| {
            !self.prefetching.contains(chat) && self.prefetched.get(chat) != Some(expected)
        });
        let mut stale = stale_chats(candidates, |id| self.cache_last.get(id).cloned());
        stale.truncate(PREFETCH_AT_ONCE.saturating_sub(self.prefetching.len()));
        stale.retain(|(chat, _)| self.prefetching.insert(chat.clone()));
        stale
    }

    pub(crate) fn take_previous_direct(&mut self, chat: &str) -> Option<Vec<teams_model::MessageVm>> {
        self.previous_direct.take_if(|(id, _)| id == chat).map(|(_, rows)| rows)
    }
}

impl Model {
    /// Activity can arrive before we leave a chat or after it enters the
    /// cache. Invalidate either copy before it can be reused.
    pub(super) fn invalidate_direct(&mut self, changed: impl Fn(&str) -> bool) {
        self.sync.previous_direct.take_if(|(id, _)| changed(id));
        if self.open_id(Pane::Main).is_some_and(changed) {
            self.sync.main_page_rev = None;
        }
    }

    /// Going straight back to a direct chat can reuse its page while a
    /// fresh one loads, even when this window may not write the disk cache.
    /// Move the rows rather than cloning them. Larger histories, channel
    /// replies and meetings still use the normal cache path.
    pub(crate) fn keep_previous_direct(&mut self, old: Option<OpenConv>, rev: u64) {
        self.sync.previous_direct = None;
        if self.sync.main_page_rev.take() != Some(rev) {
            return;
        }
        let Some(OpenConv { id, history: History::Known(rows), net, .. }) = old else { return };
        if net.failed.is_none()
            && net.gaps.is_empty()
            && net.fetch == super::Fetch::Idle
            && !rows.is_empty()
            && rows.len() <= PAGE as usize
            && !id.starts_with("48:")
            && !rows.iter().any(|row| row.pending)
            && !self.panes.iter().any(|p| p.conv.as_ref().is_some_and(|c| c.id == id))
            && self.sidebar.find(&id).is_some_and(|chat| chat.user_id.is_some())
        {
            self.sync.previous_direct = Some((id, rows));
        }
    }
}

impl Teams {
    /// Read the newest page of each chat whose preview is empty, once per
    /// last message.
    pub fn backfill_previews(&mut self) {
        if !self.svc.online() {
            return;
        }
        let wanted = {
            let m = self.m.read();
            let sidebar = &m.sidebar;
            backfill_wanted(sidebar.folders.iter().flat_map(|f| f.chats.iter()).chain(sidebar.recent.iter()), &m.sync.backfilled)
        };
        for (chat, last_id) in wanted {
            self.m.write_here().sync.backfilled.insert(chat.clone(), last_id);
            let fetch = chat.clone();
            self.svc.spawn(move |client| async move { client.get_messages(&fetch, PAGE).await }, move |s: &mut Teams, result, _| s.on_backfill(&chat, result));
        }
    }

    /// The newest page of `chat`, read for its empty preview: the newest
    /// message still there fills it (a call's or a membership line
    /// skipped, as the row does). The live copy keeps the page as the
    /// chat's cache when the chat isn't open (the open one's is its own).
    pub fn on_backfill(&mut self, chat: &str, result: anyhow::Result<Vec<Message>>) -> bool {
        let messages = match result {
            Ok(messages) => build_message_list(&self.m.read().me.id, messages),
            Err(e) => {
                log::warn!("preview of {chat} not backfilled: {e:#}");
                return false;
            }
        };
        if self.panes_showing(chat).is_empty() {
            self.keep_fetched(chat, &messages);
        }
        let marked = messages.iter().any(|m| m.call_event.is_some()) && self.m.write_here().call.note_page_calls(chat, &messages);
        let Some(newest) = preview_source(&messages) else { return marked };
        let preview = preview_of_message(newest);
        let changed = {
            let m = self.m.read();
            let chats = m.sidebar.folders.iter().flat_map(|f| &f.chats).chain(&m.sidebar.recent);
            let channels = m.sidebar.teams.iter().flat_map(|t| &t.channels);
            chats.chain(channels).filter(|c| c.id == chat).any(|c| {
                c.preview != preview.text
                    || c.preview_icon != preview.icon
                    || (!newest.iso.is_empty() && c.last_time.as_deref() != Some(newest.iso.as_str()))
            })
        };
        if changed {
            for c in self.m.write().sidebar.rows_of_mut(chat) {
                take_preview(c, newest);
            }
            self.refresh_sidebar();
            self.persist_sidebar();
        }
        changed || marked
    }

    fn note_cached_times(&mut self, times: Vec<(String, Option<String>)>) {
        let sync = &mut self.m.write_here().sync;
        sync.cache_indexing = false;
        for (id, last) in times {
            sync.cache_checked.insert(id.clone());
            if let Some(last) = last {
                // A live page that landed during the read wins.
                sync.cache_last.entry(id).or_insert(last);
            }
        }
    }

    /// The live copy fetches ahead the stale chats teams-model's
    /// `stale_chats` picks, six at a time, writing each one's cache.
    pub fn prefetch_stale_chats(&mut self) {
        if !self.writes_caches() || !self.svc.online() {
            return;
        }
        let open = self.open_id(crate::state::Pane::Main);
        let candidates = {
            let m = self.m.read();
            prefetch_candidates(&m.sidebar.folders, &m.sidebar.recent, &|id| open.as_deref() == Some(id))
        };
        let missing = {
            let sync = &self.m.read().sync;
            if sync.cache_indexing {
                return;
            }
            candidates.iter().map(|(id, _)| id).filter(|id| !sync.cache_checked.contains(*id)).cloned().collect::<Vec<_>>()
        };
        if !missing.is_empty() {
            if let crate::services::Backend::Online(online) = &self.svc.backend && matches!(self.svc.cache, Cache::Disk(_)) {
                self.m.write_here().sync.cache_indexing = true;
                let cache = self.svc.cache.clone();
                let app = online.app.clone();
                online.rt.spawn_blocking(move || {
                    let times = cached_times(&cache, missing);
                    app.update_if(move |s, _| {
                        s.note_cached_times(times);
                        // The sidebar or open chat may have changed during the read.
                        s.prefetch_stale_chats();
                        false
                    });
                });
                return;
            }
            self.note_cached_times(cached_times(&self.svc.cache, missing));
        }
        let stale = self.m.write_here().sync.start_prefetches(candidates);
        for (chat, expected) in stale {
            let fetch = chat.clone();
            let done = chat.clone();
            if !self.svc.spawn(move |client| async move { client.get_messages(&fetch, PAGE).await }, move |s: &mut Teams, result, _| {
                s.on_prefetched(&done, expected, result)
            }) {
                self.m.write_here().sync.prefetching.remove(&chat);
            }
        }
    }

    /// `chat`'s page fetched ahead, when the sidebar said its last message
    /// was at `expected`: that is what the cache now covers (not the
    /// page's own newest, which a call's or a control message the sidebar
    /// names never matches, and would be fetched for ever), and the page
    /// is kept unless the chat was opened meanwhile (its open path keeps
    /// its own).
    pub fn on_prefetched(&mut self, chat: &str, expected: String, result: anyhow::Result<Vec<Message>>) -> bool {
        self.m.write_here().sync.prefetching.remove(chat);
        let messages = match result {
            Ok(messages) => messages,
            Err(e) => {
                log::warn!("{chat} not fetched ahead: {e:#}");
                return false;
            }
        };
        if !self.panes_showing(chat).is_empty() {
            return false;
        }
        let messages = build_message_list(&self.m.read().me.id, messages);
        if self.keep_fetched(chat, &messages) {
            self.m.write_here().sync.prefetched.insert(chat.to_owned(), expected);
        }
        log::info!("{chat}: fetched ahead ({} messages)", messages.len());
        messages.iter().any(|m| m.call_event.is_some()) && self.m.write_here().call.note_page_calls(chat, &messages)
    }

    /// The live copy keeps `messages` as `chat`'s cache, its newest noted.
    fn keep_fetched(&mut self, chat: &str, messages: &[teams_model::MessageVm]) -> bool {
        self.m.write_here().sync.take_previous_direct(chat);
        if !self.writes_caches() || !self.save_cache(&Cache::messages_file(chat), Snapshot::Messages(messages.to_vec())) {
            return false;
        }
        let sync = &mut self.m.write_here().sync;
        sync.prefetched.remove(chat);
        if let Some(newest) = messages.last() {
            sync.cache_last.insert(chat.to_owned(), newest.time.clone());
        } else {
            sync.cache_last.remove(chat);
        }
        true
    }
}

fn cached_times(cache: &Cache, ids: Vec<String>) -> Vec<(String, Option<String>)> {
    ids.into_iter().map(|id| {
        let last = cache.load::<Vec<teams_model::MessageVm>>(&Cache::messages_file(&id)).and_then(|mut m| m.pop().map(|m| m.time));
        (id, last)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Win;

    const TOMAS: &str = "19:fx-me_fx-tomas@unq.gbl.spaces";

    fn msg(id: &str, body: &str, iso: &str) -> Message {
        Message {
            id: id.into(),
            from: Some("8:orgid:fx-tomas".into()),
            imdisplayname: Some("Felix Calder".into()),
            content: Some(body.into()),
            messagetype: Some("Text".into()),
            composetime: Some(iso.into()),
            kind: Some("Message".into()),
            ..Message::default()
        }
    }

    #[test]
    fn backfill_and_prefetch_avoid_redundant_redraws_and_sibling_writes() {
        let mut s = crate::testing::fixtures();
        s.m.write().me = crate::testing::fixture_me();
        s.svc.offline_mode = teams_core::api::Mode::Live;
        s.open(Pane::Main, crate::testing::DESIGN_REVIEW, None);

        for c in s.m.write().sidebar.rows_of_mut(TOMAS) {
            c.preview.clear();
        }
        let page = vec![msg("1761732000000", "Updated preview", "2026-10-29T10:00:00.000Z")];
        assert!(s.on_backfill(TOMAS, Ok(page.clone())), "filling an empty preview redraws");
        let writes = s.m.writes_by(Win::Main);

        // Identical backfill does not redraw or bump sibling writes.
        assert!(!s.on_backfill(TOMAS, Ok(page.clone())));
        assert_eq!(s.m.writes_by(Win::Main), writes);

        // Prefetching a closed chat without call events writes cache without waking sibling.
        let expected = "2026-10-29T10:03:00.000Z";
        let fetch = |s: &mut Teams| s.m.write_here().sync.start_prefetches(vec![(TOMAS.into(), expected.into())]);
        assert_eq!(fetch(&mut s).len(), 1);
        assert!(fetch(&mut s).is_empty(), "in flight");
        assert!(!s.on_prefetched(TOMAS, expected.into(), Err(anyhow::anyhow!("busy"))));
        assert_eq!(fetch(&mut s).len(), 1, "can retry");
        assert!(!s.on_prefetched(TOMAS, expected.into(), Ok(page)));
        assert_ne!(s.m.read().sync.cache_last[TOMAS], expected);
        assert!(fetch(&mut s).is_empty(), "covered despite the control event");
        assert_eq!(s.m.write_here().sync.start_prefetches(vec![(TOMAS.into(), "later".into())]).len(), 1);
        assert_eq!(s.m.writes_by(Win::Main), writes);
    }
}
