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

    /// Write the changes, merged over what `load` reads now, through
    /// `save`, when anything changed.
    pub fn persist(&mut self, load: impl FnOnce() -> Option<HashMap<String, String>>, save: impl FnOnce(&HashMap<String, String>)) {
        if !self.is_dirty() {
            return;
        }
        if let Some(merged) = self.merge(load().unwrap_or_default()) {
            save(&merged);
        }
    }

    /// [`Drafts::persist`] to [`FILE`] in `dir`, written whole or not at
    /// all (`store::write_atomic`). Whether anything was written; on an
    /// error nothing was, and the changes are kept for the next write.
    /// For tests on directories of their own: it writes past
    /// `store::persists`, so an app writes its drafts through `persist`
    /// and `store::save`, which a test copy or a read-only one refuses.
    #[cfg(test)]
    pub fn persist_in(&mut self, dir: &std::path::Path) -> std::io::Result<bool> {
        if !self.is_dirty() {
            return Ok(false);
        }
        let path = dir.join(FILE);
        let on_disk: HashMap<String, String> = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(e),
        };
        let before = self.clone();
        let Some(merged) = self.merge(on_disk) else { return Ok(false) };
        let bytes = serde_json::to_vec(&merged).map_err(std::io::Error::other)?;
        if let Err(e) = crate::store::write_atomic(&path, &bytes) {
            *self = before;
            return Err(e);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own under the system's temporary one, removed
    /// when dropped.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!("teams-model-drafts-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("a temporary directory");
            TempDir(dir)
        }

        fn read(&self) -> HashMap<String, String> {
            serde_json::from_slice(&std::fs::read(self.0.join(FILE)).expect("drafts.json written")).expect("drafts.json parses")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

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
        let dir = TempDir::new("merge");
        // Another instance's drafts are on disk.
        std::fs::write(dir.0.join(FILE), r#"{"theirs":"keep me","both":"old"}"#).expect("seeded");
        let mut ours = Drafts::new(HashMap::from([("both".to_string(), "old".to_string()), ("sent".to_string(), "gone soon".to_string())]));
        ours.note("mine", "new draft");
        ours.note("both", "changed here");
        ours.forget("sent");
        assert_eq!(ours.persist_in(&dir.0).ok(), Some(true));
        let on_disk = dir.read();
        assert_eq!(on_disk.get("theirs").map(String::as_str), Some("keep me"));
        assert_eq!(on_disk.get("mine").map(String::as_str), Some("new draft"));
        assert_eq!(on_disk.get("both").map(String::as_str), Some("changed here"));
        assert!(!on_disk.contains_key("sent"));
        // Spent: nothing more to write, and the drafts are the file's.
        assert!(!ours.is_dirty());
        assert_eq!(ours.persist_in(&dir.0).ok(), Some(false));
        assert_eq!(ours.get("theirs"), Some("keep me"));
    }

    #[test]
    fn a_draft_sent_in_one_instance_is_not_put_back_by_another() {
        let dir = TempDir::new("two");
        let mut a = Drafts::default();
        a.note("chat", "draft");
        assert_eq!(a.persist_in(&dir.0).ok(), Some(true));
        // B starts from the file, and touches another chat only.
        let mut b = Drafts::new(dir.read());
        // A sends it: the draft goes.
        a.forget("chat");
        assert_eq!(a.persist_in(&dir.0).ok(), Some(true));
        b.note("other", "b's own");
        assert_eq!(b.persist_in(&dir.0).ok(), Some(true));
        let on_disk = dir.read();
        assert!(!on_disk.contains_key("chat"), "B's stale copy of the sent draft stays out");
        assert_eq!(on_disk.get("other").map(String::as_str), Some("b's own"));
    }

    #[test]
    fn a_write_that_fails_keeps_the_changes_for_the_next() {
        let dir = TempDir::new("fail");
        let mut d = Drafts::default();
        d.note("chat", "draft");
        // drafts.json is a directory: it can be neither read nor replaced.
        std::fs::create_dir_all(dir.0.join(FILE)).expect("in the way");
        assert!(d.persist_in(&dir.0).is_err());
        assert!(d.is_dirty());
        std::fs::remove_dir_all(dir.0.join(FILE)).expect("out of the way");
        assert_eq!(d.persist_in(&dir.0).ok(), Some(true));
        assert_eq!(dir.read().get("chat").map(String::as_str), Some("draft"));
    }

    #[test]
    fn persist_goes_through_the_given_store() {
        let mut d = Drafts::default();
        d.note("chat", "x");
        let mut written = None;
        d.persist(|| Some(HashMap::from([("other".to_string(), "y".to_string())])), |m| written = Some(m.clone()));
        assert_eq!(written.map(|m| m.len()), Some(2));
        let mut called = false;
        d.persist(|| None, |_| called = true);
        assert!(!called, "nothing changed, nothing written");
    }
}
