use serde::Deserialize;

/// The feed can propose only Teams' six standard reactions.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Reaction {
    Like,
    Heart,
    Laugh,
    Surprised,
    Sad,
    Angry,
}

impl Reaction {
    pub fn key(self) -> &'static str {
        match self {
            Self::Like => "like",
            Self::Heart => "heart",
            Self::Laugh => "laugh",
            Self::Surprised => "surprised",
            Self::Sad => "sad",
            Self::Angry => "angry",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Hash)]
pub struct SuggestedReaction {
    pub id: String,
    #[serde(default, alias = "tenant_id")]
    pub account: Option<String>,
    pub conversation: String,
    #[serde(rename = "message_id")]
    pub message: String,
    #[serde(rename = "thread_id")]
    pub thread: Option<String>,
    pub reaction: Reaction,
    pub reason: Option<String>,
    pub title: Option<String>,
    pub updated: Option<String>,
}

impl SuggestedReaction {
    /// Decode one suggestion at a time so an unsupported key or invalid
    /// target leaves the rest of the feed usable.
    pub(super) fn parse(value: serde_json::Value) -> Option<Self> {
        let mut item: Self = serde_json::from_value(value).ok()?;
        let numeric = |id: &str| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit());
        if item.id.trim().is_empty()
            || matches!(item.id.as_str(), "." | "..")
            || item.conversation.trim().is_empty()
            || item.conversation.contains(super::THREAD_MARK)
            || !numeric(&item.message)
            || item.thread.as_deref().is_some_and(|id| !numeric(id))
        {
            return None;
        }
        item.account = item.account.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        item.reason = item.reason.filter(|s| !s.trim().is_empty());
        item.title = item.title.filter(|s| !s.trim().is_empty());
        Some(item)
    }

    pub fn matches(&self, conversation: &str, message: &str) -> bool {
        self.message == message && super::matches_conversation(conversation, &self.conversation, self.thread.as_deref())
    }
}
