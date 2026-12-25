//! The composer, as the GPUI app's (`src/ui/composer.rs`,
//! `src/ui/app/composer.rs`, `src/ui/app/rich_composer.rs`): a box under
//! each pane's transcript whose text is the markdown it sends. Enter
//! sends, Shift+Enter breaks the line; the box grows with its text. With
//! the GPUI app's `composer_rich_text` on, its markdown is styled as it
//! will look (the markers stay as typed), each picked person's `@name`
//! and each staged picture's `[image N]` is drawn as a chip and each emoji
//! as Teams' picture (`art.rs`); off, it is plain text. An `@` opens the mention picker; emoji come from the emoji
//! button's grid; a pasted or attached picture or file is staged beside
//! the box. Up in an empty box edits our last message.
//!
//! The box's own state is the window's ([`Composer`], in `WinUi`, where a
//! text field's lens reaches it); what outlives a chat switch is the
//! model's ([`ComposeModel`]): the drafts (`drafts.json`, read at start and
//! written only by the live copy, merged over what the file holds), what
//! each chat had staged, the channels' rosters and the custom emoji.
//!
//! An observer's client refuses every write but those to the notes chat:
//! the box says so, and a send it refuses leaves the text where it was.

mod art;
mod cache;
mod chips;
mod emoji;
mod keys;
mod picker;
mod send;
mod stage;
mod stash;
pub mod suggested;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use rune::TextEdit;
use teams_core::util::Mention;
use teams_model::composer::ReplyTo;
use teams_model::drafts::Drafts;
use teams_model::send::Outgoing;

pub use art::{BoxEmoji, note_scale};
pub use emoji::{EmojiGlyphs, EmojiTable};
pub use picker::{Picker, PickerItem};
pub use send::{Sending, read_only_note};
pub use stage::{Staged, StagedFile, StagedImage, StagedName};
pub use stash::MessageStash;
pub(crate) use view::{MAX_W, SIDE_PAD};
pub use view::{drop_zone, key_path, mentions_key, toast, view};

use crate::state::{Pane, Teams};

/// A pane's composer.
#[derive(Default)]
pub struct Composer {
    /// The box's text: the markdown it sends.
    pub edit: TextEdit,
    pub stash_selection: Option<usize>,
    pub completed_shortcode: Option<String>,
    /// The list of several drafts shows none of them whole (Escape, a
    /// press on the one shown, an Insert).
    pub suggestions_folded: bool,
    pub previewed_suggestion: Option<String>,
    pub pending_suggestion: Option<suggested::Insert>,
    pub unreached_suggestion: Option<String>,
    pub fetching_suggestion: Option<String>,
    pub draft_feedback: Option<suggested::Feedback>,
    pub draft_feedback_text: TextEdit,
    /// People picked into the text: their `@name` is a chip, and a mention
    /// once sent.
    pub mentions: Vec<Mention>,
    /// What goes with the next message besides its text.
    pub staged: Staged,
    /// A reply to a message, or an edit of one of ours.
    pub context: Context,
    /// While the box is an edit's (until it lands or is let go): what the
    /// chat's own draft had besides its words, which the drafts keep.
    set_aside: Option<Stash>,
    /// The mention picker over the box while an `@query` is typed.
    pub picker: Option<Picker>,
    /// A send or an edit on its way.
    pub sending: Option<Sending>,
    /// The box had the keyboard when its send went (the box takes no
    /// typing meanwhile): it has it back when the send lands.
    pub refocus: bool,
    /// The last send that failed (not one refused), kept for Retry.
    pub failed: Option<FailedSend>,
    /// What the line under the box says instead of its hint.
    pub note: Option<Note>,
    /// The conversation we last said we were typing in, and when (the
    /// poll clock).
    pub typing_sent: Option<(String, f64)>,
    /// The toast over the transcript, about a send, an edit or a delete.
    pub toast: Option<Toast>,
    /// Counts the pictures staged, for their thumbnails' keys.
    pub staged_seq: u64,
    /// Each file of a send going up, by `<pending id>/<name>`: the bytes
    /// its upload has sent (which the upload counts as it goes) and its
    /// size, for its card's progress (the GPUI app's `upload_progress`).
    pub uploads: HashMap<String, (Arc<AtomicU64>, u64)>,
    /// In-flight sends, failed sends, active uploads and pending transcript
    /// rows kept per conversation while another conversation is open.
    pub(crate) in_flight: HashMap<String, InFlight>,
    /// How many of the window's drop targets that stage on this pane a
    /// file drag is over (the pane's, the window's): its drop zone shows
    /// while any is.
    pub drop_over: u8,
    /// Per-composer cached markup, quote, chip and emoji analysis.
    cache: cache::ComposerCache,
}

