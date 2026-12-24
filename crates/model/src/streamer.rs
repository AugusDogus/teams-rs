//! Streamer mode's words: a person's name scrambled to a stand-in of the
//! same shape, the names of everyone the window knows of, and plain text
//! cut where one of those names is in it, so a view can draw each name
//! apart (blurred, as the apps do) and never holds the real one as text.

use crate::{ChatVm, MessageVm};

/// A stand-in name with the same shape as `name` (word lengths, case,
/// punctuation) but different letters, fixed per name so the same person
/// always scrambles the same way. "Quinn Mercer" → "Kbsxt Pmeowzv"-ish.
pub fn scramble(name: &str) -> String {
    let mut state = name
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
        | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    name.chars()
        .map(|c| match c {
            'a'..='z' => (b'a' + (next() % 26) as u8) as char,
            'A'..='Z' => (b'A' + (next() % 26) as u8) as char,
            '0'..='9' => (b'0' + (next() % 10) as u8) as char,
            c if c.is_alphabetic() => (b'a' + (next() % 26) as u8) as char,
            c => c,
        })
        .collect()
}

/// Names of everyone the window knows of: ourselves, the open chat's
/// senders and the authors it quotes, the resolved ids' names, and the
/// people in 1:1 and unnamed group chats. Limit first names to participants
/// in the open conversation so a large directory doesn't mask ordinary
/// words. Longest first so a scan matches "Wren Ashby" before "Wren".
pub fn known_names<'a>(
    me: &str,
    messages: &[MessageVm],
    resolved: impl IntoIterator<Item = &'a String>,
    chats: impl IntoIterator<Item = &'a ChatVm>,
) -> Vec<String> {
    let mut names: Vec<String> = vec![me.to_string()];
    names.extend(messages.iter().map(|m| m.sender.clone()));
    names.extend(messages.iter().filter_map(|m| m.reply.as_ref()).map(|r| r.author.clone()));
    names.extend(resolved.into_iter().cloned());
    for chat in chats {
        if chat.user_id.is_some() {
            names.push(chat.title.trim_end_matches(" (You)").to_string());
        } else if !chat.members_label.is_empty() {
            names.extend(chat.members_label.split(", ").map(str::to_string));
        }
    }
    names.retain(|n| n.split_whitespace().count() >= 2);
    let participants = messages.iter().flat_map(|m| {
        std::iter::once(m.sender.as_str()).chain(m.reply.as_ref().map(|r| r.author.as_str()))
    });
    names.extend(participants.filter_map(|n| n.split_whitespace().next()).map(str::to_owned));
    names.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    names.dedup();
    names
}

/// A piece of plain text as streamer mode draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    /// A word with the whitespace after it, drawn as it is (and wrapped
    /// between words).
    Word(String),
    /// One of the known names, drawn scrambled and blurred.
    Name(&'a str),
}

/// `text` as words and the known names in it, in order. A name is matched
/// where a word begins and only whole (what follows it isn't a letter or
/// digit), the first of `known` that fits winning, so with
/// [`known_names`]' order the longest one does.
pub fn pieces<'a>(text: &str, known: &'a [String]) -> Vec<Piece<'a>> {
    let mut out = Vec::new();
    let mut rest = text;
    let mut word = String::new();
    while !rest.is_empty() {
        let hit = word
            .is_empty()
            .then(|| known.iter().find(|n| rest.starts_with(n.as_str()) && rest[n.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric())))
            .flatten();
        if let Some(name) = hit {
            out.push(Piece::Name(name.as_str()));
            rest = &rest[name.len()..];
            continue;
        }
        let Some(c) = rest.chars().next() else { break };
        word.push(c);
        rest = &rest[c.len_utf8()..];
        if c.is_whitespace() {
            out.push(Piece::Word(std::mem::take(&mut word)));
        }
    }
    if !word.is_empty() {
        out.push(Piece::Word(word));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrambles_keep_shape_and_are_stable() {
        let a = scramble("Quinn Mercer");
        assert_eq!(a, scramble("Quinn Mercer"));
        assert_ne!(a, "Quinn Mercer");
        assert_eq!(a.len(), "Quinn Mercer".len());
        assert_eq!(a.chars().nth(5), Some(' '));
        assert!(a.chars().next().is_some_and(|c| c.is_ascii_uppercase()));
        assert!(a.chars().nth(1).is_some_and(|c| c.is_ascii_lowercase()));
        assert_ne!(scramble("Clara Avery"), scramble("Clara Okafur"));
        assert_eq!(scramble("J. (You)").matches(['.', '(', ')']).count(), 3);
    }

    fn chat(title: &str, user: Option<&str>, members: &str) -> ChatVm {
        ChatVm {
            title: title.into(),
            user_id: user.map(str::to_string),
            bot_mri: None,
            members_label: members.into(),
            ..crate::vm::synthesize_chat(&format!("19:{title}"), "", "")
        }
    }

    #[test]
    fn known_names_are_whole_names_longest_first() {
        let resolved = ["Wren Ashby".to_string(), "Wren".to_string()];
        let chats = [chat("Theo Hartley (You)", Some("u1"), ""), chat("Design crew", None, "Isla Vale, Wren Ashby-Hart, Bo")];
        let names = known_names("Felix Ito", &[], &resolved, &chats);
        assert_eq!(names, ["Wren Ashby-Hart", "Theo Hartley", "Wren Ashby", "Felix Ito", "Isla Vale"]);
    }

    #[test]
    fn a_name_is_cut_out_where_a_word_begins_and_only_whole() {
        let known = known_names("", &[], &["Wren Ashby".to_string(), "Wren Ashby-Hart".to_string()], &[]);
        let words = |p: &[Piece]| p.iter().map(|p| match p { Piece::Word(w) => w.clone(), Piece::Name(n) => format!("<{n}>") }).collect::<String>();
        assert_eq!(words(&pieces("ask Wren Ashby-Hart, then Wren Ashby.", &known)), "ask <Wren Ashby-Hart>, then <Wren Ashby>.");
        // Inside a word, or running on into one, it is no name.
        assert_eq!(words(&pieces("xWren Halloway Wren Halloways", &known)), "xWren Halloway Wren Halloways");
        assert_eq!(pieces("Wren Ashby", &known), [Piece::Name("Wren Ashby")]);
        assert_eq!(pieces("two words", &known), [Piece::Word("two ".into()), Piece::Word("words".into())]);
    }
}
