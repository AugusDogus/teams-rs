//! A chat pane: the state of one open conversation (its transcript,
//! composer, thread panel and menus). There are two, the main window's and
//! the meeting's, so a DM can stay open beside a call's chat.
//!
//! The chat code was written for one open conversation and reads it as
//! "the" one; rather than thread a pane through every function, the app
//! keeps a *current* pane ([`AppRoot::pane`], read through [`chat!`]) and
//! sets it at every way in: each window's and pane's render, an invisible
//! layer over a pane's elements that claims any mouse or key event before
//! the elements' own handlers ([`AppRoot::pane_scope`]), the composer
//! views and the input subscriptions (each bound to a pane), and the
//! callbacks of requests a pane started (they carry it along).

use super::*;

/// Which pane: the index into [`AppRoot::panes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// The main window's chat, what the sidebar selects.
    Main = 0,
    /// The call's chat, in the meeting window or beside the stage.
    Meeting = 1,
    /// A channel post's thread, in the panel beside the main pane: the
    /// chain's own conversation (`<channel>;messageid=<root>`).
    Thread = 2,
    /// The forward dialog's message box: a pane with no conversation, there
    /// for its composer, so that a message typed anywhere is typed in the
    /// same box (its emoji, its `:name` list, its spelling).
    Forward = 3,
}

impl Pane {
    pub(in crate::ui) const ALL: [Pane; 4] = [Pane::Main, Pane::Meeting, Pane::Thread, Pane::Forward];

    /// A box that takes words alone: nothing is attached in it, and what
    /// is around it sends (the forward dialog's button).
    pub(in crate::ui) fn words_only(self) -> bool {
        self == Pane::Forward
    }
}

/// The current pane's state, as a place expression (so its fields borrow
/// apart from the app's other fields, as they did when they were the
/// app's own).
macro_rules! chat {
    ($app:expr) => {
        $app.panes[$app.pane as usize]
    };
}

