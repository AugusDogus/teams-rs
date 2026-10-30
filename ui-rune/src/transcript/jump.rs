//! Landing on a message: a chat opened unread lands on its first unread
//! message, a forward's header on the original, a message link on its
//! message. The row is revealed (rune builds it if it is outside the
//! virtual window), then on the next frame put 48 pt below the
//! viewport's top, as the GPUI app's jump leaves context above it
//! (`JUMP_CONTEXT`). A message not loaded yet is looked for in older
//! pages, up to eight, as the GPUI app does.

use std::time::Duration;

use rune::Tx;

use crate::state::{Pane, Teams};
use crate::sync::Older;

/// How far below the viewport's top a jumped-to message lands.
pub const CONTEXT: f32 = 48.0;
/// How many older pages a jump looks through for its message.
const PAGES: u8 = 8;

/// A jump under way in a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Jump {
    /// The message's id.
    pub id: String,
    pub phase: Phase,
    pages_left: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Reveal its row.
    Seek,
    /// Its row is built: place it.
    Place,
}

impl Teams {
    /// Land `pane` on message `id` from the next frame on.
    pub fn jump_to_message(&mut self, pane: Pane, id: &str) {
        self.ui.transcript.jumps[pane.ix()] = Some(Jump { id: id.to_owned(), phase: Phase::Seek, pages_left: PAGES });
    }

    /// A chat opened unread lands on its first message from someone else
    /// after where it was read to (and stays at its end when that is in
    /// view anyway: the placing stops at the content's end).
    pub fn jump_to_first_unread(&mut self, pane: Pane) {
        self.ui.transcript.jumps[pane.ix()] = None;
        let Some(conv) = self.m.panes[pane.ix()].conv.as_ref() else { return };
        let Some(after) = conv.unread_after else { return };
        let first = conv.messages().iter().find(|m| !m.from_me && m.id.parse::<i64>().is_ok_and(|id| id > after)).map(|m| m.id.clone());
        if let Some(id) = first {
            self.jump_to_message(pane, &id);
        }
    }

    /// Whether `pane` has a jump under way.
    pub fn jumping(&self, pane: Pane) -> bool {
        self.ui.transcript.jumps[pane.ix()].is_some()
    }

    /// Take each pane's jump a step: reveal the row, then place it. Called
    /// at the start of every frame (the app's poll) and when a chat opens.
    pub fn advance_jumps(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        for pane in Pane::ALL {
            changed |= self.advance_jump(pane, tx);
        }
        changed
    }

    fn advance_jump(&mut self, pane: Pane, tx: &mut Tx) -> bool {
        let Some(jump) = self.ui.transcript.jumps[pane.ix()].clone() else { return false };
        let was = jump.phase;
        let loaded = self.m.panes[pane.ix()].conv.as_ref().is_some_and(|c| c.messages().iter().any(|m| m.id == jump.id));
        let key = format!("m-{}", jump.id);
        let next = match jump.phase {
            Phase::Seek if loaded => {
                tx.scroll_into_view_in(pane.transcript_key(), key);
                tx.wake_after(Duration::ZERO);
                Some(Jump { phase: Phase::Place, ..jump })
            }
            Phase::Seek => {
                // Older than what is loaded: page back for it while the
                // history goes on, a page at a time.
                let older = self.m.panes[pane.ix()].conv.as_ref().map(|c| c.net.older.clone());
                match older {
                    Some(Older::Loading) => Some(jump),
                    Some(Older::Next(_)) if jump.pages_left > 0 => {
                        self.load_older(pane);
                        Some(Jump { pages_left: jump.pages_left - 1, ..jump })
                    }
                    _ => {
                        log::info!("jump: message {} isn't in the loaded history", jump.id);
                        None
                    }
                }
            }
            Phase::Place => {
                tx.scroll_key_to(key, CONTEXT);
                None
            }
        };
        let changed = next.as_ref().map(|j| j.phase) != Some(was);
        self.ui.transcript.jumps[pane.ix()] = next;
        changed
    }
}
