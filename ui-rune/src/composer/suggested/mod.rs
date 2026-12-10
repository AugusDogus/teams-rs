//! Draft feed polling and composer placement. Only an explicit Insert or Tab places a draft.

pub mod edits;
mod view;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use rune::{TextEdit, Tx};
use teams_core::draft_feed::{Fetched, Outcome, Source, Told};
use teams_model::composer::ReplyTo;
use teams_model::suggested::{DraftFile, Feed, SuggestedDraft};
use teams_model::{DraftRowVm, SideRow};

use super::{Context, Staged};
use crate::services::Cache;
use crate::state::{Pane, Teams};

pub use view::{card, hint, settings};

const IN_BOX: &str = "suggested-in-box.json";
const PLACED: &str = "suggested-placed.json";
const INTERVAL: Duration = Duration::from_secs(10);

#[derive(Default)]
pub struct Suggested {
    pub feed: Option<Feed>,
    pub source: Option<Source>,
    problem: Option<String>,
    etag: Option<String>,
    initialized: bool,
    asking: bool,
    next: f64,
    settled: HashSet<String>,
    applying: HashSet<String>,
    hushed: HashSet<String>,
    in_box: HashMap<String, String>,
    placed: HashMap<String, String>,
    displaced: HashMap<String, String>,
    changes: HashMap<String, Change>,
    /// Streamer mode as the sidebar's rows were last made: they say
    /// nothing of a draft's words while it is on.
    hidden: bool,
}

#[derive(Clone)]
enum Change {
    Updated(SuggestedDraft),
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

impl Suggested {
    pub fn load(cache: &Cache) -> Self {
        Self {
            in_box: cache.load(IN_BOX).unwrap_or_default(),
            placed: cache.load(PLACED).unwrap_or_default(),
            ..Self::default()
        }
    }

    fn find(&self, id: &str) -> Option<&SuggestedDraft> {
        self.feed
            .as_ref()?
            .drafts
            .iter()
            .find(|draft| draft.id == id && !self.settled.contains(id))
    }

    fn waiting<'a>(&'a self, conversation: &'a str) -> impl Iterator<Item = &'a SuggestedDraft> {
        self.feed.iter().flat_map(|feed| &feed.drafts).filter(move |draft| {
            draft.is_for(conversation) && !self.settled.contains(&draft.id) && !self.in_box.values().any(|placed| placed == &draft.id)
        })
    }

    pub fn sidebar_rows(&self, sidebar: &crate::state::Sidebar, filter: &str) -> Vec<SideRow> {
        let Some(feed) = &self.feed else { return Vec::new() };
        let mut rows: Vec<DraftRowVm> = Vec::new();
        for draft in feed.drafts.iter().filter(|draft| !self.settled.contains(&draft.id)) {
            let chat = sidebar.find(&draft.conversation);
            // (Hidden words are not found by either: a match would tell of them.)
            if !filter.is_empty()
                && !chat.is_some_and(|chat| chat.title.to_lowercase().contains(filter))
                && (self.hidden || !draft.summary().to_lowercase().contains(filter))
            {
                continue;
            }
            if let Some(row) = rows.iter_mut().find(|row| row.conversation == draft.conversation) {
                row.count += 1;
            } else {
                rows.push(DraftRowVm {
                    conversation: draft.conversation.clone(),
                    chat: chat.cloned(),
                    line: if self.hidden { "Suggested message".into() } else { draft.summary() },
                    reply: draft.reply_to.is_some(),
                    count: 1,
                });
            }
        }
        for edit in feed.edits.iter().filter(|edit| !self.settled.contains(&edit.id)) {
            let chat = sidebar.find(&edit.conversation);
            if !filter.is_empty() && !chat.is_some_and(|chat| chat.title.to_lowercase().contains(filter)) {
                continue;
            }
            if let Some(row) = rows.iter_mut().find(|row| row.conversation == edit.conversation) {
                row.count += 1;
            } else {
                rows.push(DraftRowVm {
                    conversation: edit.conversation.clone(),
                    chat: chat.cloned(),
                    line: if self.hidden { "Suggested edit".into() } else { format!("Edit: {}", edit.summary()) },
                    reply: false,
                    count: 1,
                });
            }
        }
        if rows.is_empty() {
            return Vec::new();
        }
        let expanded = sidebar.expanded.get("__drafts").copied().unwrap_or(true);
        let header = SideRow::Section {
            key: "__drafts".into(),
            label: "Drafts".into(),
            expanded,
        };
        let mut items = vec![header];
        if expanded {
            items.extend(rows.into_iter().map(SideRow::Draft));
        }
        items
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
            changed |= self.expire_draft_feedback(pane, now, tx);
        }
        changed
    }

