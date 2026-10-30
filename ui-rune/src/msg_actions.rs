//! What a message's hover bar, its menu and the emoji picker hand to the
//! parts of the window other lanes draw: the composer's reply, edit and
//! forward and the emoji it is given (M5), the message's menu and the
//! delete it asks about (M7). Each is a seam here, saying in the toast
//! that this build doesn't have it yet, for the integrator to replace with
//! the real one; the callers (`reactions::toolbar`, `reactions::picker`)
//! already call them as the GPUI app's do.

use crate::state::{Pane, Teams};

impl Teams {
    /// Reply to message `msg` of `pane`'s conversation: the composer
    /// quotes it (the GPUI app's `start_reply`). M5.
    pub fn begin_reply(&mut self, pane: Pane, msg: &str) {
        self.not_in_this_build("Replying", pane, msg);
    }

    /// Edit our message `msg` in `pane`'s composer (`start_edit`). M5.
    pub fn begin_edit(&mut self, pane: Pane, msg: &str) {
        self.not_in_this_build("Editing a message", pane, msg);
    }

    /// Forward message `msg` (`start_forward`). M5.
    pub fn begin_forward(&mut self, pane: Pane, msg: &str) {
        self.not_in_this_build("Forwarding", pane, msg);
    }

    /// Ask whether to delete our message `msg`, then delete it
    /// (`delete_own_message`). M7's message menu calls it.
    pub fn ask_delete(&mut self, pane: Pane, msg: &str) {
        self.not_in_this_build("Deleting a message", pane, msg);
    }

    /// Put `text` at the caret of `pane`'s composer: the emoji picked in the
    /// picker (`PickerFor::Composer`), its glyph, or `:name:` for a custom
    /// emoji, which the send makes its picture. `key` is the emoticon
    /// picked, which the send keeps when the glyph is another's too (the
    /// GPUI app's `composer_emoji`). M5.
    pub fn insert_emoji(&mut self, pane: Pane, text: &str, key: &str) {
        let _ = (text, key);
        self.not_in_this_build("The composer", pane, "");
    }

    fn not_in_this_build(&mut self, what: &str, pane: Pane, msg: &str) {
        log::info!("{what} isn't in this build yet (pane {pane:?}, message {msg})");
        self.notify(format!("{what} isn't in this build yet; teams-client has it."));
    }
}