/// What the composer is doing besides writing a new message.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Context {
    #[default]
    New,
    /// Replying to a message, quoted over the box.
    Reply(ReplyTo),
    /// Editing one of ours.
    Edit(Editing),
}

/// One of our messages being edited.
#[derive(Clone, Debug, PartialEq)]
pub struct Editing {
    pub id: String,
    /// Compare the saved words with the editor's own starting Markdown.
    original: Arc<str>,
    /// The pictures it already had, as their tags: `[image 1]` to their
    /// count in the box stand for them, and a staged picture's token
    /// counts on from there.
    pub images: Vec<String>,
    /// What each is drawn from, in the strip over the box, one for one
    /// with `images` (none for a picture the window can't draw).
    pub shown: Vec<Option<crate::media::Pic>>,
}

/// What the box held as a send left it.
#[derive(Clone)]
pub struct Unsent {
    pub text: String,
    pub mentions: Vec<Mention>,
    pub staged: Staged,
    pub context: Context,
}

/// Keep the original Markdown with the wire payload through every retry.
pub struct FailedSend {
    outgoing: Outgoing,
    unsent: Unsent,
    suggestion: Option<suggested::Submission>,
}

/// In-flight or unsettled send state preserved across conversation switches.
#[derive(Default)]
pub(crate) struct InFlight {
    pub(crate) sending: Option<Sending>,
    pub(crate) refocus: bool,
    pub(crate) failed: Option<FailedSend>,
    pub(crate) toast: Option<Toast>,
    pub(crate) uploads: HashMap<String, (Arc<AtomicU64>, u64)>,
    pub(crate) pending_rows: Vec<teams_model::MessageVm>,
}

impl InFlight {
    pub(crate) fn is_empty(&self) -> bool {
        self.sending.is_none()
            && self.failed.is_none()
            && self.uploads.is_empty()
            && self.pending_rows.is_empty()
    }
}

/// The line under the box, when it says more than its hint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The client refused the send: this copy is an observer.
    Refused(String),
    /// Something couldn't be staged, or a delete or edit failed.
    Problem(String),
}

/// The toast over the foot of the transcript: a line that goes after a
/// while, with Retry while it is about a send that failed.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    /// Selected at render time, including Copy, if streamer mode changes.
    masked: Option<String>,
    /// When it showed, on the poll clock.
    pub at: f64,
    pub copy: rune_kit::CopyButtonState,
}

/// How long a toast shows (seconds), unless it offers Retry or takes
/// reading (`notice::shown_for`: a failure, or words too long for a
/// glance, stay thirty).
pub const TOAST_FOR: f64 = 8.0;

/// What outlives a chat switch.
#[derive(Default)]
pub struct ComposeModel {
    /// Unsent text by conversation.
    pub drafts: Drafts,
    draft_replies: HashMap<String, ReplyTo>,
    reply_changes: HashMap<String, Option<ReplyTo>>,
    /// Each conversation's staged pictures and files and picked people
    /// while another chat is open (the GPUI app's `staged_drafts`).
    pub stashed: HashMap<String, Stash>,
    pub message_stash: MessageStash,
    pub suggested: suggested::Suggested,
    /// Member ids by roster thread. Names resolve independently in the sidebar.
    pub channel_members: HashMap<String, Vec<String>>,
    /// Rosters whose members are being asked for.
    pub members_asked: HashSet<String>,
    /// The tenant's custom emoji, whose `:name:` the send makes their
    /// pictures.
    pub emoji: EmojiTable,
}

/// The rest of a conversation's draft, kept while another chat is open.
#[derive(Clone, Default)]
pub struct Stash {
    pub staged: Staged,
    pub mentions: Vec<Mention>,
}

impl ComposeModel {
    fn note_reply(&mut self, conversation: &str, reply: Option<ReplyTo>) {
        if self.draft_replies.get(conversation) == reply.as_ref() {
            return;
        }
        match &reply {
            Some(reply) => self.draft_replies.insert(conversation.to_owned(), reply.clone()),
            None => self.draft_replies.remove(conversation),
        };
        self.reply_changes.insert(conversation.to_owned(), reply);
    }

