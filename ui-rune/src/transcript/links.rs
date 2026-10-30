//! A link pressed in a message, as the GPUI app's `on_link` takes it: a
//! channel link to a channel in the sidebar opens it here; a meeting link
//! opens its pre-join screen where this window joins calls, the notice
//! saying why not elsewhere (`call::Teams::start_call`; never the browser,
//! which would join outside the window's gate); anything else, chat and
//! message links included, opens in the browser. A mention's link is
//! inert.

use rune::Tx;
use teams_model::vm::{channel_from_link, is_meeting_link};

use crate::state::{Pane, Teams};

impl Teams {
    /// A link in a message was pressed.
    pub fn open_link(&mut self, href: &str, tx: &mut Tx) {
        if href.starts_with("mention:") {
            return;
        }
        if is_meeting_link(href) {
            self.start_call(href, None);
            return;
        }
        if !is_meeting_link(href)
            && let Some(channel) = channel_from_link(href)
            && self.m.read().sidebar.find(&channel).is_some()
        {
            self.open_message(&channel, None, tx);
            return;
        }
        if let Err(e) = tx.open_url(href) {
            log::info!("a message's link wasn't opened: {e}");
        }
    }

    /// Open conversation `conv` in the main pane (when it isn't open
    /// there) and land on `message` when given.
    pub fn open_message(&mut self, conv: &str, message: Option<&str>, tx: &mut Tx) {
        let pane = Pane::Main;
        if self.open_id(pane).as_deref() != Some(conv) {
            if self.m.read().sidebar.find(conv).is_none() {
                log::info!("a link names a conversation the sidebar doesn't list ({conv})");
                return;
            }
            self.select(pane, conv, tx);
        }
        if let Some(id) = message {
            self.jump_to_message(pane, id);
            self.advance_jumps(tx);
        }
    }
}