/// One open conversation and everything drawn for it.
pub struct ChatPane {
    /// The pane's text-selection group: a drag that begins in this pane's
    /// transcript never reaches another pane's text in the same window.
    pub(super) selection_group: gpui_base::TextSelectionGroupId,
    pub(super) selected: Option<String>,
    pub(super) selected_title: String,
    pub(super) messages: Vec<MessageVm>,
    pub(super) last_message_id: Option<String>,
    /// The `syncState` URL of the page last fetched for the conversation, for a delta refresh.
    pub(super) messages_sync: Option<(String, String)>,
    /// The `backwardLink` of the oldest page loaded, for endless history.
    pub(super) messages_back: Option<(String, String)>,
    pub(super) messages_back_loading: bool,
    pub(super) read_receipts_at: Option<std::time::Instant>,
    pub(super) transcript_list: ListState,
    pub(super) body_states: HashMap<String, (String, Entity<TextViewState>)>,
    pub(super) copy_handles: HashMap<String, gpui_base::TextSelectionHandle>,
    pub(super) transcript_order_base: u64,
    pub(super) transcript_items: Vec<(String, u64)>,
    pub(super) transcript_last_own: Option<usize>,
    /// The messages that have had a receipt's line under them since the
    /// transcript's last message became the one it is (its id is kept
    /// beside them): see `AppRoot::note_receipt_lines`.
    pub(super) receipt_lines: (Option<String>, Vec<String>),
    pub(super) transcript_reset: bool,
    pub(super) transcript_following_on_leave: bool,
    pub(super) read_sent: Option<(String, String)>,
    pub(super) read_until: Option<i64>,
    pub(super) read_by_member: HashMap<String, i64>,
    pub(super) seen_hover: HoverIntent,
    pub(super) reaction_hover: HoverIntent,
    pub(super) reaction_hover_key: Option<(String, String)>,
    pub(super) pending_jump: Option<PendingJump>,
    pub(super) flash_msg: Option<(String, std::time::Instant)>,
    pub(super) members_btn_zone: Zone,
    pub(super) composer: Entity<ComposerView>,
    pub(super) transcript_bar: std::rc::Rc<ScrollbarState>,
    pub(super) autoscroll: Option<AutoScroll>,
    pub(super) transcript_smooth: SmoothScroll,
    pub(super) input: Entity<TextareaState>,
    /// The box's text with its marks, and what styles the box.
    pub(super) rich: super::rich_composer::RichComposer,
    pub(super) hovered_msg: Option<MsgLoc>,
    pub(super) reaction_picker: Option<(String, gpui::Point<Pixels>)>,
    pub(super) msg_menu: Option<(MsgLoc, gpui::Point<Pixels>)>,
    pub(super) menu_link: Option<String>,
    /// What the composer says while empty, as last set (see
    /// `sync_composer_placeholders`).
    pub(super) placeholder: String,
    pub(super) loading_messages_since: Option<std::time::Instant>,
    /// Message being replied to, shown as a chip over the composer.
    pub(super) composing_reply: Option<ReplyTo>,
    /// Images pasted into the composer, staged until Enter sends them.
    pub(super) pending_images: Vec<PendingImage>,
    /// The pictures the message being edited already had: `[image N]`
    /// tokens 1 to their count in the box stand for them, and a staged
    /// picture's token counts on from there.
    pub(super) editing_images: Vec<KeptPicture>,
    /// Other files staged to send, shown as cards in the box.
    pub(super) pending_files: Vec<PendingFile>,
    /// Files from outside are being dragged over the window: the transcript
    /// shows a drop zone.
    pub(super) file_drag_over: bool,
    /// Uploads under way, by `<pending message id>/<file name>`: bytes
    /// landed so far, and the file's size.
    pub(super) upload_progress: HashMap<String, (Arc<std::sync::atomic::AtomicU64>, u64)>,
    /// Text (an emoji) to insert into the composer on the next frame, which
    /// has the window the input needs.
    pub(super) composer_insert_pending: Option<String>,
    /// A replacement queued for the composer (a picked mention going in
    /// over its `@query`), applied at the next render, where the window
    /// is at hand.
    pub(super) composer_replace_pending: Option<(std::ops::Range<usize>, String)>,
    /// The @mention picker, while an `@query` is being typed.
    pub(in crate::ui) mention_picker: Option<MentionPicker>,
    /// The `:name` list over the composer (see `emoji_complete`).
    pub(in crate::ui) emoji_completion: Option<super::EmojiCompletion>,
    /// The text a `:name:` was last made its emoji in, and the text that
    /// made: come back to from the second by an undo, the first is left
    /// as typed.
    pub(super) emoji_close_undone: Option<(String, String)>,
    /// People picked into the composer so far: their `@name` is drawn as
    /// a chip and becomes a mention when the message goes out. The box's
    /// styler holds the same list.
    pub(super) composer_mentions: std::rc::Rc<std::cell::RefCell<Vec<crate::util::Mention>>>,
    /// The "new messages" line: drawn before the first message from someone
    /// else newer than this (the read position when the chat was opened
    /// unread), until the next chat is opened.
    pub(super) unread_divider_after: Option<i64>,
    /// The open group's member list popover, while open.
    pub(super) members_menu: Option<gpui::Point<Pixels>>,
    /// The message a delete is being confirmed for, while its dialog is
    /// open.
    pub(super) delete_confirm: Option<super::delete_confirm::DeleteConfirm>,
    /// What the box's right-click menu shows, as of the last right-click.
    pub(super) composer_menu: super::spelling::ComposerMenu,
    /// The last send that failed, kept so the toast can retry it.
    pub(super) failed_send: Option<Outgoing>,
    /// Channels: replies per thread root, shown in the thread panel.
    pub(super) channel_threads: HashMap<String, Vec<MessageVm>>,
    /// The Files panel of the open channel, when it is showing.
    pub(super) channel_files: Option<FilesPanel>,
    /// The thread panel's root message id, while open.
    pub(super) open_thread: Option<String>,
    /// The panel sliding open (width eased from zero).
    pub(super) thread_slide: Option<WidthTween>,
    /// Focus the composer at the next render: a chat was just opened, so
    /// typing should go straight into it.
    pub(super) composer_focus_pending: bool,
    /// The roster peek attached to the open chat's live call, by call id.
    pub(super) meeting_peek: Option<(String, crate::call::RosterPeek)>,
    /// Who that call's roster says is in it.
    pub(super) meeting_roster: Vec<crate::call::CallParticipant>,
    /// Id of our message being edited in the composer.
    pub(super) editing_msg: Option<String>,
    /// Text to put in the composer on the next frame (needs the window).
    pub(super) pending_prefill: Option<String>,
    /// The text waiting in `pending_prefill` goes in as an edit of the
    /// box, which Undo takes back (a suggested draft, put in with Tab or
    /// Insert), not as the box's new starting text.
    pub(super) prefill_undoable: bool,
    /// The reactor bar over the hovered message (`hovered_msg`): anchor is
    /// the bubble, panel the bar.
    pub(super) msg_hover: HoverIntent,
    /// Painted bounds of the transcript column, so the hover zones stop at
    /// its edges (a bubble scrolled partly under the header still records
    /// its full bounds).
    pub(super) transcript_zone: Zone,
    /// Where each transcript row was last painted (its message's index,
    /// its top and its bottom in the window): which message is at the top
    /// is read from these, the list not saying while it follows its end.
    pub(super) row_spans: std::rc::Rc<std::cell::RefCell<Vec<(usize, f32, f32)>>>,
    /// The composer overlay's painted bounds: it floats over the bottom of
    /// the transcript, which keeps that much clear.
    pub(super) composer_zone: Zone,
    /// The conversation we last said we were typing in, and when.
    pub(super) typing_sent: Option<(String, std::time::Instant)>,
    pub(super) sending: bool,
    pub(super) pending_clear: bool,
    /// The members menu's Leave is armed (a second click leaves).
    pub(super) leave_armed: bool,
    /// The member row under the pointer, whose remove button shows.
    pub(super) member_hovered: Option<String>,
    /// How much of the chat's history the people being added get.
    pub(super) add_history: HistoryShare,
}

