//! Typing indicators' rules: the official client's `typingIndicator`
//! settings (`notificationFrequency` 20 s, `userTimeout` 22 s), how a
//! line names who is typing, and when to tell a chat that we are.

use std::time::Duration;

/// We tell a chat we are typing at most this often while composing.
pub const NOTIFY_EVERY: Duration = Duration::from_secs(20);

/// A typist drops out this long after their last typing push.
pub const TYPIST_TIMEOUT: Duration = Duration::from_secs(22);

/// "Clara" of "Clara Whitmore": the indicator names people by first name.
pub fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}

/// Who is typing, as the official client words it: "Lila is typing…",
/// "Lila and Ben are typing…", "Several people are typing…". None for
/// nobody. `names` are full names; the line takes their first.
pub fn typing_line(names: &[&str]) -> Option<String> {
    let first: Vec<&str> = names.iter().map(|n| first_name(n)).collect();
    Some(match first.as_slice() {
        [] => return None,
        [a] => format!("{a} is typing…"),
        [a, b] => format!("{a} and {b} are typing…"),
        _ => "Several people are typing…".to_string(),
    })
}

/// Whether to tell `conv` we are typing now, the text being `text` and
/// the last notice having gone to `last.0` `last.1` ago: only with text
/// in the box, never in a group not made yet, and once per
/// [`NOTIFY_EVERY`] per conversation.
pub fn notify_due(conv: &str, text: &str, last: Option<(&str, Duration)>) -> bool {
    if crate::send::draft_members(conv).is_some() || text.trim().is_empty() {
        return false;
    }
    !last.is_some_and(|(sent_to, ago)| sent_to == conv && ago < NOTIFY_EVERY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_first_names_then_gives_up() {
        assert_eq!(typing_line(&[]), None);
        assert_eq!(typing_line(&["Lila Fixture"]).as_deref(), Some("Lila is typing…"));
        assert_eq!(typing_line(&["Lila Fixture", "Ben"]).as_deref(), Some("Lila and Ben are typing…"));
        assert_eq!(typing_line(&["A", "B", "C"]).as_deref(), Some("Several people are typing…"));
    }

    #[test]
    fn we_tell_a_chat_once_every_twenty_seconds_while_there_is_text() {
        let s = Duration::from_secs;
        assert!(notify_due("19:a", "hi", None));
        assert!(!notify_due("19:a", "  ", None));
        assert!(!notify_due("draft:x", "hi", None));
        assert!(!notify_due("19:a", "hi", Some(("19:a", s(19)))));
        assert!(notify_due("19:a", "hi", Some(("19:a", s(20)))));
        assert!(notify_due("19:a", "hi", Some(("19:b", s(1)))));
    }
}
