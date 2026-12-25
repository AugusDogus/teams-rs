//! An open conversation's messages from the service: a chat's newest page
//! (then deltas), merged with what the cache had as the GPUI app merges
//! them; older pages as the reader nears the top; a channel's posts as its
//! roots and their replies; and the read mark, which goes through the
//! write gate (an observer's client refuses it). The GPUI app's
//! `load_messages`, `load_older_messages`, `load_channel_posts`,
//! `sync_sidebar_row_from_transcript` and `mark_open_conversation_read`.

use std::collections::{HashMap, HashSet};

use teams_core::api::Refused;
use teams_core::api::models::{MessagesPage, PostsResponse};
use teams_core::util::Preview;
use teams_model::MessageVm;
use teams_model::send::draft_members;
use teams_model::vm::{build_message_list, build_thread_view};

use super::{Fetch, Older};
use crate::state::{History, OpenConv, Pane, Teams};

mod context;
pub(crate) use context::Gaps;

/// A page's size, as the GPUI app asks.
const PAGE: u32 = 50;

/// The transcript asks for older history once its first visible row is
/// this close to the oldest loaded (about two screens of headroom).
pub const OLDER_WITHIN: usize = 15;

impl Teams {
    /// Load `pane`'s conversation from the service: a chat's newest page
    /// (`silent`: only what changed since the last, when one landed), or a
    /// channel's posts. One at a time; asked again meanwhile, it goes again.
    pub fn load_messages(&mut self, pane: Pane, silent: bool) {
        let Some(id) = self.open_id(pane) else { return };
        // A draft group has no thread yet: nothing to load.
        if draft_members(&id).is_some() {
            return;
        }
        let team = self.m.read().sidebar.team_of(&id).map(str::to_owned);
        if let Some(team) = team {
            return self.load_channel_posts(pane, id, team, silent);
        }
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane) else { return };
        if !conv.net.fetch.ask() {
            // The one on its way lands first, and this goes after it.
            drop(g);
            if !silent {
                self.begin_loading_conv(pane);
            }
            return;
        }
        let delta = if silent { conv.net.sync.clone() } else { None };
        let opened_at = conv.net.opened_at;
        drop(g);
        let is_delta = delta.is_some();
        let conv_id = id.clone();
        let sent = self.svc.spawn(
            move |client| async move {
                match delta {
                    Some(url) => client.get_messages_delta(&url).await,
                    None => client.get_messages_page(&id, PAGE).await,
                }
            },
            move |s: &mut Teams, result, _| s.same_visit(pane, opened_at) && s.on_page(pane, &conv_id, is_delta, result),
        );
        if let Some(conv) = self.m.write().conv_mut(pane).filter(|_| sent) {
            conv.net.fetch = Fetch::Busy;
        }
        if sent && !silent {
            self.begin_loading_conv(pane);
        }
    }

    pub(crate) fn same_visit(&self, pane: Pane, opened_at: u64) -> bool {
        self.m.read().panes[pane.ix()].conv.as_ref().is_some_and(|c| c.net.opened_at == opened_at)
    }

    /// A page of `conv_id`'s messages for `pane` (`delta`: only what
    /// changed since the last). A conversation left meanwhile ignores it.
    /// A load the reader waited on that fails says so in the notice, as
    /// the GPUI app's status line does, the cache still shown.
    pub fn on_page(&mut self, pane: Pane, conv_id: &str, delta: bool, result: anyhow::Result<MessagesPage>) -> bool {
        let my_id = self.m.read().me.id.clone();
        let unsettled = self.unsettled_row(pane).map(str::to_owned);
        let writes_caches = self.writes_caches();
        let mut g = self.m.write();
        let m = &mut *g;
        // Searching for a colleague opens a 1:1 before the first send
        // creates it. A missing thread is expected only on that first read.
        let unmade = !delta && conv_id.ends_with("@unq.gbl.spaces")
            && result.as_ref().is_err_and(|e| {
                let detail = format!("{e:#}");
                detail.contains("404 Not Found") && detail.contains("LocationLookupFailed")
            })
            && m.sidebar.find(conv_id).is_none();
        let pane_model = &mut m.panes[pane.ix()];
        let Some(conv) = pane_model.conv.as_mut().filter(|c| c.id == conv_id) else { return false };
        let again = conv.net.fetch.landed();
        let waited = conv.net.loading_since.take().is_some();
        let mut redraw = waited;
        match result {
            Ok(page) => {
                let had_sync = conv.net.sync.is_some();
                if let Some(sync) = page.sync_state {
                    conv.net.sync = Some(sync);
                }
                // A full page names the page before it; a delta knows
                // nothing of history and leaves ours alone, as does an
                // older page still on its way.
                if !delta && conv.net.older != Older::Loading && conv.net.gaps.is_empty() {
                    conv.net.older = page.backward_link.map_or(Older::None, Older::Next);
                }
                let was_failed = conv.net.failed.take().is_some();
                let fresh = build_message_list(&my_id, page.messages);
                let count = fresh.len();
                let page_names = had_sync.then(|| collect_unknown_names(&fresh, &m.me.id, &m.sidebar.names, &m.sync.names_asked));
                let before = conv.messages().last().map(|msg| msg.id.clone());
                if !delta {
                    conv.net.gaps.cover(&fresh);
                }
                let outcome = merge_page(conv, delta, fresh);
                // Ours shown as pending go once the service has them; a
                // send that failed stays, as the service hasn't it.
                let settled = if let History::Known(messages) = &mut conv.history {
                    let tail_only = conv.net.history_normalized && !conv.net.early_pending;
                    let settled = settle_pending_rows(messages, unsettled.as_deref(), tail_only);
                    if settled > 0 {
                        if conv.net.early_pending {
                            conv.net.early_pending = messages.iter().any(|m| m.pending && message_id_key(&m.id) != i64::MAX);
                        }
                        log::info!("{conv_id}: {settled} pending message(s) settled by the service's copy");
                    }
                    settled
                } else {
                    0
                };
                let newer = conv.messages().last().map(|msg| msg.id.as_str()) != before.as_deref();
                let shown = conv.messages().len();
                if !delta {
                    log::info!("{conv_id}: newest page loaded ({count} messages from the service, {shown} shown)");
                }
                let mutated = outcome.changed || settled > 0;
                // A delta updates only the rows it names. It cannot make
                // an invalidated or locally edited page safe to reuse.
                if !delta || mutated {
                    let rev = pane_model.rev;
                    pane_model.rev += 1;
                    if pane == Pane::Main {
                        let page_settled = if delta { m.sync.main_page_rev == Some(rev) } else { shown == count };
                        m.sync.main_page_rev = page_settled.then_some(rev + 1);
                    }
                }
                let persist = !delta || !had_sync || outcome.touched || settled > 0 || (writes_caches && conv.net.persisted_rev != Some(pane_model.rev));
                redraw |= !delta || mutated || was_failed;
                drop(g);
                if persist {
                    redraw |= self.sync_sidebar_row_from_transcript(pane);
                }
                redraw |= match page_names {
                    Some((pairs, forwarders)) => self.apply_learned_names(pairs, forwarders),
                    None => self.learn_names_from_messages(pane),
                };
                if persist {
                    self.persist_messages(pane);
                }
                self.receipts_after_page(pane, delta, newer);
            }
            Err(_) if unmade && conv.messages().iter().all(|m| m.pending) => {
                conv.net.failed = None;
                merge_page(conv, false, Vec::new());
                pane_model.rev += 1;
                redraw = true;
                drop(g);
            }
            Err(e) => {
                log::warn!("messages of {conv_id} not loaded: {e:#}");
                conv.net.failed = Some(crate::status::whole(&e));
                redraw = true;
                drop(g);
                if waited {
                    self.notify_private(load_failed(&e), "Could not load messages.");
                }
            }
        }
        // Loading the chat reads it, an error too (the service takes the
        // mark for a chat it no longer shows us), once per newest message.
        redraw |= self.mark_open_read_inner(pane);
        if again {
            self.load_messages(pane, true);
        }
        redraw
    }

    /// The reader is near the top of what is loaded: ask for the page of
    /// history before it.
    pub fn load_older(&mut self, pane: Pane) {
        if self.finding_message(pane) {
            return;
        }
        let (url, conv_id, opened_at) = {
            let mut g = self.m.write();
            let Some(conv) = g.conv_mut(pane) else { return };
            // Nothing before it, or already on its way.
            let Older::Next(url) = conv.net.older.clone() else { return };
            (url, conv.id.clone(), conv.net.opened_at)
        };
        let link = url.clone();
        let sent = self.svc.spawn(
            move |client| async move { client.get_messages_delta(&url).await },
            move |s: &mut Teams, result, _| s.same_visit(pane, opened_at) && s.on_older(pane, &conv_id, link, result),
        );
        if let Some(conv) = self.m.write().conv_mut(pane).filter(|_| sent) {
            conv.net.older = Older::Loading;
        }
    }

    /// The page before what `pane` has of `conv_id`, asked for by `link`:
    /// what isn't there yet goes in above. Failed, the link is kept, and
    /// the reader's next scroll near the top asks again, as in the GPUI
    /// app.
    pub fn on_older(&mut self, pane: Pane, conv_id: &str, link: String, result: anyhow::Result<MessagesPage>) -> bool {
        if self.m.read().open_id(pane) != Some(conv_id) {
            return false;
        }
        let page = match result {
            Ok(page) => page,
            Err(e) => {
                log::warn!("older messages of {conv_id} not loaded (asked again on the next scroll near the top): {e:#}");
                if let Some(conv) = self.m.write().conv_mut(pane) {
                    conv.net.older = Older::Next(link);
                }
                return self.history_page_failed(pane);
            }
        };
        let older = build_message_list(&self.m.read().me.id, page.messages);
        let older_empty = older.is_empty();
        let changed = self.merge_history(pane, older);
        if let Some(conv) = self.m.write().conv_mut(pane) {
            conv.net.older = match page.backward_link {
                Some(url) if !older_empty && (changed || url != link) => Older::Next(url),
                _ => Older::None,
            };
        }
        changed || self.jumping(pane)
    }

    fn merge_history(&mut self, pane: Pane, older: Vec<MessageVm>) -> bool {
        let mut g = self.m.write();
        let m = &mut *g;
        let pane_model = &mut m.panes[pane.ix()];
        let Some(conv) = pane_model.conv.as_mut() else { return false };
        let normalized_changed = normalize_conv_history(conv);
        let mut messages = match std::mem::replace(&mut conv.history, History::NotCached) {
            History::Known(messages) => messages,
            History::NotCached => Vec::new(),
        };
        let (added, pairs, forwarders) = merge_older(&mut messages, older, &m.me.id, &m.sidebar.names, &m.sync.names_asked);
        conv.history = History::Known(messages);
        conv.net.history_normalized = true;
        if added == 0 && !normalized_changed {
            return false;
        }
        pane_model.rev += 1;
        drop(g);
        let _ = self.apply_learned_names(pairs, forwarders);
        true
    }

    fn load_channel_posts(&mut self, pane: Pane, id: String, team: String, silent: bool) {
        let Some(asked) = self.m.write().conv_mut(pane).map(|conv| conv.net.fetch.ask()) else { return };
        if !asked {
            if !silent {
                self.begin_loading_conv(pane);
            }
            return;
        }
        let conv_id = id.clone();
        let opened_at = self.m.read().panes[pane.ix()].conv.as_ref().map_or(0, |conv| conv.net.opened_at);
        let sent = self.svc.spawn(
            move |client| async move { client.get_channel_posts(&id, &team).await },
            move |s: &mut Teams, result, _| s.same_visit(pane, opened_at) && s.on_channel_posts(pane, &conv_id, result),
        );
        if let Some(conv) = self.m.write().conv_mut(pane).filter(|_| sent) {
            conv.net.fetch = Fetch::Busy;
        }
        if sent && !silent {
            self.begin_loading_conv(pane);
        }
    }

    /// A channel's posts for `pane`: its roots in the order they were
    /// posted, each root's replies beside them (the thread view the GPUI
    /// app builds).
    pub fn on_channel_posts(&mut self, pane: Pane, conv_id: &str, result: anyhow::Result<PostsResponse>) -> bool {
        let my_id = self.m.read().me.id.clone();
        let unsettled = self.unsettled_row(pane).map(str::to_owned);
        let writes_caches = self.writes_caches();
        let mut g = self.m.write();
        let m = &mut *g;
        let pane_model = &mut m.panes[pane.ix()];
        let Some(conv) = pane_model.conv.as_mut().filter(|c| c.id == conv_id) else { return false };
        let again = conv.net.fetch.landed();
        conv.net.loading_since = None;
        let changed = match result {
            Ok(page) => {
                conv.net.failed = None;
                let (mut roots, threads, follows) = build_thread_view(&my_id, page.posts);
                let pending: Vec<MessageVm> = conv.messages().iter().filter(|m| m.pending).cloned().collect();
                if !pending.is_empty() {
                    roots.extend(pending);
                    settle_pending_rows(&mut roots, unsettled.as_deref(), false);
                }
                let mut changed = !matches!(&conv.history, History::Known(m) if *m == roots) || threads != conv.threads;
                if changed {
                    conv.history = History::Known(roots);
                    conv.threads = threads;
                    conv.net.history_normalized = false;
                    conv.net.early_pending = false;
                    conv.net.normalized_threads.clear();
                    pane_model.rev += 1;
                }
                let persist = changed || (writes_caches && conv.net.persisted_rev != Some(pane_model.rev));
                m.follows.extend(follows);
                drop(g);
                if changed {
                    let _ = self.learn_names_from_messages(pane);
                }
                if persist {
                    self.persist_messages(pane);
                }
                if pane == Pane::Main {
                    self.thread_after_posts();
                }
                changed |= self.mark_open_read_inner(pane);
                changed
            }
            Err(e) => {
                log::warn!("posts of {conv_id} not loaded: {e:#}");
                conv.net.failed = Some(crate::status::whole(&e));
                drop(g);
                // Said on every failure, a silent refresh's too, as the
                // GPUI app's posts say it (a chat's messages only when
                // waited on).
                self.notify_private(format!("Couldn't load posts: {}", crate::status::whole(&e)), "Could not load posts.");
                true
            }
        };
        if again {
            self.load_messages(pane, true);
        }
        changed
    }

    /// The conversation's sidebar row follows the transcript's newest
    /// settled message when that is newer than what the row shows (the
    /// notes chat never gets a last message from the service).
    /// Returns whether any sidebar row changed.
    fn sync_sidebar_row_from_transcript(&mut self, pane: Pane) -> bool {
        let (newest_ms, conv_id, newest) = {
            let m = self.m.read();
            let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return false };
            let Some(newest) = teams_model::sync::preview_source(conv.messages()) else { return false };
            let newest_ms = newest.id.parse::<i64>().unwrap_or(0);
            let chats = m.sidebar.folders.iter().flat_map(|f| &f.chats).chain(&m.sidebar.recent);
            let channels = m.sidebar.teams.iter().flat_map(|t| &t.channels);
            if !chats.chain(channels).any(|c| c.id == conv.id && newest_ms > c.last_id.as_deref().and_then(|l| l.parse::<i64>().ok()).unwrap_or(0)) {
                return false;
            }
            (newest_ms, conv.id.clone(), newest.clone())
        };
        let mut changed = false;
        for c in self.m.write().sidebar.rows_of_mut(&conv_id) {
            if newest_ms > c.last_id.as_deref().and_then(|l| l.parse::<i64>().ok()).unwrap_or(0) {
                teams_model::sync::take_preview(c, &newest);
                c.last_id = Some(newest.id.clone());
                changed = true;
            }
        }
        if changed {
            self.m.write().sidebar.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
            self.refresh_sidebar();
            self.persist_sidebar();
        }
        changed
    }

    /// See [`Teams::learn_names`]: the senders of `pane`'s messages. The
    /// people its messages were forwarded from, whom a message doesn't
    /// name, are asked for once each, as the GPUI app does after a page.
    /// Returns whether any sidebar name changed.
    fn learn_names_from_messages(&mut self, pane: Pane) -> bool {
        let (pairs, forwarders) = {
            let m = self.m.read();
            let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return false };
            collect_unknown_names(conv.messages(), &m.me.id, &m.sidebar.names, &m.sync.names_asked)
        };
        self.apply_learned_names(pairs, forwarders)
    }

    fn apply_learned_names(&mut self, pairs: Vec<(String, String)>, forwarders: Vec<String>) -> bool {
        let mut renamed = false;
        if !pairs.is_empty() {
            let before = self.m.read().sidebar.names.len();
            self.learn_names(pairs);
            if self.m.read().sidebar.names.len() != before {
                self.refresh_sidebar();
                renamed = true;
            }
        }
        if !forwarders.is_empty() {
            self.ask_names(forwarders);
        }
        renamed
    }

    /// Mark `pane`'s conversation read up to its newest message (the
    /// rendered one or the one the sidebar names, whichever is newer), once
    /// per message. What is read here stays read in the sidebar; the mark
    /// itself goes through the write gate, which an observer's client
    /// refuses: after the first refusal it isn't asked for again.
    pub fn mark_open_read(&mut self, pane: Pane) {
        let _ = self.mark_open_read_inner(pane);
    }

    fn mark_open_read_inner(&mut self, pane: Pane) -> bool {
        let (id, conv_id) = {
            let m = self.m.read();
            let Some(conv) = m.panes[pane.ix()].conv.as_ref().filter(|c| draft_members(&c.id).is_none()) else { return false };
            let rendered = conv.messages().last().and_then(|m| m.id.parse::<i64>().ok());
            let listed = m.sidebar.find(&conv.id).and_then(|c| c.last_id.as_deref()?.parse::<i64>().ok());
            let Some(id) = rendered.max(listed) else { return false };
            if conv.net.read_sent == Some(id) {
                return false;
            }
            (id, conv.id.clone())
        };
        {
            let mut g = self.m.write_here();
            if let Some(conv) = g.conv_mut(pane).filter(|c| c.id == conv_id) {
                conv.net.read_sent = Some(id);
            }
            let marked = g.sync.read_marked.entry(conv_id.clone()).or_default();
            *marked = (*marked).max(id);
        }
        // What is read here is read in the activity feed too: a mention, a
        // reply or a reaction on a message up to this one, in this chat (or
        // in this thread, for a reply in a channel).
        let unread_activity = self.activity_unread();
        self.activity_read_in(&conv_id, id);
        let mut changed = self.activity_unread() != unread_activity;
        // Read here: its badge clears now, whether the mark goes or not.
        // The live app's own mark comes back as a read push that clears it;
        // a refused one never does, and a delta that landed before this
        // page may have lit it for the message just read.
        if self.m.write().sidebar.set_unread(&conv_id, false) {
            self.refresh_sidebar();
            changed = true;
        }
        // Read receipts off: read here only, as the GPUI app's
        // `mark_open_conversation_read` (turning them on marks it again).
        if !self.m.read().prefs.read_receipts || self.svc.read_marks_refused {
            return changed;
        }
        if self.svc.canary().is_some_and(|canary| !canary.permits_chat(&conv_id)) {
            return changed;
        }
        let conv = conv_id.clone();
        self.svc.spawn(
            move |client| async move { client.set_consumption_horizon(&conv_id, id).await },
            move |s: &mut Teams, result, _| s.on_read_mark(&conv, id, result),
        );
        changed
    }

    /// The answer to a read mark. A refusal (an observer's) was logged by
    /// the gate; read marks aren't asked for again this session. Nothing
    /// else changes: the chat stays read here.
    pub fn on_read_mark(&mut self, conv: &str, id: i64, result: anyhow::Result<()>) -> bool {
        match result {
            Ok(()) => {}
            Err(e) if e.downcast_ref::<Refused>().is_some() => self.svc.read_marks_refused = true,
            Err(e) => log::warn!("read mark for {conv} up to {id} not sent: {e:#}"),
        }
        false
    }
}

