//! Draft feed polling and composer placement. Only an explicit Insert or Tab places a draft.

mod attachments;
mod new_chat;
pub mod edits;
pub mod reactions;
#[cfg(test)]
mod attachment_tests;
#[cfg(test)]
mod hint_tests;
#[cfg(test)]
mod reaction_tests;
mod sent;
#[cfg(test)]
mod sent_tests;
mod submission;
#[cfg(test)]
mod submission_tests;
mod view;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use rune::{TextEdit, Tx};
use teams_core::draft_feed::{Failure, Fetched, Outcome, Source, Told};
use teams_model::composer::ReplyTo;
use teams_model::suggested::{DraftFile, Feed, SuggestedDraft};
use teams_model::{DraftRowVm, SideRow};

use super::{Context, Staged};
use attachments::with_picture_tokens;
use crate::services::Cache;
use crate::state::{Model, Pane, Teams};

pub use submission::Submission;
pub use view::{card, hint, settings};

const IN_BOX: &str = "suggested-in-box.json";
const PLACED: &str = "suggested-placed.json";
const INTERVAL: Duration = Duration::from_secs(10);
/// How long before a box's draft's files are asked for again after they
/// could not be had.
const FILES_RETRY: f64 = 15.0;

#[derive(Default)]
pub struct Suggested {
    pub feed: Option<Feed>,
    pub source: Option<Source>,
    problem: Option<String>,
    /// Last successful poll in local time, including an unchanged list.
    answered: Option<chrono::NaiveDateTime>,
    etag: Option<String>,
    initialized: bool,
    asking: bool,
    next: f64,
    sent: sent::SentDrafts,
    directory: new_chat::Directory,
    lookup: Option<std::sync::Arc<str>>,
    restored: HashMap<String, [u8; 32]>,
    settled: HashSet<String>,
    applying: HashSet<String>,
    hushed: HashSet<String>,
    pub(super) in_box: HashMap<String, String>,
    placed: HashMap<String, String>,
    displaced: HashMap<String, String>,
    changes: HashMap<String, Change>,
    /// The draft whose files this run put in each conversation's box, and
    /// which files: what [`Teams::keep_suggestion_files`] holds against
    /// the feed's. Kept in memory alone, as staged files are: after a
    /// restart a box holds its draft's words and none of its files.
    staged_files: HashMap<String, (String, Vec<DraftFile>)>,
    /// The files of a box's draft that could not be had, and when: asked
    /// for again after [`FILES_RETRY`], said once.
    files_refused: HashMap<String, (String, Vec<DraftFile>, f64)>,
    /// Streamer mode as the sidebar's rows were last made: they say
    /// nothing of a draft's words while it is on.
    hidden: bool,
}

#[derive(Clone)]
enum Change {
    Updated(Box<SuggestedDraft>),
    Withdrawn { reply_to: Option<String> },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Insert {
    draft: SuggestedDraft,
    conversation: String,
    target: String,
}

#[derive(Clone)]
struct ReplyTarget {
    pane: Pane,
    reply: Option<ReplyTo>,
}

type Files = Vec<(DraftFile, Vec<u8>)>;

async fn report(source: Source, id: String, outcome: Outcome, told: Told) -> Result<(), Failure> {
    let result = source.report(&id, outcome, &told).await;
    // Transport errors can contain the private feed URL.
    match &result {
        Ok(()) => log::info!("draft feed accepted {outcome:?}"),
        Err(Failure::Refused(code) | Failure::Status(code)) => log::warn!("draft feed rejected {outcome:?} (HTTP {code})"),
        Err(_) => log::warn!("could not deliver {outcome:?} to the draft feed"),
    }
    result
}

impl Suggested {
    /// The last accepted list's validator for the next conditional request.
    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }

    pub fn load(cache: &Cache) -> Self {
        Self {
            in_box: cache.load(IN_BOX).unwrap_or_default(),
            placed: cache.load(PLACED).unwrap_or_default(),
            sent: sent::SentDrafts::load(cache),
            restored: cache.load(new_chat::TARGETS).unwrap_or_default(),
            ..Self::default()
        }
    }

    fn available(&self, id: &str) -> bool {
        !self.settled.contains(id) && !self.applying.contains(id)
    }

    pub(crate) fn waiting_drafts(&self) -> impl Iterator<Item = &SuggestedDraft> {
        self.feed.iter().flat_map(|feed| &feed.drafts).filter(|draft| {
            self.available(&draft.id) && !self.in_box.values().any(|placed| placed == &draft.id)
        })
    }

    fn find(&self, id: &str) -> Option<&SuggestedDraft> {
        self.feed
            .as_ref()?
            .drafts
            .iter()
            .find(|draft| draft.id == id && !self.settled.contains(id))
    }

    fn waiting<'a>(&'a self, conversation: &'a str) -> impl Iterator<Item = &'a SuggestedDraft> {
        self.waiting_drafts().filter(move |draft| draft.is_for(conversation))
    }

