//! An open conversation's messages from the service: a chat's newest page
//! (then deltas), merged with what the cache had as the GPUI app merges
//! them; older pages as the reader nears the top; a channel's posts as its
//! roots and their replies; and the read mark, which goes through the
//! write gate (an observer's client refuses it). The GPUI app's
//! `load_messages`, `load_older_messages`, `load_channel_posts`,
//! `sync_sidebar_row_from_transcript` and `mark_open_conversation_read`.

use teams_core::api::Refused;
use teams_core::api::models::{MessagesPage, PostsResponse};
use teams_core::util::Preview;
use teams_model::MessageVm;
use teams_model::send::draft_members;
use teams_model::vm::{build_message_list, build_thread_view, merge_message_delta};

use super::{Fetch, Older};
use crate::services::Write;
use crate::state::{History, OpenConv, Pane, Teams};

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

    fn same_visit(&self, pane: Pane, opened_at: u64) -> bool {
        self.m.read().panes[pane.ix()].conv.as_ref().is_some_and(|c| c.net.opened_at == opened_at)
    }

    /// A page of `conv_id`'s messages for `pane` (`delta`: only what
    /// changed since the last). A conversation left meanwhile ignores it.
    /// A load the reader waited on that fails says so in the notice, as
    /// the GPUI app's status line does, the cache still shown.
    pub fn on_page(&mut self, pane: Pane, conv_id: &str, delta: bool, result: anyhow::Result<MessagesPage>) -> bool {
        let my_id = self.m.read().me.id.clone();
        let unsettled = self.failed_row(pane).map(str::to_owned);
        let mut g = self.m.write();
        // Searching for a colleague opens a 1:1 before the first send
        // creates it. A missing thread is expected only on that first read.
        let unmade = !delta && conv_id.ends_with("@unq.gbl.spaces")
            && result.as_ref().is_err_and(|e| {
                let detail = format!("{e:#}");
                detail.contains("404 Not Found") && detail.contains("LocationLookupFailed")
            })
            && g.sidebar.find(conv_id).is_none();
        let Some(conv) = g.conv_mut(pane).filter(|c| c.id == conv_id) else { return false };
        let again = conv.net.fetch.landed();
        let waited = conv.net.loading_since.take().is_some();
        match result {
            Ok(page) => {
                if let Some(sync) = page.sync_state {
                    conv.net.sync = Some(sync);
                }
                // A full page names the page before it; a delta knows
                // nothing of history and leaves ours alone, as does an
                // older page still on its way.
                if !delta && conv.net.older != Older::Loading {
                    conv.net.older = page.backward_link.map_or(Older::None, Older::Next);
                }
                conv.net.failed = None;
                let fresh = build_message_list(&my_id, page.messages);
                let count = fresh.len();
                let newest = |c: &OpenConv| c.messages().last().map(|m| m.id.clone());
                let before = newest(conv);
                merge_page(conv, delta, fresh);
                // Ours shown as pending go once the service has them; a
                // send that failed stays, as the service hasn't it.
                if let History::Known(messages) = &mut conv.history {
                    let pending = messages.iter().filter(|m| m.pending).count();
                    let kept = unsettled.and_then(|id| messages.iter().position(|m| m.pending && m.id == id)).map(|i| messages.remove(i));
                    teams_model::send::settle_pending(messages);
                    if let Some(row) = kept {
                        // Back among the pending rows, in the order they were made.
                        let made = |m: &MessageVm| teams_model::pending_created_ms(&m.id);
                        let at = messages.iter().position(|m| m.pending && made(m) > made(&row)).unwrap_or(messages.len());
                        messages.insert(at, row);
                    }
                    let settled = pending - messages.iter().filter(|m| m.pending).count();
                    if settled > 0 {
                        log::info!("{conv_id}: {settled} pending message(s) settled by the service's copy");
                    }
                }
                let newer = newest(conv) != before;
                let shown = conv.messages().len();
                if !delta {
                    log::info!("{conv_id}: newest page loaded ({count} messages from the service, {shown} shown)");
                }
                // A delta updates only the rows it names. It cannot make
                // an invalidated or locally edited page safe to reuse.
                let rev = g.panes[pane.ix()].rev;
                g.panes[pane.ix()].rev += 1;
                if pane == Pane::Main {
                    let settled = if delta { g.sync.main_page_rev == Some(rev) } else { shown == count };
                    g.sync.main_page_rev = settled.then_some(rev + 1);
                }
                drop(g);
                self.after_messages(pane);
                self.receipts_after_page(pane, delta, newer);
            }
            Err(_) if unmade && conv.messages().iter().all(|m| m.pending) => {
                conv.net.failed = None;
                merge_page(conv, false, Vec::new());
                g.panes[pane.ix()].rev += 1;
                drop(g);
            }
            Err(e) => {
                log::warn!("messages of {conv_id} not loaded: {e:#}");
                conv.net.failed = Some(crate::status::whole(&e));
                drop(g);
                if waited {
                    self.notify(load_failed(&e));
                }
            }
        }
        // Loading the chat reads it, an error too (the service takes the
        // mark for a chat it no longer shows us), once per newest message.
        self.mark_open_read(pane);
        if again {
            self.load_messages(pane, true);
        }
        true
    }

    /// The reader is near the top of what is loaded: ask for the page of
    /// history before it.
    pub fn load_older(&mut self, pane: Pane) {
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
        let my_id = self.m.read().me.id.clone();
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane).filter(|c| c.id == conv_id) else { return false };
        let page = match result {
            Ok(page) => page,
            Err(e) => {
                log::warn!("older messages of {conv_id} not loaded (asked again on the next scroll near the top): {e:#}");
                conv.net.older = Older::Next(link);
                return false;
            }
        };
        let older = build_message_list(&my_id, page.messages);
        // The next older page, or the start of the history.
        conv.net.older = match page.backward_link {
            Some(url) if !older.is_empty() => Older::Next(url),
            _ => Older::None,
        };
        let mut messages = match std::mem::replace(&mut conv.history, History::NotCached) {
            History::Known(messages) => messages,
            History::NotCached => Vec::new(),
        };
        let new: Vec<MessageVm> = older.into_iter().filter(|m| !messages.iter().any(|e| e.id == m.id)).collect();
        let added = new.len();
        messages.extend(new);
        messages.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
        conv.history = History::Known(messages);
        if added == 0 {
            return false;
        }
        g.panes[pane.ix()].rev += 1;
        drop(g);
        self.learn_names_from_messages(pane);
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
        let sent = self.svc.spawn(
            move |client| async move { client.get_channel_posts(&id, &team).await },
            move |s: &mut Teams, result, _| s.on_channel_posts(pane, &conv_id, result),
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
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane).filter(|c| c.id == conv_id) else { return false };
        let again = conv.net.fetch.landed();
        conv.net.loading_since = None;
        let changed = match result {
            Ok(page) => {
                conv.net.failed = None;
                let (roots, threads, follows) = build_thread_view(&my_id, page.posts);
                let changed = !matches!(&conv.history, History::Known(m) if *m == roots) || threads != conv.threads;
                if changed {
                    conv.history = History::Known(roots);
                    conv.threads = threads;
                    g.panes[pane.ix()].rev += 1;
                }
                g.follows.extend(follows);
                drop(g);
                if changed {
                    self.learn_names_from_messages(pane);
                    self.persist_messages(pane);
                }
                if pane == Pane::Main {
                    self.thread_after_posts();
                }
                self.mark_open_read(pane);
                changed
            }
            Err(e) => {
                log::warn!("posts of {conv_id} not loaded: {e:#}");
                conv.net.failed = Some(crate::status::whole(&e));
                drop(g);
                // Said on every failure, a silent refresh's too, as the
                // GPUI app's posts say it (a chat's messages only when
                // waited on).
                self.notify(format!("Couldn't load posts: {}", crate::status::short(&e)));
                true
            }
        };
        if again {
            self.load_messages(pane, true);
        }
        changed
    }

    /// After a page: the sidebar row follows the transcript, and the
    /// senders' names are learned.
    fn after_messages(&mut self, pane: Pane) {
        self.sync_sidebar_row_from_transcript(pane);
        self.learn_names_from_messages(pane);
        self.persist_messages(pane);
    }

    /// The conversation's sidebar row follows the transcript's newest
    /// settled message when that is newer than what the row shows (the
    /// notes chat never gets a last message from the service).
    fn sync_sidebar_row_from_transcript(&mut self, pane: Pane) {
        let (newest_ms, conv_id, newest) = {
            let m = self.m.read();
            let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return };
            let Some(newest) = teams_model::sync::preview_source(conv.messages()) else { return };
            (newest.id.parse::<i64>().unwrap_or(0), conv.id.clone(), newest.clone())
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
    }

    /// See [`Teams::learn_names`]: the senders of `pane`'s messages. The
    /// people its messages were forwarded from, whom a message doesn't
    /// name, are asked for once each, as the GPUI app does after a page.
    fn learn_names_from_messages(&mut self, pane: Pane) {
        let (pairs, forwarders, before) = {
            let m = self.m.read();
            let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return };
            let pairs: Vec<(String, String)> = conv.messages().iter().filter_map(|m| Some((m.sender_id.clone()?, m.sender.clone()))).collect();
            let forwarders: Vec<String> = conv.messages().iter().filter_map(|m| m.forwarded.as_ref().map(|f| f.sender_id.clone())).collect();
            (pairs, forwarders, m.sidebar.names.len())
        };
        self.learn_names(pairs);
        if self.m.read().sidebar.names.len() != before {
            self.refresh_sidebar();
        }
        self.ask_names(forwarders);
    }

    /// Mark `pane`'s conversation read up to its newest message (the
    /// rendered one or the one the sidebar names, whichever is newer), once
    /// per message. What is read here stays read in the sidebar; the mark
    /// itself goes through the write gate, which an observer's client
    /// refuses: after the first refusal it isn't asked for again.
    pub fn mark_open_read(&mut self, pane: Pane) {
        let (id, conv_id) = {
            let mut g = self.m.write();
            let m = &mut *g;
            let Some(conv) = m.panes[pane.ix()].conv.as_mut().filter(|c| draft_members(&c.id).is_none()) else { return };
            let rendered = conv.messages().last().and_then(|m| m.id.parse::<i64>().ok());
            let listed = m.sidebar.find(&conv.id).and_then(|c| c.last_id.as_deref()?.parse::<i64>().ok());
            let Some(id) = rendered.max(listed) else { return };
            if conv.net.read_sent == Some(id) {
                return;
            }
            conv.net.read_sent = Some(id);
            let conv_id = conv.id.clone();
            let marked = m.sync.read_marked.entry(conv_id.clone()).or_default();
            *marked = (*marked).max(id);
            (id, conv_id)
        };
        // What is read here is read in the activity feed too: a mention, a
        // reply or a reaction on a message up to this one, in this chat (or
        // in this thread, for a reply in a channel).
        self.activity_read_in(&conv_id, id);
        // Read here: its badge clears now, whether the mark goes or not.
        // The live app's own mark comes back as a read push that clears it;
        // a refused one never does, and a delta that landed before this
        // page may have lit it for the message just read.
        if self.m.write().sidebar.set_unread(&conv_id, false) {
            self.refresh_sidebar();
        }
        // Read receipts off: read here only, as the GPUI app's
        // `mark_open_conversation_read` (turning them on marks it again).
        if !self.m.read().prefs.read_receipts || !self.svc.writes.allowed(Write::ReadMark) {
            return;
        }
        if self.svc.canary().is_some_and(|canary| !canary.permits_chat(&conv_id)) {
            return;
        }
        let conv = conv_id.clone();
        self.svc.spawn(
            move |client| async move { client.set_consumption_horizon(&conv_id, id).await },
            move |s: &mut Teams, result, _| s.on_read_mark(&conv, id, result),
        );
    }

    /// The answer to a read mark. A refusal (an observer's) was logged by
    /// the gate; read marks aren't asked for again this session. Nothing
    /// else changes: the chat stays read here.
    pub fn on_read_mark(&mut self, conv: &str, id: i64, result: anyhow::Result<()>) -> bool {
        match result {
            Ok(()) => {}
            Err(e) if e.downcast_ref::<Refused>().is_some() => self.svc.writes.refuse(Write::ReadMark),
            Err(e) => log::warn!("read mark for {conv} up to {id} not sent: {e:#}"),
        }
        false
    }


}

