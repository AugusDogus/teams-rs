//! Unsent composer text by conversation (`drafts.json`): a draft stays
//! with its chat across switches and restarts. Writing is merge-on-write:
//! only this instance's changes go, laid over what the file holds when it
//! is written, so another instance beside this one (a second app, a test
//! copy) cannot put back a draft this one sent, nor this one a draft that
//! one sent.

use std::collections::HashMap;

/// The drafts file in the application data directory.
pub const FILE: &str = "drafts.json";

/// The drafts as this instance knows them, and what it changed since they
/// were last written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drafts {
    texts: HashMap<String, String>,
    /// The text kept for a conversation, or `None` for one dropped.
    changes: HashMap<String, Option<String>>,
}

impl Drafts {
    /// The drafts as the file held them at start.
    pub fn new(on_disk: HashMap<String, String>) -> Drafts {
        Drafts { texts: on_disk, changes: HashMap::new() }
    }

    /// `conv`'s draft, if it has one.
    pub fn get(&self, conv: &str) -> Option<&str> {
        self.texts.get(conv).map(String::as_str)
    }

    /// Conversations with unsent text, including channel threads.
    pub fn conversations(&self) -> impl Iterator<Item = &str> {
        self.texts.keys().map(String::as_str)
    }

    /// The text in `conv`'s box now (the caller leaves an edit's text out:
    /// the chat's draft from before the edit is the one kept): kept, or
    /// forgotten once it is blank. Whether the draft changed.
    pub fn note(&mut self, conv: &str, text: &str) -> bool {
        let changed = if text.trim().is_empty() {
            self.texts.remove(conv).is_some()
        } else {
            self.texts.insert(conv.to_string(), text.to_string()).as_deref() != Some(text)
        };
        if changed {
            self.changes.insert(conv.to_string(), (!text.trim().is_empty()).then(|| text.to_string()));
        }
        changed
    }

    /// `conv` has nothing unsent (its message went).
    pub fn forget(&mut self, conv: &str) {
        if self.texts.remove(conv).is_some() {
            self.changes.insert(conv.to_string(), None);
        }
    }

    /// `from`'s draft is `to`'s now (a draft group became its thread).
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(text) = self.texts.remove(from) {
            self.changes.insert(from.to_string(), None);
            self.changes.insert(to.to_string(), Some(text.clone()));
            self.texts.insert(to.to_string(), text);
        }
    }

    /// Whether anything changed since the drafts were last written.
    pub fn is_dirty(&self) -> bool {
        !self.changes.is_empty()
    }

    /// Hand just the pending changes to an ordered writer. The UI keeps
    /// its current texts and immediately starts a new batch of changes.
    pub fn take_changes(&mut self) -> Self {
        Self { texts: HashMap::new(), changes: std::mem::take(&mut self.changes) }
    }

    /// This instance's changes laid over `on_disk`, what the file holds
    /// now: what to write. The drafts become that, and the changes are
    /// spent. None when nothing changed (nothing to write).
    pub fn merge(&mut self, mut on_disk: HashMap<String, String>) -> Option<HashMap<String, String>> {
        if self.changes.is_empty() {
            return None;
        }
        for (conv, text) in std::mem::take(&mut self.changes) {
            match text {
                Some(text) => on_disk.insert(conv, text),
                None => on_disk.remove(&conv),
            };
        }
        self.texts = on_disk.clone();
        Some(on_disk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_is_kept_until_blank_and_forgotten_once_sent() {
        let mut d = Drafts::default();
        assert!(d.note("a", "hello"));
        assert!(!d.note("a", "hello"));
        assert_eq!(d.get("a"), Some("hello"));
        assert!(d.note("a", "   "));
        assert_eq!(d.get("a"), None);
        d.note("b", "x");
        d.forget("b");
        assert_eq!(d.get("b"), None);
        assert!(d.is_dirty());
    }

    #[test]
    fn ordered_background_saves_do_not_restore_a_sent_draft() {
        let mut drafts = Drafts::default();
        drafts.note("chat", "first");
        let mut first = drafts.take_changes();
        assert_eq!(drafts.get("chat"), Some("first"));
        assert!(!drafts.is_dirty());
        drafts.forget("chat");
        let mut second = drafts.take_changes();
        let mut disk = HashMap::from([("other".to_owned(), "untouched".to_owned())]);
        for batch in [&mut first, &mut second] {
            disk = batch.merge(disk).expect("a pending change");
        }
        assert_eq!(disk, HashMap::from([("other".to_owned(), "untouched".to_owned())]));
    }

    #[test]
    fn writing_lays_only_this_instances_changes_over_the_file() {
        let file = |texts: &[(&str, &str)]| texts.iter().map(|(conv, text)| (conv.to_string(), text.to_string())).collect::<HashMap<_, _>>();
        let mut ours = Drafts::new(file(&[("both", "old"), ("sent", "gone soon")]));
        ours.note("mine", "new draft");
        ours.note("both", "changed here");
        ours.forget("sent");
        // Another instance's drafts are on disk.
        let on_disk = ours.merge(file(&[("theirs", "keep me"), ("both", "old"), ("sent", "gone soon")]));
        assert_eq!(on_disk, Some(file(&[("theirs", "keep me"), ("mine", "new draft"), ("both", "changed here")])));
        // Spent: nothing more to write, and the drafts are the file's.
        assert!(!ours.is_dirty());
        assert_eq!(ours.merge(HashMap::new()), None);
        assert_eq!(ours.get("theirs"), Some("keep me"));
    }

    #[test]
    fn a_draft_sent_in_one_instance_is_not_put_back_by_another() {
        let mut a = Drafts::default();
        a.note("chat", "draft");
        let on_disk = a.merge(HashMap::new()).expect("a draft to write");
        // B starts from the file, and touches another chat only.
        let mut b = Drafts::new(on_disk.clone());
        // A sends it: the draft goes.
        a.forget("chat");
        let on_disk = a.merge(on_disk).expect("a draft to drop");
        b.note("other", "b's own");
        let on_disk = b.merge(on_disk).expect("a draft to write");
        assert_eq!(on_disk, HashMap::from([("other".to_owned(), "b's own".to_owned())]), "B's stale copy of the sent draft stays out");
    }
}