    /// In a team's list an inserted suggestion has its own composer row.
    /// Home and Activity keep the full feed, grouped by conversation.
    fn listed_drafts<'a>(&'a self, feed: &'a Feed, model: &'a Model) -> impl Iterator<Item = &'a SuggestedDraft> {
        let team = model.sidebar.shown_team(&model.prefs).is_some();
        feed.drafts.iter().filter(|draft| self.available(&draft.id)).filter(move |draft| {
            !team || !self.in_box.iter().any(|(conv, id)| {
                *id == draft.id && draft.is_for(conv) && model.compose.drafts.get(conv).is_some()
            })
        })
    }

    pub(crate) fn sidebar_rows(&self, model: &Model) -> Vec<SideRow> {
        let sidebar = &model.sidebar;
        let team = sidebar.shown_team(&model.prefs);
        let mut rows: Vec<DraftRowVm> = Vec::new();
        if let Some(team) = team {
            for conversation in model.compose.drafts.conversations() {
                let thread = conversation.split_once(";messageid=");
                let parent = thread.map_or(conversation, |(channel, _)| channel);
                let Some(channel) = team.channels.iter().find(|c| c.id == parent) else { continue };
                rows.push(DraftRowVm {
                    conversation: conversation.to_owned(),
                    unsent: true,
                    chat: Some(channel.clone()),
                    line: if thread.is_some() { "Unsent reply" } else { "Unsent post" }.into(),
                    reply: thread.is_some(),
                    count: 1,
                });
            }
            rows.sort_by(|a, b| a.conversation.cmp(&b.conversation));
        }
        if let Some(feed) = &self.feed {
            self.add_suggestions(feed, model, &mut rows);
        }
        if rows.is_empty() {
            return Vec::new();
        }
        let expanded = sidebar.expanded.get("__drafts").copied().unwrap_or(true);
        let mut items = vec![SideRow::Section { key: "__drafts".into(), label: "Drafts".into(), expanded }];
        if expanded {
            items.extend(rows.into_iter().map(SideRow::Draft));
        }
        if team.is_some() {
            items.push(SideRow::Section { key: "__channels".into(), label: "Channels".into(), expanded: true });
        }
        items
    }

    fn add_suggestions(&self, feed: &Feed, model: &Model, rows: &mut Vec<DraftRowVm>) {
        let sidebar = &model.sidebar;
        let team = sidebar.shown_team(&model.prefs);
        let mut add = |conversation: &str, line: String, reply| {
            if team.is_some_and(|team| !team.channels.iter().any(|c| c.id == conversation)) {
                return;
            }
            if let Some(row) = rows.iter_mut().find(|row| !row.unsent && row.conversation == conversation) {
                row.count += 1;
            } else {
                rows.push(DraftRowVm {
                    conversation: conversation.to_owned(),
                    unsent: false,
                    chat: sidebar.find(conversation).cloned().or_else(|| self.recipient_preview(model, conversation)),
                    line,
                    reply,
                    count: 1,
                });
            }
        };
        for draft in self.listed_drafts(feed, model) {
            add(&draft.conversation, if self.hidden { "Suggested message".into() } else { draft.summary() }, draft.reply_to.is_some());
        }
        for edit in feed.edits.iter().filter(|edit| !self.settled.contains(&edit.id)) {
            add(&edit.conversation, if self.hidden { "Suggested edit".into() } else { format!("Edit: {}", edit.summary()) }, false);
        }
        for item in feed.reactions.iter().filter(|item| !self.settled.contains(&item.id)) {
            let line = if self.hidden { "Suggested reaction".to_owned() } else { reactions::sidebar_line(item) };
            add(&item.conversation, line, false);
        }
    }
}

impl Teams {
    pub fn poll_draft_feed(&mut self, tx: &mut Tx) -> bool {
        let now = self.ui.clock.now();
        if self.svc.online() && self.m.win() == crate::host::Win::Main {
            let mut model = self.m.write();
            let suggested = &mut model.compose.suggested;
            if !suggested.initialized {
                suggested.source = if self.svc.canary().is_some() { canary_feed() } else { Source::load() };
                suggested.initialized = true;
            }
            if let Some(source) = suggested.source.clone() {
                if !suggested.asking && now >= suggested.next {
                    suggested.asking = true;
                    suggested.next = now + INTERVAL.as_secs_f64();
                    let etag = suggested.etag.clone();
                    drop(model);
                    self.ask_draft_feed(source, etag);
                } else if !suggested.asking {
                    tx.wake_after(Duration::from_secs_f64((suggested.next - now).max(0.0)));
                }
            }
        }
        let mut changed = self.retire_late_edits();
        // Streamer mode turned on or off: the sidebar's Drafts rows are
        // made again, with or without their drafts' words.
        let hidden = self.m.read().prefs.streamer_mode;
        let was = self.m.read().compose.suggested.hidden;
        if was != hidden {
            self.m.write().compose.suggested.hidden = hidden;
            self.refresh_sidebar();
            changed = true;
        }
        for pane in Pane::ALL {
            changed |= self.settle_draft_reply(pane);
            changed |= self.keep_suggestion_files(pane, now);
            changed |= self.expire_draft_feedback(pane, now, tx);
        }
        changed
    }

    fn ask_draft_feed(&self, source: Source, etag: Option<String>) {
        let request = source.clone();
        self.svc.spawn(
            move |_| async move { request.fetch(etag.as_deref()).await },
            move |s, response, tx| s.on_draft_feed(&source, response, tx),
        );
    }

    /// Apply a poll result only if the reader still uses this feed.
    pub fn on_draft_feed(&mut self, source: &Source, response: Result<Fetched, Failure>, tx: &mut Tx) -> bool {
        let mut model = self.m.write();
        let suggested = &mut model.compose.suggested;
        if suggested.source.as_ref() != Some(source) {
            return false;
        }
        suggested.asking = false;
        let now = self.ui.clock.now();
        tx.wake_after(Duration::from_secs_f64((suggested.next - now).max(0.0)));
        let read = match response {
            Ok(Fetched::Unchanged) => Ok(None),
            Ok(Fetched::Body { body, etag }) => Feed::parse(&body).map(|feed| Some((feed, etag))).map_err(|e| e.to_string()),
            Err(error) => Err(error.to_string()),
        };
        match read {
            Ok(list) => {
                suggested.problem = None;
                suggested.answered = Some(self.ui.cal.wall.now(now));
                let feed = list.map(|(feed, etag)| {
                    suggested.etag = etag;
                    feed
                });
                drop(model);
                if let Some(feed) = feed {
                    let parked_ids = self.svc.accounts.slot_ids();
                    if !parked_ids.is_empty() {
                        for id in parked_ids {
                            let copy = feed.clone();
                            self.with_account_slot(&id, tx, |s, _| {
                                s.receive_draft_feed(copy);
                                false
                            });
                        }
                    }
                    self.receive_draft_feed(feed);
                }
                self.refresh_draft_recipients(now);
            }
            Err(problem) => suggested.problem = Some(problem),
        }
        true
    }

