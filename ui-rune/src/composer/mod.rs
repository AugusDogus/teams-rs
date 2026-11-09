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
mod chips;
mod emoji;
mod keys;
mod picker;
mod send;
mod stage;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use rune::{Mark, MarkRange, TextEdit};
use teams_core::util::{Mention, image_tokens, mention_spans};
use teams_model::composer::ReplyTo;
use teams_model::drafts::Drafts;
use teams_model::html::EmojiPicks;
use teams_model::send::Outgoing;

pub use art::{BoxEmoji, note_scale};
pub use chips::{BoxChip, Chip};
pub use emoji::{EmojiGlyphs, EmojiTable};
pub use picker::{Picker, PickerItem};
pub use send::{Sending, read_only_note};
pub use stage::{Staged, StagedFile, StagedImage, StagedName};
pub use view::{drop_zone, key_path, mentions_key, toast, view};

use crate::state::{Pane, Teams};

/// A pane's composer.
#[derive(Default)]
pub struct Composer {
    /// The box's text: the markdown it sends.
    pub edit: TextEdit,
    /// People picked into the text: their `@name` is a chip, and a mention
    /// once sent.
    pub mentions: Vec<Mention>,
    /// The emoticon each picked glyph stands for.
    pub emoji: EmojiPicks,
    /// What goes with the next message besides its text.
    pub staged: Staged,
    /// A reply to a message, or an edit of one of ours.
    pub context: Context,
    /// The mention picker over the box while an `@query` is typed.
    pub picker: Option<Picker>,
    /// A send or an edit on its way.
    pub sending: Option<Sending>,
    /// The box had the keyboard when its send went (the box takes no
    /// typing meanwhile): it has it back when the send lands.
    pub refocus: bool,
    /// The last send that failed (not one refused), kept for Retry.
    pub failed: Option<Outgoing>,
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
    /// How many of the window's drop targets that stage on this pane a
    /// file drag is over (the pane's, the window's): its drop zone shows
    /// while any is.
    pub drop_over: u8,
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
    /// The pictures it already had, as their tags: `[image 1]` to their
    /// count in the box stand for them, and a staged picture's token
    /// counts on from there.
    pub images: Vec<String>,
}

/// What the box held as a send left it.
#[derive(Clone)]
pub struct Unsent {
    pub text: String,
    pub mentions: Vec<Mention>,
    pub emoji: EmojiPicks,
    pub staged: Staged,
    pub context: Context,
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
    /// When it showed, on the poll clock.
    pub at: f64,
}

/// How long a toast shows (seconds), unless it offers Retry.
pub const TOAST_FOR: f64 = 8.0;

/// What outlives a chat switch.
#[derive(Default)]
pub struct ComposeModel {
    /// Unsent text by conversation.
    pub drafts: Drafts,
    /// Each conversation's staged pictures and files and picked people
    /// while another chat is open (the GPUI app's `staged_drafts`).
    pub stashed: HashMap<String, Stash>,
    /// A channel's members, for its mention picker: `(object id, name)`.
    pub channel_members: HashMap<String, Vec<(String, String)>>,
    /// Channels whose members are being asked for.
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
    pub emoji: EmojiPicks,
}

impl ComposeModel {
    /// What the GPUI app's cache holds for the composers: the drafts and
    /// the custom emoji (read only). A cache on disk also gives the
    /// process its emoji table, which the send makes the official markup
    /// from, as the GPUI app's does.
    pub fn from_cache(cache: &crate::services::Cache) -> ComposeModel {
        use teams_core::api::models::EmojiCatalog;
        let catalog: Option<EmojiCatalog> = cache.load("emoji-catalog.json");
        if let (crate::services::Cache::Disk(_), Some(c)) = (cache, &catalog) {
            teams_model::html::set_emoji_table(
                c.categories.iter().flat_map(|c| c.emoticons.iter()).filter_map(|e| e.unicode.clone().map(|u| (u, e.id.clone(), e.description.clone()))).collect(),
            );
        }
        ComposeModel {
            drafts: Drafts::new(cache.load(teams_model::drafts::FILE).unwrap_or_default()),
            emoji: EmojiTable::new(cache.load("custom-emoji.json")),
            ..ComposeModel::default()
        }
    }
}

