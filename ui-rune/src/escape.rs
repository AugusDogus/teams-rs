//! Escape, as the GPUI app's root key handler takes it (`src/ui/app.rs`):
//! one press peels the topmost layer, else the first open of the contexts
//! that aren't layers, in its order: the search palette, the open
//! channel's Files panel, a video playing inline, the composer's edit,
//! reply or attachments, the open thread. With nothing to close, Escape
//! goes on to rune.
//!
//! Who sees Escape first:
//! - A focused field. rune gives it the key before the window's keys, and
//!   would take Escape only to blur. The sidebar's filter clears, then
//!   leaves (`Teams::filter_key`), as the GPUI app's capture does. The
//!   composer closes its picker first, as the GPUI app's capture does,
//!   and otherwise hands Escape to [`Teams::escape`]
//!   (`Teams::composer_key`), whose step for it is its edit, reply,
//!   attachments or delete asked for (`composer/send.rs`).
//! - The active modal. rune gives it Escape before the window's keys too;
//!   a layer drawn as one dismisses through `Teams::dismiss_top_layer`.
//! - Otherwise the window's keys (`shell::on_key`), which call
//!   [`Teams::escape`].
//!
//! The palette's own field hands Escape here too (`Teams::palette_key`),
//! as do the menus' and dialogs' fields.

use rune::Tx;

use crate::layers::Layer;
use crate::state::{Pane, Teams};

/// What one press of Escape closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Escape {
    /// The topmost open layer.
    Layer(Layer),
    /// The search palette.
    Search,
    /// The sidebar covering a narrow chat.
    SidebarDrawer,
    /// The open channel's Files panel.
    ChannelFiles(Pane),
    /// A video playing inline in a transcript.
    InlineVideo,
    /// The composer's edit of a message, its reply, its attachments.
    ComposeContext(Pane),
    /// The open thread.
    OpenThread(Pane),
}

impl Teams {
    /// What Escape would close now, in the GPUI app's order.
    pub fn escape_target(&self) -> Option<Escape> {
        // The pane the keyboard is in: the thread's while its box has it
        // and is drawn, else the main one. The Files tab and the thread
        // are the main pane's, so they close from it alone: the GPUI app
        // walks the current pane's own chat (`chat!`), whose Files tab
        // and open thread a thread's or a call's chat hasn't, so with
        // their keyboard Escape closes nothing past their box's edit,
        // reply or attachments. The meeting window has only the call's
        // chat, and what is open over it.
        let meeting = self.m.win() != crate::host::Win::Main;
        let pane = if meeting {
            Pane::Meeting
        } else if self.composer(Pane::Thread).edit.focused && self.transcript_drawn(Pane::Thread) {
            Pane::Thread
        } else if self.composer(Pane::Meeting).edit.focused && self.call_chat_shown() {
            // A call's chat beside its stage: its own edit, reply or
            // attachments.
            Pane::Meeting
        } else {
            Pane::Main
        };
        if let Some(layer) = self.ui.layers.top() {
            Some(Escape::Layer(layer))
        } else if self.search_open() {
            Some(Escape::Search)
        } else if !meeting && self.ui.shell.drawer_open() {
            Some(Escape::SidebarDrawer)
        } else if pane == Pane::Main && self.channel_files_open(Pane::Main) {
            Some(Escape::ChannelFiles(Pane::Main))
        } else if self.ui.layers.video_player.as_ref().is_some_and(|v| matches!(v.source, crate::video::Source::Share { .. })) {
            // Over the window it was a layer; this is the inline one (a
            // recording playing in the Recordings view stays).
            Some(Escape::InlineVideo)
        } else if self.in_compose_context(pane) {
            Some(Escape::ComposeContext(pane))
        } else if pane == Pane::Main && self.thread_open() {
            Some(Escape::OpenThread(Pane::Main))
        } else {
            None
        }
    }

    /// One press of Escape: close what [`Teams::escape_target`] names, at
    /// once. Whether anything was open to close.
    pub fn escape(&mut self, tx: &mut Tx) -> bool {
        let Some(target) = self.escape_target() else { return false };
        match target {
            Escape::Layer(layer) => self.close_layer(layer),
            Escape::Search => self.close_search(),
            Escape::SidebarDrawer => self.ui.shell.dismiss_drawer(),
            Escape::ChannelFiles(pane) => self.close_channel_files(pane),
            Escape::InlineVideo => self.close_layer(Layer::VideoPlayer),
            Escape::ComposeContext(pane) => self.cancel_compose_context(pane),
            Escape::OpenThread(_) => self.close_thread(),
        }
        // Nothing keyboard-driven animates, as in the GPUI app.
        tx.instant();
        true
    }

    // The search palette's steps are `palette.rs`'s (`search_open`,
    // `close_search`); the thread's, `threads.rs`'s.

    /// A channel's Files tab over `pane`'s transcript (`chat!().channel_files`).
    fn channel_files_open(&self, pane: Pane) -> bool {
        pane == Pane::Main && self.ui.files.is_some()
    }

    fn close_channel_files(&mut self, _pane: Pane) {
        self.ui.files = None;
        self.ui.autoscroll = None;
    }
}