/// What a chat's composer says while empty.
const COMPOSER_PLACEHOLDER: &str = "Type a message";

impl ChatPane {
    /// A pane with nothing open, its composer and thread input made and
    /// wired to the app (their events act on this pane).
    pub(super) fn new(pane: Pane, emoji_art: &std::rc::Rc<std::cell::RefCell<super::rich_composer::EmojiArt>>, window: &mut Window, cx: &mut Context<AppRoot>) -> Self {
        let input = cx.new(|cx| {
            // A textarea that wraps and grows with the message (up to
            // sixteen lines: a picture in it stands some eight tall);
            // Enter sends, Shift+Enter breaks a line.
            TextareaState::new(window, cx).placeholder(COMPOSER_PLACEHOLDER).auto_grow(1, 16).submit_on_enter(true)
        });
        let composer = {
            let app = cx.entity().downgrade();
            cx.new(|_| ComposerView::new(app, input.clone(), pane))
        };
        let rich = super::rich_composer::RichComposer::new(emoji_art.clone(), cx.entity().downgrade(), pane, cx);
        cx.subscribe(&input, move |this, _input, event: &InputEvent, cx| {
            this.enter(pane);
            match event {
                // Shift+Enter is a line break; plain Enter sends, or takes the
                // mention picker's choice while it's up.
                InputEvent::PressEnter { shift: false, .. } => {
                    if this.restore_highlighted_stash(cx) {
                    } else if chat!(this).mention_picker.is_some() {
                        this.pick_selected_mention(cx);
                    } else if this.pick_selected_emoji_completion(cx) {
                    } else if pane == Pane::Forward {
                        this.send_forward(cx);
                    } else {
                        this.send_current_message(cx);
                    }
                }
                InputEvent::Change => {
                    // The stash's list is of an untouched box.
                    this.close_stash_menu(cx);
                    // A suggested draft cleared out of the box is suggested again.
                    let words = this.composer_markdown(cx);
                    if words.trim().is_empty() {
                        this.suggested_emptied(cx);
                    } else {
                        this.suggested_back_in_box(&words, cx);
                    }
                    this.on_composer_text_changed(cx);
                    this.update_mention_picker(cx);
                    this.update_emoji_completion(cx);
                    this.maybe_send_typing(cx);
                    this.note_draft(cx);
                }
                _ => {}
            }
        })
        .detach();
        Self {
            selection_group: gpui_base::TextSelectionGroupId::new(),
            selected: None,
            selected_title: "Select a chat".into(),
            messages: Vec::new(),
            last_message_id: None,
            messages_sync: None,
            messages_back: None,
            messages_back_loading: false,
            read_receipts_at: None,
            transcript_list: ListState::new(0, ListAlignment::Bottom, px(600.)),
            body_states: HashMap::new(),
            copy_handles: HashMap::new(),
            transcript_order_base: 0,
            transcript_items: Vec::new(),
            transcript_last_own: None,
            receipt_lines: (None, Vec::new()),
            transcript_reset: false,
            transcript_following_on_leave: false,
            read_sent: None,
            read_until: None,
            read_by_member: HashMap::new(),
            seen_hover: HoverIntent::default().with_grace(Duration::from_millis(80)).with_open_delay(Duration::from_millis(350)),
            reaction_hover: HoverIntent::default().with_grace(Duration::from_millis(80)).with_open_delay(Duration::from_millis(350)),
            reaction_hover_key: None,
            pending_jump: None,
            flash_msg: None,
            members_btn_zone: Zone::default(),
            composer,
            transcript_bar: ScrollbarState::new(),
            autoscroll: None,
            transcript_smooth: SmoothScroll::default(),
            composer_mentions: rich.styler.mentions.clone(),
            rich,
            input,
            hovered_msg: None,
            reaction_picker: None,
            msg_menu: None,
            menu_link: None,
            placeholder: COMPOSER_PLACEHOLDER.to_string(),
            loading_messages_since: None,
            composing_reply: None,
            pending_images: Vec::new(),
            editing_images: Vec::new(),
            pending_files: Vec::new(),
            file_drag_over: pane == Pane::Main && std::env::var_os("TEAMS_DEBUG_DROPZONE").is_some(),
            upload_progress: HashMap::new(),
            composer_insert_pending: None,
            composer_replace_pending: None,
            mention_picker: None,
            emoji_completion: None,
            emoji_close_undone: None,
            unread_divider_after: None,
            members_menu: None,
            composer_menu: Default::default(),
            delete_confirm: None,
            failed_send: None,
            channel_threads: HashMap::new(),
            channel_files: None,
            open_thread: None,
            thread_slide: None,
            composer_focus_pending: false,
            meeting_peek: None,
            meeting_roster: Vec::new(),
            editing_msg: None,
            pending_prefill: None,
            prefill_undoable: false,
            msg_hover: HoverIntent::default(),
            transcript_zone: Default::default(),
            row_spans: Default::default(),
            composer_zone: Default::default(),
            typing_sent: None,
            sending: false,
            pending_clear: false,
            leave_armed: false,
            member_hovered: None,
            add_history: HistoryShare::None,
        }
    }

