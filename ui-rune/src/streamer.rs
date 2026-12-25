//! Streamer mode as the GPUI app draws it (`src/ui/streamer.rs`,
//! `src/ui/look.rs`), so a stream or a recording doesn't show who the user
//! talks to. A person's name, and a chat's, team's, channel's or meeting's
//! title, is scrambled (`teams_model::streamer::scramble`: the same shape,
//! other letters) before it becomes text, so neither the tree nor a copy
//! ever holds the real one, and drawn blurred as Tailwind's `blur-xs`
//! (4 pt); the names the window knows of are cut out of a quote's, a
//! subject's or a notice's plain text and drawn the same way; a mention in
//! a message is too; people's pictures are blurred as `blur-sm` (8 pt)
//! inside their round frame, and initials are a scrambled name's. The
//! switch is the look's (`Look::streamer`): turning it makes a new look,
//! so every memo hashing the look's rev draws again.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use rune::{Color, El, TextStyle, row, text};
use teams_model::MessageVm;
use teams_model::streamer::{Piece, pieces, scramble};

use crate::look::Look;
use crate::state::{Model, Pane, Teams};

/// A name's blur, in points (CSS `blur(4px)`).
pub const TEXT_BLUR: f32 = 4.0;
/// A person's picture's (CSS `blur(8px)`).
pub const PICTURE_BLUR: f32 = 8.0;

impl Look {
    /// `name` as it may become text: scrambled in streamer mode.
    pub fn shown<'a>(&self, name: &'a str) -> Cow<'a, str> {
        if self.streamer { Cow::Owned(scramble(name)) } else { Cow::Borrowed(name) }
    }

    /// A name's text: [`Look::shown`], blurred in streamer mode. The
    /// caller styles it as it would the name.
    pub fn name(&self, name: &str) -> El {
        text(self.shown(name).into_owned()).blur(self.name_blur())
    }

    /// A person's name in a list (who has seen a message, who reacted)
    /// that can be selected and copied (the GPUI app's `selectable_name`);
    /// in streamer mode [`Look::name`], which can't and shouldn't be.
    pub fn selectable_name(&self, name: &str) -> El {
        if self.streamer { self.name(name) } else { text(name).selectable(true).selection_color(self.selection) }
    }

    /// A line of plain text on one line (a preview), the `known` names in
    /// it scrambled in streamer mode but not drawn apart.
    pub fn scrubbed<'a>(&self, known: &[String], words: &'a str) -> Cow<'a, str> {
        if self.streamer { Cow::Owned(scramble_names(words, known)) } else { Cow::Borrowed(words) }
    }

    /// Snippets can contain short names or fragments that cannot be matched
    /// against the directory. Keep them out of the accessible label too.
    pub fn message_preview<'a>(&self, words: &'a str) -> &'a str {
        if self.streamer && !words.is_empty() { "Preview hidden" } else { words }
    }

    pub(crate) fn picture_pixels<'a>(&self, picture: &'a crate::media::Picture) -> Option<&'a rune::Pixels> {
        if self.streamer { picture.private_pixels() } else { Some(picture.pixels()) }
    }

    /// How much a name's text is blurred: none outside streamer mode.
    pub fn name_blur(&self) -> f32 {
        if self.streamer { TEXT_BLUR } else { 0.0 }
    }

    /// How much a person's picture is blurred.
    pub fn picture_blur(&self) -> f32 {
        if self.streamer { PICTURE_BLUR } else { 0.0 }
    }

    /// Plain text in `style` and `color`, wrapping: as it is, or in
    /// streamer mode word by word with each of the `known` names in it
    /// drawn as [`Look::name`] (the GPUI app's `text_with_names`). Given a
    /// `key`, it is selectable: the one text keyed `key`, or each word
    /// `key~<n>` ([`word_key`]), which a copy runs together.
    pub fn with_names(&self, known: &[String], words: &str, style: TextStyle, color: Color, key: Option<&str>) -> El {
        let selectable = |e: El, k: String| match key {
            Some(_) => e.key(k).selectable(true).selection_color(self.selection),
            None => e,
        };
        if !self.streamer {
            return selectable(text(words).font(style).color(color).wrap(), key.unwrap_or_default().to_owned());
        }
        let mut line = row().flex_wrap().min_w(0.0).shrink();
        for (n, piece) in pieces(words, known).into_iter().enumerate() {
            let piece = match piece {
                Piece::Word(word) => text(word),
                Piece::Name(name) => self.name(name),
            };
            line = line.child(selectable(piece.font(style).color(color), word_key(key.unwrap_or_default(), n)));
        }
        line
    }
}

