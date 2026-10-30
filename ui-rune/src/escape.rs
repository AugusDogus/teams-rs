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
//!   composer (M5) closes its @mention picker first, as the GPUI app's
//!   capture does, and otherwise hands Escape to [`Teams::escape`].
//! - The active modal. rune gives it Escape before the window's keys too;
//!   a layer drawn as one dismisses through `Teams::dismiss_top_layer`.
//! - Otherwise the window's keys (`shell::on_key`), which call
//!   [`Teams::escape`].
//!
//! The contexts not drawn yet are never open: each has a seam below,
//! named after the GPUI app's field and function, for its milestone to
//! fill in. The dialogs' fields hand Escape here too.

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
        // The pane the keyboard is in: the main one until the thread and
        // meeting panes are drawn.
        let pane = Pane::Main;
        if let Some(layer) = self.ui.layers.top() {
            Some(Escape::Layer(layer))
        } else if self.search_open() {
            Some(Escape::Search)
        } else if self.channel_files_open(pane) {
            Some(Escape::ChannelFiles(pane))
        } else if self.ui.layers.video_player.is_some() {
            // Over the window it was a layer; this is the inline one.
            Some(Escape::InlineVideo)
        } else if self.in_compose_context(pane) {
            Some(Escape::ComposeContext(pane))
        } else if self.thread_open(pane) {
            Some(Escape::OpenThread(pane))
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
            Escape::ChannelFiles(pane) => self.close_channel_files(pane),
            Escape::InlineVideo => self.close_layer(Layer::VideoPlayer),
            Escape::ComposeContext(pane) => self.cancel_compose_context(pane),
            Escape::OpenThread(pane) => self.close_thread(pane),
        }
        // Nothing keyboard-driven animates, as in the GPUI app.
        tx.instant();
        true
    }

    // The seams. Each is never open until its milestone draws it.

    /// The search palette (`search_open`, `close_search`): M7.
    fn search_open(&self) -> bool {
        false
    }

    fn close_search(&mut self) {}

    /// A channel's Files panel (`chat!().channel_files`): M9.
    fn channel_files_open(&self, _pane: Pane) -> bool {
        false
    }

    fn close_channel_files(&mut self, _pane: Pane) {}

    /// The composer's edit, reply or attachments (`chat!().editing_msg`,
    /// `composing_reply`, `pending_images`; `cancel_compose_context`): M5.
    fn in_compose_context(&self, _pane: Pane) -> bool {
        false
    }

    fn cancel_compose_context(&mut self, _pane: Pane) {}

    /// The thread panel (`chat!().open_thread`; `set_open_thread(None)`):
    /// M9.
    fn thread_open(&self, _pane: Pane) -> bool {
        false
    }

    fn close_thread(&mut self, _pane: Pane) {}
}
