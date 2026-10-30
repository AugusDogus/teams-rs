//! Who is typing in a chat, from the push channel's `Control/Typing` and
//! `Control/ClearTyping`, worded as the official client words it (the
//! GPUI app's `typing.rs`, its display only: this copy never says that we
//! are typing).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::state::Teams;

/// A typist drops out this long after their last push, as the official
/// client's `userTimeout` (22 s).
const TYPIST_TIMEOUT: Duration = Duration::from_secs(22);

/// Someone composing a message in a chat.
pub struct Typist {
    pub mri: String,
    pub name: String,
    pub since: Instant,
}

/// The typists by conversation.
#[derive(Default)]
pub struct Typing {
    by_conv: HashMap<String, Vec<Typist>>,
}

impl Typing {
    /// Who is typing in `conv`, as the official client words it: "Ana is
    /// typing…", "Ana and Ben are typing…", "Several people are typing…".
    pub fn line(&self, conv: &str) -> Option<String> {
        let live: Vec<&str> =
            self.by_conv.get(conv)?.iter().filter(|t| t.since.elapsed() < TYPIST_TIMEOUT).map(|t| first_name(&t.name)).collect();
        Some(match live.as_slice() {
            [] => return None,
            [a] => format!("{a} is typing…"),
            [a, b] => format!("{a} and {b} are typing…"),
            _ => "Several people are typing…".to_owned(),
        })
    }
}

/// "Ana" of "Ana Fixture".
fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

impl Teams {
    /// A typing push: `active` is whether they are still composing. Ours
    /// (from another device) aren't shown. Whether an open chat's line
    /// changed.
    pub fn note_typing(&mut self, conv: &str, mri: &str, name: &str, active: bool) -> bool {
        if mri == self.m.me.mri() {
            return false;
        }
        let name = if name.is_empty() {
            let id = mri.strip_prefix("8:orgid:").unwrap_or(mri);
            self.m.sidebar.names.get(id).cloned().unwrap_or_else(|| "Someone".into())
        } else {
            name.to_owned()
        };
        let list = self.m.typing.by_conv.entry(conv.to_owned()).or_default();
        list.retain(|t| t.mri != mri);
        if active {
            list.push(Typist { mri: mri.to_owned(), name, since: Instant::now() });
        }
        if list.is_empty() {
            self.m.typing.by_conv.remove(conv);
        }
        !self.panes_showing(conv).is_empty()
    }

    /// A message from someone ends their typing; whether a line changed.
    pub fn typist_sent(&mut self, conv: &str, mri: &str) -> bool {
        let Some(list) = self.m.typing.by_conv.get_mut(conv) else { return false };
        let before = list.len();
        list.retain(|t| t.mri != mri);
        let changed = list.len() != before;
        if list.is_empty() {
            self.m.typing.by_conv.remove(conv);
        }
        changed && !self.panes_showing(conv).is_empty()
    }

    /// Typists whose last push is older than the timeout drop out; whether
    /// any did.
    pub fn expire_typists(&mut self) -> bool {
        let before: usize = self.m.typing.by_conv.values().map(Vec::len).sum();
        for list in self.m.typing.by_conv.values_mut() {
            list.retain(|t| t.since.elapsed() < TYPIST_TIMEOUT);
        }
        self.m.typing.by_conv.retain(|_, list| !list.is_empty());
        let after: usize = self.m.typing.by_conv.values().map(Vec::len).sum();
        before != after
    }
}