/// The key of word `n` of a text keyed `key` drawn word by word.
pub fn word_key(key: &str, n: usize) -> String {
    format!("{key}~{n}")
}

/// The key of the text a word of it is keyed after, and whether it is
/// such a word.
pub fn unworded(key: &str) -> (&str, bool) {
    match key.split_once('~') {
        Some((whole, _)) => (whole, true),
        None => (key, false),
    }
}

/// `text` with every one of the `known` names in it scrambled: what a copy
/// of it holds in streamer mode.
pub fn scramble_names(words: &str, known: &[String]) -> String {
    pieces(words, known)
        .into_iter()
        .map(|p| match p {
            Piece::Word(word) => word,
            Piece::Name(name) => scramble(name),
        })
        .collect()
}

/// Render and copy the same masked prose. Leave mention text to the
/// renderer (or `redact_mentions` for a copy) so it is scrambled just once.
pub(crate) fn masked_prose(html: &str, known: &[String]) -> String {
    teams_model::html::map_message_prose(html, |text, out| {
        if !text.is_empty() {
            out.push_str(&scramble_names(text, known));
        }
    })
}

/// `html` with each mention's text scrambled: an `<a href="mention:…">`
/// as the app's HTML has them, or a `<span itemtype="…/Mention">` as a
/// message cached before that came.
pub fn redact_mentions(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    loop {
        let next = [("<a ", "</a>"), ("<span", "</span>")]
            .into_iter()
            .filter_map(|(open, close)| Some((rest.find(open)?, close)))
            .min_by_key(|(at, _)| *at);
        let Some((start, close)) = next else { break };
        let Some(tag_len) = rest[start..].find('>').map(|i| i + 1) else { break };
        let tag = &rest[start..start + tag_len];
        let after = &rest[start + tag_len..];
        let mention = tag.contains("href=\"mention:") || tag.contains("schema.skype.com/Mention");
        match after.find(close) {
            Some(end) if mention => {
                let name = teams_core::util::html_to_text(&after[..end]);
                out.push_str(&rest[..start + tag_len]);
                out.push_str(&teams_model::html::escape_text(&scramble(&name)));
                out.push_str(close);
                rest = &after[end + close.len()..];
            }
            _ => {
                out.push_str(&rest[..start + tag_len]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A message as a copy of it reads in streamer mode, including the
/// sender, quoted author, mentions and known names in its prose.
pub fn redacted_message(m: &MessageVm, known: &[String]) -> MessageVm {
    let mut m = m.clone();
    m.sender = scramble(&m.sender);
    m.html = redact_mentions(&masked_prose(&m.html, known));
    if let Some(reply) = m.reply.as_mut() {
        reply.author = scramble(&reply.author);
        reply.preview = scramble_names(&reply.preview, known);
    }
    if let Some(subject) = m.subject.as_mut() {
        *subject = scramble_names(subject, known);
    }
    if let Some(card) = m.recording.as_mut() {
        card.title = scramble_names(&card.title, known);
    }
    m
}

/// What the known names were made from, and them.
type KnownCache = Option<((u64, u64, usize, String), Rc<Vec<String>>)>;

thread_local! {
    static KNOWN: RefCell<[KnownCache; Pane::COUNT]> = const { RefCell::new([const { None }; Pane::COUNT]) };
}

/// Every name known where `pane`'s messages are: what their words are
/// searched for in streamer mode, on screen and in a copy alike.
pub(crate) fn known_names_in(model: &Model, pane: Pane) -> Vec<String> {
    let sidebar = &model.sidebar;
    let chats = sidebar.folders.iter().flat_map(|f| f.chats.iter()).chain(sidebar.recent.iter());
    let messages = model.panes[pane.ix()].conv.as_ref().map(|c| c.messages()).unwrap_or(&[]);
    teams_model::streamer::known_names(&model.me.name, messages, sidebar.names.values(), chats)
}

impl Teams {
    /// The names the window knows of, for a scan of `pane`'s plain text
    /// (`teams_model::streamer::known_names`): ourselves, its senders and
    /// the authors it quotes, the names resolved, the people of 1:1 and
    /// unnamed group chats. Made again when the sidebar or the pane
    /// changes; empty outside streamer mode, where nothing is scanned.
    pub fn known_names(&self, pane: Pane) -> Rc<Vec<String>> {
        if !self.m.read().prefs.streamer_mode {
            return Rc::default();
        }
        let p = &self.m.read().panes[pane.ix()];
        let key = (self.m.read().sidebar.rev, p.rev, self.m.read().sidebar.names.len(), self.m.read().me.name.clone());
        KNOWN.with(|cache| {
            let mut cache = cache.borrow_mut();
            if let Some((k, names)) = &cache[pane.ix()]
                && *k == key
            {
                return names.clone();
            }
            let names = Rc::new(known_names_in(&self.m.read(), pane));
            cache[pane.ix()] = Some((key, names.clone()));
            names
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_recordings_title_is_scrambled() {
        let m: MessageVm = serde_json::from_value(serde_json::json!({
            "id": "1", "sender": "Clara Whitmore", "html": "", "time": "10:00 AM", "from_me": false, "reactions": [], "images": [],
            "recording": { "title": "Sync with Sloane Avery", "href": "https://larkspur.example/r" }
        })).expect("fixture message");
        let title = redacted_message(&m, &["Sloane Avery".into()]).recording.map(|r| r.title).unwrap_or_default();
        assert_eq!(title, format!("Sync with {}", scramble("Sloane Avery")));
    }

    #[test]
    fn mentions_are_scrambled_in_both_forms_and_nothing_else_is() {
        let html = r#"<p>hi <a href="mention:0">Isla</a> <a href="mention:1">Vale</a>, <a href="https://x.example">a link</a> and <span itemtype="http://schema.skype.com/Mention" itemid="2">Bo Hart</span><span class="x">kept</span></p>"#;
        let out = redact_mentions(html);
        assert!(!out.contains("Isla") && !out.contains("Vale") && !out.contains("Bo Hart"), "{out}");
        assert!(out.contains(&format!(r#"<a href="mention:0">{}</a>"#, scramble("Isla"))), "{out}");
        assert!(out.contains(r#"<a href="https://x.example">a link</a>"#) && out.contains(r#"<span class="x">kept</span>"#), "{out}");
    }

    #[test]
    fn prose_masking_preserves_markup_and_leaves_mentions_to_their_own_mask() {
        let html = r#"<p>Thanks <b>Clara!</b> <a href="mention:0">Clara</a> <a href="https://larkspur.example/Clara">Clara</a> <code>Clara</code> Clarabelle</p>"#;
        let masked = masked_prose(html, &["Clara".into()]);
        let name = scramble("Clara");
        assert_eq!(masked, format!(r#"<p>Thanks <b>{name}!</b> <a href="mention:0">Clara</a> <a href="https://larkspur.example/Clara">{name}</a> <code>Clara</code> Clarabelle</p>"#));
        assert!(redact_mentions(&masked).contains(&format!(r#"<a href="mention:0">{name}</a>"#)));
    }

    #[test]
    fn a_copy_holds_the_known_names_scrambled() {
        let known = vec!["Isla Vale".to_owned()];
        assert_eq!(scramble_names("ask Isla Vale today", &known), format!("ask {} today", scramble("Isla Vale")));
    }
}