/// Sort key for a transcript message: its numeric arrival timestamp, with
/// non-numeric ids (such as `pending-<ms>`) ordered after settled rows.
pub(super) fn message_id_key(id: &str) -> i64 {
    id.parse::<i64>().unwrap_or(i64::MAX)
}

/// Ensure `messages` is stably sorted by [`message_id_key`] with duplicate ids
/// removed (keeping the first entry in sorted order). Returns
/// `(changed, early_pending)` where `early_pending` reports whether any pending
/// row has a numeric id `< i64::MAX` outside the tail.
pub(super) fn normalize_history(messages: &mut Vec<MessageVm>) -> (bool, bool) {
    let mut sorted = true;
    let mut equal_keys = false;
    let mut early_pending = false;
    let mut prev: Option<i64> = None;
    for m in messages.iter() {
        let key = message_id_key(&m.id);
        early_pending |= m.pending && key != i64::MAX;
        if let Some(p) = prev {
            sorted &= key >= p;
            equal_keys |= key == p;
        }
        prev = Some(key);
    }
    if sorted && !equal_keys {
        return (false, early_pending);
    }
    if !sorted {
        messages.sort_by_key(|m| message_id_key(&m.id));
    }
    // Only malformed or tied histories reach this point. Distinct IDs
    // can map to the same key, so adjacent deduplication is insufficient.
    let original = messages.len();
    let mut seen = HashSet::new();
    messages.retain(|m| seen.insert(m.id.clone()));
    (!sorted || messages.len() != original, early_pending)
}

