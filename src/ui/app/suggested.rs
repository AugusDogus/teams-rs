//! Messages suggested for a chat by a draft feed (`teams_model::suggested`,
//! `teams_core::draft_feed`): the feed is asked each minute, and a draft
//! for the open chat stands over its box as a card. "Insert" puts it in the
//! box, where it is read, changed and sent as any message is, or not;
//! the cross dismisses it. The feed is told when one is sent or
//! dismissed. Nothing is sent by the feed or for it.

use super::*;
use std::collections::{HashMap, HashSet};
use teams_core::draft_feed::{Fetched, Outcome, Source, Told};
use teams_model::suggested::{DraftFile, Feed, SuggestedDraft, SuggestedEdit};

/// Which draft is in which box, kept between runs beside the boxes' own
/// words (`drafts.json`): chat or thread id to draft id.
const IN_BOX_FILE: &str = "suggested-in-box.json";

/// The words each draft in a box was put there with, by draft, kept
/// between runs: what a feed's later change to it is held against.
const PLACED_FILE: &str = "suggested-placed.json";

/// How often a feed is asked for its list: often enough that a draft
/// changed at its source is changed here in seconds (an unchanged list is
/// a 304 by its ETag). It was a minute until 2026-12-03.
const ASK_EVERY: Duration = Duration::from_secs(10);

/// What the app knows of its draft feed.
#[derive(Default)]
pub(in crate::ui) struct Suggested {
    /// The feed, if one is set (`Source::load`).
    pub source: Option<Source>,
    /// What the feed calls itself.
    pub name: String,
    pub drafts: Vec<SuggestedDraft>,
    /// The changes it proposes to messages already sent
    /// (`suggested_edit.rs`).
    pub(super) edits: Vec<SuggestedEdit>,
    /// The proposed edits being applied.
    pub(super) applying: HashSet<String>,
    /// The draft just sent or dismissed by hand, whose writer can be told
    /// why in a line over its chat's box (`suggested_note.rs`).
    pub(super) note: Option<super::suggested_note::Note>,
    /// How many such lines there have been.
    pub(super) note_serial: u64,
    etag: Option<String>,
    /// Drafts dealt with here (sent, or dismissed) that the feed may still
    /// list until it hears of it.
    pub(super) settled: HashSet<String>,
    /// The draft put in each chat's box and not yet sent, by chat (kept
    /// in `IN_BOX_FILE`, as the boxes' words are kept).
    in_box: HashMap<String, String>,
    /// A reply draft waiting for the message it answers to be loaded.
    seeking: Option<Seeking>,
    /// Reply drafts whose message could not be loaded: a second Insert puts
    /// one in as a new message.
    unreached: HashSet<String>,
    /// The chat whose drafts are open as a list over its box.
    listed_for: Option<String>,
    /// A list has been read from the feed since it was set.
    read_once: bool,
    /// The draft whose words are shown whole under its row of the list.
    previewed: Option<String>,
    /// The words each draft in a box was put there with (`PLACED_FILE`).
    placed: HashMap<String, String>,
    /// Drafts in a box whose feed has changed them since, and whose words
    /// there were edited by hand: said over the box, not overwritten.
    outdated: HashSet<String>,
    /// The chats whose box holds a draft its feed has withdrawn, the words
    /// there edited by hand: said over the box, not cleared.
    withdrawn: HashSet<String>,
    /// The drafts whose hint in their chat's empty box was put away with
    /// Escape, for as long as the app runs (T3 Code's dismissed keys).
    hushed: HashSet<String>,
    /// The files of drafts being put in a box, by their address: fetched
    /// at Insert, and handed to the box with the words.
    files: HashMap<String, Vec<u8>>,
    /// The drafts whose files are being fetched.
    fetching: HashSet<String>,
    /// Why the last asking came to nothing, as last said in a toast.
    pub problem: Option<String>,
    /// When the feed last answered.
    pub answered: Option<chrono::DateTime<chrono::Local>>,
    asking: bool,
}

/// A draft in a box that its feed no longer lists.
struct Gone {
    chat: String,
    id: String,
    /// The words it was put in the box with, where they are on record.
    placed: Option<String>,
    reply_to: Option<String>,
}

/// A reply draft, the chat it is for, the message it answers and what is
/// done once that message is loaded.
#[derive(Clone)]
struct Seeking {
    conversation: String,
    draft: String,
    message: String,
    then: Then,
}

/// What a draft's message is being found for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Then {
    /// The draft goes in the box as a reply to it (Insert).
    Place,
    /// It is shown, with its thread if it is a channel's post (a press on
    /// the draft itself).
    Show,
}

impl Suggested {
    /// The drafts waiting to be used or dismissed.
    pub fn waiting(&self) -> impl Iterator<Item = &SuggestedDraft> {
        self.drafts.iter().filter(|draft| !self.settled.contains(&draft.id) && !self.in_box.values().any(|id| *id == draft.id))
    }
}

impl AppRoot {
    /// Read the feed this app is set to, and ask it now and each minute.
    pub(super) fn start_suggested_drafts(&mut self, cx: &mut Context<Self>) {
        self.suggested.source = Source::load();
        // The drafts left in boxes when the app last closed: still theirs
        // where the box still has words. (Without this a draft inserted
        // and not yet sent stood over its own words after a restart, and
        // its send would not have been told to the feed.)
        let left: HashMap<String, String> = store::load(IN_BOX_FILE).unwrap_or_default();
        self.suggested.in_box = left.into_iter().filter(|(chat, _)| self.drafts.get(chat).is_some_and(|words| !words.trim().is_empty())).collect();
        self.suggested.placed = store::load(PLACED_FILE).unwrap_or_default();
        cx.spawn(async move |this, cx| loop {
            if this.update(cx, |this, cx| this.ask_draft_feed(cx)).is_err() {
                break;
            }
            cx.background_executor().timer(ASK_EVERY).await;
        })
        .detach();
    }

    /// The feed's address and token, changed in Settings: kept, and asked
    /// at once. An empty address turns the feed off.
    pub(in crate::ui) fn set_draft_feed(&mut self, url: &str, token: &str, cx: &mut Context<Self>) {
        let source = match url.trim() {
            "" => None,
            url => match Source::check(url) {
                Ok(_) => Some(Source { url: url.to_string(), token: token.trim().to_string() }),
                Err(e) => {
                    self.status = Some(format!("The draft feed was not changed: {e}. The feed in use is as it was."));
                    cx.notify();
                    return;
                }
            },
        };
        if let Err(e) = Source::save(source.as_ref()) {
            self.status = Some(format!("The draft feed's address and token could not be saved ({e}). They are used until the app closes; set them again after fixing the config folder."));
        }
        self.suggested = Suggested { source, ..Default::default() };
        self.save_suggested_in_box();
        self.ask_draft_feed(cx);
        cx.notify();
    }

