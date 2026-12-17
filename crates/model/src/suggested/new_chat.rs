//! An address-only draft has no Teams conversation until the reader opens it.
use super::RawDraft;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewChat {
    pub users: Vec<String>,
    pub topic: Option<String>,
}

impl NewChat {
    /// Leave out a repeated domain on a compact group row. Keep domains
    /// visible when a recipient is outside the group’s organisation.
    pub fn short_names(&self) -> Option<String> {
        let (_, domain) = self.users.first()?.split_once('@')?;
        if self.users.len() < 2 {
            return None;
        }
        let names = self.users.iter().map(|address| {
            let (name, host) = address.split_once('@')?;
            (host == domain).then_some(name)
        }).collect::<Option<Vec<_>>>()?;
        Some(names.join(", "))
    }

    pub(super) fn parse(draft: &RawDraft) -> Option<Self> {
        if draft.new_chat == Some(false) || draft.reply_to.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            return None;
        }
        // Studio has already decoded and validated the Teams link. Use
        // its structured recipients directly, including their order.
        if let (Some(true), Some(value)) = (draft.new_chat, &draft.target_users) {
            let users = addresses(value.as_array()?.iter().map(|v| v.as_str()))?;
            return Some(Self { topic: group_topic(&users, draft.chat_topic.clone()), users });
        }
        let mut linked = None;
        for link in [&draft.where_link, &draft.destination_link].into_iter().flatten() {
            let chat = Self::from_link(link)?;
            if linked.as_ref().is_some_and(|other| other != &chat) {
                return None;
            }
            linked = Some(chat);
        }
        let users = match &draft.target_users {
            Some(value) => {
                let users = addresses(value.as_array()?.iter().map(|v| v.as_str()))?;
                if linked.as_ref().is_some_and(|chat| chat.users.len() != users.len() || !chat.users.iter().all(|user| users.contains(user))) {
                    return None;
                }
                users
            }
            None => linked.as_ref()?.users.clone(),
        };
        let topic = draft.chat_topic.clone().or_else(|| linked.and_then(|chat| chat.topic));
        Some(Self { topic: group_topic(&users, topic), users })
    }

    fn from_link(link: &str) -> Option<Self> {
        // In Teams links a literal plus is part of the mailbox name.
        let url = url::Url::parse(&link.trim().replace('+', "%2B")).ok()?;
        let teams = matches!(url.host_str(), Some("teams.microsoft.com" | "teams.cloud.microsoft"));
        match url.scheme() {
            "https" if teams => {}
            "msteams" if teams || url.host_str().is_none() => {}
            _ => return None,
        }
        if !url.path().trim_end_matches('/').eq_ignore_ascii_case("/l/chat/0/0") {
            return None;
        }
        let mut lists = url.query_pairs().filter(|(key, _)| key == "users");
        let (_, list) = lists.next()?;
        if lists.next().is_some() {
            return None;
        }
        let users = addresses(list.split(',').map(Some))?;
        let topic = url.query_pairs().find(|(key, _)| key == "topicName").map(|(_, value)| value.into_owned());
        Some(Self { topic: group_topic(&users, topic), users })
    }
}

fn group_topic(users: &[String], topic: Option<String>) -> Option<String> {
    if users.len() < 2 {
        return None;
    }
    let clean: String = topic?.chars().filter(|c| !c.is_control()).collect();
    let title = clean.trim();
    (!title.is_empty()).then(|| title.chars().take(250).collect())
}

// Match the feed's plain mailbox subset. Never drop a bad address and
// quietly turn a group message into a direct message.
fn addresses<'a>(raw: impl Iterator<Item = Option<&'a str>>) -> Option<Vec<String>> {
    let mut users = Vec::new();
    for value in raw {
        let address = value?.trim().to_ascii_lowercase();
        let (local, domain) = address.split_once('@')?;
        if address.len() > 254 || local.len() > 64 || local.starts_with(['+', '-']) || !domain.contains('.')
            || !local.split('.').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b)))
            || !domain.split('.').all(|s| (1..=63).contains(&s.len()) && !s.starts_with('-') && !s.ends_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return None;
        }
        if !users.contains(&address) {
            users.push(address);
            if users.len() > 20 {
                return None;
            }
        }
    }
    (!users.is_empty()).then_some(users)
}

#[cfg(test)]
mod tests {
    use super::super::Feed;

    #[test]
    fn structured_new_chats_need_no_link_parser() {
        let feed = Feed::parse(r#"{"version":1,"drafts":[
            {"id":"n","text":"Hi","new_chat":true,"where_link":"msteams:/l/chat/0/0/?users=nora@larkspur.example,+felix@larkspur.example&topicName=First+review",
             "target_users":["nora@larkspur.example","felix@larkspur.example"],"chat_topic":"First review"}
        ]}"#).unwrap();
        let chat = feed.drafts[0].new_chat.as_ref().unwrap();
        assert_eq!(chat.users, ["nora@larkspur.example", "felix@larkspur.example"]);
        assert_eq!(chat.topic.as_deref(), Some("First review"));
    }

    #[test]
    fn accepts_both_address_formats_without_guessing_an_incomplete_roster() {
        let feed = Feed::parse(r#"{"version":1,"drafts":[
            {"id":"one","text":"Hi","where_link":"msteams:/l/chat/0/0?users=Clara+art%40larkspur.example"},
            {"id":"two","text":"Hi","conversation":null,"where_link":"https://teams.cloud.microsoft/l/chat/0/0?users=clara@larkspur.example%2Cfelix@larkspur.example&topicName=Design%20review"},
            {"id":"three","text":"Hi","target_users":["CLARA@larkspur.example","clara@larkspur.example"]},
            {"id":"four","text":"Hi","conversation":"19:existing","where_link":"msteams:/l/message/19:existing/321"},
            {"id":"bad1","text":"Hi","where_link":"https://elsewhere.example/l/chat/0/0?users=clara@larkspur.example"},
            {"id":"bad2","text":"Hi","target_users":["clara@larkspur.example","broken"]},
            {"id":"bad3","text":"Hi","target_users":["clara@larkspur.example"],"where_link":"msteams:/l/chat/0/0?users=felix@larkspur.example"},
            {"id":"bad4","text":"Hi","where_link":"msteams:/l/chat/0/0?users=clara@larkspur.example&users=felix@larkspur.example"},
            {"id":"bad5","text":"Hi","reply_to":"1","target_users":["clara@larkspur.example"]}
        ]}"#).unwrap();
        assert_eq!((feed.left_out, feed.drafts.len()), (5, 4));
        let chat = |n: usize| feed.drafts[n].new_chat.as_ref().unwrap();
        assert_eq!(chat(0).users, ["clara+art@larkspur.example"]);
        assert_eq!(chat(1).topic.as_deref(), Some("Design review"));
        assert_eq!(chat(2).users, ["clara@larkspur.example"]);
        assert_eq!(feed.drafts[3].reply_to, None);
    }
}
