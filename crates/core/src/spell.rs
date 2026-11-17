//! Spelling, for the composer: which words of a text are misspelled, what
//! to put for one, and the words the user has added.
//!
//! The word list is the one Chromium's spellchecker ships for en-US
//! (`assets/spell`, from chromium/deps/hunspell_dictionaries: the SCOWL
//! Hunspell dictionary and Google's additions to it), which is what an
//! Electron app such as Discord checks with. It is read by `spellbook`, a
//! Hunspell-compatible checker, so a word is right or wrong as it is
//! there; the suggestions are spellbook's own and may differ in order.
//! Nothing is fetched: the list is part of the binary.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};

use unicode_segmentation::UnicodeSegmentation;

const AFF: &str = include_str!("../../../assets/spell/en_US.aff");
const DIC: &str = include_str!("../../../assets/spell/en_US.dic");
/// Google's additions to the list, lines as the list's own.
const DIC_DELTA: &str = include_str!("../../../assets/spell/en_US.dic_delta");

/// As many suggestions as Chromium offers for a word.
const MAX_SUGGESTIONS: usize = 5;

static SPELLER: OnceLock<Speller> = OnceLock::new();

/// Read the dictionary on a thread of its own (it takes a moment), with
/// the user's added words. Until it is read, [`speller`] is `None` and
/// nothing is marked.
pub fn start() {
    let spawned = std::thread::Builder::new().name("spell".into()).spawn(|| {
        let began = std::time::Instant::now();
        match Speller::new(read_learned()) {
            Ok(speller) => {
                log::info!("spelling: the en-US dictionary was read in {:.0} ms, {} added words", began.elapsed().as_secs_f64() * 1000., speller.learned_count());
                let _ = SPELLER.set(speller);
            }
            Err(e) => log::warn!("spelling: the bundled en-US dictionary could not be read ({e}); no words will be marked"),
        }
    });
    if let Err(e) = spawned {
        log::warn!("spelling: no thread to read the dictionary on ({e}); no words will be marked");
    }
}

/// The speller, once [`start`] has read the dictionary.
pub fn speller() -> Option<&'static Speller> {
    SPELLER.get()
}

pub struct Speller {
    dict: spellbook::Dictionary,
    /// The words the user added, as they were spelled.
    learned: RwLock<BTreeSet<String>>,
    /// Counts the added words: what was worked out before one was added
    /// is stale after.
    generation: AtomicUsize,
}

impl Speller {
    fn new(learned: BTreeSet<String>) -> Result<Self, spellbook::ParseDictionaryError> {
        let dic = format!("{DIC}\n{DIC_DELTA}");
        Ok(Speller { dict: spellbook::Dictionary::new(AFF, &dic)?, learned: RwLock::new(learned), generation: AtomicUsize::new(0) })
    }

    /// Whether `word` is spelled right: in the dictionary, or added by
    /// the user (as spelled, and its possessive with it).
    pub fn check(&self, word: &str) -> bool {
        if self.dict.check(word) {
            return true;
        }
        let stem = word.strip_suffix("'s").or_else(|| word.strip_suffix("\u{2019}s")).unwrap_or(word);
        self.learned.read().map(|learned| learned.contains(word) || learned.contains(stem)).unwrap_or(false)
    }

    /// What `word` may have been meant to be, likeliest first.
    pub fn suggest(&self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.dict.suggest(word, &mut out);
        out.truncate(MAX_SUGGESTIONS);
        out
    }

