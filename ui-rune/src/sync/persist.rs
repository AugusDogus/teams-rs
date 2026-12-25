//! The caches the live copy writes for teams-client and for its own next
//! start, as the GPUI app's `persist_sidebar`, `persist_messages`, its
//! channel's threads and its read horizons: `sidebar.json` (the chat
//! tree, the names, the sections folded and the chat open with its title),
//! `msg-<key>.json` and `threads-<key>.json` for a conversation loaded,
//! and `read-horizons.json`. An observer, or any process that doesn't
//! persist (`TEAMS_NO_PERSIST`), writes none of them: it shares them with
//! the GPUI app beside it, which would find its own copies overwritten.
//! Each is written whole or not at all (`Cache::save`).

use teams_model::{MessageVm, SidebarSnapshot, SidebarSync};

use crate::services::{Cache, SaveError, Snapshot};
use crate::state::{Pane, Teams};

/// The read horizons' cache file.
pub const READ_HORIZONS: &str = "read-horizons.json";

impl Teams {
    /// Whether this copy writes the caches it shares: the live copy (an
    /// offline window judged as its `offline_mode`, for tests of the live
    /// copy). A process that doesn't persist has its saves refused too.
    pub fn writes_caches(&self) -> bool {
        self.live_copy()
    }

    /// Save `value` as `name` when this copy writes the caches; a failure
    /// is logged (the cache is a convenience: the service has it all).
    /// Returns whether the write was queued or written.
    pub(crate) fn save_cache(&mut self, name: &str, value: Snapshot) -> bool {
        if !self.writes_caches() {
            return false;
        }
        if let Some(writer) = self.svc.writer() {
            writer.save(self.svc.cache.clone(), name.to_owned(), value);
            return true;
        }
        match self.svc.cache.save(name, &value) {
            Ok(()) => true,
            Err(SaveError::NotPersisting) => {
                log::debug!("cache: {name} not saved: this process doesn't persist");
                false
            }
            Err(e) => {
                log::warn!("cache: {name} not saved: {e}");
                false
            }
        }
    }

    /// The sidebar to `sidebar.json`: after each refresh, a chat opened,
    /// a section folded, a preview filled in.
    pub fn persist_sidebar(&mut self) {
        if !self.writes_caches() {
            return;
        }
        let snapshot = {
            let m = self.m.read();
            let sidebar = &m.sidebar;
            let main = m.panes[Pane::Main.ix()].conv.as_ref();
            let updates = &m.sync.updates;
            let sync = updates.token.clone().filter(|_| !updates.cold_wanted).map(|token| SidebarSync {
                user: m.me.id.clone(),
                token,
                folder_order: sidebar.folder_order.clone(),
            });
            SidebarSnapshot {
                folders: sidebar.folders.clone(),
                recent: sidebar.recent.clone(),
                teams: sidebar.teams.clone(),
                names: sidebar.names.clone(),
                expanded: sidebar.expanded.clone(),
                selected: main.map(|c| c.id.clone()),
                selected_title: main.map(|c| c.title.clone()).unwrap_or_default(),
                sync,
            }
        };
        self.save_cache("sidebar.json", Snapshot::Sidebar(snapshot));
    }

    /// `pane`'s conversation's messages as the service settled them (ours
    /// still on their way left out) to its `msg-<key>.json`, and a
    /// channel's replies to its `threads-<key>.json`; the cache's newest
    /// is noted for the prefetch. A draft group has no thread to cache.
    pub fn persist_messages(&mut self, pane: Pane) {
        if !self.writes_caches() {
            return;
        }
        let (settled, threads, id, newest, rev) = {
            let m = self.m.read();
            let pane_model = &m.panes[pane.ix()];
            let Some(conv) = pane_model.conv.as_ref().filter(|c| teams_model::send::draft_members(&c.id).is_none()) else { return };
            // The disk cache has no gap markers. Only save contiguous recent history.
            let settled: Vec<MessageVm> = conv.net.gaps.recent(conv.messages()).iter().filter(|m| !m.pending).cloned().collect();
            let threads = m.sidebar.team_of(&conv.id).is_some().then(|| conv.threads.clone());
            let newest = settled.last().map(|m| m.time.clone());
            (settled, threads, conv.id.clone(), newest, pane_model.rev)
        };
        let saved_msgs = self.save_cache(&Cache::messages_file(&id), Snapshot::Messages(settled));
        let saved_threads = match threads {
            Some(threads) => self.save_cache(&Cache::threads_file(&id), Snapshot::Threads(threads)),
            None => true,
        };
        if saved_msgs {
            let mut m = self.m.write_here();
            if saved_threads
                && let Some(conv) = m.conv_mut(pane).filter(|c| c.id == id)
            {
                conv.net.persisted_rev = Some(rev);
            }
            m.sync.prefetched.remove(&id);
            if let Some(newest) = newest {
                m.sync.cache_last.insert(id, newest);
            }
        }
    }

    /// How far the others had read each conversation, to
    /// `read-horizons.json`, when one moved.
    pub fn persist_read_horizons(&mut self) {
        if !self.writes_caches() {
            return;
        }
        let horizons = self.m.read().read_horizons.clone();
        self.save_cache(READ_HORIZONS, Snapshot::Horizons(horizons));
    }
}
