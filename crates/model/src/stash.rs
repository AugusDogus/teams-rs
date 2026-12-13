//! Messages set aside from a composer to be brought back later, as T3
//! Code's prompt stash is (its `promptStashStore.ts` and
//! `useComposerStash.ts`): a message being written is stashed whole, its
//! pictures and files with it, the box left empty; a stashed one is taken
//! back out into whichever box is open. The newest is first, and the
//! stash holds twenty.

use serde::{Deserialize, Serialize};

/// Someone a stashed message's text names with an `@`, to be mentioned
/// again when it is brought back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashedMention {
    pub name: String,
    pub mri: String,
    pub kind: String,
}

/// A picture or file stashed with a message: its own name, and whether it
/// goes out under a made-up one. Its bytes are kept beside the stash, in
/// the entry's folder under its place in the list (`<n>/<name>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashedFile {
    pub name: String,
    #[serde(default)]
    pub anonymise: bool,
}

/// One message set aside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StashEntry {
    pub id: String,
    /// When it was stashed, in milliseconds since the epoch.
    pub created_ms: i64,
    /// The box's text as it was, a picture's `[image N]` token where the
    /// picture goes, N counting this entry's pictures from 1.
    pub text: String,
    #[serde(default)]
    pub mentions: Vec<StashedMention>,
    #[serde(default)]
    pub pictures: Vec<StashedFile>,
    #[serde(default)]
    pub files: Vec<StashedFile>,
}

/// The messages set aside, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Stash {
    entries: Vec<StashEntry>,
}

impl Stash {
    /// How many the stash holds (T3 Code's `MAX_STASH_ENTRIES`).
    pub const MAX_ENTRIES: usize = 20;
    /// How much of a message its row shows (T3 Code's `SNIPPET_MAX_CHARS`).
    const SNIPPET_CHARS: usize = 90;

