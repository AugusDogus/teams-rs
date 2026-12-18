//! Teams conversation and message links open in the app. Meeting links
//! go to pre-join through the call gate. Other URLs open in the browser.

use rune::Tx;
use teams_model::link::TeamsLink;

use crate::state::{Pane, Teams};

impl Teams {
    /// A link in a message was pressed.
    pub fn open_link(&mut self, href: &str, tx: &mut Tx) {
        if href.starts_with("mention:") {
            return;
        }
        match TeamsLink::parse(href) {
            Some(TeamsLink::App { url }) => {
                if tx.open_url(&url).is_err() {
                    self.notify("Couldn’t open the app in Teams on the web. Check your default browser and try again.");
                }
                return;
            }
            Some(TeamsLink::Meeting { url }) => {
                self.start_call(&url, None);
                return;
            }
            Some(TeamsLink::Conversation { id, message }) => {
                self.open_message(&id, message.as_deref(), None, tx);
                return;
            }
            None => {}
        }
        if let Err(e) = tx.open_url(href) {
            log::info!("a message's link wasn't opened: {e}");
        }
    }

    /// Open conversation `conv` in the main pane (when it isn't open
    /// there) and land on `message` when given. One the sidebar doesn't
    /// list (a forward's original in a chat we aren't in) opens all the
    /// same, titled `title` until the service names it (the GPUI app's
    /// `jump_to_message`, titled with the forwarder's name).
    pub fn open_message(&mut self, conv: &str, message: Option<&str>, title: Option<String>, tx: &mut Tx) {
        self.show_view(teams_model::AppView::Chat);
        let pane = Pane::Main;
        if self.open_id(pane).as_deref() != Some(conv) {
            self.select_titled(pane, conv, title, tx);
        }
        if let Some(id) = message {
            self.jump_to_message(pane, id);
            self.advance_jumps(tx);
        }
    }
}