    /// Something is staged to go with the next message.
    pub(in crate::ui) fn has_pending_attachments(&self) -> bool {
        !self.pending_images.is_empty() || !self.pending_files.is_empty()
    }

    /// No conversation open: everything bound to the one that was goes.
    pub(super) fn close(&mut self) {
        self.selected = None;
        self.selected_title = "Select a chat".into();
        self.messages.clear();
        self.last_message_id = None;
        self.messages_sync = None;
        self.messages_back = None;
        self.messages_back_loading = false;
        self.body_states.clear();
        self.copy_handles.clear();
        self.transcript_items.clear();
        self.transcript_order_base = 0;
        self.transcript_reset = true;
        self.read_sent = None;
        self.read_until = None;
        self.read_by_member.clear();
        self.hovered_msg = None;
        self.reaction_picker = None;
        self.msg_menu = None;
        self.members_menu = None;
        self.composing_reply = None;
        self.editing_msg = None;
        self.editing_images.clear();
        self.mention_picker = None;
        self.emoji_completion = None;
        self.composer_mentions.borrow_mut().clear();
        self.pending_images.clear();
        self.pending_files.clear();
        self.channel_threads.clear();
        self.channel_files = None;
        self.open_thread = None;
        self.meeting_peek = None;
        self.meeting_roster.clear();
        self.typing_sent = None;
        self.pending_jump = None;
        self.flash_msg = None;
        self.unread_divider_after = None;
        self.loading_messages_since = None;
    }
}

