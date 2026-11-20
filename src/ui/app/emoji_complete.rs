//! The composer's `:name` completion, as Discord's box has it: a colon and
//! two letters open a list of the emoji they name, Up and Down move in
//! it, Enter or Tab puts the chosen one in, and a name closed with its
//! second colon becomes its emoji as it is typed.

use super::*;

/// The most rows the list offers.
const MAX_ROWS: usize = 10;
/// The letters after the colon before anything is offered: one is a
/// smiley's (`:D`), or a time's.
const MIN_QUERY: usize = 2;

/// The list over the composer: where the colon is in the text, what was
/// typed after it, the emoji that names, and which of them is up.
#[derive(Clone)]
pub(in crate::ui) struct EmojiCompletion {
    pub(in crate::ui) at: usize,
    pub(in crate::ui) query: String,
    pub(in crate::ui) items: Vec<EmojiHit>,
    pub(in crate::ui) selected: usize,
}

/// An emoji the list offers: its catalog key, and the name it was found
/// under.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct EmojiHit {
    pub(in crate::ui) key: String,
    pub(in crate::ui) name: String,
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-')
}

/// The names an emoticon is typed by: its shortcuts without their
/// brackets (`(thumbsup)`), and its id without the code points some begin
/// with (`1f44b_wavinghand`) or, a custom one's, the document after it.
fn emoticon_names(e: &Emoticon) -> Vec<String> {
    let mut id = e.id.split(';').next().unwrap_or_default();
    while let Some((head, rest)) = id.split_once('_') {
        if head.len() < 4 || !head.chars().all(|c| c.is_ascii_hexdigit()) || !head.chars().any(|c| c.is_ascii_digit()) {
            break;
        }
        id = rest;
    }
    let mut names: Vec<String> = Vec::new();
    for name in e.shortcuts.iter().map(|s| s.trim_start_matches('(').trim_end_matches(')')).chain([id]) {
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
pub(super) fn emoji_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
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
pub(super) fn emoji_closed(text: &str, cursor: usize) -> Option<(usize, &str)> {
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
pub(super) fn in_code(text: &str, at: usize) -> bool {
    text.get(..at).is_some_and(|before| before.matches('`').count() % 2 == 1)
}

/// The emoticons `query` (lower case) names, each once under the name
/// that matched: the one named exactly so first, then those with a name
/// beginning with it, then those with it inside a name; the shorter name
/// first among each, else in the order given.
pub(super) fn emoji_hits<'a>(query: &str, emoticons: impl Iterator<Item = &'a Emoticon>, max: usize) -> Vec<EmojiHit> {
    let mut found: Vec<(usize, EmojiHit)> = Vec::new();
    for e in emoticons {
        if found.iter().any(|(_, hit)| hit.key == e.id) {
            continue;
        }
        let names = emoticon_names(e);
        let rank = |name: &String| if name == query { 0 } else if name.starts_with(query) { 1 } else { 2 };
        if let Some(name) = names.iter().filter(|name| name.contains(query)).min_by_key(|name| (rank(name), name.len())) {
            found.push((rank(name), EmojiHit { key: e.id.clone(), name: name.clone() }));
        }
    }
    found.sort_by_key(|(rank, hit)| (*rank, hit.name.len()));
    found.into_iter().take(max).map(|(_, hit)| hit).collect()
}

impl AppRoot {
    /// What the list is drawn from: the tenant's custom emoji, then the
    /// catalog's.
    fn completable_emoji(&self) -> impl Iterator<Item = &Emoticon> {
        self.custom_emoji.iter().chain(self.emoji_catalog.iter().flat_map(|c| c.emoticons.iter()))
    }

    /// Recompute the list from the composer's text and caret; a `:name:`
    /// just closed becomes its emoji.
    pub(super) fn update_emoji_completion(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let state = chat!(self).input.read(cx);
            (state.value().to_string(), state.cursor())
        };
        // (Not in code, where a colon is a colon.)
        let in_code = |at: usize| in_code(&text, at);
        // A name closed as it is typed becomes its emoji. Undone, the
        // text is as typed again, and is left so (or the undo could never
        // get past it), with the caret after the name: the undo leaves
        // the name selected, for the next letter to replace.
        match chat!(self).emoji_close_undone.take() {
            Some((typed, made)) if text == made => chat!(self).emoji_close_undone = Some((typed, made)),
            Some((typed, made)) if text == typed => {
                chat!(self).emoji_close_undone = Some((typed, made));
                let end = chat!(self).input.read(cx).selected_range().end;
                chat!(self).input.update(cx, |state, cx| state.set_selected_range(end..end, cx));
                self.set_emoji_completion(None, cx);
                return;
            }
            _ => {}
        }
        if let Some((at, name)) = emoji_closed(&text, cursor).filter(|(at, _)| !in_code(*at)) {
            let name = name.to_lowercase();
            // (A custom emoji is its `:name:` in the box already.)
            let emoji = self.emoji_catalog.iter().flat_map(|c| c.emoticons.iter()).find(|e| emoticon_names(e).contains(&name)).and_then(|e| super::html::emoticon_text(&e.id));
            if let Some(emoji) = emoji {
                let made = format!("{}{emoji}{}", &text[..at], &text[cursor..]);
                chat!(self).composer_replace_pending = Some((at..cursor, emoji));
                chat!(self).emoji_close_undone = Some((text, made));
                self.set_emoji_completion(None, cx);
                return;
            }
        }
        let completion = if chat!(self).mention_picker.is_some() {
            None
        } else {
            emoji_query(&text, cursor).filter(|(at, _)| !in_code(*at)).and_then(|(at, query)| {
                let items = emoji_hits(&query.to_lowercase(), self.completable_emoji(), MAX_ROWS);
                (!items.is_empty()).then(|| EmojiCompletion { at, query: query.to_string(), items, selected: 0 })
            })
        };
        self.set_emoji_completion(completion, cx);
    }

    fn set_emoji_completion(&mut self, completion: Option<EmojiCompletion>, cx: &mut Context<Self>) {
        if completion.is_none() && chat!(self).emoji_completion.is_none() {
            return;
        }
        chat!(self).emoji_completion = completion;
        self.refresh_composer(cx);
        cx.notify();
    }

    /// Move the list's choice, round its ends. False with no list up.
    pub(super) fn move_emoji_completion(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(completion) = &mut chat!(self).emoji_completion else { return false };
        let n = completion.items.len() as isize;
        completion.selected = (completion.selected as isize + delta).rem_euclid(n) as usize;
        self.refresh_composer(cx);
        cx.notify();
        true
    }

    /// Put the list's chosen emoji in. False with no list up.
    pub(super) fn pick_selected_emoji_completion(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(ix) = chat!(self).emoji_completion.as_ref().map(|c| c.selected) else { return false };
        self.pick_emoji_completion(ix, cx);
        true
    }

    /// Take the list down. False with none up.
    pub(super) fn close_emoji_completion(&mut self, cx: &mut Context<Self>) -> bool {
        let open = chat!(self).emoji_completion.is_some();
        self.set_emoji_completion(None, cx);
        open
    }

    /// Put the list's `ix`th emoji into the composer over the `:query`,
    /// with a blank after it: a catalog one as its glyph, a custom one as
    /// its `:name:`, which the send makes its picture.
    pub(in crate::ui) fn pick_emoji_completion(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(completion) = chat!(self).emoji_completion.take() else { return };
        let Some(hit) = completion.items.get(ix) else { return };
        let emoji = if hit.key.contains(';') {
            format!(":{}:", hit.name)
        } else {
            super::html::emoticon_text(&hit.key).unwrap_or_else(|| super::reactions::glyph_for(&self.emoji_unicode, &hit.key))
        };
        let cursor = chat!(self).input.read(cx).cursor().max(completion.at);
        chat!(self).composer_replace_pending = Some((completion.at..cursor, format!("{emoji} ")));
        self.refresh_composer(cx);
        cx.notify();
    }

    /// An emoji's picture for the list: a catalog one's own (a `like` is
    /// the face it is in a message), a custom one's from the picker's.
    pub(in crate::ui) fn emoji_completion_face(&self, key: &str, size: f32) -> AnyElement {
        match self.reaction_images.get(key) {
            Some(img) if key.contains(';') => gpui::img(img.clone()).size(px(size)).into_any_element(),
            _ if key.contains(';') => div().size(px(size)).into_any_element(),
            _ => gpui::img(gpui::SharedUri::from(super::html::emoticon_asset_url(key, "40_f"))).size(px(size)).into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn emoticon(id: &str, shortcuts: &[&str]) -> Emoticon {
        Emoticon { id: id.into(), shortcuts: shortcuts.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn a_colon_and_two_letters_ask_for_an_emoji() {
        assert_eq!(emoji_query("ok :th", 6), Some((3, "th")));
        assert_eq!(emoji_query(":thumbs_up", 10), Some((0, "thumbs_up")));
        assert_eq!(emoji_query("a\n:+1", 5), Some((2, "+1")));
        // One letter is a smiley's; a colon inside a word, a time's or an
        // address's; a blank ends the name.
        assert_eq!(emoji_query(":D", 2), None);
        assert_eq!(emoji_query("at 10:30", 8), None);
        assert_eq!(emoji_query("https://x", 9), None);
        assert_eq!(emoji_query(":th umb", 7), None);
        // Only what is before the caret counts.
        assert_eq!(emoji_query(":thumb", 3), Some((0, "th")));
        assert_eq!(emoji_closed("so :yes:", 8), Some((3, "yes")));
        assert_eq!(emoji_closed("so :yes: ", 9), None);
        assert_eq!(emoji_closed("10:30:", 6), None);
        assert_eq!(emoji_closed("::", 2), None);
        // Code is left as typed, while it is being typed too.
        assert!(in_code("`a :yes:", 3) && in_code("```\nlet x = :yes:", 12) && in_code("`a :yes: b`", 3));
        assert!(!in_code("`a` :yes:", 4) && !in_code("```\nx\n```\n:yes:", 10) && !in_code(":yes:", 0));
    }

    #[test]
    fn the_emoji_a_query_names_come_nearest_first() {
        let catalog = [
            emoticon("smilingfacewithtear", &[]),
            emoticon("like", &["(like)"]),
            emoticon("yes", &["(y)", "(thumbsup)", "(yes)"]),
            emoticon("1f44b_wavinghand", &[]),
            emoticon("1f1fa_1f1f8_flagunitedstates", &[]),
            emoticon("smile", &["(smile)", ":)"]),
            emoticon("facepalm", &[]),
            emoticon("maaaaan;0-eus-d11-abc", &["maaaaan"]),
        ];
        let names = |query: &str| emoji_hits(query, catalog.iter(), 10).into_iter().map(|hit| (hit.key, hit.name)).collect::<Vec<_>>();
        let hit = |key: &str, name: &str| (key.to_string(), name.to_string());
        // A shortcut names its emoticon, without its brackets.
        assert_eq!(names("thumb"), vec![hit("yes", "thumbsup")]);
        // The exact name first, then the names beginning so (the shorter
        // first), then those holding it.
        assert_eq!(names("smil"), vec![hit("smile", "smile"), hit("smilingfacewithtear", "smilingfacewithtear")]);
        assert_eq!(names("yes"), vec![hit("yes", "yes")]);
        assert_eq!(names("face"), vec![hit("facepalm", "facepalm"), hit("smilingfacewithtear", "smilingfacewithtear")]);
        // An id's code points are no part of its name; a custom emoji's
        // document is none of its.
        assert_eq!(names("wav"), vec![hit("1f44b_wavinghand", "wavinghand")]);
        assert_eq!(names("1f44b"), vec![]);
        assert_eq!(names("flag"), vec![hit("1f1fa_1f1f8_flagunitedstates", "flagunitedstates")]);
        assert_eq!(names("maa"), vec![hit("maaaaan;0-eus-d11-abc", "maaaaan")]);
        assert_eq!(names("eus"), vec![]);
        assert_eq!(emoji_hits("a", catalog.iter(), 2).len(), 2);
    }
}