    /// The draft of conversation `from`, with its files, people and reply,
    /// is `to`'s from now on.
    pub(crate) fn rename(&mut self, from: &str, to: &str) {
        self.drafts.rename(from, to);
        if let Some(stash) = self.stashed.remove(from) {
            self.stashed.insert(to.to_owned(), stash);
        }
        if let Some(reply) = self.draft_replies.get(from).cloned() {
            self.note_reply(from, None);
            self.note_reply(to, Some(reply));
        }
    }

    /// What the GPUI app's cache holds for the composers: the drafts and
    /// the custom emoji (read only). A cache on disk also gives the
    /// process its emoji table, which the send makes the official markup
    /// from, as the GPUI app's does.
    pub fn from_cache(cache: &crate::services::Cache) -> ComposeModel {
        use teams_core::api::models::EmojiCatalog;
        let catalog: Option<EmojiCatalog> = cache.load("emoji-catalog.json");
        if let Some(c) = &catalog {
            crate::reactions::sync_emoji_table(cache, c);
        }
        let drafts = Drafts::new(cache.load(teams_model::drafts::FILE).unwrap_or_default());
        let mut draft_replies: HashMap<String, ReplyTo> = cache.load("draft_replies.json").unwrap_or_default();
        draft_replies.retain(|conversation, _| drafts.get(conversation).is_some());
        ComposeModel {
            drafts,
            draft_replies,
            emoji: EmojiTable::new(cache.load("custom-emoji.json")),
            message_stash: MessageStash::load(cache),
            suggested: suggested::Suggested::load(cache),
            ..ComposeModel::default()
        }
    }
}

impl Stash {
    fn is_empty(&self) -> bool {
        self.staged.is_empty() && self.mentions.is_empty()
    }
}

impl Composer {
    /// The box's text as it will go: trimmed.
    pub fn text(&self) -> &str {
        self.edit.text.trim()
    }

    /// Something to send: text, or something staged.
    pub fn has_content(&self) -> bool {
        !self.text().is_empty() || !self.staged.is_empty()
    }

    /// Put `text` in the box, the caret at its end, keeping whether the
    /// box has the keyboard.
    pub fn set_text(&mut self, text: &str) {
        self.cache = cache::ComposerCache::default();
        let focused = self.edit.focused;
        self.edit = TextEdit::new(text);
        self.edit.focused = focused;
    }

    /// Replace the text as one undo step while preserving the editor.
    pub fn replace_text(&mut self, text: &str) {
        if text != self.edit.text {
            self.edit.undo_group(|edit| {
                edit.set_selection(0, edit.text.len());
                edit.insert(text);
            });
        }
    }

    /// Whether the box is an edit's: being written, or on its way.
    pub(crate) fn editing(&self) -> bool {
        self.set_aside.is_some()
    }

    /// Set the draft's pictures and people aside for an edit. Its files
    /// stay staged, for the next message.
    fn set_draft_aside(&mut self) {
        if self.set_aside.is_none() {
            let images = std::mem::take(&mut self.staged.images);
            self.set_aside = Some(Stash { staged: Staged { images, files: Vec::new() }, mentions: std::mem::take(&mut self.mentions) });
        }
    }

    /// Take the tokens of pictures the box does not have out of its text,
    /// which would send them as words. Whether there were any.
    fn drop_orphan_tokens(&mut self) -> bool {
        let text = stage::without_orphan_tokens(&self.edit.text, self.kept_images() + self.staged.images.len());
        let orphans = text != self.edit.text;
        if orphans {
            self.set_text(&text);
        }
        orphans
    }

    /// The edit's pictures, which hold the first `[image N]` numbers.
    pub fn kept_images(&self) -> usize {
        match &self.context {
            Context::Edit(e) => e.images.len(),
            _ => 0,
        }
    }

    /// The pictures the message being edited already had that are still
    /// in it: each one's number (from 1) whose `[image N]` token the box
    /// still holds, with what it is drawn from.
    pub fn kept_shown(&self) -> Vec<(usize, Option<&crate::media::Pic>)> {
        let Context::Edit(editing) = &self.context else { return Vec::new() };
        let tokens: Vec<usize> = teams_core::util::image_tokens(&self.edit.text).into_iter().map(|(_, n)| n).collect();
        editing.shown.iter().enumerate().map(|(ix, pic)| (ix + 1, pic.as_ref())).filter(|(n, _)| tokens.contains(n)).collect()
    }