    pub fn receive_draft_feed(&mut self, mut feed: Feed) {
        // Filter account-scoped items to the mounted account; untagged items
        // apply to the primary account (or sole account when single-account).
        {
            let mounted_id = self
                .svc
                .accounts
                .in_background_for
                .clone()
                .unwrap_or_else(|| self.svc.accounts.active_id.clone());
            let model = self.m.read();
            let multi = model.accounts.has_multiple();
            let acct = model.accounts.by_id(&mounted_id).or_else(|| model.accounts.active());
            let is_primary = acct.map(|a| a.is_primary).unwrap_or(true);
            let tenant = model.tenant.clone();
            let org = acct.map(|a| a.org.clone()).unwrap_or_default();
            let email = acct.map(|a| a.email.clone()).unwrap_or_default();
            let keep = |selector: Option<&str>| match selector {
                Some(sel) => teams_model::suggested::matches_account(Some(sel), &mounted_id, &tenant, &org, &email),
                None => !multi || is_primary,
            };
            feed.drafts.retain(|d| keep(d.account.as_deref()));
            feed.edits.retain(|e| keep(e.account.as_deref()));
            feed.reactions.retain(|r| keep(r.account.as_deref()));
        }
        {
            let model = self.m.read();
            model.compose.suggested.restore_targets(&model.me.id, &mut feed);
        }
        let in_box = self.m.read().compose.suggested.in_box.clone();
        for (conversation, id) in in_box {
            // The outgoing message owns these words and files until delivery.
            if self.m.read().compose.suggested.applying.contains(&id) {
                continue;
            }
            if feed.unreadable.contains(&id) {
                log::warn!("draft feed: the entry of the draft {id} in the box could not be read, so the box keeps it as it is");
                continue;
            }
            let new = feed.drafts.iter().find(|draft| draft.id == id && draft.is_for(&conversation));
            self.reconcile_draft(&conversation, &id, new);
        }
        self.m.write().compose.suggested.feed = Some(feed);
        self.refresh_sidebar();
        // Removing only pictures can change tokens even when the draft's
        // wording did not change or the reader is deciding what to keep.
        self.persist_drafts();
        self.persist_suggested();
    }