    fn ask_draft_feed(&self, source: Source, etag: Option<String>) {
        let request = source.clone();
        self.svc.spawn(
            move |_| async move { request.fetch(etag.as_deref()).await },
            move |s, response, tx| {
                {
                    let mut model = s.m.write();
                    let suggested = &mut model.compose.suggested;
                    if suggested.source.as_ref() != Some(&source) {
                        return false;
                    }
                    suggested.asking = false;
                    suggested.problem = None;
                    tx.wake_after(Duration::from_secs_f64((suggested.next - s.ui.clock.now()).max(0.0)));
                }
                match response {
                    Ok(Fetched::Unchanged) => {}
                    Ok(Fetched::Body { body, etag }) => match Feed::parse(&body) {
                        Ok(feed) => {
                            s.m.write().compose.suggested.etag = etag;
                            s.receive_draft_feed(feed);
                        }
                        Err(error) => s.m.write().compose.suggested.problem = Some(error.to_string()),
                    },
                    Err(error) => s.m.write().compose.suggested.problem = Some(error.to_string()),
                }
                true
            },
        );
    }

    pub fn receive_draft_feed(&mut self, feed: Feed) {
        let in_box = self.m.read().compose.suggested.in_box.clone();
        for (conversation, id) in in_box {
            let new = feed.drafts.iter().find(|draft| draft.id == id);
            self.reconcile_draft(&conversation, &id, new);
        }
        self.m.write().compose.suggested.feed = Some(feed);
        self.refresh_sidebar();
        self.persist_suggested();
    }

