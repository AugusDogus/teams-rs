//! Who is typing in a chat, from the push channel's `Control/Typing` and
//! `Control/ClearTyping`, worded as the official client words it (the
//! GPUI app's `typing.rs`, its display only: this copy never says that we
//! are typing). A typist drops out on a timer on the window's poll clock.

use std::collections::HashMap;

use crate::state::Teams;
use crate::timers::Timer;

/// A typist drops out this long after their last push (seconds), as the
/// official client's `userTimeout` (22 s).
const TYPIST_TIMEOUT: f64 = 22.0;
/// The timer fires this much after a typist would have timed out, as the
/// GPUI app's does, so the line is drawn again with them gone.
const SLACK: f64 = 0.05;

/// Someone composing a message in a chat.
pub struct Typist {
    pub mri: String,
    pub name: String,
    /// Their last push, on the poll clock.
    pub since: f64,
}

/// The typists by conversation.
#[derive(Default)]
pub struct Typing {
    by_conv: HashMap<String, Vec<Typist>>,
}

impl Typing {
    /// How many are listed in `conv`, those timed out too until their
    /// timer drops them.
    pub fn typists(&self, conv: &str) -> usize {
        self.by_conv.get(conv).map_or(0, Vec::len)
    }

    /// Who is typing in `conv` at `now` on the poll clock, by first name.
    pub fn line(&self, conv: &str, now: f64) -> Option<TypingLine> {
        let live: Vec<&str> =
            self.by_conv.get(conv)?.iter().filter(|t| now - t.since < TYPIST_TIMEOUT).map(|t| first_name(&t.name)).collect();
        Some(match live.as_slice() {
            [] => return None,
            [a] => TypingLine::One(a.to_string()),
            [a, b] => TypingLine::Two(a.to_string(), b.to_string()),
            _ => TypingLine::Several,
        })
    }
}

/// Who the typing line names: one or two people by first name, or
/// several.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypingLine {
    One(String),
    Two(String, String),
    Several,
}

impl TypingLine {
    /// The line in pieces, as the official client words it ("Lila is
    /// typing…", "Lila and Ben are typing…", "Several people are
    /// typing…"): each a name (`true`) or words between them.
    pub fn pieces(&self) -> Vec<(bool, &str)> {
        match self {
            TypingLine::One(a) => vec![(true, a), (false, " is typing…")],
            TypingLine::Two(a, b) => vec![(true, a), (false, " and "), (true, b), (false, " are typing…")],
            TypingLine::Several => vec![(false, "Several people are typing…")],
        }
    }

    /// The whole line as text.
    pub fn words(&self) -> String {
        self.pieces().into_iter().map(|(_, w)| w).collect()
    }
}

/// "Lila" of "Lila Reyes".
fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

impl Teams {
    /// A typing push: `active` is whether they are still composing. Ours
    /// (from another device) aren't shown. Whether an open chat's line
    /// changed.
    pub fn note_typing(&mut self, conv: &str, mri: &str, name: &str, active: bool) -> bool {
        if mri == self.m.read().me.mri() {
            return false;
        }
        let name = if name.is_empty() {
            let id = mri.strip_prefix("8:orgid:").unwrap_or(mri);
            self.m.read().sidebar.names.get(id).cloned().unwrap_or_else(|| "Someone".into())
        } else {
            name.to_owned()
        };
        let now = self.ui.clock.now();
        {
            let mut m = self.m.write();
            let list = m.typing.by_conv.entry(conv.to_owned()).or_default();
            list.retain(|t| t.mri != mri);
            if active {
                list.push(Typist { mri: mri.to_owned(), name, since: now });
                // Draw again once this typist would have timed out.
                self.ui.timers.arm(now + TYPIST_TIMEOUT + SLACK, Timer::TypingExpiry);
            }
            if list.is_empty() {
                m.typing.by_conv.remove(conv);
            }
        }
        !self.panes_showing(conv).is_empty()
    }

    /// A message from someone ends their typing; whether a line changed.
    pub fn typist_sent(&mut self, conv: &str, mri: &str) -> bool {
        let changed = {
            let mut m = self.m.write();
            let Some(list) = m.typing.by_conv.get_mut(conv) else { return false };
            let before = list.len();
            list.retain(|t| t.mri != mri);
            let changed = list.len() != before;
            if list.is_empty() {
                m.typing.by_conv.remove(conv);
            }
            changed
        };
        changed && !self.panes_showing(conv).is_empty()
    }

    /// Typists whose last push is older than the timeout at `now` drop
    /// out; whether any did.
    pub fn expire_typists(&mut self, now: f64) -> bool {
        let before: usize = self.m.read().typing.by_conv.values().map(Vec::len).sum();
        for list in self.m.write().typing.by_conv.values_mut() {
            list.retain(|t| now - t.since < TYPIST_TIMEOUT);
        }
        self.m.write().typing.by_conv.retain(|_, list| !list.is_empty());
        let after: usize = self.m.read().typing.by_conv.values().map(Vec::len).sum();
        before != after
    }
}