impl AppRoot {
    /// Make `pane` the one the chat code acts on.
    pub(in crate::ui) fn enter(&mut self, pane: Pane) {
        self.pane = pane;
    }

    pub(in crate::ui) fn chat_at(&self, pane: Pane) -> &ChatPane {
        &self.panes[pane as usize]
    }

    /// What the open thread's post is about, briefly: its subject, the
    /// bold line it opens with, or how it begins.
    fn thread_about(&self) -> Option<String> {
        let main = &self.panes[Pane::Main as usize];
        let root = main.open_thread.as_deref()?;
        let post = main.messages.iter().find(|m| m.id == root)?;
        let about = post.subject.clone().filter(|s| !s.is_empty()).or_else(|| super::activity::bold_heading(&post.html)).unwrap_or_else(|| crate::util::html_to_text(&post.html).split_whitespace().collect::<Vec<_>>().join(" "));
        let short: String = about.chars().take(44).collect();
        Some(if short.len() < about.len() { format!("{}…", short.trim_end()) } else { short }).filter(|s| !s.is_empty())
    }

    /// Each composer says where its message goes while it's empty: a new
    /// post in a channel, a reply in a thread, a message anywhere else.
    pub(super) fn sync_composer_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for pane in Pane::ALL {
            let chat = &self.panes[pane as usize];
            let wanted = match (pane, chat.selected.as_deref()) {
                (Pane::Forward, _) => "Add a message (optional)".to_string(),
                // A thread's box names the post it answers.
                (Pane::Thread, _) => match self.thread_about() {
                    Some(about) => format!("Reply to this thread: {about}"),
                    None => "Reply to this thread".to_string(),
                },
                (_, Some(id)) if teams_model::is_channel(id) => "Start a new post".to_string(),
                // A chat's box names who it writes to.
                (_, Some(_)) if !chat.selected_title.is_empty() => format!("Message {}", self.shown_name(&chat.selected_title)),
                _ => COMPOSER_PLACEHOLDER.to_string(),
            };
            // (A draft offered as the box's hint stands where these would.)
            let wanted = if self.suggested_hint(pane).is_some() { String::new() } else { wanted };
            let chat = &self.panes[pane as usize];
            if chat.placeholder != wanted {
                self.panes[pane as usize].placeholder = wanted.clone();
                self.panes[pane as usize].input.update(cx, |input, cx| input.set_placeholder(wanted, window, cx));
            }
        }
    }

    /// Whether `pane` is drawn in this window right now. A pane's zones
    /// keep their last bounds after it closes, so anything that asks
    /// "which pane is the pointer over" asks this first.
    pub(in crate::ui) fn pane_shown(&self, pane: Pane) -> bool {
        match pane {
            Pane::Main => true,
            Pane::Meeting => self.call.is_some() && !self.call_in_own_window() && self.call_chat_open,
            Pane::Thread => self.chat_at(Pane::Main).open_thread.is_some(),
            Pane::Forward => self.forward.is_some(),
        }
    }

    /// The pane whose transcript is under `pos`, the main one when none is
    /// (a point off every transcript still belongs to the window's chat).
    /// Every pane but the main is checked, so a new one joins by being
    /// shown, not by being listed here.
    pub(in crate::ui) fn pane_under(&self, pos: gpui::Point<Pixels>) -> Pane {
        [Pane::Meeting, Pane::Thread]
            .into_iter()
            .find(|p| self.pane_shown(*p) && self.chat_at(*p).transcript_zone.get().is_some_and(|b| b.contains(&pos)))
            .unwrap_or(Pane::Main)
    }

    /// The pane whose composer has the keyboard, if one does.
    pub(super) fn focused_pane(&self, window: &Window, cx: &App) -> Option<Pane> {
        Pane::ALL.into_iter().find(|p| self.chat_at(*p).input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Make current the pane whose box has the keyboard, if one has: for
    /// the handler of an action a key is bound to, which is dispatched
    /// ahead of every key listener (the panes' key claims never see it),
    /// with the pane the last render left.
    pub(super) fn enter_focused_pane(&mut self, window: &Window, cx: &App) {
        if let Some(pane) = self.focused_pane(window, cx) {
            self.enter(pane);
        }
    }

    /// `value` back, with `pane` made current: for a request's callback,
    /// `match this.entered(pane, result) { .. }`.
    pub(super) fn entered<T>(&mut self, pane: Pane, value: T) -> T {
        self.enter(pane);
        value
    }

    /// The current pane's work that waits for a frame with the window at
    /// hand: the composer cleared, prefilled, focused or written into. Each
    /// window settles the panes it draws.
    pub(super) fn settle_pane_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let main = self.pane == Pane::Main;
        if chat!(self).pending_clear {
            chat!(self).pending_clear = false;
            chat!(self).input.update(cx, |state, cx| state.set_value("", window, cx));
            // Set by hand, the box raises no change: the draft goes here.
            self.forget_draft();
            self.prefill_rich("");
        }
        if let Some(text) = chat!(self).pending_prefill.take() {
            // The box takes the text flat, the model its marks.
            let text = self.prefill_rich(&text);
            // Editing continues from the end of the text, not its start.
            let end = text.len();
            // A suggested draft goes in as an edit, so Ctrl+Z takes it out
            // again (T3 Code's Tab is an edit of its editor too); the box's
            // own text coming back with its chat starts a clean history.
            let undoable = std::mem::take(&mut chat!(self).prefill_undoable);
            chat!(self).input.update(cx, |state, cx| {
                if undoable {
                    state.replace_all(&text, window, cx);
                } else {
                    state.set_value(&text, window, cx);
                }
                state.set_selected_range(end..end, cx);
            });
        }
        if !(main && self.search_open) && std::mem::take(&mut chat!(self).composer_focus_pending) {
            let handle = if main && self.view != AppView::Chat { self.focus_handle.clone() } else { chat!(self).input.read(cx).focus_handle(cx) };
            window.focus(&handle, cx);
        }
        if let Some(text) = chat!(self).composer_insert_pending.take() {
            chat!(self).input.update(cx, |state, cx| state.insert(text, window, cx));
            let handle = chat!(self).input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if let Some((range, text)) = chat!(self).composer_replace_pending.take() {
            chat!(self).input.update(cx, |state, cx| {
                state.set_selected_range(range, cx);
                state.replace(text, window, cx);
            });
            let handle = chat!(self).input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
    }

    /// The current pane's composer text, remembered for its conversation
    /// (and forgotten once it is empty).
    pub(super) fn note_draft(&mut self, cx: &mut Context<Self>) {
        let Some(conv) = chat!(self).selected.clone() else { return };
        // A message being edited is not a draft: the chat's draft from
        // before the edit is the one kept.
        if chat!(self).editing_msg.is_some() {
            return;
        }
        let text = self.composer_markdown(cx);
        let changed = if text.trim().is_empty() {
            self.drafts.remove(&conv).is_some()
        } else {
            self.drafts.insert(conv.clone(), text.clone()).as_deref() != Some(text.as_str())
        };
        if changed {
            self.draft_changes.insert(conv, (!text.trim().is_empty()).then_some(text));
        }
        self.note_reply();
    }

    /// The message the current pane's composer answers, remembered for
    /// its conversation as part of the draft (and forgotten once it
    /// answers none).
    pub(super) fn note_reply(&mut self) {
        let Some(conv) = chat!(self).selected.clone() else { return };
        let reply = chat!(self).composing_reply.clone();
        if self.draft_replies.get(&conv) == reply.as_ref() {
            return;
        }
        match &reply {
            Some(reply) => self.draft_replies.insert(conv.clone(), reply.clone()),
            None => self.draft_replies.remove(&conv),
        };
        self.reply_changes.insert(conv, reply);
    }

    /// The current pane's staged pictures and files, and the people picked
    /// into its text, go into their conversation's keeping as it is left
    /// (the text itself goes to `drafts`, see [`Self::note_draft`]).
    pub(super) fn stash_staged(&mut self) {
        let Some(conv) = chat!(self).selected.clone() else { return };
        let staged = StagedDraft {
            images: std::mem::take(&mut chat!(self).pending_images),
            files: std::mem::take(&mut chat!(self).pending_files),
            mentions: std::mem::take(&mut *chat!(self).composer_mentions.borrow_mut()),
        };
        if staged.images.is_empty() && staged.files.is_empty() && staged.mentions.is_empty() {
            self.staged_drafts.remove(&conv);
        } else {
            self.staged_drafts.insert(conv, staged);
        }
    }

    /// What the current pane's conversation had staged when it was left
    /// comes back to the pane.
    pub(super) fn restore_staged(&mut self) {
        let Some(conv) = chat!(self).selected.clone() else { return };
        let staged = self.staged_drafts.remove(&conv).unwrap_or_default();
        chat!(self).pending_images = staged.images;
        chat!(self).pending_files = staged.files;
        *chat!(self).composer_mentions.borrow_mut() = staged.mentions;
    }

    /// The current pane's conversation has nothing unsent (its message went).
    pub(super) fn forget_draft(&mut self) {
        if let Some(conv) = chat!(self).selected.as_deref() {
            if self.drafts.remove(conv).is_some() {
                self.draft_changes.insert(conv.to_string(), None);
            }
            if self.draft_replies.remove(conv).is_some() {
                self.reply_changes.insert(conv.to_string(), None);
            }
        }
    }

    /// The drafts to disk, when any changed: as a chat is left, and on the
    /// poll tick. Only this instance's changes go: they are laid over what
    /// the file holds now, so another instance running beside this one
    /// (a second window, a test run) cannot put back a draft this one sent,
    /// nor this one a draft that one sent.
    pub(super) fn persist_drafts(&mut self) {
        if !self.draft_changes.is_empty() {
            let mut on_disk: HashMap<String, String> = store::load("drafts.json").unwrap_or_default();
            for (conv, text) in std::mem::take(&mut self.draft_changes) {
                match text {
                    Some(text) => on_disk.insert(conv, text),
                    None => on_disk.remove(&conv),
                };
            }
            store::save("drafts.json", &on_disk);
            self.drafts = on_disk;
        }
        // The messages the drafts answer, the same way.
        if !self.reply_changes.is_empty() {
            let mut on_disk: HashMap<String, ReplyTo> = store::load("draft_replies.json").unwrap_or_default();
            for (conv, reply) in std::mem::take(&mut self.reply_changes) {
                match reply {
                    Some(reply) => on_disk.insert(conv, reply),
                    None => on_disk.remove(&conv),
                };
            }
            store::save("draft_replies.json", &on_disk);
            self.draft_replies = on_disk;
        }
    }

    /// The current pane's per-frame work: the hover graces, the flash of a
    /// jumped-to message, middle-click autoscroll, the eased transcript
    /// scroll, the thread panel's slide. Frames are asked of
    /// `window` (the one drawing the pane) while any is live; the return
    /// says whether one is.
    pub(super) fn tick_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Reactor-bar hover grace: unmount only after the pointer has been
        // off both the bubble and the bar for a beat. While the message's
        // menu or picker is open the bar is pinned; when that closes, the
        // grace starts (a move over the bubble or bar re-arms it).
        let pinned = self.hover_pinned_now();
        let pointer = window.mouse_position();
        // A bubble half-scrolled under the header still reports its full
        // bounds; only the part inside the column counts.
        let clip = chat!(self).transcript_zone.get();
        match chat!(self).msg_hover.tick(pinned, pointer, clip) {
            Tick::Closed => chat!(self).hovered_msg = None,
            Tick::Waiting => window.request_animation_frame(),
            Tick::Idle => {}
        }
        if chat!(self).seen_hover.tick(false, pointer, clip) == Tick::Waiting {
            window.request_animation_frame();
        }
        if chat!(self).reaction_hover.tick(false, pointer, clip) == Tick::Waiting {
            window.request_animation_frame();
        }
        self.advance_pending_jump(window, cx);
        self.settle_suggested_reply(cx);
        self.retire_late_edits(cx);
        self.sync_meeting_peek(cx);
        if let Some((_, at)) = chat!(self).flash_msg {
            if at.elapsed() > FLASH {
                chat!(self).flash_msg = None;
            } else {
                window.request_animation_frame();
            }
        }
        // Middle-click autoscroll: step it every frame while a session runs.
        if let Some(auto) = &mut chat!(self).autoscroll {
            auto.tick(std::time::Instant::now(), window.scale_factor());
            window.request_animation_frame();
        }
        // Step any eased wheel scroll; keep frames coming while one is live.
        let animating = chat!(self).transcript_smooth.tick(&ScrollTarget::from(&chat!(self).transcript_list));
        if animating || chat!(self).thread_slide.is_some() {
            window.request_animation_frame();
        }
        animating || chat!(self).autoscroll.is_some() || chat!(self).thread_slide.is_some()
    }

    /// The panes with `conv` open (two can have the same chat), the thread
    /// pane counting when its chain is one of `conv`'s posts (a reply's
    /// push names the channel).
    pub(super) fn panes_showing(&self, conv: &str) -> Vec<Pane> {
        let chain = format!("{conv};messageid=");
        [Pane::Main, Pane::Meeting, Pane::Thread]
            .into_iter()
            .filter(|p| self.panes[*p as usize].selected.as_deref().is_some_and(|s| s == conv || s.starts_with(&chain)))
            .collect()
    }

    /// The thread panel on `root`, a post of the current pane's channel, or
    /// closed: the thread pane takes the chain's own conversation
    /// (`<channel>;messageid=<root>`), which the service serves and takes
    /// replies on like any other, so the panel is the transcript and
    /// composer of every other chat.
    pub(super) fn set_open_thread(&mut self, root: Option<String>, cx: &mut Context<Self>) {
        match root {
            Some(root) => {
                // (A post still on its way has no thread yet.)
                if root.starts_with(PENDING_ID) {
                    return;
                }
                let Some(channel) = chat!(self).selected.clone() else { return };
                if chat!(self).open_thread.is_none() && !crate::ui::motion::reduced() {
                    chat!(self).thread_slide = Some(WidthTween::new(0.));
                }
                chat!(self).open_thread = Some(root.clone());
                let prev = self.pane;
                self.enter(Pane::Thread);
                self.select_conversation(format!("{channel};messageid={root}"), "Thread".into(), cx);
                chat!(self).composer_focus_pending = true;
                self.enter(prev);
            }
            None => {
                chat!(self).open_thread = None;
                let prev = self.pane;
                self.enter(Pane::Thread);
                self.note_draft(cx);
                self.stash_staged();
                self.enter(prev);
                self.panes[Pane::Thread as usize].close();
            }
        }
        cx.notify();
    }

    /// An invisible layer over `pane`'s elements: a mouse event inside it
    /// makes `pane` current in the capture phase, ahead of the element's
    /// own handler, so that handler acts on the pane it was drawn for. A
    /// window's root carries one for its home pane; a pane drawn inside
    /// another's window (the meeting chat beside the stage) carries its
    /// own over that, which claims the events inside it.
    pub(super) fn pane_scope(&self, pane: Pane, cx: &mut Context<Self>) -> AnyElement {
        let app = cx.entity();
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let claim = move |app: &Entity<Self>, cx: &mut App| {
                    app.update(cx, |this, _| this.enter(pane));
                };
                let a = app.clone();
                window.on_mouse_event(move |e: &gpui::MouseDownEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture && bounds.contains(&e.position) {
                        claim(&a, cx);
                    }
                });
                let a = app.clone();
                window.on_mouse_event(move |e: &gpui::MouseUpEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture && bounds.contains(&e.position) {
                        claim(&a, cx);
                    }
                });
                let a = app.clone();
                window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture && bounds.contains(&e.position) {
                        claim(&a, cx);
                    }
                });
                let a = app.clone();
                window.on_mouse_event(move |e: &gpui::ScrollWheelEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture && bounds.contains(&e.position) {
                        claim(&a, cx);
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}