    /// Whether the strip over the box has anything to show: staged
    /// pictures or files, or an edited message's own pictures.
    pub fn has_strip(&self) -> bool {
        !self.staged.is_empty() || !self.kept_shown().is_empty()
    }

    /// Whether a send or edit is in flight for the open chat or any
    /// background chat previously opened in this pane.
    pub fn has_sending(&self) -> bool {
        self.sending.is_some() || self.in_flight.values().any(|f| f.sending.is_some())
    }

    /// Whether a failed send awaits Retry in the open chat or any
    /// background chat previously opened in this pane.
    pub fn has_failed(&self) -> bool {
        self.failed.is_some() || self.in_flight.values().any(|f| f.failed.is_some())
    }
}

impl Teams {
    /// `pane`'s composer.
    pub fn composer(&self, pane: Pane) -> &Composer {
        &self.ui.composer[pane.ix()]
    }

    pub fn composer_mut(&mut self, pane: Pane) -> &mut Composer {
        &mut self.ui.composer[pane.ix()]
    }

    /// What `pane`'s empty box says, which is where its message goes (the
    /// GPUI app's `sync_composer_placeholders`): a reply in a thread, a new
    /// post in a channel, a message to whoever the chat is with.
    pub fn composer_placeholder(&self, pane: Pane) -> String {
        if pane == Pane::Forward {
            return "Add a message (optional)".to_owned();
        }
        if pane == Pane::Thread {
            return "Reply to this thread".to_owned();
        }
        let model = self.m.read();
        match model.open_id(pane) {
            Some(id) if teams_model::is_channel(id) => "Start a new post".to_owned(),
            Some(id) => match model.sidebar.title_of(id).filter(|title| !title.is_empty()) {
                Some(title) => format!("Message {}", crate::look::Look::current().shown(title)),
                None => "Type a message".to_owned(),
            },
            None => "Type a message".to_owned(),
        }
    }

    /// Whether the composer styles its markdown and draws chips (the GPUI
    /// app's `composer_rich_text`).
    pub fn composer_rich(&self) -> bool {
        self.m.read().prefs.composer_rich_text
    }

    /// Show the composer's formatting, or plain text: in this window only
    /// (the setting is the GPUI app's to save).
    pub fn set_composer_rich_text(&mut self, rich: bool) {
        self.m.write().prefs.composer_rich_text = rich;
        for pane in Pane::ALL {
            self.restyle_composer(pane);
        }
    }

    /// The chips in `pane`'s box, from its text: each picked person's
    /// `@name` and each staged picture's token as a pill (`mention:<mri>`,
    /// `image:<n>`), in a rich box; none in a plain one. A custom emoji's
    /// `:name:` stays text, as in the GPUI app. Its emoji's art is wanted.
    pub fn restyle_composer(&mut self, pane: Pane) {
        let rich = self.composer_rich();
        let c = &mut self.ui.composer[pane.ix()];
        if rich {
            let (_, marks) = c.cache.chips_and_marks(&c.edit.text, &c.mentions);
            if c.edit.marks() != marks.as_ref() {
                c.edit.set_marks(marks.to_vec());
            }
        } else {
            c.cache = cache::ComposerCache::default();
            if !c.edit.marks().is_empty() {
                c.edit.set_marks(Vec::new());
            }
        }
        self.want_box_art(pane);
    }

    /// The edit in `pane`'s box is over: the chat's draft comes back to
    /// it, pictures, people and reply too. What was put in the box while
    /// the edit was on its way (a picture dropped on it) stays, after it.
    pub(crate) fn end_edit(&mut self, pane: Pane) {
        let Some(aside) = self.composer_mut(pane).set_aside.take() else { return };
        let (draft, reply, suggested) = match self.open_id(pane) {
            Some(conv) => {
                let model = self.m.read();
                let compose = &model.compose;
                (compose.drafts.get(&conv).unwrap_or_default().to_owned(), compose.draft_replies.get(&conv).cloned(), compose.suggested.in_box.contains_key(&conv))
            }
            None => Default::default(),
        };
        let c = self.composer_mut(pane);
        let edited = matches!(c.context, Context::Edit(_));
        let since = if edited { String::new() } else { c.edit.text.clone() };
        let pictures = std::mem::replace(&mut c.staged.images, aside.staged.images);
        let people = std::mem::replace(&mut c.mentions, aside.mentions);
        c.context = reply.map_or(Context::New, Context::Reply);
        c.set_text(&draft);
        // (As in `restore_composer`.)
        if !suggested {
            c.drop_orphan_tokens();
        }
        if since.trim().is_empty() {
            self.restyle_composer(pane);
        } else {
            let text = teams_model::stash::Stash::restored_text(&c.edit.text, &since, c.staged.images.len());
            c.staged.images.extend(pictures);
            c.mentions.extend(people);
            c.set_text(&text);
            self.composer_changed(pane);
        }
        self.show_staged(pane);
    }