    pub(in crate::ui) fn ask_draft_feed(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.suggested.source.clone() else { return };
        if std::mem::replace(&mut self.suggested.asking, true) {
            return;
        }
        let etag = self.suggested.etag.clone();
        let asked = source.clone();
        self.spawn_api(cx, async move { Ok(source.fetch(etag.as_deref()).await) }, move |this, answer, cx| {
            this.suggested.asking = false;
            // (An answer for a feed since replaced is no longer wanted.)
            if this.suggested.source.as_ref() != Some(&asked) {
                return;
            }
            let read = match answer {
                Ok(Ok(Fetched::Unchanged)) => Ok(None),
                Ok(Ok(Fetched::Body { body, etag })) => Feed::parse(&body).map(|feed| Some((feed, etag))).map_err(|e| e.to_string()),
                Ok(Err(failure)) => Err(failure.to_string()),
                Err(e) => Err(format!("the request did not finish ({e:#})")),
            };
            match read {
                Ok(feed) => {
                    this.suggested.answered = Some(chrono::Local::now());
                    this.suggested.problem = None;
                    if let Some((feed, etag)) = feed {
                        this.take_draft_feed(feed, etag, cx);
                    }
                }
                Err(why) => {
                    let problem = format!(
                        "Suggested drafts are not being read from {}: {why}. Drafts already shown stay, and the app asks again every ten seconds. The address and token are in Settings, Agents.",
                        asked.url
                    );
                    // Said once, not each minute it stays so.
                    if this.suggested.problem.as_ref() != Some(&problem) {
                        log::warn!("{problem}");
                        this.status = Some(problem.clone());
                        this.suggested.problem = Some(problem);
                    }
                }
            }
            cx.notify();
        });
    }

    /// A feed's new list: what it no longer lists is forgotten, and what
    /// it lists for the first time is told of.
    fn take_draft_feed(&mut self, feed: Feed, etag: Option<String>, cx: &mut Context<Self>) {
        if feed.left_out > 0 {
            log::warn!("draft feed: {} of {} entries were left out for lacking an id, words, a chat, or a file's name or address", feed.left_out, feed.left_out + feed.drafts.len());
        }
        let listed: HashSet<&str> = feed.drafts.iter().map(|draft| draft.id.as_str()).chain(feed.edits.iter().map(|edit| edit.id.as_str())).collect();
        let suggested = &mut self.suggested;
        // The drafts in boxes that the feed no longer lists: withdrawn at
        // their source (one sent or dismissed here left its box as it was).
        let gone: Vec<Gone> = suggested
            .in_box
            .iter()
            .filter(|(_, id)| !listed.contains(id.as_str()))
            .map(|(chat, id)| Gone {
                chat: chat.clone(),
                id: id.clone(),
                placed: suggested.placed.get(id).cloned(),
                reply_to: suggested.drafts.iter().find(|draft| draft.id == *id).and_then(|draft| draft.reply_to.clone()),
            })
            .collect();
        suggested.settled.retain(|id| listed.contains(id.as_str()));
        suggested.in_box.retain(|_, id| listed.contains(id.as_str()));
        suggested.unreached.retain(|id| listed.contains(id.as_str()));
        suggested.hushed.retain(|id| listed.contains(id.as_str()));
        let wanted: HashSet<&str> = feed.drafts.iter().flat_map(|draft| draft.attachments.iter().map(|file| file.url.as_str())).collect();
        suggested.files.retain(|url, _| wanted.contains(url.as_str()));
        // (No toast tells of a draft: the sidebar's Drafts lists it and
        // its chat's box carries it. One did until 2026-12-03, over the
        // very card it told of, and Augie asked what it was for, twice.)
        let arrived = std::mem::replace(&mut suggested.read_once, true);
        // The first list of a run: a draft whose words a box was left
        // holding, with no record of it (put there by a build that kept
        // none), is that box's.
        if !arrived {
            for draft in &feed.drafts {
                if suggested.settled.contains(&draft.id) || suggested.in_box.values().any(|id| *id == draft.id) {
                    continue;
                }
                if let Some(held) = draft.box_holding(&self.drafts).filter(|held| !suggested.in_box.contains_key(*held)) {
                    suggested.in_box.insert(held.to_string(), draft.id.clone());
                }
            }
        }
        store::save(IN_BOX_FILE, &suggested.in_box);
        self.suggested.name = feed.source;
        self.suggested.drafts = feed.drafts;
        self.suggested.edits = feed.edits;
        self.suggested.etag = etag;
        self.take_changes_to_placed(cx);
        self.take_withdrawn(gone, cx);
        cx.notify();
    }

    /// A feed has withdrawn drafts that are in boxes (removed there, or
    /// sent or dismissed from somewhere else): each is taken out of its
    /// box, where its words are still there as they were put (what else
    /// was typed stays, and the reply it set goes with it), and a toast
    /// says so. Where the words were edited by hand, or no record of them
    /// was kept, the box is left and a line over it says the draft was
    /// withdrawn, with Clear and a cross. Before 2026-12-03 the box kept
    /// the words and the app forgot whose they were (Augie: "why did you
    /// keep the draft to todd in my composer?", of one removed at Studio).
    fn take_withdrawn(&mut self, gone: Vec<Gone>, cx: &mut Context<Self>) {
        if gone.is_empty() {
            return;
        }
        let from = self.pane;
        for gone in gone {
            let pane = Pane::ALL.into_iter().find(|pane| self.panes[*pane as usize].selected.as_deref() == Some(gone.chat.as_str()));
            let words = match pane {
                Some(pane) => {
                    self.enter(pane);
                    chat!(self).pending_prefill.clone().unwrap_or_else(|| self.composer_markdown(cx))
                }
                None => self.drafts.get(&gone.chat).cloned().unwrap_or_default(),
            };
            let placed = gone.placed.as_deref().map(str::trim).filter(|placed| !placed.is_empty() && words.contains(placed));
            let Some(placed) = placed else {
                log::info!("draft feed: draft {} was withdrawn at its source; its words in the box were edited or not on record, so the box is left", gone.id);
                if !words.trim().is_empty() {
                    self.suggested.withdrawn.insert(gone.chat.clone());
                }
                continue;
            };
            let next = words.replacen(placed, "", 1).trim().to_string();
            match next.is_empty() {
                true => {
                    self.drafts.remove(&gone.chat);
                    self.draft_changes.insert(gone.chat.clone(), None);
                }
                false => {
                    self.drafts.insert(gone.chat.clone(), next.clone());
                    self.draft_changes.insert(gone.chat.clone(), Some(next.clone()));
                }
            }
            // The reply it was put in as is no longer being written.
            match (pane, &gone.reply_to) {
                (Some(_), answered) => {
                    chat!(self).pending_prefill = Some(next);
                    if answered.is_some() && chat!(self).composing_reply.as_ref().map(|reply| &reply.id) == answered.as_ref() {
                        chat!(self).composing_reply = None;
                        self.note_reply();
                    }
                }
                (None, Some(answered)) if self.draft_replies.get(&gone.chat).is_some_and(|reply| reply.id == *answered) => {
                    self.draft_replies.remove(&gone.chat);
                    self.reply_changes.insert(gone.chat.clone(), None);
                }
                (None, _) => {}
            }
            let place = self.find_chat(&gone.chat).map(|chat| self.shown_name(&chat.title)).unwrap_or_else(|| "a chat".to_string());
            log::info!("draft feed: draft {} was withdrawn at its source and taken out of its box", gone.id);
            self.status = Some(format!("A draft for {place} was withdrawn."));
        }
        self.enter(from);
        self.persist_drafts();
    }

    /// The line over a box whose draft was withdrawn, "Clear": the box
    /// emptied.
    fn clear_withdrawn(&mut self, cx: &mut Context<Self>) {
        let Some(conversation) = chat!(self).selected.clone() else { return };
        self.suggested.withdrawn.remove(&conversation);
        self.drafts.remove(&conversation);
        self.draft_changes.insert(conversation, None);
        chat!(self).pending_prefill = Some(String::new());
        chat!(self).composer_focus_pending = true;
        cx.notify();
    }