    fn reconcile_draft(&mut self, conversation: &str, id: &str, draft: Option<&SuggestedDraft>) {
        // A withdrawn or expired draft has no entry for the file poller
        // to reconcile. Drop its files even if the reader edited the text.
        let removed = match draft {
            None => true,
            Some(draft) => draft.attachments.is_empty()
                && self.m.read().compose.suggested.staged_files.get(conversation).is_some_and(|(_, files)| !files.is_empty()),
        };
        if removed {
            self.unstage_suggestion(conversation, id);
        }
        let pane = Pane::ALL
            .into_iter()
            .find(|pane| self.open_id(*pane).as_deref() == Some(conversation) && !self.composer(*pane).editing());
        let (placed, saved, already_listed, reply_to) = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            (
                inbox.placed.get(id).cloned(),
                model.compose.drafts.get(conversation).unwrap_or_default().to_owned(),
                inbox.feed.is_some(),
                inbox.find(id).and_then(|draft| draft.reply_to.clone()),
            )
        };
        let words = pane.map(|pane| self.composer(pane).edit.text.clone()).unwrap_or(saved);
        let previous = placed.as_deref().map(str::trim).filter(|text| !text.is_empty());
        if draft.is_none() && !already_listed && previous.is_none() {
            return;
        }
        if let (Some(draft), Some(previous)) = (draft, previous)
            && draft.text.trim() == previous
        {
            return;
        }
        let replacement = match (draft, previous) {
            (Some(draft), Some(previous)) => draft.swapped_into(&words, previous),
            (None, Some(previous)) if words.contains(previous) => Some(words.replacen(previous, "", 1).trim().to_owned()),
            (None, _) if words.trim().is_empty() => Some(String::new()),
            _ => None,
        };
        let Some(replacement) = replacement else {
            let change = draft.cloned().map_or(Change::Withdrawn { reply_to }, |d| Change::Updated(Box::new(d)));
            self.m.write().compose.suggested.changes.insert(conversation.to_owned(), change);
            return;
        };
        let name = self.m.read().sidebar.title_of(conversation).unwrap_or("this chat").to_owned();
        if let Some(pane) = pane {
            let composer = self.composer_mut(pane);
            composer.replace_text(&replacement);
            if draft.is_none() {
                clear_suggestion_reply(composer, reply_to.as_deref());
            }
            self.restyle_composer(pane);
        }
        {
            let mut model = self.m.write();
            model.compose.drafts.note(conversation, &replacement);
            if draft.is_none() && model.compose.draft_replies.get(conversation).is_some_and(|reply| Some(reply.id.as_str()) == reply_to.as_deref()) {
                model.compose.note_reply(conversation, None);
            }
            let inbox = &mut model.compose.suggested;
            inbox.changes.remove(conversation);
            if let Some(draft) = draft {
                inbox.placed.insert(id.to_owned(), draft.text.trim().to_owned());
            } else {
                inbox.placed.remove(id);
                inbox.in_box.remove(conversation);
            }
        }
        let change = if draft.is_some() { "updated" } else { "withdrawn" };
        self.notify_private(format!("A draft for {name} was {change}."), format!("A draft was {change}."));
    }

    fn persist_suggested(&mut self) {
        if !self.svc.live() {
            return;
        }
        let (targets, placed, in_box) = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            (inbox.placed_targets(&model.me.id), inbox.placed.clone(), inbox.in_box.clone())
        };
        let save = move |cache: &mut crate::Cache| {
            if let Err(error) = cache.save(new_chat::TARGETS, &targets) {
                log::warn!("could not save draft recipients: {error}");
            }
            for (file, entries) in [(PLACED, &placed), (IN_BOX, &in_box)] {
                if let Err(error) = cache.save(file, entries) {
                    log::warn!("could not save {file}: {error}");
                }
            }
        };
        if matches!(self.svc.cache, crate::Cache::Disk(_))
            && let Some(writer) = self.svc.writer()
        {
            let mut cache = self.svc.cache.clone();
            writer.submit(move || save(&mut cache));
        } else {
            save(&mut self.svc.cache);
        }
    }

    /// The drafts for `pane`'s chat as its banner lists them: those
    /// waiting and, where another waits beside it, the one in the box (so
    /// it can be told from the rest and swapped for one of them), in the
    /// order of the messages they answer, oldest first, then those that
    /// answer none. The order to send them in: Augie, 2026-12-10, "the
    /// oldest message should get a reply first".
    pub(super) fn suggestion_list(&self, pane: Pane) -> Vec<SuggestedDraft> {
        let model = self.m.read();
        let Some(conversation) = model.open_id(pane) else { return Vec::new() };
        let inbox = &model.compose.suggested;
        let mut drafts: Vec<SuggestedDraft> = inbox.waiting(conversation).cloned().collect();
        if !drafts.is_empty()
            && let Some(id) = inbox.in_box.get(conversation)
            && !inbox.applying.contains(id)
            && let Some(draft) = inbox.find(id).filter(|draft| draft.is_for(conversation))
        {
            drafts.push(draft.clone());
        }
        // On wide screens the channel and its thread share the same
        // sample draft. Keep the reply beside the post it answers.
        #[cfg(target_arch = "wasm32")]
        if pane == Pane::Main && let Some(thread) = model.open_id(Pane::Thread) {
            drafts.retain(|draft| !draft.is_for(thread));
        }
        drafts.sort_by_key(|draft| (draft.reply_to.is_none(), draft.reply_to.as_deref().and_then(|id| id.parse::<u64>().ok()).unwrap_or(u64::MAX)));
        drafts
    }

    fn suggested_hint(&self, pane: Pane) -> Option<SuggestedDraft> {
        let composer = self.composer(pane);
        if composer.has_content()
            || composer.context != Context::New
            || composer.sending.is_some()
            || composer.pending_suggestion.is_some()
            || composer.fetching_suggestion.is_some()
        {
            return None;
        }
        let model = self.m.read();
        // No draft's words are offered while the screen is being shown to
        // others (the GPUI app's hint gives way to its smudge).
        if model.prefs.streamer_mode {
            return None;
        }
        let conversation = model.open_id(pane)?;
        let inbox = &model.compose.suggested;
        let drafts = inbox.waiting(conversation);
        #[cfg(target_arch = "wasm32")]
        let drafts = drafts.filter(|draft| pane != Pane::Main || !model.open_id(Pane::Thread).is_some_and(|thread| draft.is_for(thread)));
        let mut candidates = drafts;
        let first = candidates.next()?;
        (candidates.next().is_none() && !inbox.hushed.contains(&first.id)).then(|| first.clone())
    }

    pub(super) fn accept_suggested_hint(&mut self, pane: Pane) -> bool {
        let Some(draft) = self.suggested_hint(pane) else { return false };
        self.insert_suggestion(pane, &draft.id);
        true
    }

    pub(super) fn hush_suggestion(&mut self, pane: Pane) -> bool {
        if !self.composer(pane).suggestions_folded && self.suggestion_list(pane).len() > 1 {
            self.composer_mut(pane).suggestions_folded = true;
            return true;
        }
        let Some(draft) = self.suggested_hint(pane) else { return false };
        self.m.write().compose.suggested.hushed.insert(draft.id);
        true
    }

    pub fn insert_suggestion(&mut self, pane: Pane, id: &str) {
        let Some(conversation) = self.open_id(pane) else { return };
        let Some(draft) = self
            .m
            .read()
            .compose
            .suggested
            .find(id)
            .filter(|draft| draft.is_for(&conversation))
            .cloned()
        else {
            return;
        };
        let composer = self.composer(pane);
        if matches!(composer.context, Context::Edit(_))
            || composer.sending.is_some()
            || composer.fetching_suggestion.is_some()
            || composer.pending_suggestion.is_some()
        {
            return;
        }
        if let Some(target) = &draft.reply_to {
            if let Some(message) = self.message_in(pane, target) {
                let into = self.suggestion_target(pane, &message);
                self.load_suggestion_files(into, draft);
                return;
            }
            if composer.unreached_suggestion.as_deref() != Some(id) {
                self.jump_to_message(pane, target);
                self.composer_mut(pane).pending_suggestion = Some(Insert {
                    target: target.clone(),
                    conversation,
                    draft,
                });
                return;
            }
        }
        self.load_suggestion_files(ReplyTarget { pane, reply: None }, draft);
    }

    fn suggestion_target(&mut self, pane: Pane, message: &teams_model::MessageVm) -> ReplyTarget {
        if pane == Pane::Main && message.thread_root.is_some() {
            self.open_thread(message.thread_root.as_deref().unwrap_or(&message.id));
            return ReplyTarget {
                pane: Pane::Thread,
                reply: None,
            };
        }
        let model = self.m.read();
        ReplyTarget {
            pane,
            reply: Some(ReplyTo::to(message, (&model.me.id, &model.me.name))),
        }
    }

    fn settle_draft_reply(&mut self, pane: Pane) -> bool {
        let Some(pending) = self.composer(pane).pending_suggestion.clone() else {
            return false;
        };
        if self.open_id(pane).as_deref() != Some(&pending.conversation)
            || self.composer(pane).editing()
            || self.m.read().compose.suggested.find(&pending.draft.id) != Some(&pending.draft)
        {
            self.composer_mut(pane).pending_suggestion = None;
            return true;
        }
        if let Some(message) = self.message_in(pane, &pending.target) {
            self.composer_mut(pane).pending_suggestion = None;
            let into = self.suggestion_target(pane, &message);
            self.load_suggestion_files(into, pending.draft);
            true
        } else if !self.jumping(pane) {
            self.composer_mut(pane).pending_suggestion = None;
            self.composer_mut(pane).unreached_suggestion = Some(pending.draft.id);
            self.show_toast(
                pane,
                "Could not load the message this draft replies to. Choose Insert again to write a new message.".into(),
                None,
            );
            true
        } else {
            false
        }
    }

    fn load_suggestion_files(&mut self, target: ReplyTarget, draft: SuggestedDraft) {
        let pane = target.pane;
        if self.open_id(pane).is_none() {
            return;
        }
        // Place the draft text immediately so clicking Tab or Insert swaps
        // without waiting on attachment downloads. When attachments are
        // present, leave them owed (blocking Send) and fetch in the background.
        let owed = !draft.attachments.is_empty();
        self.place_suggestion(target, &draft, Vec::new());
        if owed {
            let now = self.ui.clock.now();
            self.keep_suggestion_files(pane, now);
        }
    }

    /// The draft in `pane`'s box whose files the box does not have as the
    /// feed lists them: none staged (the app was started again, and
    /// staged files are kept in memory alone; or the feed gave the draft
    /// its files after it had gone in), or others than the feed's now.
    #[doc(hidden)]
    pub fn suggestion_files_owed(&self, pane: Pane) -> Option<SuggestedDraft> {
        let conversation = self.open_id(pane)?;
        let composer = self.composer(pane);
        if composer.sending.is_some()
            || composer.fetching_suggestion.is_some()
            || composer.pending_suggestion.is_some()
            || matches!(composer.context, Context::Edit(_))
        {
            return None;
        }
        let model = self.m.read();
        let inbox = &model.compose.suggested;
        // (A change already put to the reader waits on their answer.)
        if inbox.changes.contains_key(&conversation) {
            return None;
        }
        let id = inbox.in_box.get(&conversation)?;
        let draft = inbox.find(id).filter(|draft| draft.is_for(&conversation))?;
        match inbox.staged_files.get(&conversation) {
            Some((held, files)) if held == id && *files == draft.attachments => None,
            None if draft.attachments.is_empty() => None,
            _ => Some(draft.clone()),
        }
    }

    /// Keep the files of the draft in `pane`'s box in step with the feed:
    /// what [`Self::suggestion_files_owed`] names is fetched and put in
    /// ([`Self::settle_suggestion_files`]). Before 2026-12-11 a draft's
    /// files were fetched at Insert alone: a draft given its pictures a
    /// minute after it had gone in kept none (Augie: "seems like the
    /// images aren't attached that I asked for"), and after a restart the
    /// box had its `[image N]` words and no pictures, which a send would
    /// have posted as those words. Whether anything changed.
    fn keep_suggestion_files(&mut self, pane: Pane, now: f64) -> bool {
        let Some(draft) = self.suggestion_files_owed(pane) else { return false };
        let Some(conversation) = self.open_id(pane) else { return false };
        let waiting = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            inbox.files_refused.get(&conversation).is_some_and(|(id, files, at)| *id == draft.id && *files == draft.attachments && now - at < FILES_RETRY)
        };
        if waiting {
            return false;
        }
        if draft.attachments.is_empty() {
            self.settle_suggestion_files(pane, &draft, Vec::new());
            return true;
        }
        let Some(source) = self.m.read().compose.suggested.source.clone() else { return false };
        let files = draft.attachments.clone();
        self.composer_mut(pane).fetching_suggestion = Some(draft.id.clone());
        let asked_of = conversation.clone();
        let refused = (draft.id.clone(), draft.attachments.clone(), now);
        let started = self.svc.spawn(
            move |_| async move {
                let mut fetched = Vec::with_capacity(files.len());
                for file in files {
                    let bytes = source.file(&file.url).await.map_err(|error| format!("{}: {error}", file.name))?;
                    fetched.push((file, bytes));
                }
                Ok::<_, String>(fetched)
            },
            move |s, result, _| {
                if s.open_id(pane).as_deref() != Some(&asked_of) || s.composer(pane).fetching_suggestion.as_deref() != Some(&draft.id) {
                    return false;
                }
                s.composer_mut(pane).fetching_suggestion = None;
                if s.m.read().compose.suggested.find(&draft.id) != Some(&draft) {
                    return true;
                }
                match result {
                    Ok(files) => s.settle_suggestion_files(pane, &draft, files),
                    Err(error) => {
                        log::warn!("draft {}: its files were not had: {error}", draft.id);
                        let at = s.ui.clock.now();
                        let first = s.m.write().compose.suggested.files_refused.insert(asked_of.clone(), (draft.id.clone(), draft.attachments.clone(), at)).is_none();
                        if first {
                            s.show_toast(pane, format!("The draft's attachments are not in your message yet: they could not be fetched ({error}). Trying again."),
                                Some("The draft’s attachments could not be fetched. Retrying automatically."));
                        }
                    }
                }
                true
            },
        );
        if !started {
            // Offline: asked again later, with nothing said.
            self.composer_mut(pane).fetching_suggestion = None;
            self.m.write().compose.suggested.files_refused.insert(conversation, refused);
        }
        started
    }

    /// `files` are the feed's for the draft in `pane`'s box, which did not
    /// have them:
    /// - none of the draft's were staged and the box's words still have a
    ///   token for each picture with no picture behind it (the app was
    ///   started again): the pictures go behind their tokens, the words
    ///   left as they are;
    /// - none were staged and the words name none (the feed gave the
    ///   draft its files after it went in): each picture is set after the
    ///   words, as Insert sets them;
    /// - others were staged and the box is as the draft was put: the
    ///   draft goes in afresh with these;
    /// - anything else is the reader's own work: the line over the box
    ///   says the draft was updated and offers Replace.
    #[doc(hidden)]
    pub fn settle_suggestion_files(&mut self, pane: Pane, draft: &SuggestedDraft, files: Files) {
        let Some(conversation) = self.open_id(pane) else { return };
        // The box is another message's while it is edited: they stay owed,
        // and are asked for again once it is the draft's.
        if self.composer(pane).editing() {
            return;
        }
        let (staged, placed) = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            if inbox.in_box.get(&conversation) != Some(&draft.id) || inbox.find(&draft.id) != Some(draft) {
                return;
            }
            (inbox.staged_files.contains_key(&conversation), inbox.placed.get(&draft.id).cloned().unwrap_or_default())
        };
        let composer = self.composer(pane);
        let words = composer.edit.text.clone();
        let staged_pictures = composer.staged.images.len();
        let pictures = files.iter().filter(|(file, _)| file.is_picture()).count();
        // The tokens the words have, counted from the first.
        let tokens = (1..).take_while(|n| words.contains(&teams_core::util::image_token(*n))).count();
        let orphans = tokens.saturating_sub(staged_pictures);
        enum Way {
            Behind,
            After,
            Afresh,
            Ask,
        }
        let way = match staged {
            false if pictures > 0 && orphans == pictures => Way::Behind,
            false if orphans == 0 => Way::After,
            true if words.trim() == with_picture_tokens(&placed, staged_pictures) => Way::Afresh,
            _ => Way::Ask,
        };
        match way {
            Way::Ask => {
                self.m.write().compose.suggested.changes.insert(conversation, Change::Updated(Box::new(draft.clone())));
                return;
            }
            Way::Afresh => {
                self.unstage_suggestion(&conversation, &draft.id);
            }
            Way::Behind | Way::After => {}
        }
        let text = (!matches!(way, Way::Behind) && pictures > 0).then(|| self.composer(pane).edit.text.trim_end().to_owned());
        let given = self.stage_suggestion_files(pane, &draft.id, files, text);
        {
            let mut model = self.m.write();
            let inbox = &mut model.compose.suggested;
            if given.len() == draft.attachments.len() {
                inbox.staged_files.insert(conversation.clone(), (draft.id.clone(), given));
            } else {
                inbox.staged_files.remove(&conversation);
            }
            inbox.files_refused.remove(&conversation);
        }
        self.composer_changed(pane);
        self.show_staged(pane);
    }

    /// The feed's files for the draft in `pane`'s box, their bytes given:
    /// the tests' way in, with no feed to fetch from.
    #[doc(hidden)]
    pub fn give_suggestion_files(&mut self, pane: Pane, files: Vec<Vec<u8>>) {
        let Some(draft) = self.suggestion_files_owed(pane) else { return };
        let files = draft.attachments.iter().cloned().zip(files).collect();
        self.settle_suggestion_files(pane, &draft, files);
    }

    /// What a restart loses of `pane`'s box: the files staged in it, which
    /// are kept in memory alone. Its words and its draft are kept on disk.
    #[doc(hidden)]
    pub fn forget_staged_as_a_restart_does(&mut self, pane: Pane) {
        let Some(conversation) = self.open_id(pane) else { return };
        self.composer_mut(pane).staged = Staged::default();
        self.m.write().compose.suggested.staged_files.remove(&conversation);
        self.show_staged(pane);
    }

    /// Put draft `id` in `pane`'s box with `files` as its attachments' bytes,
    /// in the feed's order, as the fetch's answer does: the tests' way in
    /// with no feed to fetch from.
    #[doc(hidden)]
    pub fn insert_suggestion_with_files(&mut self, pane: Pane, id: &str, files: Vec<Vec<u8>>) {
        let Some(draft) = self.m.read().compose.suggested.find(id).cloned() else { return };
        let files = draft.attachments.iter().cloned().zip(files).collect();
        self.place_suggestion(ReplyTarget { pane, reply: None }, &draft, files);
    }

    fn place_suggestion(&mut self, target: ReplyTarget, draft: &SuggestedDraft, files: Files) {
        let pane = target.pane;
        let Some(conversation) = self.open_id(pane) else { return };
        let composer = self.composer(pane);
        if composer.sending.is_some() || matches!(composer.context, Context::Edit(_)) {
            self.show_toast(pane, "Finish the current edit or send before inserting the draft.".into(), None);
            return;
        }
        let held = self.m.read().compose.suggested.in_box.get(&conversation).cloned();
        if let Some(id) = held {
            self.unstage_suggestion(&conversation, &id);
        }
        let composer = self.composer(pane);
        // Another draft in the box, as it was put there: this one takes
        // its place (pressing through the drafts of a chat swaps them);
        // anything typed stays, and the draft goes after it.
        let swapped = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            inbox
                .in_box
                .get(&conversation)
                .filter(|held| *held != &draft.id)
                .and_then(|held| Some((inbox.placed.get(held)?.clone(), inbox.find(held).and_then(|held| held.reply_to.clone()))))
                .filter(|(words, _)| composer.edit.text.trim() == words.trim())
        };
        let previous = if swapped.is_some() { "" } else { composer.edit.text.trim_end() };
        let words = if previous.is_empty() {
            draft.text.trim().to_owned()
        } else {
            format!("{previous}\n\n{}", draft.text.trim())
        };
        let given = self.stage_suggestion_files(pane, &draft.id, files, Some(words));
        let composer = self.composer_mut(pane);
        if let Some((_, reply_to)) = &swapped {
            clear_suggestion_reply(composer, reply_to.as_deref());
        }
        if let Some(reply) = target.reply {
            composer.context = Context::Reply(reply);
        }
        composer.suggestions_folded = true;
        composer.previewed_suggestion = None;
        composer.unreached_suggestion = None;
        {
            let mut model = self.m.write();
            let inbox = &mut model.compose.suggested;
            inbox.in_box.insert(conversation.clone(), draft.id.clone());
            inbox.placed.insert(draft.id.clone(), draft.text.trim().to_owned());
            inbox.displaced.remove(&conversation);
            inbox.changes.remove(&conversation);
            if given.len() == draft.attachments.len() {
                inbox.staged_files.insert(conversation.clone(), (draft.id.clone(), given));
            } else {
                inbox.staged_files.remove(&conversation);
            }
            inbox.files_refused.remove(&conversation);
        }
        let already_listed = self.m.read().compose.drafts.get(&conversation).is_some();
        self.note_named_mentions(pane, &draft.text);
        self.focus_composer(pane);
        self.composer_changed(pane);
        // A new composer row already refreshed the list. Appending or
        // swapping a suggestion also changes which feed items remain.
        if already_listed {
            self.refresh_team_drafts();
        }
        self.show_staged(pane);
        self.persist_suggested();
    }

    fn acknowledge_suggestion_change(&mut self, pane: Pane, replace: bool) {
        if self.composer(pane).editing() {
            return;
        }
        let Some(conversation) = self.open_id(pane) else { return };
        let change = self.m.write().compose.suggested.changes.remove(&conversation);
        match (change, replace) {
            (Some(Change::Updated(draft)), true) => {
                let draft = *draft;
                self.unstage_suggestion(&conversation, &draft.id);
                // Accept the new words now. The regular poll fetches any new
                // attachments, including retries, just as after a restart.
                let composer = self.composer_mut(pane);
                let words = draft.text.trim();
                composer.replace_text(&with_picture_tokens(words, composer.staged.images.len()));
                self.m.write().compose.suggested.placed.insert(draft.id, words.to_owned());
                self.note_named_mentions(pane, words);
                self.focus_composer(pane);
            }
            (Some(Change::Withdrawn { reply_to }), clear) => {
                if clear {
                    let composer = self.composer_mut(pane);
                    composer.replace_text(&with_picture_tokens("", composer.staged.images.len()));
                    clear_suggestion_reply(composer, reply_to.as_deref());
                }
                let mut model = self.m.write();
                let inbox = &mut model.compose.suggested;
                if let Some(id) = inbox.in_box.remove(&conversation) {
                    inbox.placed.remove(&id);
                }
            }
            (Some(Change::Updated(draft)), false) => {
                let mut model = self.m.write();
                let inbox = &mut model.compose.suggested;
                inbox.staged_files.insert(conversation.clone(), (draft.id.clone(), draft.attachments.clone()));
                inbox.placed.insert(draft.id, draft.text);
            }
            _ => {}
        }
        self.composer_changed(pane);
        self.persist_suggested();
    }

    pub(super) fn suggestion_words_changed(&mut self, pane: Pane, conversation: &str) {
        let composer = self.composer(pane);
        if composer.sending.is_some() || matches!(composer.context, Context::Edit(_)) {
            return;
        }
        let text_empty = composer.text().is_empty();
        let in_box_id = self.m.read().compose.suggested.in_box.get(conversation).cloned();
        let empty = match &in_box_id {
            Some(id) => text_empty && !composer.staged.has_draft(id),
            None => text_empty,
        };
        let needed = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            if empty {
                in_box_id.is_some()
            } else {
                inbox.displaced.contains_key(conversation)
            }
        };
        if !needed {
            return;
        }
        let words_in_box = self.composer(pane).text().to_owned();
        let mut model = self.m.write();
        let inbox = &mut model.compose.suggested;
        if empty {
            if let Some(id) = inbox.in_box.remove(conversation) {
                inbox.changes.remove(conversation);
                let reply_to = inbox.find(&id).and_then(|draft| draft.reply_to.clone());
                inbox.displaced.insert(conversation.to_owned(), id.clone());
                drop(model);
                self.unstage_suggestion(conversation, &id);
                clear_suggestion_reply(self.composer_mut(pane), reply_to.as_deref());
                self.persist_suggested();
            }
        } else if let Some(id) = inbox.displaced.get(conversation).cloned()
            && inbox.placed.get(&id).is_some_and(|words| words_in_box.contains(words))
            && let Some(draft) = inbox.find(&id)
        {
            let reply_to = draft.reply_to.clone();
            let reply = reply_to.as_deref().and_then(|target| {
                model.panes[pane.ix()].conv.as_ref()?.messages().iter().find(|message| message.id == target)
            }).map(|message| ReplyTo::to(message, (&model.me.id, &model.me.name)));
            let inbox = &mut model.compose.suggested;
            inbox.displaced.remove(conversation);
            inbox.in_box.insert(conversation.to_owned(), id);
            drop(model);
            if let Some(reply) = reply && matches!(self.composer(pane).context, Context::New) {
                self.composer_mut(pane).context = Context::Reply(reply);
            }
            self.persist_suggested();
        }
    }

    pub(crate) fn open_unsent(&mut self, conversation: &str, tx: &mut Tx) {
        self.ui.files = None;
        if let Some((channel, root)) = conversation.split_once(";messageid=") {
            self.open_from_sidebar(channel, tx);
            self.open_thread_from_pill(root, tx);
            self.jump_to_message(Pane::Main, root);
        } else {
            self.open_from_sidebar(conversation, tx);
            self.close_thread();
        }
    }

    pub fn open_draft_chat(&mut self, conversation: &str, tx: &mut Tx) {
        if self.open_new_chat_draft(conversation) {
            return;
        }
        enum Target {
            ReplyTo(String),
            Message { thread: Option<String>, id: String },
        }
        // Resolve the row in the list that was clicked, before selecting a
        // channel changes the list from Home or Activity to that team.
        let target = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            let Some(feed) = &inbox.feed else { return };
            let mut drafts = inbox.listed_drafts(feed, &model).filter(|draft| draft.conversation == conversation);
            match (drafts.next(), drafts.next()) {
                (Some(draft), None) => draft.reply_to.clone().map(Target::ReplyTo),
                (None, None) => feed.edits.iter()
                    .find(|edit| edit.conversation == conversation && !inbox.settled.contains(&edit.id))
                    .map(|edit| Target::Message { thread: edit.thread.clone(), id: edit.message.clone() })
                    .or_else(|| feed.reactions.iter()
                        .find(|item| item.conversation == conversation && !inbox.settled.contains(&item.id))
                        .map(|item| Target::Message { thread: item.thread.clone(), id: item.message.clone() })),
                _ => None,
            }
        };
        self.open_from_sidebar(conversation, tx);
        self.ui.files = None;
        match target {
            Some(Target::ReplyTo(id)) => self.show_suggestion_target(Pane::Main, &id),
            Some(Target::Message { thread: Some(root), id }) => {
                self.jump_to_message(Pane::Main, &root);
                self.open_thread(&root);
                self.jump_to_message(Pane::Thread, &id);
            }
            Some(Target::Message { thread: None, id }) => {
                // Opening a channel post's thread would cover its actions on narrow screens.
                self.close_thread();
                self.jump_to_message(Pane::Main, &id);
            }
            None => self.close_thread(),
        }
    }

    fn show_suggestion_target(&mut self, pane: Pane, target: &str) {
        if pane == Pane::Thread {
            return;
        }
        self.jump_to_message(pane, target);
        if pane == Pane::Main
            && let Some(root) = self.message_in(pane, target).and_then(|message| message.thread_root)
        {
            self.open_thread(&root);
        }
    }

    fn dismiss_suggestion(&mut self, pane: Pane, id: String) {
        if let Some(conversation) = self.open_id(pane)
            && self.m.read().compose.suggested.in_box.get(&conversation) == Some(&id)
        {
            self.unstage_suggestion(&conversation, &id);
            let mut model = self.m.write();
            model.compose.suggested.in_box.remove(&conversation);
            model.compose.suggested.changes.remove(&conversation);
            drop(model);
            self.persist_drafts();
        }
        self.close_suggestion(pane, id, Outcome::Dismissed, Told::default(), true);
    }

    fn close_suggestion(&mut self, pane: Pane, id: String, outcome: Outcome, told: Told, offer_feedback: bool) {
        {
            let mut model = self.m.write();
            let inbox = &mut model.compose.suggested;
            inbox.settled.insert(id.clone());
            inbox.placed.remove(&id);
        }
        self.persist_suggested();
        self.refresh_sidebar();
        if self.svc.live() {
            self.report_suggestion(id.clone(), outcome, told.clone(), false, pane);
            if offer_feedback {
                self.offer_draft_feedback(pane, id, FeedbackFor::Draft(outcome), told);
            }
        }
    }

    fn offer_draft_feedback(&mut self, pane: Pane, id: String, kind: FeedbackFor, told: Told) {
        let now = self.ui.clock.now();
        let source = self.m.read().compose.suggested.source.clone();
        let composer = self.composer_mut(pane);
        if composer
            .draft_feedback
            .as_ref()
            .is_none_or(|note| note.source != source || composer.draft_feedback_text.text.trim().is_empty())
        {
            composer.draft_feedback_text = TextEdit::new("");
            composer.draft_feedback = Some(Feedback {
                source,
                id,
                kind,
                told,
                until: now + 60.0,
                sending: false,
            });
        }
    }

    /// Offline scenes don't have a feed to trigger the prompt.
    pub(crate) fn show_draft_feedback(&mut self, pane: Pane, kind: FeedbackFor, words: &str) {
        self.offer_draft_feedback(pane, String::new(), kind, Told::default());
        self.composer_mut(pane).draft_feedback_text = TextEdit::new(words);
    }

    fn report_suggestion(&mut self, id: String, outcome: Outcome, told: Told, feedback: bool, pane: Pane) -> bool {
        let Some(source) = self.m.read().compose.suggested.source.clone().filter(|_| self.svc.live()) else {
            return false;
        };
        let request_id = id.clone();
        let name = self.m.read().compose.suggested.feed.as_ref().map_or_else(|| "the draft feed".to_owned(), |feed| feed.source.clone());
        self.svc.spawn(
            move |_| report(source, request_id, outcome, told),
            move |s, result, _| {
                // A note on a draft: said either way, as the GPUI app's
                // (`send_suggested_note`).
                if feedback {
                    let standing = s.composer(pane).draft_feedback.as_ref().is_some_and(|note| note.id == id && note.sending);
                    match &result {
                        Ok(()) => {
                            if standing {
                                s.composer_mut(pane).draft_feedback = None;
                                s.focus_composer(pane);
                            }
                            s.show_toast(pane, format!("Your feedback was sent to {name}."), Some("Your feedback was sent to the draft feed."));
                        }
                        Err(error) => {
                            let kept = if standing { "It is still where you typed it; Send feedback tries again." } else { "It was not kept." };
                            if let Some(note) = s.composer_mut(pane).draft_feedback.as_mut().filter(|note| note.id == id && note.sending) {
                                note.sending = false;
                            }
                            s.show_toast(pane, format!("Your feedback was not sent to {name}: {error}.\n{kept}"),
                                Some(&format!("Your feedback was not sent.\n{kept}")));
                        }
                    }
                } else if let Err(error) = result {
                    s.show_toast(pane, format!("Could not report the draft outcome to its feed ({error})."),
                        Some("Could not report the draft outcome to its feed."));
                }
                true
            },
        )
    }

    fn send_draft_feedback(&mut self, pane: Pane) {
        let composer = self.composer(pane);
        let Some(note) = composer
            .draft_feedback
            .as_ref()
            .filter(|note| !note.sending && !composer.draft_feedback_text.text.trim().is_empty())
        else {
            return;
        };
        if self.m.read().compose.suggested.source != note.source {
            return;
        }
        let told = Told {
            feedback: Some(composer.draft_feedback_text.text.clone()),
            ..note.told.clone()
        };
        if self.report_suggestion(note.id.clone(), note.kind.outcome(), told, true, pane)
            && let Some(note) = &mut self.composer_mut(pane).draft_feedback
        {
            note.sending = true;
        }
    }

    fn expire_draft_feedback(&mut self, pane: Pane, now: f64, tx: &mut Tx) -> bool {
        let composer = self.composer_mut(pane);
        let Some(note) = composer
            .draft_feedback
            .as_ref()
            .filter(|_| composer.draft_feedback_text.text.trim().is_empty())
        else {
            return false;
        };
        if now < note.until {
            tx.wake_after(Duration::from_secs_f64(note.until - now));
            return false;
        }
        composer.draft_feedback = None;
        true
    }
}