    fn reconcile_draft(&mut self, conversation: &str, id: &str, draft: Option<&SuggestedDraft>) {
        let pane = Pane::ALL
            .into_iter()
            .find(|pane| self.open_id(*pane).as_deref() == Some(conversation));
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
        if let (Some(draft), Some(previous)) = (draft, previous) {
            if draft.text.trim() == previous {
                return;
            }
        }
        let replacement = match (draft, previous) {
            (Some(draft), Some(previous)) => draft.swapped_into(&words, previous),
            (None, Some(previous)) if words.contains(previous) => Some(words.replacen(previous, "", 1).trim().to_owned()),
            (None, _) if words.trim().is_empty() => Some(String::new()),
            _ => None,
        };
        let Some(replacement) = replacement else {
            let change = draft.cloned().map_or(Change::Withdrawn { reply_to }, Change::Updated);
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
        self.persist_drafts();
        self.notify(format!(
            "A draft for {name} was {}.",
            if draft.is_some() { "updated" } else { "withdrawn" }
        ));
    }

    fn persist_suggested(&mut self) {
        if !self.svc.live() {
            return;
        }
        let model = self.m.read();
        let inbox = &model.compose.suggested;
        for (file, entries) in [(PLACED, &inbox.placed), (IN_BOX, &inbox.in_box)] {
            if let Err(error) = self.svc.cache.save(file, entries) {
                log::warn!("could not save {file}: {error}");
            }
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
        if !drafts.is_empty() {
            drafts.extend(inbox.in_box.get(conversation).and_then(|id| inbox.find(id)).filter(|draft| draft.is_for(conversation)).cloned());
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
        let mut drafts = inbox.waiting(conversation);
        let first = drafts.next()?;
        (drafts.next().is_none() && !inbox.hushed.contains(&first.id)).then(|| first.clone())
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
            );
            true
        } else {
            false
        }
    }

    fn load_suggestion_files(&mut self, target: ReplyTarget, draft: SuggestedDraft) {
        let pane = target.pane;
        let Some(conversation) = self.open_id(pane) else { return };
        if draft.attachments.is_empty() {
            self.place_suggestion(target, &draft, Vec::new());
            return;
        }
        let Some(source) = self.m.read().compose.suggested.source.clone() else {
            return;
        };
        let files = draft.attachments.clone();
        self.composer_mut(pane).fetching_suggestion = Some(draft.id.clone());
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
                if s.open_id(pane).as_deref() != Some(&conversation) || s.composer(pane).fetching_suggestion.as_deref() != Some(&draft.id) {
                    return false;
                }
                s.composer_mut(pane).fetching_suggestion = None;
                if s.m.read().compose.suggested.find(&draft.id) != Some(&draft) {
                    return true;
                }
                match result {
                    Ok(files) => s.place_suggestion(target, &draft, files),
                    Err(error) => s.show_toast(
                        pane,
                        format!("Could not insert the draft. Its attachment could not be fetched ({error})."),
                    ),
                }
                true
            },
        );
        if !started {
            self.composer_mut(pane).fetching_suggestion = None;
        }
    }

    fn place_suggestion(&mut self, target: ReplyTarget, draft: &SuggestedDraft, files: Files) {
        let pane = target.pane;
        let Some(conversation) = self.open_id(pane) else { return };
        let composer = self.composer(pane);
        if composer.sending.is_some() || matches!(composer.context, Context::Edit(_)) {
            self.show_toast(pane, "Finish the current edit or send before inserting the draft.".into());
            return;
        }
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
        let mut words = if previous.is_empty() {
            draft.text.trim().to_owned()
        } else {
            format!("{previous}\n\n{}", draft.text.trim())
        };
        let mut attachments = Staged::default();
        let first = composer.staged.images.len();
        for (file, bytes) in files {
            let picture = file.is_picture();
            attachments.push_named(bytes, file.name, false, picture);
            if picture {
                words.push('\n');
                words.push_str(&teams_core::util::image_token(first + attachments.images.len()));
            }
        }
        let composer = self.composer_mut(pane);
        for mut image in attachments.images {
            composer.staged_seq += 1;
            image.id = format!("staged-{}-{}", pane.ix(), composer.staged_seq);
            composer.staged.images.push(image);
        }
        composer.staged.files.extend(attachments.files);
        composer.replace_text(&words);
        if let Some((_, reply_to)) = &swapped {
            clear_suggestion_reply(composer, reply_to.as_deref());
        }
        if let Some(reply) = target.reply {
            composer.context = Context::Reply(reply);
        }
        composer.suggestions_folded = true;
        composer.unreached_suggestion = None;
        {
            let mut model = self.m.write();
            let inbox = &mut model.compose.suggested;
            inbox.in_box.insert(conversation.clone(), draft.id.clone());
            inbox.placed.insert(draft.id.clone(), draft.text.trim().to_owned());
            inbox.displaced.remove(&conversation);
            inbox.changes.remove(&conversation);
        }
        self.note_named_mentions(pane, &draft.text);
        self.focus_composer(pane);
        self.composer_changed(pane);
        self.show_staged(pane);
        self.persist_suggested();
    }

    fn acknowledge_suggestion_change(&mut self, pane: Pane, replace: bool) {
        let Some(conversation) = self.open_id(pane) else { return };
        let change = self.m.write().compose.suggested.changes.remove(&conversation);
        match (change, replace) {
            (Some(Change::Updated(draft)), true) => {
                self.composer_mut(pane).replace_text("");
                self.place_suggestion(ReplyTarget { pane, reply: None }, &draft, Vec::new());
            }
            (Some(Change::Withdrawn { reply_to }), clear) => {
                if clear {
                    let composer = self.composer_mut(pane);
                    composer.replace_text("");
                    clear_suggestion_reply(composer, reply_to.as_deref());
                }
                let mut model = self.m.write();
                let inbox = &mut model.compose.suggested;
                if let Some(id) = inbox.in_box.remove(&conversation) {
                    inbox.placed.remove(&id);
                }
            }
            (Some(Change::Updated(draft)), false) => {
                self.m.write().compose.suggested.placed.insert(draft.id, draft.text);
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
        let words_in_box = composer.text().to_owned();
        let empty = words_in_box.is_empty();
        let mut model = self.m.write();
        let inbox = &mut model.compose.suggested;
        if empty {
            if let Some(id) = inbox.in_box.remove(conversation) {
                let reply_to = inbox.find(&id).and_then(|draft| draft.reply_to.clone());
                inbox.displaced.insert(conversation.to_owned(), id);
                drop(model);
                clear_suggestion_reply(self.composer_mut(pane), reply_to.as_deref());
                self.persist_suggested();
            }
        } else if let Some(id) = inbox.displaced.get(conversation).cloned() {
            if inbox.placed.get(&id).is_some_and(|words| words_in_box.contains(words)) && inbox.find(&id).is_some() {
                let reply_to = inbox.find(&id).and_then(|draft| draft.reply_to.clone());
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
    }

    pub fn open_draft_chat(&mut self, conversation: &str, tx: &mut Tx) {
        self.open_from_sidebar(conversation, tx);
        let target = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            let Some(feed) = &inbox.feed else { return };
            let mut drafts = feed
                .drafts
                .iter()
                .filter(|draft| draft.conversation == conversation && !inbox.settled.contains(&draft.id));
            let first = drafts.next();
            match (first, drafts.next()) {
                (Some(draft), None) => draft.reply_to.clone(),
                (None, None) => feed
                    .edits
                    .iter()
                    .find(|edit| edit.conversation == conversation && !inbox.settled.contains(&edit.id))
                    .map(|edit| edit.thread.clone().unwrap_or_else(|| edit.message.clone())),
                _ => None,
            }
        };
        if let Some(target) = target {
            self.show_suggestion_target(Pane::Main, &target);
        }
    }

    fn show_suggestion_target(&mut self, pane: Pane, target: &str) {
        if pane == Pane::Thread {
            return;
        }
        self.jump_to_message(pane, target);
        if pane == Pane::Main {
            if let Some(root) = self.message_in(pane, target).and_then(|message| message.thread_root) {
                self.open_thread(&root);
            }
        }
    }

    pub(super) fn suggested_sent(&mut self, pane: Pane, conversation: &str, message: Option<String>) {
        let Some(id) = self.m.write().compose.suggested.in_box.remove(conversation) else {
            return;
        };
        self.close_suggestion(
            pane,
            id,
            Outcome::Done,
            Told {
                sent_message: message,
                feedback: None,
            },
        );
    }

    fn dismiss_suggestion(&mut self, pane: Pane, id: String) {
        self.close_suggestion(pane, id, Outcome::Dismissed, Told::default());
    }

    fn close_suggestion(&mut self, pane: Pane, id: String, outcome: Outcome, told: Told) {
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
            let now = self.ui.clock.now();
            let composer = self.composer_mut(pane);
            if composer
                .draft_feedback
                .as_ref()
                .is_none_or(|_| composer.draft_feedback_text.text.trim().is_empty())
            {
                composer.draft_feedback_text = TextEdit::new("");
                composer.draft_feedback = Some(Feedback {
                    id,
                    outcome,
                    told,
                    until: now + 60.0,
                    sending: false,
                });
            }
        }
    }

    /// The feedback line as a draft just sent (`sent`) or dismissed
    /// leaves it over `pane`'s box, with `words` typed in it: for scenes,
    /// which are offline, where no draft is reported and so none offers it.
    pub(crate) fn show_draft_feedback(&mut self, pane: Pane, sent: bool, words: &str) {
        let until = self.ui.clock.now() + 60.0;
        let composer = self.composer_mut(pane);
        composer.draft_feedback_text = TextEdit::new(words);
        composer.draft_feedback = Some(Feedback { id: String::new(), outcome: if sent { Outcome::Done } else { Outcome::Dismissed }, told: Told::default(), until, sending: false });
    }

    fn report_suggestion(&mut self, id: String, outcome: Outcome, told: Told, feedback: bool, pane: Pane) -> bool {
        let Some(source) = self.m.read().compose.suggested.source.clone().filter(|_| self.svc.live()) else {
            return false;
        };
        let request_id = id.clone();
        let name = self.m.read().compose.suggested.feed.as_ref().map_or_else(|| "the draft feed".to_owned(), |feed| feed.source.clone());
        self.svc.spawn(
            move |_| async move { source.report(&request_id, outcome, &told).await },
            move |s, result, _| {
                // A note on a draft: said either way, as the GPUI app's
                // (`send_suggested_note`).
                if feedback {
                    let standing = s.composer(pane).draft_feedback.as_ref().is_some_and(|note| note.id == id);
                    match &result {
                        Ok(()) => {
                            if standing {
                                s.composer_mut(pane).draft_feedback = None;
                                s.focus_composer(pane);
                            }
                            s.show_toast(pane, format!("Your feedback was sent to {name}."));
                        }
                        Err(error) => {
                            let kept = if standing { "It is still where you typed it; Send feedback tries again." } else { "It was not kept." };
                            if let Some(note) = s.composer_mut(pane).draft_feedback.as_mut().filter(|note| note.id == id) {
                                note.sending = false;
                            }
                            s.show_toast(pane, format!("Your feedback was not sent to {name}: {error}.\n{kept}"));
                        }
                    }
                } else if let Err(error) = result {
                    s.show_toast(pane, format!("Could not report the draft outcome to its feed ({error})."));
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
        let told = Told {
            feedback: Some(composer.draft_feedback_text.text.clone()),
            ..note.told.clone()
        };
        if self.report_suggestion(note.id.clone(), note.outcome, told, true, pane) {
            if let Some(note) = &mut self.composer_mut(pane).draft_feedback {
                note.sending = true;
            }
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

pub struct Feedback {
    id: String,
    outcome: Outcome,
    told: Told,
    until: f64,
    sending: bool,
}