/// Normalize `conv.history` once on entry (disk cache or fixture data may be
/// unsorted, contain duplicates, malformed ids, or mixed pending rows).
pub(super) fn normalize_conv_history(conv: &mut OpenConv) -> bool {
    if conv.net.history_normalized {
        return false;
    }
    let History::Known(messages) = &mut conv.history else { return false };
    let (changed, early_pending) = normalize_history(messages);
    conv.net.history_normalized = true;
    conv.net.early_pending = early_pending;
    changed
}

/// Find `id` (with precomputed `key`) in a history sorted by [`message_id_key`].
pub(super) fn find_sorted_id(sorted: &[MessageVm], id: &str, key: i64) -> Option<usize> {
    if sorted.last().is_none_or(|m| message_id_key(&m.id) < key) {
        return None;
    }
    let mut i = sorted.partition_point(|m| message_id_key(&m.id) < key);
    while i < sorted.len() && message_id_key(&sorted[i].id) == key {
        if sorted[i].id == id {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Merge `inserted` (sorted by its `i64` key) into `existing` (sorted by
/// [`message_id_key`]), keeping existing entries before inserted ones on equal
/// keys to match a stable `sort_by_key` after `extend`.
fn merge_sorted_insertions(existing: &mut Vec<MessageVm>, inserted: Vec<(i64, MessageVm)>) {
    let Some(first_key) = inserted.first().map(|(k, _)| *k) else { return };
    let start = if existing.last().is_none_or(|m| message_id_key(&m.id) <= first_key) {
        existing.len()
    } else {
        existing.partition_point(|m| message_id_key(&m.id) <= first_key)
    };
    if start == existing.len() {
        existing.extend(inserted.into_iter().map(|(_, m)| m));
        return;
    }
    let tail = existing.split_off(start);
    existing.reserve(tail.len() + inserted.len());
    let mut tail_it = tail.into_iter().peekable();
    let mut ins_it = inserted.into_iter().peekable();
    let mut tail_key = tail_it.peek().map(|m| message_id_key(&m.id));
    while let (Some(tk), Some(ik)) = (tail_key, ins_it.peek().map(|(k, _)| *k)) {
        if tk <= ik {
            existing.extend(tail_it.next());
            tail_key = tail_it.peek().map(|m| message_id_key(&m.id));
        } else {
            existing.extend(ins_it.next().map(|(_, m)| m));
        }
    }
    existing.extend(tail_it);
    existing.extend(ins_it.map(|(_, m)| m));
}

struct MergeOutcome {
    /// At least one in-window message came from the service (or history moved
    /// from uncached to known, was normalized, or a full page landed).
    touched: bool,
    /// The rendered list changed.
    changed: bool,
}

/// Fold a delta page into a history without scanning or re-sorting the full
/// history on every poll. Preserves `teams_model::vm::merge_message_delta`
/// semantics: drops messages older than `existing[0]`, replaces edits in place,
/// keeps later-wins on duplicate delta ids and stays stably ordered by id.
fn merge_delta_into(existing: &mut Vec<MessageVm>, delta: Vec<MessageVm>) -> MergeOutcome {
    if delta.is_empty() {
        return MergeOutcome { touched: false, changed: false };
    }
    let floor = existing.first().and_then(|m| m.id.parse::<i64>().ok());
    let (mut touched, mut changed) = (false, false);
    let mut inserted: Vec<(i64, MessageVm)> = Vec::new();
    let mut inserted_idx: HashMap<String, usize> = HashMap::new();
    for msg in delta {
        let parsed = msg.id.parse::<i64>().ok();
        if let (Some(floor), Some(id)) = (floor, parsed)
            && id < floor
        {
            continue;
        }
        let key = parsed.unwrap_or(i64::MAX);
        if let Some(idx) = find_sorted_id(existing, &msg.id, key) {
            touched = true;
            if existing[idx] != msg {
                existing[idx] = msg;
                changed = true;
            }
            continue;
        }
        touched = true;
        changed = true;
        if let Some(&pos) = inserted_idx.get(&msg.id) {
            inserted[pos].1 = msg;
        } else {
            inserted_idx.insert(msg.id.clone(), inserted.len());
            inserted.push((key, msg));
        }
    }
    if !inserted.is_empty() {
        if !inserted.is_sorted_by_key(|(k, _)| *k) {
            inserted.sort_by_key(|(k, _)| *k);
        }
        merge_sorted_insertions(existing, inserted);
    }
    MergeOutcome { touched, changed }
}

/// Merge an older page into a history, deduplicating both within `older` and
/// against `existing` in O(M log N), and returning the added count plus only
/// the unknown sender/forwarder names from the newly added rows.
fn merge_older(
    existing: &mut Vec<MessageVm>,
    mut older: Vec<MessageVm>,
    me: &str,
    names: &HashMap<String, String>,
    asked: &HashSet<String>,
) -> (usize, Vec<(String, String)>, Vec<String>) {
    if older.is_empty() {
        return (0, Vec::new(), Vec::new());
    }
    normalize_history(&mut older);
    let first_key = existing.first().map(|m| message_id_key(&m.id));
    let mut new: Vec<(i64, MessageVm)> = Vec::with_capacity(older.len());
    for msg in older {
        let key = message_id_key(&msg.id);
        let duplicate = match first_key {
            Some(fk) if key < fk => false,
            Some(_) => find_sorted_id(existing, &msg.id, key).is_some(),
            None => false,
        };
        if !duplicate {
            new.push((key, msg));
        }
    }
    let added = new.len();
    if added == 0 {
        return (0, Vec::new(), Vec::new());
    }
    let (pairs, forwarders) = collect_unknown_names(new.iter().map(|(_, m)| m), me, names, asked);
    merge_sorted_insertions(existing, new);
    (added, pairs, forwarders)
}

/// Whether `messages` contains any pending row other than `unsettled` (a failed
/// send). When `tail_only` is true, pending rows can only live in the trailing
/// `i64::MAX` key run (covering `pending-*`, malformed ids and `i64::MAX`),
/// keeping the no-pending steady state O(1).
pub(super) fn has_settleable_pending(messages: &[MessageVm], unsettled: Option<&str>, tail_only: bool) -> bool {
    if tail_only {
        messages
            .iter()
            .rev()
            .take_while(|m| m.pending || message_id_key(&m.id) == i64::MAX)
            .any(|m| m.pending && unsettled != Some(m.id.as_str()))
    } else {
        messages.iter().any(|m| m.pending && unsettled != Some(m.id.as_str()))
    }
}

/// Settle pending rows via the shared `teams_model::send::settle_pending`,
/// skipping the scan in O(1) when no settleable pending row is present and
/// leaving `unsettled` (a failed send) untouched.
pub(crate) fn settle_pending_rows(messages: &mut Vec<MessageVm>, unsettled: Option<&str>, tail_only: bool) -> usize {
    if !has_settleable_pending(messages, unsettled, tail_only) {
        return 0;
    }
    let pending = messages.iter().filter(|m| m.pending).count();
    let kept = unsettled.and_then(|id| messages.iter().position(|m| m.pending && m.id == id)).map(|i| messages.remove(i));
    teams_model::send::settle_pending(messages);
    if let Some(row) = kept {
        // Back among the pending rows, in the order they were made.
        let made = |m: &MessageVm| teams_model::pending_created_ms(&m.id);
        let at = messages.iter().position(|m| m.pending && made(m) > made(&row)).unwrap_or(messages.len());
        messages.insert(at, row);
    }
    pending - messages.iter().filter(|m| m.pending).count()
}

/// Collect only sender names and forwarder ids not yet known or asked for.
fn collect_unknown_names<'a>(
    messages: impl IntoIterator<Item = &'a MessageVm>,
    me: &str,
    names: &HashMap<String, String>,
    asked: &HashSet<String>,
) -> (Vec<(String, String)>, Vec<String>) {
    let mut pairs = Vec::new();
    let mut seen_senders: HashSet<&'a str> = HashSet::new();
    let mut forwarders = Vec::new();
    let mut seen_forwarders: HashSet<&'a str> = HashSet::new();
    for msg in messages {
        if let Some(id) = msg.sender_id.as_deref() {
            let name = msg.sender.trim();
            if !id.is_empty() && !name.is_empty() && id != me && !names.contains_key(id) && seen_senders.insert(id) {
                pairs.push((id.to_owned(), name.to_owned()));
            }
        }
        if let Some(fwd) = msg.forwarded.as_ref() {
            let id = fwd.sender_id.as_str();
            if !id.is_empty() && id != me && !names.contains_key(id) && !asked.contains(id) && seen_forwarders.insert(id) {
                forwarders.push(id.to_owned());
            }
        }
    }
    (pairs, forwarders)
}

/// Fold a page into what `conv` has, as the GPUI app does: a delta into
/// the loaded list; a full page, the service's sliding newest-50 window,
/// over its overlap, keeping the older history already loaded (replacing
/// it whole would shift what the reader looks at) and ours still on their
/// way at the end.
fn merge_page(conv: &mut OpenConv, delta: bool, mut fresh: Vec<MessageVm>) -> MergeOutcome {
    let was_not_cached = matches!(conv.history, History::NotCached);
    if delta && fresh.is_empty() && !was_not_cached && conv.net.history_normalized {
        return MergeOutcome { touched: false, changed: false };
    }
    let normalized_changed = normalize_conv_history(conv);
    let mut existing = match std::mem::replace(&mut conv.history, History::NotCached) {
        History::Known(messages) => messages,
        History::NotCached => Vec::new(),
    };
    if delta {
        let mut outcome = merge_delta_into(&mut existing, fresh);
        outcome.touched |= was_not_cached || normalized_changed;
        outcome.changed |= was_not_cached || normalized_changed;
        conv.history = History::Known(existing);
        conv.net.history_normalized = true;
        return outcome;
    }
    normalize_history(&mut fresh);
    if let Some(pushes) = conv.net.preview_pushes.take() {
        // Replace the preview even when the service now has no messages.
        // Keep only in-flight sends and pushes absent from this response.
        let mut kept_rows: Vec<(i64, MessageVm)> = Vec::new();
        for row in existing.drain(..) {
            let key = message_id_key(&row.id);
            if row.pending || (pushes.contains(&row.id) && find_sorted_id(&fresh, &row.id, key).is_none()) {
                kept_rows.push((key, row));
            }
        }
        if !kept_rows.is_empty() {
            kept_rows.sort_by_key(|(k, _)| *k);
            merge_sorted_insertions(&mut fresh, kept_rows);
        }
        conv.net.early_pending = conv.net.early_pending && fresh.iter().any(|m| m.pending && message_id_key(&m.id) != i64::MAX);
        conv.history = History::Known(fresh);
        conv.net.history_normalized = true;
        return MergeOutcome { touched: true, changed: true };
    }
    if existing.is_empty() {
        conv.net.early_pending = false;
        conv.history = History::Known(fresh);
        conv.net.history_normalized = true;
    } else if let Some(first) = fresh.first().and_then(|m| m.id.parse::<i64>().ok()) {
        // Replace only the overlap tail (`>= first`) in place, leaving the
        // older loaded history untouched and keeping pending rows at the end.
        if conv.net.early_pending {
            let (pending, older): (Vec<MessageVm>, Vec<MessageVm>) = existing.into_iter().partition(|m| m.pending);
            existing = older.into_iter().filter(|m| m.id.parse::<i64>().is_ok_and(|v| v < first)).collect();
            existing.extend(fresh);
            let moved_early = pending.iter().any(|m| message_id_key(&m.id) != i64::MAX);
            existing.extend(pending);
            conv.net.early_pending = moved_early;
            conv.net.history_normalized = !moved_early;
        } else {
            let cut = existing.partition_point(|m| message_id_key(&m.id) < first);
            let pending: Vec<MessageVm> = existing.drain(cut..).filter(|m| m.pending).collect();
            existing.extend(fresh);
            existing.extend(pending);
            conv.net.history_normalized = true;
        }
        conv.history = History::Known(existing);
    } else if !fresh.is_empty() {
        conv.net.early_pending = false;
        conv.history = History::Known(fresh);
        conv.net.history_normalized = true;
    } else {
        conv.history = History::Known(existing);
        conv.net.history_normalized = true;
    }
    MergeOutcome { touched: true, changed: true }
}

/// A sidebar preview for a transcript message (teams-model's rule).
pub(crate) fn preview_of_message(msg: &MessageVm) -> Preview {
    teams_model::sync::preview_of_message(msg)
}

/// What the notice says of a conversation's messages that didn't load,
/// as the GPUI app's status line: a meeting of another organisation drops
/// us from its roster when it ends (the service's AclCheckFailed), and its
/// messages with it, what was cached while we were in it still shown.
pub(crate) fn load_failed(e: &anyhow::Error) -> String {
    if teams_core::api::client::interrupted_chat_read(e) {
        return "Connection interrupted. Messages may be out of date. Retrying automatically.".to_owned();
    }
    if format!("{e:#}").contains("AclCheckFailed") {
        return "This chat is no longer available to you: the meeting was another organization's and has ended. Messages from while you were in it are shown."
            .to_owned();
    }
    format!("Failed to load messages: {}", crate::status::whole(e))
}

#[cfg(test)]
mod tests {
    use teams_core::api::Mode;
    use teams_core::api::models::{ForwardContext, Message};
    use teams_model::activity::{ActivityKind, ActivityVm};
    use teams_model::vm::{merge_message_delta, synthesize_chat};

    use super::*;
    use crate::services::Cache;
    use crate::state::Me;
    use crate::sync::ConvNet;

    const CONV: &str = "19:fx-me_fx-clara@unq.gbl.spaces";

    fn wire_msg(id: &str, who: &str, name: &str, html: &str) -> Message {
        Message {
            id: id.to_owned(),
            from: Some(format!("https://x/v1/users/ME/contacts/8:orgid:{who}")),
            imdisplayname: Some(name.to_owned()),
            content: Some(html.to_owned()),
            messagetype: Some("RichText/Html".to_owned()),
            composetime: Some("2026-10-29T10:00:00.000Z".to_owned()),
            kind: Some("Message".to_owned()),
            ..Default::default()
        }
    }

    fn page(messages: Vec<Message>, sync: Option<&str>, backward_link: Option<&str>) -> MessagesPage {
        MessagesPage { messages, sync_state: sync.map(str::to_owned), backward_link: backward_link.map(str::to_owned) }
    }

    fn template_vm() -> MessageVm {
        build_message_list("fx-me", vec![wire_msg("1", "fx-clara", "Clara Whitmore", "<p>hello</p>")]).remove(0)
    }

    fn vm(base: &MessageVm, id: &str, html: &str, from_me: bool) -> MessageVm {
        let mut m = base.clone();
        m.id = id.to_owned();
        m.html = html.to_owned();
        m.from_me = from_me;
        m.sender_id = Some(if from_me { "fx-me" } else { "fx-clara" }.to_owned());
        m.sender = if from_me { "Theo Hartley" } else { "Clara Whitmore" }.to_owned();
        m
    }

    fn pending_vm(base: &MessageVm, id: &str, html: &str, sent_after: i64) -> MessageVm {
        let mut m = vm(base, id, html, true);
        m.pending = true;
        m.sent_after = sent_after;
        m
    }

    fn summary(list: &[MessageVm]) -> Vec<(&str, &str, bool, i64)> {
        list.iter().map(|m| (m.id.as_str(), m.html.as_str(), m.pending, m.sent_after)).collect()
    }

    fn history(base: &MessageVm, count: usize, start_id: i64, step: i64) -> Vec<MessageVm> {
        (0..count).map(|i| vm(base, &(start_id + (i as i64) * step).to_string(), &format!("<p>message {i}</p>"), i % 3 == 0)).collect()
    }

    fn open_conv(id: &str, rows: History) -> OpenConv {
        OpenConv { id: id.to_owned(), title: "Clara Whitmore".to_owned(), history: rows, threads: HashMap::new(), net: ConvNet::default(), unread_after: None, reads: Default::default() }
    }

    fn live_teams() -> Teams {
        let mut s = Teams::from_cache(Cache::Fixtures(HashMap::new()), None);
        s.m.write().me = Me { id: "fx-me".into(), name: "Theo Hartley".into() };
        s.m.write().sidebar.names.insert("fx-clara".into(), "Clara Whitmore".into());
        s.svc.offline_mode = Mode::Live;
        s
    }

    #[test]
    fn delta_merge_matches_baseline_for_edits_inserts_floor_duplicates_and_ties() {
        let base = template_vm();
        let initial = vec![vm(&base, "1000", "a", false), vm(&base, "2000", "b", true), vm(&base, "3000", "c", false), pending_vm(&base, "pending-1", "sending", 2000)];

        let mut buf = initial.clone();
        assert!(!merge_delta_into(&mut buf, Vec::new()).touched);
        assert!(!merge_delta_into(&mut buf, vec![vm(&base, "500", "too old", false)]).touched);
        let echo = merge_delta_into(&mut buf, vec![vm(&base, "2000", "b", true)]);
        assert!(echo.touched && !echo.changed);
        assert_eq!(summary(&buf), summary(&initial));

        let delta = vec![
            vm(&base, "4000", "tail-v1", false),
            vm(&base, "1000", "a-edited", false),
            vm(&base, "500", "ancient", false),
            vm(&base, "2500", "mid", false),
            vm(&base, "4000", "tail-v2", false),
            vm(&base, "02000", "tie-with-2000", false),
            vm(&base, "non-numeric-extra", "extra", false),
        ];
        let baseline = merge_message_delta(initial.clone(), delta.clone());
        let mut fast = initial;
        let outcome = merge_delta_into(&mut fast, delta);
        assert!(outcome.touched && outcome.changed && fast == baseline);

        // Pending-only (`floor == None`) and large (> 16 rows) deltas match baseline too.
        let pending_only = vec![pending_vm(&base, "pending-5", "first", 0)];
        let d_small = vec![vm(&base, "100", "earlier", false), vm(&base, "200", "later", true)];
        let mut fast_p = pending_only.clone();
        merge_delta_into(&mut fast_p, d_small.clone());
        assert!(fast_p == merge_message_delta(pending_only, d_small));

        let long = history(&base, 200, 10_000, 10);
        let mut large_delta: Vec<MessageVm> = (0..25)
            .map(|i| if i % 3 == 0 { vm(&base, &(10_000 + i * 50).to_string(), &format!("e{i}"), false) } else { vm(&base, &(10_005 + i * 100).to_string(), &format!("n{i}"), true) })
            .collect();
        large_delta.push(vm(&base, "10105", "later-wins", true));
        let mut fast_l = long.clone();
        merge_delta_into(&mut fast_l, large_delta.clone());
        assert!(fast_l == merge_message_delta(long, large_delta));
    }

    #[test]
    fn full_page_merge_preserves_older_history_drops_deleted_and_keeps_pending() {
        let base = template_vm();
        let mut existing = history(&base, 100, 1_000, 10);
        existing.push(pending_vm(&base, "pending-1", "in flight", 1_990));
        existing.push(pending_vm(&base, "pending-2", "second", 1_990));
        let mut conv = open_conv(CONV, History::Known(existing));

        let fresh = vec![
            vm(&base, "1950", "<p>message 95</p>", false),
            vm(&base, "1970", "<p>edited 97</p>", false),
            vm(&base, "1980", "<p>message 98</p>", false),
            vm(&base, "1990", "<p>message 99</p>", true),
            vm(&base, "2000", "<p>brand new</p>", false),
        ];
        merge_page(&mut conv, false, fresh);
        let msgs = conv.messages();
        assert_eq!(msgs.len(), 102);
        assert_eq!((msgs[0].id.as_str(), msgs[94].id.as_str(), msgs[95].id.as_str()), ("1000", "1940", "1950"));
        assert!(!msgs.iter().any(|m| m.id == "1960"));
        assert_eq!((msgs[96].id.as_str(), msgs[96].html.as_str()), ("1970", "<p>edited 97</p>"));
        assert_eq!((msgs[99].id.as_str(), msgs[100].id.as_str(), msgs[101].id.as_str()), ("2000", "pending-1", "pending-2"));

        let mut preview = open_conv(
            CONV,
            History::Known(vec![vm(&base, "1000", "stale", false), vm(&base, "1010", "v1", false), vm(&base, "1020", "push", false), pending_vm(&base, "pending-9", "mine", 1000)]),
        );
        preview.net.preview_pushes = Some(["1010".to_owned(), "1020".to_owned()].into());
        merge_page(&mut preview, false, vec![vm(&base, "1010", "v2", false)]);
        assert_eq!(summary(preview.messages()), vec![("1010", "v2", false, 0), ("1020", "push", false, 0), ("pending-9", "mine", true, 1000)]);
    }

    #[test]
    fn unsorted_malformed_duplicate_and_mixed_pending_histories_normalize_safely() {
        let base = template_vm();
        let messy = vec![
            vm(&base, "3000", "c", false),
            vm(&base, "bad-id", "malformed", false),
            vm(&base, "1000", "a-first", false),
            pending_vm(&base, "1500", "numeric-pending", 1000),
            vm(&base, "2000", "b", false),
            vm(&base, "1000", "a-dup", false),
            pending_vm(&base, "pending-1", "tail-pending", 2000),
        ];

        let mut conv = open_conv(CONV, History::Known(messy.clone()));
        let outcome = merge_page(&mut conv, true, vec![vm(&base, "500", "old", false), vm(&base, "1000", "a-ed", false), vm(&base, "bad-id", "bad-ed", false), vm(&base, "2500", "mid", false)]);
        assert!(outcome.touched && outcome.changed);
        assert_eq!(
            summary(conv.messages()),
            vec![
                ("1000", "a-ed", false, 0),
                ("1500", "numeric-pending", true, 1000),
                ("2000", "b", false, 0),
                ("2500", "mid", false, 0),
                ("3000", "c", false, 0),
                ("bad-id", "bad-ed", false, 0),
                ("pending-1", "tail-pending", true, 2000),
            ]
        );

        let mut full = open_conv(CONV, History::Known(messy));
        merge_page(&mut full, false, vec![vm(&base, "1800", "f1", false), vm(&base, "3000", "f2", false)]);
        assert_eq!(
            summary(full.messages()),
            vec![("1000", "a-first", false, 0), ("1800", "f1", false, 0), ("3000", "f2", false, 0), ("1500", "numeric-pending", true, 1000), ("pending-1", "tail-pending", true, 2000)]
        );
    }

    #[test]
    fn older_page_dedups_internal_and_existing_entries_and_stops_on_repeated_link() {
        let base = template_vm();
        let mut existing = vec![vm(&base, "2010", "b", false), vm(&base, "2000", "a", false), vm(&base, "2010", "b-dup", false)];
        let names: HashMap<String, String> = [("fx-clara".to_owned(), "Clara Whitmore".to_owned())].into();
        let asked: HashSet<String> = HashSet::new();

        let mut older_new = vm(&base, "1980", "older 1", false);
        older_new.sender_id = Some("fx-felix".to_owned());
        older_new.sender = "Felix Calder".to_owned();
        older_new.forwarded = Some(ForwardContext { sender_id: "fx-nora".to_owned(), time: None, thread_id: None, message_id: None });
        let older_page = vec![older_new, vm(&base, "1980", "dup", false), vm(&base, "1990", "older 2", false), vm(&base, "2000", "dup2", false), vm(&base, "2005", "gap", false)];
        assert!(normalize_history(&mut existing).0);
        let (added, pairs, forwarders) = merge_older(&mut existing, older_page, "fx-me", &names, &asked);
        assert_eq!((added, pairs, forwarders), (3, vec![("fx-felix".into(), "Felix Calder".into())], vec!["fx-nora".into()]));
        assert_eq!(existing.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["1980", "1990", "2000", "2005", "2010"]);
        assert_eq!(existing[0].html, "older 1");

        let mut s = live_teams();
        s.open(Pane::Main, CONV, Some("Clara Whitmore".into()));
        s.m.write().conv_mut(Pane::Main).expect("open").history = History::Known(vec![vm(&base, "2000", "a", false)]);

        let dup_same = page(vec![wire_msg("2000", "fx-clara", "Clara Whitmore", "<p>a</p>")], None, Some("https://x/older-1"));
        assert!(!s.on_older(Pane::Main, CONV, "https://x/older-1".into(), Ok(dup_same)));
        assert_eq!(s.m.read().panes[Pane::Main.ix()].conv.as_ref().map(|c| c.net.older.clone()), Some(Older::None));

        let dup_next = page(vec![wire_msg("2000", "fx-clara", "Clara Whitmore", "<p>a</p>")], None, Some("https://x/older-2"));
        assert!(!s.on_older(Pane::Main, CONV, "https://x/older-1".into(), Ok(dup_next)));
        assert_eq!(s.m.read().panes[Pane::Main.ix()].conv.as_ref().map(|c| c.net.older.clone()), Some(Older::Next("https://x/older-2".into())));
    }

    #[test]
    fn pending_settlement_handles_i64_max_malformed_ids_and_failed_row() {
        let base = template_vm();
        let mut no_pending = history(&base, 50, 1_000, 10);
        assert_eq!(settle_pending_rows(&mut no_pending, None, true), 0);

        let mut only_failed = vec![vm(&base, "1200", "mine", true), pending_vm(&base, "pending-100", "failed", 1000)];
        assert_eq!(settle_pending_rows(&mut only_failed, Some("pending-100"), true), 0);

        let mut rows = vec![
            vm(&base, "1000", "m0", true),
            vm(&base, "bad-own", "bad", true),
            vm(&base, "1200", "m1", true),
            pending_vm(&base, "pending-100", "failed", 1000),
            pending_vm(&base, "pending-200", "first", 1000),
            pending_vm(&base, "pending-300", "second", 1000),
        ];
        assert_eq!(settle_pending_rows(&mut rows, Some("pending-100"), false), 1);
        assert_eq!(rows.iter().find(|m| m.id == "pending-100").map(|m| m.sent_after), Some(1000));
        assert!(rows.iter().all(|m| m.id != "pending-200"));
        assert_eq!(rows.iter().find(|m| m.id == "pending-300").map(|m| m.sent_after), Some(1200));

        let max_id = i64::MAX.to_string();
        let mut max_rows = vec![vm(&base, "1000", "m0", true), pending_vm(&base, "pending-100", "failed", 1000), pending_vm(&base, "pending-200", "wait", 1000), vm(&base, &max_id, "max", true)];
        assert_eq!(settle_pending_rows(&mut max_rows, Some("pending-100"), true), 1);
        assert!(max_rows.iter().all(|m| m.id != "pending-200"));
        assert!(max_rows.iter().any(|m| m.id == "pending-100" && m.sent_after == 1000));
    }

    #[test]
    fn empty_delta_after_sync_skips_rev_bump_and_cache_rewrite_while_first_page_learns_cached_names() {
        let base = template_vm();
        let mut cached = history(&base, 20, 1_000, 10);
        cached[0].forwarded = Some(ForwardContext { sender_id: "fx-nora".to_owned(), time: None, thread_id: None, message_id: None });
        let mut exact_row = base.clone();
        exact_row.id = "1010".to_owned();
        cached[1] = exact_row;

        let mut s = live_teams();
        s.open(Pane::Main, CONV, Some("Clara Whitmore".into()));
        s.m.write().conv_mut(Pane::Main).expect("open").history = History::Known(cached);

        let cache_file = Cache::messages_file(CONV);
        assert!(!s.on_page(Pane::Main, CONV, true, Ok(page(Vec::new(), Some("https://x/sync-1"), None))));
        assert!(s.m.read().sync.names_asked.contains("fx-nora"));
        assert!(s.svc.cache.load::<Vec<MessageVm>>(&cache_file).is_some());

        if let Cache::Fixtures(files) = &mut s.svc.cache {
            files.remove(&cache_file);
        }
        let rev_before = s.m.read().panes[Pane::Main.ix()].rev;
        assert!(!s.on_page(Pane::Main, CONV, true, Ok(page(Vec::new(), Some("https://x/sync-2"), None))));
        assert_eq!(s.m.read().panes[Pane::Main.ix()].rev, rev_before);
        assert!(s.svc.cache.load::<Vec<MessageVm>>(&cache_file).is_none());

        let echo = page(vec![wire_msg("1010", "fx-clara", "Clara Whitmore", "<p>hello</p>")], Some("https://x/sync-3"), None);
        assert!(!s.on_page(Pane::Main, CONV, true, Ok(echo)));
        assert_eq!(s.m.read().panes[Pane::Main.ix()].rev, rev_before);
        assert!(s.svc.cache.load::<Vec<MessageVm>>(&cache_file).is_some());

        let edit = page(vec![wire_msg("1200", "fx-julian", "Julian Ashford", "<p>new</p>")], Some("https://x/sync-4"), None);
        assert!(s.on_page(Pane::Main, CONV, true, Ok(edit)));
        assert!(s.m.read().panes[Pane::Main.ix()].rev > rev_before);
        assert_eq!(s.m.read().sidebar.names.get("fx-julian").map(String::as_str), Some("Julian Ashford"));
        assert_eq!(s.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().last()).map(|m| m.id.as_str()), Some("1200"));
    }

    #[test]
    fn quiet_and_tombstone_deltas_persist_after_local_delete_and_retry_failed_saves() {
        let cache_file = Cache::messages_file(CONV);
        let mut s = live_teams();
        s.open(Pane::Main, CONV, Some("Clara Whitmore".into()));

        let initial = page(vec![wire_msg("1000", "fx-clara", "Clara Whitmore", "<p>keep</p>"), wire_msg("1010", "fx-me", "Theo Hartley", "<p>del</p>")], Some("https://x/sync-1"), None);
        assert!(s.on_page(Pane::Main, CONV, false, Ok(initial)));
        assert_eq!(s.svc.cache.load::<Vec<MessageVm>>(&cache_file).map(|v| v.len()), Some(2));

        // Local delete bumps rev; tombstone delta (filtered to empty) still persists the deletion.
        s.delete_own_message(Pane::Main, "1010");
        let tombstone = page(vec![wire_msg("1010", "fx-me", "Theo Hartley", "")], Some("https://x/sync-2"), None);
        assert!(!s.on_page(Pane::Main, CONV, true, Ok(tombstone)));
        let cached = s.svc.cache.load::<Vec<MessageVm>>(&cache_file).expect("persisted after delete");
        assert_eq!(cached.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), vec!["1000"]);

        // Once saved, the next quiet delta skips persistence again.
        if let Cache::Fixtures(files) = &mut s.svc.cache {
            files.remove(&cache_file);
        }
        assert!(!s.on_page(Pane::Main, CONV, true, Ok(page(Vec::new(), Some("https://x/sync-3"), None))));
        assert!(s.svc.cache.load::<Vec<MessageVm>>(&cache_file).is_none());

        // A failed save does not advance persisted_rev, so the next quiet delta retries.
        s.m.write().panes[Pane::Main.ix()].rev += 1;
        let saved_cache = std::mem::replace(&mut s.svc.cache, Cache::disk(std::path::PathBuf::from("/nonexistent/teams-rune-save-fail")));
        assert!(!s.on_page(Pane::Main, CONV, true, Ok(page(Vec::new(), Some("https://x/sync-4"), None))));
        s.svc.cache = saved_cache;
        assert!(!s.on_page(Pane::Main, CONV, true, Ok(page(Vec::new(), Some("https://x/sync-5"), None))));
        assert!(s.svc.cache.load::<Vec<MessageVm>>(&cache_file).is_some());
    }

    #[test]
    fn identical_delta_redraws_when_sidebar_or_activity_changes() {
        let mut s = live_teams();
        let mut row = synthesize_chat(CONV, "fx-me", "Theo Hartley");
        row.last_id = Some("1000".into());
        s.m.write().sidebar.recent.push(row);
        s.open(Pane::Main, CONV, Some("Clara Whitmore".into()));
        let base = template_vm();
        let mut exact = base.clone();
        exact.id = "1010".into();
        {
            let mut m = s.m.write();
            let conv = m.conv_mut(Pane::Main).expect("open");
            conv.history = History::Known(vec![vm(&base, "1000", "old", false), exact]);
            conv.net.sync = Some("https://x/sync-1".into());
            conv.net.read_sent = Some(1010);
        }
        let echo = |sync| page(vec![wire_msg("1010", "fx-clara", "Clara Whitmore", "<p>hello</p>")], Some(sync), None);

        // 1. Sidebar preview/last_id updates on an identical delta -> redraws.
        assert!(s.on_page(Pane::Main, CONV, true, Ok(echo("https://x/sync-2"))));
        assert_eq!(s.m.read().sidebar.find(CONV).and_then(|c| c.last_id.as_deref()), Some("1010"));

        // 2. Sidebar unread clears via mark_open_read on an identical delta -> redraws.
        {
            let mut m = s.m.write();
            let chat = m.sidebar.recent.first_mut().expect("row");
            chat.unread = true;
            chat.last_id = Some("1020".into());
        }
        assert!(s.on_page(Pane::Main, CONV, true, Ok(echo("https://x/sync-3"))));
        assert!(!s.m.read().sidebar.find(CONV).expect("row").unread);

        // 3. Activity row marked read via mark_open_read on an identical delta -> redraws.
        {
            let mut m = s.m.write();
            m.conv_mut(Pane::Main).expect("open").net.read_sent = None;
            m.activity.rows.push(ActivityVm {
                id: "act-1".into(),
                when_ms: 1010,
                kind: ActivityKind::Mention { subtype: "person".into() },
                actor: "Clara Whitmore".into(),
                actor_id: Some("fx-clara".into()),
                when: "2026-10-29T10:00:00.000Z".into(),
                preview: "hello".into(),
                parent: None,
                thread_id: CONV.into(),
                message_id: Some("1010".into()),
                reply_chain_id: None,
                topic: None,
                meeting: None,
                read: false,
                horizon_ref: String::new(),
            });
        }
        assert!(s.on_page(Pane::Main, CONV, true, Ok(echo("https://x/sync-4"))));
        assert_eq!(s.activity_unread(), 0);
    }
}