fn canary_feed() -> Option<Source> {
    let url = std::env::var("TEAMS_DRAFT_FEED_URL").ok()?;
    let parsed = Source::check(&url).ok()?;
    if parsed.host_str() != Some("127.0.0.1") {
        return None;
    }
    Some(Source { url, token: std::env::var("TEAMS_DRAFT_FEED_TOKEN").unwrap_or_default() })
}

fn clear_suggestion_reply(composer: &mut super::Composer, reply_to: Option<&str>) {
    if matches!(&composer.context, Context::Reply(reply) if Some(reply.id.as_str()) == reply_to) {
        composer.context = Context::New;
    }
}

#[derive(Clone, Copy)]
pub(crate) enum FeedbackFor {
    Draft(Outcome),
    Edited,
    ReactionDismissed,
}

impl FeedbackFor {
    fn outcome(self) -> Outcome {
        match self {
            Self::Draft(outcome) => outcome,
            Self::Edited => Outcome::Done,
            Self::ReactionDismissed => Outcome::Dismissed,
        }
    }
}

pub struct Feedback {
    // A meeting window may keep its own prompt after Settings changes the shared feed.
    source: Option<Source>,
    id: String,
    kind: FeedbackFor,
    told: Told,
    until: f64,
    sending: bool,
}
