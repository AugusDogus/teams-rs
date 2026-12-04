//! Shortcode names and matches for the Teams emoji catalog.

use teams_core::api::models::Emoticon;

const MIN_QUERY: usize = 2;

/// An emoji the list offers: its catalog key, and the name it was found
/// under.
#[derive(Clone, Debug, PartialEq)]
pub struct EmojiHit {
    pub key: String,
    pub name: String,
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')
}

/// The names an emoticon is typed by: its shortcuts without their
/// brackets (`(thumbsup)`), and its id without the code points some begin
/// with (`1f44b_wavinghand`) or, a custom one's, the document after it.
pub fn emoticon_names(e: &Emoticon) -> Vec<String> {
    let mut id = e.id.split(';').next().unwrap_or_default();
    while let Some((head, rest)) = id.split_once('_') {
        if head.len() < 4 || !head.chars().all(|c| c.is_ascii_hexdigit()) || !head.chars().any(|c| c.is_ascii_digit()) {
            break;
        }
        id = rest;
    }
    let mut names: Vec<String> = Vec::new();
    for name in e
        .shortcuts
        .iter()
        .map(|s| s.trim_start_matches('(').trim_end_matches(')'))
        .chain([id])
    {
        let name = name.to_lowercase();
        if !name.is_empty() && name.chars().all(is_name_char) && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The `:query` the caret is at the end of, as (offset of the colon,
/// query): a colon at a line's start or after a blank, then nothing but a
/// name's characters up to the caret, `MIN_QUERY` of them at least.
pub fn emoji_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let before = text.get(..cursor)?;
    let name_len = before.chars().rev().take_while(|c| is_name_char(*c)).count();
    let at = (before.len() - name_len).checked_sub(1)?;
    if before.as_bytes().get(at) != Some(&b':') || (at > 0 && !before[..at].ends_with(char::is_whitespace)) {
        return None;
    }
    (name_len >= MIN_QUERY).then(|| (at, &before[at + 1..]))
}

/// The `:name:` the caret is right after, as (offset of its first colon,
/// name).
pub fn emoji_closed(text: &str, cursor: usize) -> Option<(usize, &str)> {
    let named = text.get(..cursor)?.strip_suffix(':')?;
    let name_len = named.chars().rev().take_while(|c| is_name_char(*c)).count();
    let at = (named.len() - name_len).checked_sub(1)?;
    if name_len == 0 || named.as_bytes().get(at) != Some(&b':') || (at > 0 && !named[..at].ends_with(char::is_whitespace)) {
        return None;
    }
    Some((at, &named[at + 1..]))
}

/// Whether `at` is in code, closed yet or not: after a backtick, or a
/// fence, with none since to close it.
pub fn in_code(text: &str, at: usize) -> bool {
    text.get(..at).is_some_and(|before| before.matches('`').count() % 2 == 1)
}

/// The emoticons `query` (lower case) names, each once under the name
/// that matched: the one named exactly so first, then those with a name
/// beginning with it, then those with it inside a name; the shorter name
/// first among each, else in the order given.
pub fn emoji_hits<'a>(query: &str, emoticons: impl Iterator<Item = &'a Emoticon>, max: usize) -> Vec<EmojiHit> {
    let mut found: Vec<(usize, EmojiHit)> = Vec::new();
    for e in emoticons {
        if found.iter().any(|(_, hit)| hit.key == e.id) {
            continue;
        }
        let names = emoticon_names(e);
        let rank = |name: &String| {
            if name == query {
                0
            } else if name.starts_with(query) {
                1
            } else {
                2
            }
        };
        if let Some(name) = names
            .iter()
            .filter(|name| name.contains(query))
            .min_by_key(|name| (rank(name), name.len()))
        {
            found.push((
                rank(name),
                EmojiHit {
                    key: e.id.clone(),
                    name: name.clone(),
                },
            ));
        }
    }
    found.sort_by_key(|(rank, hit)| (*rank, hit.name.len()));
    found.into_iter().take(max).map(|(_, hit)| hit).collect()
}
