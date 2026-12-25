//! When to tell a chat that we are typing: the official client's
//! `typingIndicator` setting (`notificationFrequency` 20 s).

use std::time::Duration;

/// We tell a chat we are typing at most this often while composing.
pub const NOTIFY_EVERY: Duration = Duration::from_secs(20);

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