    pub fn entries(&self) -> &[StashEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Put `entry` first. The oldest is given back when it had to go to
    /// make room, for its files to be cleared away.
    pub fn push(&mut self, entry: StashEntry) -> Option<StashEntry> {
        self.entries.insert(0, entry);
        (self.entries.len() > Self::MAX_ENTRIES).then(|| self.entries.pop()).flatten()
    }

    /// Recovery never evicts a saved message. Each interrupted upload
    /// needs its own entry because a plain draft cannot hold its files.
    pub fn try_recover(&mut self, entry: StashEntry) -> bool {
        let upload = !entry.pictures.is_empty() || !entry.files.is_empty();
        if !upload && self.len() >= Self::MAX_ENTRIES {
            return false;
        }
        self.entries.insert(0, entry);
        true
    }

    /// Take the entry `id` out, if it is there.
    pub fn take(&mut self, id: &str) -> Option<StashEntry> {
        let at = self.entries.iter().position(|entry| entry.id == id)?;
        Some(self.entries.remove(at))
    }

    /// What a row says of an entry: its words on one line (a picture's
    /// token is no word), cut at ninety characters; with no words, what it
    /// holds instead.
    pub fn snippet(entry: &StashEntry) -> String {
        let mut text = String::with_capacity(entry.text.len());
        let mut from = 0;
        for (range, _) in crate::util::image_tokens(&entry.text) {
            text.push_str(&entry.text[from..range.start]);
            from = range.end;
        }
        text.push_str(&entry.text[from..]);
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !words.is_empty() {
            return match words.char_indices().nth(Self::SNIPPET_CHARS) {
                Some((cut, _)) => format!("{}…", &words[..cut]),
                None => words,
            };
        }
        let (pictures, files) = (entry.pictures.len(), entry.files.len());
        let label = match (pictures, files) {
            (0, 0) => return "(empty)".to_string(),
            (_, 0) => "image",
            (0, _) => "file",
            _ => "attachment",
        };
        let count = pictures + files;
        format!("({count} {label}{})", if count == 1 { "" } else { "s" })
    }

    /// The box's text once `restored` is brought back into it: alone in
    /// an empty box, else after what is there and a blank line. Its
    /// picture tokens count on from the `pictures_in_box` already there.
    pub fn restored_text(current: &str, restored: &str, pictures_in_box: usize) -> String {
        let restored = shift_image_tokens(restored, pictures_in_box);
        if restored.is_empty() {
            current.to_string()
        } else if current.trim().is_empty() {
            restored
        } else {
            format!("{}\n\n{restored}", current.trim_end())
        }
    }
}

/// `text` with each picture token's number raised by `by`.
fn shift_image_tokens(text: &str, by: usize) -> String {
    if by == 0 {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 4);
    let mut from = 0;
    for (range, n) in crate::util::image_tokens(text) {
        out.push_str(&text[from..range.start]);
        out.push_str(&crate::util::image_token(n + by));
        from = range.end;
    }
    out.push_str(&text[from..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, text: &str) -> StashEntry {
        StashEntry { id: id.into(), created_ms: 0, text: text.into(), mentions: Vec::new(), pictures: Vec::new(), files: Vec::new() }
    }

    fn file(name: &str) -> StashedFile {
        StashedFile { name: name.into(), anonymise: false }
    }

    #[test]
    fn the_newest_is_first_and_the_twenty_first_pushes_the_oldest_out() {
        let mut stash = Stash::default();
        for n in 0..Stash::MAX_ENTRIES {
            assert_eq!(stash.push(entry(&n.to_string(), "words")), None);
        }
        assert_eq!(stash.entries()[0].id, "19");
        let evicted = stash.push(entry("new", "words"));
        assert_eq!(evicted.map(|e| e.id).as_deref(), Some("0"));
        assert_eq!((stash.len(), stash.entries()[0].id.as_str(), stash.entries()[19].id.as_str()), (20, "new", "1"));
    }

    #[test]
    fn a_full_stash_recovers_uploads_from_multiple_panes_without_evicting_messages() {
        let mut stash = Stash::default();
        for n in 0..Stash::MAX_ENTRIES {
            stash.push(entry(&n.to_string(), "words"));
        }
        let saved = stash.clone();
        assert!(!stash.try_recover(entry("text", "words")));
        let upload = StashEntry { files: vec![file("upload.txt")], ..entry("upload", "") };
        let second = StashEntry { pictures: vec![file("picture.png")], ..entry("second", "") };
        assert!(stash.try_recover(upload.clone()));
        assert!(stash.try_recover(second.clone()));
        let mut restored: Stash = serde_json::from_slice(&serde_json::to_vec(&stash).unwrap()).unwrap();
        assert!(!restored.try_recover(entry("text", "words")));
        assert_eq!(restored.take("second"), Some(second));
        assert_eq!(restored.take("upload"), Some(upload));
        assert_eq!(restored, saved);
        assert_eq!(restored.push(entry("new", "words")), Some(entry("0", "words")));
        assert_eq!(restored.len(), Stash::MAX_ENTRIES);
    }

    #[test]
    fn an_entry_is_taken_out_once() {
        let mut stash = Stash::default();
        stash.push(entry("a", "one"));
        stash.push(entry("b", "two"));
        assert_eq!(stash.take("a").map(|e| e.text).as_deref(), Some("one"));
        assert_eq!(stash.take("a"), None);
        assert_eq!(stash.entries().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn a_row_shows_the_words_on_one_line_or_what_the_entry_holds() {
        assert_eq!(Stash::snippet(&entry("a", "  Here's the list\n\n- one\n- two  ")), "Here's the list - one - two");
        let long = "é".repeat(100);
        assert_eq!(Stash::snippet(&entry("a", &long)), format!("{}…", "é".repeat(90)));
        assert_eq!(Stash::snippet(&entry("a", &"é".repeat(90))), "é".repeat(90));
        assert_eq!(Stash::snippet(&entry("a", " \n ")), "(empty)");
        assert_eq!(Stash::snippet(&StashEntry { pictures: vec![file("a.png")], ..entry("a", "Numbers, picture below\n[image 1]") }), "Numbers, picture below");
        assert_eq!(Stash::snippet(&StashEntry { pictures: vec![file("a.png")], ..entry("a", "[image 1]\n") }), "(1 image)");
        let with = |pictures: &[&str], files: &[&str]| StashEntry { pictures: pictures.iter().map(|n| file(n)).collect(), files: files.iter().map(|n| file(n)).collect(), ..entry("a", "") };
        assert_eq!(Stash::snippet(&with(&["a.png"], &[])), "(1 image)");
        assert_eq!(Stash::snippet(&with(&[], &["a.pdf", "b.pdf"])), "(2 files)");
        assert_eq!(Stash::snippet(&with(&["a.png"], &["a.pdf"])), "(2 attachments)");
    }

    #[test]
    fn a_message_brought_back_goes_after_what_is_in_the_box() {
        assert_eq!(Stash::restored_text("", "hello", 0), "hello");
        assert_eq!(Stash::restored_text("  \n", "hello", 0), "hello");
        assert_eq!(Stash::restored_text("first \n", "second", 0), "first\n\nsecond");
        assert_eq!(Stash::restored_text("first", "", 0), "first");
        // Its pictures count on from the ones the box already has.
        assert_eq!(Stash::restored_text("see [image 1]", "and [image 1]\n[image 2] too", 1), "see [image 1]\n\nand [image 2]\n[image 3] too");
        assert_eq!(Stash::restored_text("", "[image 2] [image x]", 3), "[image 5] [image x]");
    }

    #[test]
    fn the_stash_is_kept_as_a_list_and_reads_an_older_entry() {
        let mut stash = Stash::default();
        stash.push(StashEntry { pictures: vec![file("shot.png")], ..entry("a", "see [image 1]") });
        let json = serde_json::to_string(&stash).unwrap();
        assert!(json.starts_with("[{"), "{json}");
        assert_eq!(serde_json::from_str::<Stash>(&json).unwrap(), stash);
        // An entry written before it had mentions or files still reads.
        let old: Stash = serde_json::from_str(r#"[{"id":"x","created_ms":5,"text":"hi"}]"#).unwrap();
        assert_eq!(old.entries()[0], StashEntry { created_ms: 5, ..entry("x", "hi") });
    }
}