impl Stash {
    fn is_empty(&self) -> bool {
        self.staged.is_empty() && self.mentions.is_empty() && self.emoji.is_empty()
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
        let focused = self.edit.focused;
        self.edit = TextEdit::new(text);
        self.edit.focused = focused;
    }

    /// The edit's pictures, which hold the first `[image N]` numbers.
    pub fn kept_images(&self) -> usize {
        match &self.context {
            Context::Edit(e) => e.images.len(),
            _ => 0,
        }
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
        let marks: Vec<MarkRange> = if rich {
            let text = &c.edit.text;
            let mut marks: Vec<MarkRange> =
                mention_spans(text, &c.mentions).into_iter().map(|(range, ix)| MarkRange::new(range, Mark::Pill(format!("mention:{}", c.mentions[ix].mri)))).collect();
            marks.extend(image_tokens(text).into_iter().map(|(range, n)| MarkRange::new(range, Mark::Pill(format!("image:{n}")))));
            marks.sort_by_key(|m| m.start);
            marks
        } else {
            Vec::new()
        };
        if c.edit.marks() != marks.as_slice() {
            c.edit.set_marks(marks);
        }
        self.want_box_art(pane);
    }

    /// `pane`'s conversation is being left: its text goes to the drafts
    /// (an edit's doesn't: the chat's draft from before it is kept), an
    /// edit or a reply ends with it (an edit's pictures and people with
    /// it), and what it staged and picked is kept for it (the GPUI app's
    /// `note_draft`, `stash_staged`).
    pub(crate) fn stash_composer(&mut self, pane: Pane) {
        let Some(conv) = self.open_id(pane) else { return };
        let c = &mut self.ui.composer[pane.ix()];
        let editing = matches!(c.context, Context::Edit(_));
        if !editing {
            self.m.write().compose.drafts.note(&conv, &c.edit.text);
        }
        c.context = Context::New;
        if editing {
            c.staged = Staged::default();
            c.mentions.clear();
            c.emoji.clear();
        }
        let stash = Stash { staged: std::mem::take(&mut c.staged), mentions: std::mem::take(&mut c.mentions), emoji: std::mem::take(&mut c.emoji) };
        if stash.is_empty() {
            self.m.write().compose.stashed.remove(&conv);
        } else {
            self.m.write().compose.stashed.insert(conv, stash);
        }
        self.persist_drafts();
    }

    /// `pane`'s conversation was opened: its draft, staged attachments
    /// and picked people come back to the box, and nothing of the chat
    /// left stays (its picker, note).
    pub(crate) fn restore_composer(&mut self, pane: Pane) {
        let Some(conv) = self.open_id(pane) else { return };
        let draft = self.m.read().compose.drafts.get(&conv).unwrap_or_default().to_owned();
        let stash = self.m.write().compose.stashed.remove(&conv).unwrap_or_default();
        let c = &mut self.ui.composer[pane.ix()];
        c.set_text(&draft);
        c.staged = stash.staged;
        c.mentions = stash.mentions;
        c.emoji = stash.emoji;
        c.picker = None;
        c.note = None;
        c.typing_sent = None;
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
        use teams_model::drafts::FILE;
        self.m.write().compose.drafts.persist(|| teams_core::store::load(FILE), |merged| teams_core::store::save(FILE, merged));
    }

    /// The text changed in `pane`'s box (typed, pasted, picked): its chips
    /// follow it, the picker follows the caret, the chat hears we are
    /// typing, and the draft is noted.
    pub(crate) fn composer_changed(&mut self, pane: Pane) {
        self.restyle_composer(pane);
        self.update_picker(pane);
        self.maybe_send_typing(pane);
        let Some(conv) = self.open_id(pane) else { return };
        let c = &self.ui.composer[pane.ix()];
        if !matches!(c.context, Context::Edit(_)) {
            let text = c.edit.text.clone();
            self.m.write().compose.drafts.note(&conv, &text);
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