/// Fold a page into what `conv` has, as the GPUI app does: a delta into
/// the loaded list; a full page, the service's sliding newest-50 window,
/// over its overlap, keeping the older history already loaded (replacing
/// it whole would shift what the reader looks at) and ours still on their
/// way at the end.
fn merge_page(conv: &mut OpenConv, delta: bool, mut fresh: Vec<MessageVm>) {
    let mut existing = match std::mem::replace(&mut conv.history, History::NotCached) {
        History::Known(messages) => messages,
        History::NotCached => Vec::new(),
    };
    if delta {
        fresh = merge_message_delta(std::mem::take(&mut existing), fresh);
    } else if let Some(pushes) = conv.net.preview_pushes.take() {
        // Replace the preview even when the service now has no messages.
        // Keep only in-flight sends and pushes absent from this response.
        for row in existing.drain(..) {
            if row.pending || (pushes.contains(&row.id) && !fresh.iter().any(|m| m.id == row.id)) {
                fresh.push(row);
            }
        }
        fresh.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
    }
    let merged = if existing.is_empty() {
        fresh
    } else if let Some(first) = fresh.first().and_then(|m| m.id.parse::<i64>().ok()) {
        let (pending, older): (Vec<MessageVm>, Vec<MessageVm>) = existing.into_iter().partition(|m| m.pending);
        let mut merged: Vec<MessageVm> = older.into_iter().filter(|m| m.id.parse::<i64>().is_ok_and(|v| v < first)).collect();
        merged.extend(fresh);
        merged.extend(pending);
        merged
    } else if !fresh.is_empty() {
        fresh
    } else {
        existing
    };
    conv.history = History::Known(merged);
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
    if format!("{e:#}").contains("AclCheckFailed") {
        return "This chat is no longer available to you: the meeting was another organization's and has ended. Messages from while you were in it are shown."
            .to_owned();
    }
    format!("Failed to load messages: {}", crate::status::short(e))
}