    /// `pane`'s conversation is being left: its text goes to the drafts,
    /// a reply stays with its draft, an edit ends, and what it staged and
    /// picked is kept for it (the GPUI app's `note_draft`,
    /// `stash_staged`).
    pub(crate) fn stash_composer(&mut self, pane: Pane) {
        let Some(conv) = self.open_id(pane) else { return };
        self.end_edit(pane);
        let pending_rows: Vec<teams_model::MessageVm> = self.m.read().panes[pane.ix()]
            .conv
            .as_ref()
            .filter(|c| c.id == conv)
            .map(|c| c.messages().iter().filter(|m| m.pending).cloned().collect())
            .unwrap_or_default();
        let c = &mut self.ui.composer[pane.ix()];
        let reply = match std::mem::take(&mut c.context) {
            Context::Reply(reply) => Some(reply),
            _ => None,
        };
        {
            let mut model = self.m.write();
            model.compose.drafts.note(&conv, &c.edit.text);
            model.compose.note_reply(&conv, reply);
        }
        let sending = c.sending.take();
        let refocus = std::mem::take(&mut c.refocus);
        let failed = c.failed.take();
        let toast = if failed.is_some() { c.toast.take() } else { c.toast = None; None };
        let uploads = std::mem::take(&mut c.uploads);
        let flight = InFlight { sending, refocus, failed, toast, uploads, pending_rows };
        if flight.is_empty() {
            c.in_flight.remove(&conv);
        } else {
            c.in_flight.insert(conv.clone(), flight);
        }
        let stash = Stash { staged: std::mem::take(&mut c.staged), mentions: std::mem::take(&mut c.mentions) };
        if stash.is_empty() {
            self.m.write().compose.stashed.remove(&conv);
        } else {
            self.m.write().compose.stashed.insert(conv, stash);
        }
        self.persist_drafts();
    }

    /// `pane`'s conversation was opened: its draft, staged attachments
    /// and picked people come back to the box, and nothing of the chat
    /// left stays (its picker, note). Any in-flight send, upload progress
    /// or unsettled pending rows for this conversation are restored too.
    pub(crate) fn restore_composer(&mut self, pane: Pane) {
        let Some(conv) = self.open_id(pane) else { return };
        let (draft, reply, suggested) = {
            let model = self.m.read();
            let compose = &model.compose;
            (compose.drafts.get(&conv).unwrap_or_default().to_owned(), compose.draft_replies.get(&conv).cloned(), compose.suggested.in_box.contains_key(&conv))
        };
        let stash = self.m.write().compose.stashed.remove(&conv).unwrap_or_default();
        let flight = self.ui.composer[pane.ix()].in_flight.remove(&conv).unwrap_or_default();
        let c = &mut self.ui.composer[pane.ix()];
        c.set_text(&draft);
        c.context = reply.map_or(Context::New, Context::Reply);
        c.staged = stash.staged;
        c.mentions = stash.mentions;
        // After a restart the words are here and the pictures staged with
        // them are not. (A suggested draft's are fetched again.)
        if !suggested {
            c.drop_orphan_tokens();
        }
        c.sending = flight.sending;
        c.refocus = flight.refocus;
        c.failed = flight.failed;
        c.toast = flight.toast;
        c.uploads = flight.uploads;
        c.picker = None;
        c.stash_selection = None;
        c.completed_shortcode = None;
        c.suggestions_folded = false;
        c.previewed_suggestion = None;
        c.pending_suggestion = None;
        c.unreached_suggestion = None;
        c.fetching_suggestion = None;
        c.draft_feedback = None;
        c.draft_feedback_text.clear();
        c.note = None;
        c.typing_sent = None;
        if !flight.pending_rows.is_empty() {
            let unsettled = self.unsettled_row(pane).map(str::to_owned);
            let mut g = self.m.write();
            let pane_model = &mut g.panes[pane.ix()];
            if let Some(open) = pane_model.conv.as_mut().filter(|c| c.id == conv) {
                let mut added = false;
                match &mut open.history {
                    crate::state::History::Known(messages) => {
                        for row in flight.pending_rows {
                            if !messages.iter().any(|m| m.id == row.id) {
                                messages.push(row);
                                added = true;
                            }
                        }
                        crate::sync::settle_pending_rows(messages, unsettled.as_deref(), false);
                    }
                    crate::state::History::NotCached => {
                        open.history = crate::state::History::Known(flight.pending_rows);
                        added = true;
                    }
                }
                if added {
                    pane_model.rev += 1;
                }
            }
        }
        self.restyle_composer(pane);
        self.show_staged(pane);
        self.channel_opened(pane);
    }

