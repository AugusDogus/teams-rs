//! A link pressed in a message: a channel, chat or message link to a
//! conversation in the sidebar opens it here (a message link landing on
//! its message); a meeting link goes to the browser through `xdg-open`
//! (rune's `open_url` on Linux) until calls arrive; anything else opens
//! in the browser. A mention's link is inert.

use rune::Tx;
use teams_model::vm::{channel_from_link, is_meeting_link};

use crate::state::{Pane, Teams};

/// Where a Teams link leads in the app: a conversation, and a message in
/// it.
#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub conv: String,
    pub message: Option<String>,
}

/// The conversation (and message) a Teams link names: `/l/channel/<id>/…`,
/// `/l/chat/<id>/…` or `/l/message/<id>/<message id>`, on either of
/// Teams' hosts.
pub fn target(url: &str) -> Option<Target> {
    if let Some(conv) = channel_from_link(url) {
        return Some(Target { conv, message: None });
    }
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let mut path = rest.split('/');
    if !matches!(path.next(), Some("teams.cloud.microsoft" | "teams.microsoft.com")) {
        return None;
    }
    let (Some("l"), Some(kind), Some(id)) = (path.next(), path.next(), path.next()) else { return None };
    let conv = id.replace("%3a", ":").replace("%3A", ":").replace("%40", "@");
    if !conv.starts_with("19:") && !conv.starts_with("48:") {
        return None;
    }
    match kind {
        "chat" => Some(Target { conv, message: None }),
        "message" => Some(Target { conv, message: path.next().filter(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_digit())).map(str::to_owned) }),
        _ => None,
    }
}

impl Teams {
    /// A link in a message was pressed.
    pub fn open_link(&mut self, href: &str, tx: &mut Tx) {
        if href.starts_with("mention:") {
            return;
        }
        if !is_meeting_link(href)
            && let Some(Target { conv, message }) = target(href)
            && self.m.sidebar.find(&conv).is_some()
        {
            self.open_message(&conv, message.as_deref(), tx);
            return;
        }
        if let Err(e) = tx.open_url(href) {
            log::info!("a message's link wasn't opened: {e}");
        }
    }

    /// Open conversation `conv` in the main pane (when it isn't open
    /// there) and land on `message` when given.
    pub fn open_message(&mut self, conv: &str, message: Option<&str>, tx: &mut Tx) {
        let pane = Pane::Main;
        if self.open_id(pane) != Some(conv) {
            if self.m.sidebar.find(conv).is_none() {
                log::info!("a link names a conversation the sidebar doesn't list ({conv})");
                return;
            }
            self.select(pane, conv, tx);
        }
        if let Some(id) = message {
            self.jump_to_message(pane, id);
            self.advance_jumps(tx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teams_links_name_their_conversations() {
        assert_eq!(
            target("https://teams.microsoft.com/l/chat/19:abc@thread.v2/conversations?context=x"),
            Some(Target { conv: "19:abc@thread.v2".into(), message: None })
        );
        assert_eq!(
            target("https://teams.microsoft.com/l/message/19%3Aabc%40thread.tacv2/1793178000000?groupId=g"),
            Some(Target { conv: "19:abc@thread.tacv2".into(), message: Some("1793178000000".into()) })
        );
        assert_eq!(
            target("https://teams.cloud.microsoft/l/channel/19%3Achan%40thread.tacv2/General?groupId=g"),
            Some(Target { conv: "19:chan@thread.tacv2".into(), message: None })
        );
        assert_eq!(target("https://example.com/l/chat/19:abc@thread.v2"), None);
        assert_eq!(target("https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0"), None);
    }
}