    /// Take `word` for spelled right from now on. Kept in
    /// `dictionary.txt` in the data directory, unless this copy of the
    /// app keeps its state to itself; an error is the file's.
    pub fn learn(&self, word: &str) -> std::io::Result<()> {
        let Ok(mut learned) = self.learned.write() else { return Ok(()) };
        if !learned.insert(word.to_string()) {
            return Ok(());
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
        if !crate::store::persists() {
            return Ok(());
        }
        let lines: String = learned.iter().map(|w| format!("{w}\n")).collect();
        crate::store::write_atomic(&learned_path(), lines.as_bytes())
    }

    /// Changes whenever a word is added.
    pub fn generation(&self) -> usize {
        self.generation.load(Ordering::SeqCst)
    }

    fn learned_count(&self) -> usize {
        self.learned.read().map(|learned| learned.len()).unwrap_or(0)
    }

    /// The misspelled words of `text`, as byte ranges in order. A word
    /// touching one of the `skip` ranges is not checked (code, a link, a
    /// chip: not prose).
    pub fn misspelled(&self, text: &str, skip: &[Range<usize>]) -> Vec<Range<usize>> {
        words(text)
            .into_iter()
            .filter(|word| !skip.iter().any(|s| s.start < word.end && word.start < s.end))
            .filter(|word| !self.check(&text[word.clone()]))
            .collect()
    }
}

fn learned_path() -> PathBuf {
    crate::store::data_dir().join("dictionary.txt")
}

fn read_learned() -> BTreeSet<String> {
    match std::fs::read_to_string(learned_path()) {
        Ok(text) => text.lines().map(str::trim).filter(|w| !w.is_empty()).map(str::to_string).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => {
            log::warn!("spelling: the added words in {} could not be read ({e}); they are not known this run, and the file is left as it is", learned_path().display());
            BTreeSet::new()
        }
    }
}

/// The words of `text` that are prose, to be checked, as byte ranges in
/// order. Left out, with everything else in its run of non-blanks: an
/// `@name` being typed, an emoji's `:name:`, and anything with a digit or
/// one of `. / \ @ _ :` inside it (a link, an address, a path, a file's
/// name, an identifier, `e.g.`, a version).
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for token in text.split(char::is_whitespace) {
        let start = from;
        from += token.len() + text[from + token.len()..].chars().next().map_or(0, char::len_utf8);
        if token.starts_with('@') || (token.len() > 2 && token.starts_with(':') && token.ends_with(':')) {
            continue;
        }
        let lead = token.len() - token.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
        let core = token.trim_matches(|c: char| !c.is_alphanumeric());
        if core.is_empty() || core.contains(|c: char| c.is_numeric() || matches!(c, '.' | '/' | '\\' | '@' | '_' | ':')) {
            continue;
        }
        for (at, word) in core.split_word_bound_indices() {
            if word.contains(char::is_alphabetic) {
                out.push(start + lead + at..start + lead + at + word.len());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speller() -> Speller {
        Speller::new(BTreeSet::new()).expect("the bundled dictionary parses")
    }

    fn found<'a>(text: &'a str, ranges: Vec<Range<usize>>) -> Vec<&'a str> {
        ranges.into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn prose_is_split_into_words_and_the_rest_left_out() {
        let text = "Hello, wrld! (don't) **bold** light-weight";
        assert_eq!(found(text, words(text)), ["Hello", "wrld", "don't", "bold", "light", "weight"]);
        // Not prose: a name being picked, an emoji's name, a link, an
        // address, a path, an identifier, a version, an abbreviation.
        let text = "@kar :thumbsup: https://exmple.com/pth me@exmple.com src/ui/app.rs snake_cse v2 e.g. 3rd ok";
        assert_eq!(found(text, words(text)), ["ok"]);
        // Offsets hold past blanks of every kind and characters of more
        // than one byte.
        let text = "caf\u{e9}  tw\u{f3}\n\tthree";
        assert_eq!(found(text, words(text)), ["caf\u{e9}", "tw\u{f3}", "three"]);
        assert_eq!(words(""), Vec::<Range<usize>>::new());
    }

    #[test]
    fn a_misspelled_word_is_found_and_a_right_one_offered() {
        let speller = speller();
        let text = "I recieve the wrld's email, don\u{2019}t I";
        assert_eq!(found(text, speller.misspelled(text, &[])), ["recieve", "wrld's"]);
        assert!(speller.suggest("recieve").contains(&"receive".to_string()));
        assert!(speller.suggest("recieve").len() <= MAX_SUGGESTIONS);
        // Google's additions are read with the list.
        assert!(speller.check("wildcard"));
        // A word inside a skipped stretch is not checked.
        assert_eq!(found(text, speller.misspelled(text, &[0..12])), ["wrld's"]);
    }

    #[test]
    fn an_added_word_is_right_from_then_on() {
        let _guard = crate::store::READ_ONLY_TESTS.lock().unwrap_or_else(|e| e.into_inner());
        crate::store::set_read_only(true);
        let speller = speller();
        assert!(!speller.check("Ashford"));
        let before = speller.generation();
        speller.learn("Ashford").expect("nothing is written while read only");
        assert!(speller.check("Ashford"));
        assert!(speller.check("Ashford's"));
        assert!(!speller.check("ostroski"));
        assert_ne!(speller.generation(), before);
        crate::store::set_read_only(false);
    }
}