    /// The drafts to disk when any changed, merged over what the file
    /// holds now: the live copy only (an observer writes none of the state
    /// it shares, `store::save` refusing too).
    pub fn persist_drafts(&mut self) {
        if !self.svc.live() {
            return;
        }
        let (mut changes, replies) = {
            let mut model = self.m.write();
            let compose = &mut model.compose;
            if !compose.drafts.is_dirty() && compose.reply_changes.is_empty() {
                return;
            }
            (compose.drafts.take_changes(), std::mem::take(&mut compose.reply_changes))
        };
        let mut cache = self.svc.cache.clone();
        let save = move || {
            use teams_model::drafts::FILE;
            if changes.is_dirty() {
                let Some(existing) = draft_map(&cache, FILE) else { return };
                if let Some(merged) = changes.merge(existing)
                    && let Err(error) = cache.save(FILE, &merged) {
                    log::error!("Drafts were not saved: {error}");
                    return;
                }
            }
            if !replies.is_empty() {
                let file = "draft_replies.json";
                let Some(mut saved) = draft_map(&cache, file) else { return };
                for (conversation, reply) in replies {
                    match reply {
                        Some(reply) => saved.insert(conversation, reply),
                        None => saved.remove(&conversation),
                    };
                }
                if let Err(error) = cache.save(file, &saved) {
                    log::error!("Draft reply targets were not saved: {error}");
                }
            }
        };
        match self.svc.writer() {
            Some(writer) => writer.submit(save),
            None => save(),
        }
    }

    /// The text changed in `pane`'s box (typed, pasted, picked): its chips
    /// follow it, the picker follows the caret, the chat hears we are
    /// typing, and the draft is noted.
    pub(crate) fn composer_changed(&mut self, pane: Pane) {
        self.complete_emoji(pane);
        self.restyle_composer(pane);
        self.update_picker(pane);
        self.maybe_send_typing(pane);
        let Some(conv) = self.open_id(pane) else { return };
        self.suggestion_words_changed(pane, &conv);
        let c = &self.ui.composer[pane.ix()];
        if !c.editing() {
            let reply = match &c.context {
                Context::Reply(reply) => Some(reply),
                _ => None,
            };
            let mut model = self.m.write();
            let had_draft = model.compose.drafts.get(&conv).is_some();
            model.compose.drafts.note(&conv, &c.edit.text);
            if model.compose.draft_replies.get(&conv) != reply {
                model.compose.note_reply(&conv, reply.cloned());
            }
            // Visible rows read the current words. Only membership changes the list.
            if had_draft != model.compose.drafts.get(&conv).is_some() {
                drop(model);
                self.refresh_team_drafts();
            }
        }
    }

    /// Put the composer's keyboard focus in `pane`'s box.
    pub fn focus_composer(&mut self, pane: Pane) {
        self.composer_mut(pane).edit.focused = true;
    }

    /// Hand the keyboard back once what held it closes (the palette, the
    /// organization view), as the GPUI app's `composer_focus_pending`: to
    /// the main pane's box on the chat view with a chat open, else to the
    /// window, where nothing was focused.
    pub fn return_keyboard(&mut self) {
        if self.ui.shell.view == teams_model::AppView::Chat && self.open_id(Pane::Main).is_some() {
            self.focus_composer(Pane::Main);
        }
    }
}

/// Refuse to merge over unreadable drafts. Only a missing file is empty.
fn draft_map<T: serde::de::DeserializeOwned>(cache: &crate::Cache, file: &str) -> Option<HashMap<String, T>> {
    match cache.read(file).and_then(|bytes| match bytes {
        None => Ok(HashMap::new()),
        Some(bytes) => serde_json::from_slice(&bytes).map_err(std::io::Error::other),
    }) {
        Ok(map) => Some(map),
        Err(error) => {
            log::error!("Cannot read {file} ({error}). Leaving the existing drafts intact.");
            None
        }
    }
}