    /// A feed has changed a draft that is already in a box: the box takes
    /// the new words in place of the old, where the old are still there as
    /// they were put (what else was typed stays), and says so; where they
    /// have been edited by hand nothing is overwritten, and a line over
    /// the box says the draft has changed and offers it. Before 2026-12-03
    /// a box kept whatever it was first given (Augie: "why didn't the
    /// draft update?", of one changed at its source a minute after it had
    /// gone into his box).
    fn take_changes_to_placed(&mut self, cx: &mut Context<Self>) {
        let listed: HashSet<&str> = self.suggested.drafts.iter().map(|draft| draft.id.as_str()).collect();
        let before = self.suggested.placed.len();
        self.suggested.placed.retain(|id, _| listed.contains(id.as_str()));
        self.suggested.outdated.retain(|id| listed.contains(id.as_str()));
        let mut kept = self.suggested.placed.len() == before;
        // (A draft put in its box by a build that kept no record of its
        // words is held against the words it has now: `None`.)
        let changed: Vec<(String, SuggestedDraft, Option<String>)> = self
            .suggested
            .in_box
            .iter()
            .filter_map(|(chat, id)| {
                let draft = self.suggested.drafts.iter().find(|draft| draft.id == *id)?;
                let placed = self.suggested.placed.get(id);
                placed.is_none_or(|placed| draft.text.trim() != placed.trim()).then(|| (chat.clone(), draft.clone(), placed.cloned()))
            })
            .collect();
        let from = self.pane;
        for (chat, draft, placed) in changed {
            // The box, where a pane shows the chat; else the words it left.
            let pane = Pane::ALL.into_iter().find(|pane| self.panes[*pane as usize].selected.as_deref() == Some(chat.as_str()));
            let words = match pane {
                Some(pane) => {
                    self.enter(pane);
                    chat!(self).pending_prefill.clone().unwrap_or_else(|| self.composer_markdown(cx))
                }
                None => self.drafts.get(&chat).cloned().unwrap_or_default(),
            };
            let Some(placed) = placed else {
                // No record: its words as they are now are in the box, or
                // the box has something else and the draft is offered.
                if words.contains(draft.text.trim()) {
                    self.suggested.placed.insert(draft.id.clone(), draft.text.trim().to_string());
                    kept = false;
                } else {
                    self.suggested.outdated.insert(draft.id.clone());
                }
                continue;
            };
            match draft.swapped_into(&words, &placed) {
                Some(next) => {
                    self.drafts.insert(chat.clone(), next.clone());
                    self.draft_changes.insert(chat.clone(), Some(next.clone()));
                    if pane.is_some() {
                        chat!(self).pending_prefill = Some(next);
                        self.note_pasted_mentions(&draft.text);
                    }
                    self.suggested.placed.insert(draft.id.clone(), draft.text.trim().to_string());
                    self.suggested.outdated.remove(&draft.id);
                    kept = false;
                    let place = self.find_chat(&chat).map(|chat| self.shown_name(&chat.title)).unwrap_or_else(|| "a chat".to_string());
                    log::info!("draft feed: draft {} changed at its source; its box has the new words", draft.id);
                    self.status = Some(format!("A draft for {place} was updated."));
                }
                None => {
                    if self.suggested.outdated.insert(draft.id.clone()) {
                        log::info!("draft feed: draft {} changed at its source; its words in the box were edited, so they are left as they are", draft.id);
                    }
                }
            }
        }
        self.enter(from);
        self.persist_drafts();
        if !kept {
            store::save(PLACED_FILE, &self.suggested.placed);
        }
    }

