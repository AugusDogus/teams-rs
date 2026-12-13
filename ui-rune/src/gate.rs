//! Whether this window may change a message, as its client's write gate
//! judges it (`teams_core::api::gate`): the live copy changes anything; an
//! observer only messages in the notes chat. A change refused here is
//! never asked of the service, and the toast says why.

use teams_core::api::gate::Change;

use crate::services::Backend;
use crate::state::Teams;

/// Whether a change to a message in a conversation goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageWrite {
    Goes,
    /// This copy is an observer, and the conversation isn't the notes
    /// chat: nothing is changed.
    ReadOnly,
}

impl Teams {
    /// Whether this window may change a message in `conv`, as its client's
    /// gate judges it. Offline (scenes, tests) it is judged as an
    /// observer on desktop. The website edits its own in-memory copy.
    pub fn message_write(&self, conv: &str) -> MessageWrite {
        let change = Change::Message(conv);
        let allowed = match &self.svc.backend {
            Backend::Online(online) => online.client.mode().permits(change),
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Offline => teams_core::api::Mode::Observer.permits(change),
            #[cfg(target_arch = "wasm32")]
            Backend::Offline => self.svc.permits(change),
        };
        if allowed { MessageWrite::Goes } else { MessageWrite::ReadOnly }
    }

    /// Say in the toast that `what` wasn't done here, and why.
    pub fn refused_here(&mut self, what: &str) {
        self.notify(format!(
            "{what}: this window only reads, beside teams-client, and changes nothing but your notes chat. Nothing was sent; do it in teams-client."
        ));
    }
}