    /// The changed draft into the current pane's box in place of all that
    /// is there (the line over the box, "Replace").
    fn replace_with_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.suggested.drafts.iter().find(|draft| draft.id == id).cloned() else { return };
        let Some(conversation) = chat!(self).selected.clone() else { return };
        let next = draft.text.trim().to_string();
        self.drafts.insert(conversation.clone(), next.clone());
        self.draft_changes.insert(conversation, Some(next.clone()));
        chat!(self).pending_prefill = Some(next.clone());
        chat!(self).composer_focus_pending = true;
        self.note_pasted_mentions(&draft.text);
        self.keep_over_changed(id, cx);
    }

    /// What the box holds stays, and the draft's change is no longer said
    /// (the line's cross, and the end of "Replace").
    fn keep_over_changed(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.suggested.drafts.iter().find(|draft| draft.id == id) {
            self.suggested.placed.insert(id.to_string(), draft.text.trim().to_string());
            store::save(PLACED_FILE, &self.suggested.placed);
        }
        self.suggested.outdated.remove(id);
        self.suggested.previewed = None;
        cx.notify();
    }

    fn save_suggested_in_box(&self) {
        store::save(IN_BOX_FILE, &self.suggested.in_box);
    }

    /// Put the draft `id` in the current pane's box, after what is there:
    /// to be read, changed and sent by hand. One that answers a message
    /// goes in as a reply to it, and only as one: where the message is
    /// not loaded the transcript is taken back to it first, and the draft
    /// waits out of the box meanwhile, so a reply is never sent as a new
    /// message unnoticed. If the message cannot be reached the draft
    /// stays on its card and the reason is said; Insert once more then puts
    /// it in as a new message, said as such.
    pub(in crate::ui) fn use_suggested(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.suggested.drafts.iter().find(|draft| draft.id == id).cloned() else { return };
        if !chat!(self).selected.as_deref().is_some_and(|selected| draft.is_for(selected)) {
            return;
        }
        if chat!(self).editing_msg.is_some() {
            self.status = Some("A suggested draft can't go into a message being edited. Finish or cancel the edit first; the draft is still here.".into());
            cx.notify();
            return;
        }
        // Its files first: it goes in the box whole, or not yet.
        if draft.attachments.iter().any(|file| !self.suggested.files.contains_key(&file.url)) {
            return self.fetch_suggested_files(&draft, cx);
        }
        // In the thread it answers, the box is already the reply's.
        if self.pane == Pane::Thread {
            return self.place_suggested(&draft, None, cx);
        }
        match draft.reply_to.clone() {
            None => self.place_suggested(&draft, None, cx),
            Some(message) => match self.locate_by_id(&message) {
                Some(loc) => self.place_suggested_reply(&draft, loc, cx),
                None if self.suggested.unreached.remove(&draft.id) => {
                    self.place_suggested(&draft, None, cx);
                    self.status = Some("The draft was inserted as a new message, not as the reply it was written to be: the message it answers could not be loaded.".into());
                }
                None => {
                    // Back to the message, as a forward's original is gone
                    // to; `settle_suggested_reply` takes it from there.
                    chat!(self).pending_jump = Some(PendingJump { conv: draft.conversation.clone(), id: message.clone(), pages_left: 8, phase: JumpPhase::Seek });
                    self.suggested.seeking = Some(Seeking { conversation: draft.conversation.clone(), draft: draft.id.clone(), message, then: Then::Place });
                    cx.notify();
                }
            },
        }
    }

    /// Fetch the files `draft` comes with, then put it in the box of the
    /// pane it was asked into, if that still shows its chat. One file not
    /// had and nothing goes in: a message that was to carry a file is not
    /// left in the box without it, to be sent that way unnoticed.
    fn fetch_suggested_files(&mut self, draft: &SuggestedDraft, cx: &mut Context<Self>) {
        let Some(source) = self.suggested.source.clone() else { return };
        if !self.suggested.fetching.insert(draft.id.clone()) {
            return;
        }
        let wanted: Vec<DraftFile> = draft.attachments.iter().filter(|file| !self.suggested.files.contains_key(&file.url)).cloned().collect();
        let (id, pane) = (draft.id.clone(), self.pane);
        let from = if self.suggested.name.is_empty() { "the draft feed".to_string() } else { self.suggested.name.clone() };
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let mut got: Vec<(String, Vec<u8>)> = Vec::new();
                for file in wanted {
                    match source.file(&file.url).await {
                        Ok(bytes) => got.push((file.url, bytes)),
                        Err(why) => return Ok(Err((file.name, why.to_string()))),
                    }
                }
                Ok(Ok(got))
            },
            move |this, answer, cx| {
                this.suggested.fetching.remove(&id);
                let failed = match answer {
                    Ok(Ok(got)) => {
                        this.suggested.files.extend(got);
                        this.enter(pane);
                        this.use_suggested(&id, cx);
                        None
                    }
                    Ok(Err((name, why))) => Some(format!("its file {name} could not be fetched from {from}: {why}")),
                    Err(e) => Some(format!("its files could not be fetched from {from}: the request did not finish ({e:#})")),
                };
                if let Some(why) = failed {
                    log::warn!("draft feed: draft {id} was not put in the box: {why}");
                    this.status = Some(format!("The draft was not inserted: {why}. Nothing was changed, and the draft is still waiting; press Insert to try again."));
                }
                cx.notify();
            },
        );
    }

    /// The draft into the box as an answer to the message at `loc`: a
    /// chat's as a reply quoting it, a channel's post in its thread's box
    /// (never the channel's own, where it would go out as a new post).
    fn place_suggested_reply(&mut self, draft: &SuggestedDraft, loc: MsgLoc, cx: &mut Context<Self>) {
        match self.msg_at(&loc).and_then(|msg| msg.thread_root.clone()) {
            Some(post) => {
                self.set_open_thread(Some(post), cx);
                let from = self.pane;
                self.enter(Pane::Thread);
                self.place_suggested(draft, None, cx);
                self.enter(from);
            }
            None => self.place_suggested(draft, Some(loc), cx),
        }
    }

    /// A press on a draft that answers a message: the transcript goes to
    /// that message, and a channel's post opens its thread, so what is
    /// answered can be read before the draft is put anywhere.
    pub(in crate::ui) fn show_suggested_target(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.suggested.drafts.iter().find(|draft| draft.id == id) else { return };
        let (Some(message), false) = (draft.reply_to.clone(), self.pane == Pane::Thread) else { return };
        if chat!(self).selected.as_deref() != Some(draft.conversation.as_str()) {
            return;
        }
        let (conversation, draft) = (draft.conversation.clone(), draft.id.clone());
        chat!(self).pending_jump = Some(PendingJump { conv: conversation.clone(), id: message.clone(), pages_left: 8, phase: JumpPhase::Seek });
        self.suggested.seeking = Some(Seeking { conversation, draft, message, then: Then::Show });
        cx.notify();
    }

    /// The draft into the current pane's box, answering the message at
    /// `reply` if it answers one.
    fn place_suggested(&mut self, draft: &SuggestedDraft, reply: Option<MsgLoc>, cx: &mut Context<Self>) {
        let Some(conversation) = chat!(self).selected.clone() else { return };
        // (A box just opened holds its chat's words at the next frame.)
        let current = chat!(self).pending_prefill.clone().unwrap_or_else(|| self.composer_markdown(cx));
        // Its files, staged as dropped ones are: a picture set in the
        // message after the words (its token on a line of its own), any
        // other file a card in the box.
        let pictures_in_box = chat!(self).editing_images.len() + chat!(self).pending_images.len();
        // (Under the names the feed gave them: those are the draft's, not
        // this computer's, which is what the names' setting hides.)
        let anonymise = false;
        let mut text = draft.text.trim().to_string();
        let mut pictures = 0;
        for file in &draft.attachments {
            let Some(bytes) = self.suggested.files.remove(&file.url) else { continue };
            if file.is_picture() {
                pictures += 1;
                text.push_str(&format!("\n{}", crate::util::image_token(pictures)));
                let (format, dims) = (guess_image_format(&bytes), image_dimensions(&bytes));
                chat!(self).pending_images.push(PendingImage::new(bytes, format, dims, file.name.clone(), anonymise));
            } else {
                chat!(self).pending_files.push(PendingFile::new(bytes, file.name.clone(), anonymise));
            }
        }
        let next = teams_model::stash::Stash::restored_text(&current, &text, pictures_in_box);
        // The people it names with an `@` are tagged, as pasted words' are.
        self.note_pasted_mentions(&draft.text);
        self.drafts.insert(conversation.clone(), next.clone());
        self.draft_changes.insert(conversation.clone(), Some(next.clone()));
        chat!(self).pending_prefill = Some(next);
        chat!(self).prefill_undoable = true;
        if let Some(loc) = reply {
            self.start_reply(loc, cx);
        }
        chat!(self).composer_focus_pending = true;
        self.suggested.in_box.insert(conversation, draft.id.clone());
        self.save_suggested_in_box();
        self.suggested.placed.insert(draft.id.clone(), draft.text.trim().to_string());
        store::save(PLACED_FILE, &self.suggested.placed);
        self.suggested.listed_for = None;
        cx.notify();
    }

    /// The draft offered in `pane`'s empty box as its hint, as T3 Code
    /// offers a predicted prompt (`usePromptSuggestion.ts`,
    /// `ChatComposer.tsx`, `composerCommandKey.ts`): the chat's one
    /// waiting draft, its words whole where the box's placeholder would
    /// be with "⇥ Tab" after them; Tab puts it in the box, Escape puts the
    /// hint away for this run. It is offered only where the placeholder
    /// would show and nothing is half done: no reply or edit begun,
    /// nothing staged, nothing on its way out. Nothing is in the box until
    /// Tab, so nothing can be sent or typed onto by mistake, which a draft
    /// put in the box unasked (2026-12-03, for a few hours) could be.
    /// Several drafts for a chat are a list, and none is the hint.
    pub(in crate::ui) fn suggested_hint(&self, pane: Pane) -> Option<&SuggestedDraft> {
        let chat = &self.panes[pane as usize];
        let selected = chat.selected.as_deref()?;
        let mut here = self.suggested.waiting().filter(|draft| draft.is_for(selected));
        let (draft, None) = (here.next()?, here.next()) else { return None };
        let free = chat.editing_msg.is_none() && chat.composing_reply.is_none() && !chat.sending && !chat.has_pending_attachments();
        let busy = self.suggested.hushed.contains(&draft.id) || self.suggested.fetching.contains(&draft.id) || self.suggested.seeking.as_ref().is_some_and(|seeking| seeking.draft == draft.id);
        (free && !busy && self.body_smudge.is_none()).then_some(draft)
    }

    /// Tab in the current pane's empty box: its hint's draft goes in, as
    /// Insert puts it. `true` when there was one to take.
    pub(in crate::ui) fn accept_suggested_hint(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.suggested_hint(self.pane).map(|draft| draft.id.clone()) else { return false };
        if !self.composer_markdown(cx).trim().is_empty() {
            return false;
        }
        self.use_suggested(&id, cx);
        true
    }

    /// Escape in the current pane's empty box: its hint is put away until
    /// the app next starts (the draft stays on its banner, and the feed is
    /// told nothing). `true` when there was one.
    pub(in crate::ui) fn hush_suggested_hint(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.suggested_hint(self.pane).map(|draft| draft.id.clone()) else { return false };
        if !self.composer_markdown(cx).trim().is_empty() {
            return false;
        }
        self.suggested.hushed.insert(id);
        cx.notify();
        true
    }

    /// Each frame, for the pane being drawn: a reply draft waiting on its
    /// message goes into the box once the message is loaded, and is given
    /// up with the reason said once the search for it has ended without it.
    pub(super) fn settle_suggested_reply(&mut self, cx: &mut Context<Self>) {
        let Some(seeking) = self.suggested.seeking.clone() else { return };
        if chat!(self).selected.as_deref() != Some(seeking.conversation.as_str()) {
            // (Another pane's frame; or the chat was left, and the search with it.)
            if !self.panes.iter().any(|pane| pane.selected.as_deref() == Some(seeking.conversation.as_str())) {
                self.suggested.seeking = None;
            }
            return;
        }
        if let Some(loc) = self.locate_by_id(&seeking.message) {
            self.suggested.seeking = None;
            match seeking.then {
                Then::Place => {
                    if let Some(draft) = self.suggested.drafts.iter().find(|draft| draft.id == seeking.draft).cloned() {
                        self.place_suggested_reply(&draft, loc, cx);
                    }
                }
                // (The jump shows the message; a post's thread opens beside it.)
                Then::Show => {
                    if let Some(post) = self.msg_at(&loc).and_then(|msg| msg.thread_root.clone()) {
                        self.set_open_thread(Some(post), cx);
                    }
                }
            }
        } else if chat!(self).pending_jump.as_ref().is_none_or(|jump| jump.id != seeking.message) {
            self.suggested.seeking = None;
            match seeking.then {
                Then::Place => {
                    self.suggested.unreached.insert(seeking.draft);
                    self.status = Some(
                        "The draft was not inserted: it answers a message further back than the app could load, and would have gone as a new message, not a reply. It is still waiting. Scroll back until that message is on screen and press Insert again to reply to it, or press Insert again now to put it in as a new message."
                            .into(),
                    );
                }
                Then::Show => self.status = Some("The message this draft answers is further back than the app could load. The draft is still on its card.".into()),
            }
            cx.notify();
        }
    }

    pub(in crate::ui) fn dismiss_suggested(&mut self, id: &str, cx: &mut Context<Self>) {
        self.suggested.settled.insert(id.to_string());
        self.report_suggested(id.to_string(), Outcome::Dismissed, Told::default(), cx);
        cx.notify();
    }

    /// A draft's cross, pressed in the current pane: it is dismissed, and
    /// a line over the box offers to say why to whoever wrote it.
    fn dismiss_suggested_by_hand(&mut self, id: &str, cx: &mut Context<Self>) {
        self.dismiss_suggested(id, cx);
        if let Some(conversation) = chat!(self).selected.clone() {
            self.offer_suggested_note(id.to_string(), conversation, Outcome::Dismissed, None, cx);
        }
    }

    /// A message went out in `conversation`, as `sent` on the service: the
    /// draft that was put in its box, if one was, is done. The feed is
    /// told which message it became, so that it reads that one for what
    /// was changed in the draft before it went, and a line over the box
    /// offers to say more.
    pub(in crate::ui) fn suggested_sent(&mut self, conversation: &str, sent: Option<String>, cx: &mut Context<Self>) {
        self.suggested.withdrawn.remove(conversation);
        if let Some(id) = self.suggested.in_box.remove(conversation) {
            self.save_suggested_in_box();
            self.suggested.placed.remove(&id);
            self.suggested.outdated.remove(&id);
            store::save(PLACED_FILE, &self.suggested.placed);
            self.suggested.settled.insert(id.clone());
            self.report_suggested(id.clone(), Outcome::Done, Told { sent_message: sent.clone(), feedback: None }, cx);
            self.offer_suggested_note(id, conversation.to_string(), Outcome::Done, sent, cx);
        }
    }

    /// The current pane's box was emptied without a send (cleared by hand,
    /// or stashed): the draft that was in it is suggested again.
    pub(in crate::ui) fn suggested_left_box(&mut self, cx: &mut Context<Self>) {
        self.take_suggested_out_of_box(cx);
    }

    /// The current pane's box was emptied by hand: the draft that was in
    /// it is suggested again, and the reply it was put in as is no longer
    /// being written (its banner had stayed over the empty box, under the
    /// draft's own card).
    pub(in crate::ui) fn suggested_emptied(&mut self, cx: &mut Context<Self>) {
        // (Nothing is left of a withdrawn draft to say anything of.)
        if chat!(self).selected.clone().is_some_and(|conversation| self.suggested.withdrawn.remove(&conversation)) {
            cx.notify();
        }
        let Some(id) = self.take_suggested_out_of_box(cx) else { return };
        let answered = self.suggested.drafts.iter().find(|draft| draft.id == id).and_then(|draft| draft.reply_to.clone());
        if answered.is_some() && chat!(self).composing_reply.as_ref().map(|reply| &reply.id) == answered.as_ref() {
            chat!(self).composing_reply = None;
            self.note_reply();
        }
    }

    /// The current pane's box has words again: where they hold a waiting
    /// draft's own, whole (Redo after an Undo took it out), the draft is
    /// the box's once more, so its banner goes and its send is told.
    pub(in crate::ui) fn suggested_back_in_box(&mut self, words: &str, cx: &mut Context<Self>) {
        let Some(conversation) = chat!(self).selected.clone() else { return };
        if self.suggested.in_box.contains_key(&conversation) {
            return;
        }
        let back = self.suggested.waiting().find(|draft| draft.is_for(&conversation) && !draft.text.trim().is_empty() && words.contains(draft.text.trim())).map(|draft| (draft.id.clone(), draft.text.trim().to_string()));
        if let Some((id, placed)) = back {
            self.suggested.in_box.insert(conversation, id.clone());
            self.save_suggested_in_box();
            self.suggested.placed.insert(id, placed);
            store::save(PLACED_FILE, &self.suggested.placed);
            cx.notify();
        }
    }

    fn take_suggested_out_of_box(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let conversation = chat!(self).selected.clone()?;
        let id = self.suggested.in_box.remove(&conversation)?;
        self.save_suggested_in_box();
        self.suggested.placed.remove(&id);
        self.suggested.outdated.remove(&id);
        store::save(PLACED_FILE, &self.suggested.placed);
        cx.notify();
        Some(id)
    }

    pub(super) fn report_suggested(&mut self, id: String, outcome: Outcome, told: Told, cx: &mut Context<Self>) {
        let Some(source) = self.suggested.source.clone() else { return };
        let name = if self.suggested.name.is_empty() { source.url.clone() } else { self.suggested.name.clone() };
        let draft = id.clone();
        self.spawn_api(cx, async move { Ok(source.report(&draft, outcome, &told).await) }, move |this, answer, cx| {
            let failed: Option<String> = match answer {
                Ok(Ok(())) => None,
                Ok(Err(failure)) => Some(failure.to_string()),
                Err(e) => Some(format!("the request did not finish ({e:#})")),
            };
            let what = match outcome {
                Outcome::Done => "sent",
                Outcome::Dismissed => "dismissed",
            };
            match failed {
                None => {
                    log::info!("draft feed: {name} was told draft {id} was {what}");
                    this.ask_draft_feed(cx);
                }
                Some(why) => {
                    log::warn!("draft feed: could not report draft {id} as {what}: {why}");
                    this.status = Some(format!("{name} was not told its draft was {what}: {why}. It is {what} here all the same, and stays hidden while the app runs; {name} may still list it."));
                    cx.notify();
                }
            }
        });
    }

    /// What is suggested for the chat the current pane shows, over its
    /// box: one banner, a row of it a draft (where it would go, the
    /// feed's name, the draft's first words, Insert and a cross). The row
    /// is pressed whole: a chat's one draft shows its words under it, in
    /// the same banner, and several open as a list, as the stash's tab
    /// opens the stash. Nothing here is a box inside a box: the words
    /// stand on the banner itself (a card, a list's head, a row and a box
    /// for the words, over a reply's banner, was five frames deep, and
    /// Augie said how it looked, 2026-12-03).
    pub(super) fn render_suggested_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let conversation = chat!(self).selected.as_deref()?;
        let t = Theme::current(cx);
        // A draft just sent or dismissed here: the line that takes a note
        // for its writer, over whatever else is said of drafts, in the
        // one banner.
        let note = self.render_suggested_note(conversation, &t, cx);
        let rest = self.render_suggested_rows(conversation, &t, cx);
        if note.is_none() && rest.is_none() {
            return None;
        }
        Some(super::composer::attached_banner(&t).id("suggested-card").flex_col().items_stretch().gap(px(2.)).children(note).children(rest).into_any_element())
    }

    /// The banner's rows for the drafts waiting on `conversation`.
    fn render_suggested_rows(&self, conversation: &str, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let from = if self.suggested.name.is_empty() { "a draft feed".to_string() } else { self.suggested.name.clone() };
        // The draft in this box, changed at its source since its words
        // were edited here: said first.
        let outdated = self.suggested.in_box.get(conversation).filter(|id| self.suggested.outdated.contains(*id)).and_then(|id| self.suggested.drafts.iter().find(|draft| draft.id == *id));
        if let Some(draft) = outdated {
            return Some(self.render_suggested_changed(draft, t, cx));
        }
        if self.suggested.withdrawn.contains(conversation) {
            return Some(self.render_suggested_withdrawn(t, cx));
        }
        let here: Vec<&SuggestedDraft> = self.suggested.waiting().filter(|draft| draft.is_for(conversation)).collect();
        let draft = *here.first()?;
        let (many, open) = (here.len() > 1, self.suggested.listed_for.as_deref() == Some(conversation));
        if many && open {
            return Some(self.render_suggested_list(&here, &from, t, cx));
        }
        let kind = self.suggested_kind(draft);
        let lit = t.text;
        let summary = self.suggested_summary(draft);
        let row = h_flex()
            .id("suggested-draft")
            .group("suggested-draft")
            .min_h(px(24.))
            .gap(px(4.))
            .items_center()
            .cursor_pointer()
            .child(div().flex_none().pl(px(6.)).child(icon(if draft.reply_to.is_some() { "reply" } else { "notebook-pen" }, 14., t.text_secondary)))
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child(format!("{kind} from {from}")))
            .child(div().flex_1().min_w_0().truncate().text_color(t.text_secondary).group_hover("suggested-draft", move |d| d.text_color(lit)).child(summary.clone()))
            .children(self.suggested_files_mark(draft, t))
            .children(many.then(|| {
                h_flex()
                    .flex_none()
                    .pl(px(8.))
                    .gap(px(3.))
                    .items_center()
                    .text_color(t.text_secondary)
                    .group_hover("suggested-draft", move |d| d.text_color(lit))
                    .child(format!("+{} more", here.len() - 1))
            }))
            .children(many.then(|| div().flex_none().pr(px(4.)).child(icon("chevron-up", 13., t.text_tertiary))))
            .children(self.suggested_controls(draft, &from, t, cx))
            // Several drafts open as a list. One has its words in the box
            // as its hint, so its row opens nothing: pressed, it goes to
            // the message it answers, where it answers one.
            .map(|row| {
                let target = draft.id.clone();
                match (many, draft.reply_to.is_some() && self.pane != Pane::Thread) {
                    (true, _) => row.a11y_button(format!("Show all {} drafts suggested for this chat", here.len())).on_click(cx.listener(|this, _, _, cx| this.toggle_suggested_list(cx))),
                    (false, true) => row.a11y_button(format!("Go to the message this draft answers: {summary}")).on_click(cx.listener(move |this, _, _, cx| this.show_suggested_target(&target, cx))),
                    (false, false) => row.cursor_default(),
                }
            });
        Some(row.into_any_element())
    }

    /// The line over a box whose draft its feed has withdrawn, the words
    /// there edited by hand: Clear empties the box, the cross keeps it.
    fn render_suggested_withdrawn(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (hover_bg, button, button_hover) = (t.overlay, t.overlay, t.overlay_strong);
        h_flex()
            .id("suggested-withdrawn")
            .min_h(px(24.))
            .gap(px(4.))
            .items_center()
            .child(div().flex_none().pl(px(6.)).child(icon("notebook-pen", 14., t.text_secondary)))
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child("Draft withdrawn"))
            .child(div().flex_1().min_w_0().truncate().text_color(t.text_secondary).child("Your message is unchanged."))
            .child(
                div()
                    .id("suggested-withdrawn-clear")
                    .flex_none()
                    .h(px(24.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .bg(button)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .cursor_pointer()
                    .hover(move |d| d.bg(button_hover))
                    .a11y_button("Clear your message")
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Clear your message. Nothing is sent.").build(window, cx))
                    .child("Clear")
                    .on_click(cx.listener(|this, _, _, cx| this.clear_withdrawn(cx))),
            )
            .child(
                div()
                    .id("suggested-withdrawn-keep")
                    .flex_none()
                    .size(px(24.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .a11y_button("Keep your message")
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Keep your message").build(window, cx))
                    .child(icon("x", 14., t.text_secondary))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(conversation) = chat!(this).selected.clone() {
                            this.suggested.withdrawn.remove(&conversation);
                            cx.notify();
                        }
                    })),
            )
            .into_any_element()
    }

    /// The line over a box whose draft its feed has changed since the
    /// words were edited there: pressed, it shows the changed words;
    /// Replace puts them in place of what the box has, the cross keeps
    /// what the box has.
    fn render_suggested_changed(&self, draft: &SuggestedDraft, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let open = self.suggested.previewed.as_deref() == Some(draft.id.as_str());
        let (show, replace, keep) = (draft.id.clone(), draft.id.clone(), draft.id.clone());
        let (lit, hover_bg, button, button_hover) = (t.text, t.overlay, t.overlay, t.overlay_strong);
        let row = h_flex()
            .id("suggested-changed")
            .group("suggested-changed")
            .min_h(px(24.))
            .gap(px(4.))
            .items_center()
            .cursor_pointer()
            .a11y_button("Draft updated since you edited it. Show the updated draft")
            .child(div().flex_none().pl(px(6.)).child(icon("notebook-pen", 14., t.text_secondary)))
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child("Draft updated"))
            .child(div().flex_1().min_w_0().truncate().text_color(t.text_secondary).group_hover("suggested-changed", move |d| d.text_color(lit)).child("Your message is unchanged."))
            .child(div().flex_none().pr(px(4.)).child(icon(if open { "chevron-down" } else { "chevron-up" }, 13., t.text_tertiary)))
            .child(
                div()
                    .id("suggested-changed-replace")
                    .flex_none()
                    .h(px(24.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .bg(button)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .cursor_pointer()
                    .hover(move |d| d.bg(button_hover))
                    .a11y_button("Replace your message with the updated draft")
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Replace your message with the updated draft. Nothing is sent.").build(window, cx))
                    .child("Replace")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.replace_with_changed(&replace, cx);
                    })),
            )
            .child(
                div()
                    .id("suggested-changed-keep")
                    .flex_none()
                    .size(px(24.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .a11y_button("Keep your message")
                    .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Keep your message").build(window, cx))
                    .child(icon("x", 14., t.text_secondary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.keep_over_changed(&keep, cx);
                    })),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.suggested.previewed = (this.suggested.previewed.as_deref() != Some(show.as_str())).then(|| show.clone());
                cx.notify();
            }));
        v_flex().id("suggested-changed-card").child(row).children(open.then(|| self.render_suggested_preview(draft, 24., t))).into_any_element()
    }

    /// Where a draft would go, in a word or two: a reply, or a message of
    /// its own (a channel's is a post), so that one which answers nothing
    /// is not looked for a thread to go in.
    fn suggested_kind(&self, draft: &SuggestedDraft) -> &'static str {
        match (&draft.reply_to, teams_model::is_channel(&draft.conversation)) {
            (Some(_), _) => "Reply",
            (None, true) => "New post",
            (None, false) => "New message",
        }
    }

    /// What a card or row says of a draft: nothing of its words while the
    /// screen is being shown to others.
    fn suggested_summary(&self, draft: &SuggestedDraft) -> String {
        match &self.body_smudge {
            Some(_) => "Suggested message".to_string(),
            None => draft.summary(),
        }
    }

    /// A draft's Insert and its cross, on its card or its row of the list.
    /// Insert puts the draft in the box and sends nothing, which its name
    /// and tip say ("Use" read as if it might send, Augie, 2026-12-03);
    /// the cross is for good, the feed told of it, and says so.
    fn suggested_controls(&self, draft: &SuggestedDraft, from: &str, t: &Theme, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let gone = SharedString::from(format!("Dismiss this draft for good: {from} is told, and takes it off its list"));
        let summary = self.suggested_summary(draft);
        let (use_id, dismiss_id) = (draft.id.clone(), draft.id.clone());
        // While its message is being found, Use waits.
        let seeking = self.suggested.seeking.as_ref().is_some_and(|seeking| seeking.draft == draft.id);
        let fetching = self.suggested.fetching.contains(&draft.id);
        let (waiting, seeking) = (seeking || fetching, seeking);
        let (hover_bg, use_bg, use_hover) = (t.overlay, t.overlay, t.overlay_strong);
        [
            div()
                .id(SharedString::from(format!("suggested-use-{}", draft.id)))
                .flex_none()
                .h(px(24.))
                .px(px(10.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .bg(use_bg)
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text)
                .cursor_pointer()
                .hover(move |d| d.bg(use_hover))
                .a11y_button(format!("Insert the suggested draft into your message: {summary}"))
                .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Put this draft in your message to read and edit. Nothing is sent until you send it.").build(window, cx))
                .child(match (fetching, seeking) {
                    (true, _) => "Getting its files…",
                    (false, true) => "Finding the message…",
                    (false, false) => "Insert",
                })
                .when(waiting, |d| d.opacity(0.6))
                // (A press here is not one on the card or row around it.)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !waiting {
                        this.use_suggested(&use_id, cx);
                    }
                }))
                .into_any_element(),
            div()
                .id(SharedString::from(format!("suggested-dismiss-{}", draft.id)))
                .flex_none()
                .size(px(24.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .a11y_button(format!("Dismiss the suggested draft for good: {summary}"))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(gone.clone()).build(window, cx))
                .child(icon("x", 14., t.text_secondary))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.dismiss_suggested_by_hand(&dismiss_id, cx);
                }))
                .into_any_element(),
        ]
    }

    /// Every draft suggested for this chat, the card opened into a list as
    /// the stash's is (`render_stash_menu`): its head closes it, a row is a
    /// draft with where it would go, its own Insert and its cross. A row
    /// pressed shows the draft's words whole under it, and one that
    /// answers a message goes to that message too.
    fn render_suggested_list(&self, here: &[&SuggestedDraft], from: &str, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let head = h_flex()
            .id("suggested-head")
            .min_h(px(24.))
            .px(px(6.))
            .gap(px(6.))
            .items_center()
            .rounded(px(8.))
            .cursor_pointer()
            .a11y_button("Close the list of suggested drafts")
            .child(icon("notebook-pen", 14., t.text_secondary))
            .child(div().flex_1().font_weight(FontWeight::MEDIUM).text_color(t.text).child(format!("Drafts from {from}")))
            .child(div().text_color(t.text_tertiary).child(here.len().to_string()))
            .child(icon("chevron-down", 14., t.text_tertiary))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_suggested_list(cx);
            }));
        let hover_bg = t.overlay;
        let rows = here.iter().map(|draft| {
            let target = draft.id.clone();
            let summary = self.suggested_summary(draft);
            let kind = self.suggested_kind(draft);
            let open = self.suggested.previewed.as_deref() == Some(draft.id.as_str());
            let row = h_flex()
                .id(SharedString::from(format!("suggested-row-{}", draft.id)))
                .min_h(px(28.))
                .pl(px(6.))
                .pr(px(2.))
                .gap(px(6.))
                .items_center()
                .rounded(px(8.))
                .cursor_pointer()
                .when(open, |d| d.bg(hover_bg))
                .hover(move |d| d.bg(hover_bg))
                .a11y_button(format!("{kind}: {summary}. Show the draft{}", if draft.reply_to.is_some() { " and the message it answers" } else { "" }))
                .child(icon(if draft.reply_to.is_some() { "reply" } else { "file" }, 14., t.text_tertiary))
                .child(div().flex_none().text_color(t.text_secondary).child(kind))
                .child(div().flex_1().min_w_0().truncate().text_color(t.text).child(summary))
                .children(self.suggested_files_mark(draft, t))
                .children(self.suggested_controls(draft, from, t, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.press_suggested_row(&target, cx)));
            v_flex().child(row).children(open.then(|| self.render_suggested_preview(draft, 26., t)))
        });
        v_flex()
            .id("suggested-list")
            .gap(px(2.))
            .a11y_list(format!("Drafts from {from}"))
            .child(head)
            .child(v_flex().id("suggested-rows").max_h(px(320.)).overflow_y_scroll().gap(px(1.)).children(rows))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.close_suggested_list(cx);
            }))
            .into_any_element()
    }

    /// A paperclip and how many files a draft comes with, where it has any.
    fn suggested_files_mark(&self, draft: &SuggestedDraft, t: &Theme) -> Option<gpui::Div> {
        let held = draft.attachments.len();
        (held > 0).then(|| h_flex().flex_none().gap(px(3.)).items_center().text_color(t.text_tertiary).child(icon("paperclip", 12., t.text_tertiary)).child(held.to_string()))
    }

    /// A draft's words whole, under its row and starting where its title
    /// does (`indent`): as they would be drawn once sent, on the banner
    /// itself with no frame of their own, scrolling where they are long,
    /// and the names of the files it comes with.
    fn render_suggested_preview(&self, draft: &SuggestedDraft, indent: f32, t: &Theme) -> AnyElement {
        // A channel's draft that answers nothing is a post of its own, and
        // says so in a line: pressed, it has no thread to open, which
        // "New post" on its row alone did not get across (Augie pressed
        // two looking for their thread, twice, 2026-12-03).
        let new_post = (draft.reply_to.is_none() && teams_model::is_channel(&draft.conversation)).then(|| {
            let channel = self.find_chat(&draft.conversation).map(|chat| self.shown_name(&chat.title)).unwrap_or_else(|| "this channel".to_string());
            format!("A new post for {channel}, not a reply: no thread exists for it yet. Insert puts it in \"Start a new post\" below.")
        });
        let words = match &self.body_smudge {
            Some(_) => div().text_color(t.text_secondary).child("Hidden while the screen is being shown.").into_any_element(),
            None => TextView::html(SharedString::from(format!("suggested-preview-{}", draft.id)), crate::util::compose_html(draft.text.trim())).style(Self::body_text_style(t)).selectable(true).into_any_element(),
        };
        div()
            .id(SharedString::from(format!("suggested-words-{}", draft.id)))
            .ml(px(indent))
            .mr(px(8.))
            .mt(px(2.))
            .mb(px(6.))
            .max_h(px(180.))
            .overflow_y_scroll()
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(t.text)
            .children(new_post.map(|note| div().mb(px(6.)).text_size(px(12.)).line_height(px(16.)).text_color(t.text_secondary).child(note)))
            .child(words)
            .children((!draft.attachments.is_empty() && self.body_smudge.is_none()).then(|| {
                let names: Vec<&str> = draft.attachments.iter().map(|file| file.name.as_str()).collect();
                h_flex().mt(px(6.)).gap(px(5.)).items_center().text_size(px(12.)).text_color(t.text_secondary).child(icon("paperclip", 12., t.text_tertiary)).child(div().flex_1().min_w_0().child(names.join(", ")))
            }))
            .into_any_element()
    }

    /// A row of the list pressed: its draft's words are shown under it (or
    /// put away again), and the message it answers is gone to.
    fn press_suggested_row(&mut self, id: &str, cx: &mut Context<Self>) {
        let open = self.suggested.previewed.as_deref() == Some(id);
        self.suggested.previewed = (!open).then(|| id.to_string());
        if !open {
            self.show_suggested_target(id, cx);
        }
        cx.notify();
    }

    /// A card pressed: the drafts for this chat, listed, with the words
    /// of the one the card named already shown whole (and the message it
    /// answers gone to), so one press reads a draft. It had taken three:
    /// the card, then its row (Augie, 2026-12-03).
    fn toggle_suggested_list(&mut self, cx: &mut Context<Self>) {
        let here = chat!(self).selected.clone();
        self.suggested.listed_for = if self.suggested.listed_for == here { None } else { here };
        self.suggested.previewed = None;
        let first = self.suggested.listed_for.as_deref().and_then(|selected| self.suggested.waiting().find(|draft| draft.is_for(selected))).map(|draft| draft.id.clone());
        if let Some(first) = first {
            self.press_suggested_row(&first, cx);
        }
        // (The box's keys close it: Escape is the box's to hear.)
        chat!(self).composer_focus_pending = true;
        cx.notify();
    }

    /// Whether the list of this chat's drafts is open over the pane's box.
    pub(in crate::ui) fn suggested_list_open_here(&self) -> bool {
        let Some(conversation) = chat!(self).selected.as_deref() else { return false };
        self.suggested.listed_for.as_deref() == Some(conversation) && self.suggested.waiting().any(|draft| draft.is_for(conversation))
    }

    pub(in crate::ui) fn close_suggested_list(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.suggested.listed_for.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// The chats with drafts waiting, for the sidebar's list of them: a
    /// row a chat, in the feed's order, with its first draft's words and
    /// how many it has.
    pub(super) fn draft_rows(&self) -> Vec<DraftRowVm> {
        let mut rows: Vec<DraftRowVm> = Vec::new();
        // (One already in its box is still to be sent, so still listed.)
        for draft in self.suggested.drafts.iter().filter(|draft| !self.suggested.settled.contains(&draft.id)) {
            match rows.iter_mut().find(|row| row.conversation == draft.conversation) {
                Some(row) => row.count += 1,
                None => rows.push(DraftRowVm {
                    conversation: draft.conversation.clone(),
                    chat: self.find_chat(&draft.conversation).cloned(),
                    line: self.suggested_summary(draft),
                    reply: draft.reply_to.is_some(),
                    count: 1,
                }),
            }
        }
        // The chats with a change proposed to a message already sent.
        for edit in self.suggested.edits.iter().filter(|edit| !self.suggested.settled.contains(&edit.id)) {
            match rows.iter_mut().find(|row| row.conversation == edit.conversation) {
                Some(row) => row.count += 1,
                None => rows.push(DraftRowVm {
                    conversation: edit.conversation.clone(),
                    chat: self.find_chat(&edit.conversation).cloned(),
                    line: match &self.body_smudge {
                        Some(_) => "Suggested edit".to_string(),
                        None => format!("Edit: {}", edit.summary()),
                    },
                    reply: false,
                    count: 1,
                }),
            }
        }
        rows
    }

    /// A row of the sidebar's drafts pressed: its chat, where the draft
    /// stands over the box.
    pub(in crate::ui) fn open_suggested_chat(&mut self, conversation: &str, cx: &mut Context<Self>) {
        let title = self.find_chat(conversation).map(|chat| chat.title.clone()).unwrap_or_default();
        self.select_conversation(conversation.to_string(), title, cx);
        // Its one draft answering a message, that message is where to go.
        let here: Vec<String> = self.suggested.waiting().filter(|draft| draft.conversation == conversation).map(|draft| draft.id.clone()).collect();
        if let [only] = here.as_slice() {
            self.show_suggested_target(only, cx);
        } else if let (true, Some((message, thread))) = (here.is_empty(), self.suggested_edit_target(conversation)) {
            // No draft, but a change proposed to a message: that message.
            chat!(self).pending_jump = Some(PendingJump { conv: conversation.to_string(), id: message, pages_left: 8, phase: JumpPhase::Seek });
            if let Some(thread) = thread {
                self.set_open_thread(Some(thread), cx);
            }
            cx.notify();
        }
    }

    /// Settings' Save: the address and token as typed there.
    pub(in crate::ui) fn save_draft_feed_settings(&mut self, cx: &mut Context<Self>) {
        let url = self.draft_feed_url_input.read(cx).value().to_string();
        let token = self.draft_feed_token_input.read(cx).value().to_string();
        self.set_draft_feed(&url, &token, cx);
    }

    /// What Settings says of the feed.
    pub(in crate::ui) fn draft_feed_state(&self) -> String {
        let suggested = &self.suggested;
        match (&suggested.source, &suggested.problem, suggested.answered) {
            (None, ..) => "Off. Give a feed's address to have its drafts shown over the chats they are for.".to_string(),
            (Some(_), Some(problem), _) => problem.clone(),
            (Some(source), None, None) => format!("Asking {}.", source.url),
            (Some(_), None, Some(at)) => {
                let waiting = suggested.waiting().count();
                let from = if suggested.name.is_empty() { "The feed" } else { suggested.name.as_str() };
                format!("{from} lists {waiting} draft{} to use. It last answered at {}.", if waiting == 1 { "" } else { "s" }, at.format("%-I:%M %p"))
            }
        }
    }
}
