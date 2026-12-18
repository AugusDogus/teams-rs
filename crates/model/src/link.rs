//! A Teams link the app opens itself: one to a chat, a channel or a
//! message in one, a meeting, or a Teams app. They come as the official
//! clients make them (`https://teams.microsoft.com/l/...`, either host) or
//! under the `msteams:` scheme, which a desktop hands to the app
//! registered for it (`msteams:/l/chat/<id>/0`).

/// What a Teams link asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamsLink {
    /// Open a chat or a channel, at a message of it when one is named.
    Conversation { id: String, message: Option<String> },
    /// Join a meeting: the link as the app's join takes it (`https`).
    Meeting { url: String },
    /// Review an app in Teams on the web. Installation stays with Microsoft.
    App { url: String },
}

impl TeamsLink {
    /// The link `text` is, when it is one the app opens itself. A chat's
    /// link is `/l/chat/<id>/...`, a channel's `/l/channel/<id>/...`, a
    /// message's `/l/message/<id>/<message id>` (in a channel its query
    /// names the post it is under, `parentMessageId`, which is the one
    /// landed on); `/l/meetup-join/...` and `/meet/...` join a meeting.
    /// A link that starts a new chat (`/l/chat/0/0?users=...`) is not
    /// one: its id is no conversation's.
    pub fn parse(text: &str) -> Option<TeamsLink> {
        let url = url::Url::parse(text.trim()).ok()?;
        let ours = matches!(url.host_str(), Some("teams.microsoft.com" | "teams.cloud.microsoft"));
        match url.scheme() {
            "https" if ours => {}
            // `msteams:/l/...` names no host; `msteams://teams.microsoft.com/l/...` does.
            "msteams" if ours || url.host_str().is_none() => {}
            _ => return None,
        }
        let mut path = url.path_segments()?.filter(|s| !s.is_empty());
        match (path.next()?, path.next()) {
            ("l", Some("app")) => {
                let id = uuid::Uuid::parse_str(path.next()?).ok()?;
                if path.next().is_some() || !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
                    return None;
                }
                let mut tenants = url.query_pairs().filter(|(key, _)| key.eq_ignore_ascii_case("tenantId"));
                let tenant = match tenants.next() {
                    Some((_, value)) => format!("?tenantId={}", uuid::Uuid::parse_str(&value).ok()?),
                    None => String::new(),
                };
                if tenants.next().is_some() {
                    return None;
                }
                // The /l/app launcher invokes msteams: again. Its web option
                // selects the tenant before routing to the app in the fragment.
                Some(TeamsLink::App { url: format!("https://teams.microsoft.com/v2/{tenant}#/l/app/{id}{tenant}") })
            }
            ("l", Some("meetup-join")) | ("meet", Some(_)) => {
                let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
                Some(TeamsLink::Meeting { url: format!("https://teams.microsoft.com{}{query}", url.path()) })
            }
            ("l", Some(kind @ ("chat" | "channel" | "message"))) => {
                let id = conversation_id(path.next()?)?;
                let message = (kind == "message")
                    .then(|| {
                        let post = url.query_pairs().find(|(k, _)| k == "parentMessageId").map(|(_, v)| v.into_owned());
                        post.or_else(|| path.next().map(str::to_string)).filter(|m| !m.is_empty() && m.bytes().all(|b| b.is_ascii_digit()))
                    })
                    .flatten();
                Some(TeamsLink::Conversation { id, message })
            }
            _ => None,
        }
    }

    /// The link to a conversation (and a message of it) under `msteams:`,
    /// for something outside the app to open it by.
    pub fn msteams(id: &str, message: Option<&str>) -> String {
        match message {
            Some(message) => format!("msteams:/l/message/{id}/{message}"),
            None => format!("msteams:/l/chat/{id}/0"),
        }
    }
}

/// A path segment as the conversation id it holds (`19:...`, or the notes
/// chat's `48:notes`), its percent escapes undone.
fn conversation_id(segment: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(segment.len());
    let mut rest = segment.bytes();
    while let Some(b) = rest.next() {
        if b == b'%' {
            let hex = [rest.next()?, rest.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    let id = String::from_utf8(bytes).ok()?;
    let plain = id.chars().all(|c| c.is_ascii_graphic() && c != '/');
    (plain && (id.starts_with("19:") || id.starts_with("48:")) && id.len() > 3).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conversation(id: &str, message: Option<&str>) -> Option<TeamsLink> {
        Some(TeamsLink::Conversation { id: id.into(), message: message.map(String::from) })
    }

    #[test]
    fn chat_channel_and_message_links_name_their_conversation() {
        let meeting = "19:meeting_MjJjYjk3ZTYtMjg5YS00ZmY5LTgyNzctN2U4Y2YwN2YyYzUz@thread.v2";
        assert_eq!(TeamsLink::parse(&format!("msteams:/l/chat/{meeting}/0")), conversation(meeting, None));
        assert_eq!(TeamsLink::parse(&format!("msteams://teams.microsoft.com/l/chat/{meeting}/0")), conversation(meeting, None));
        assert_eq!(
            TeamsLink::parse("https://teams.microsoft.com/l/chat/19%3Aabc_def%40unq.gbl.spaces/0?tenantId=t"),
            conversation("19:abc_def@unq.gbl.spaces", None)
        );
        assert_eq!(
            TeamsLink::parse("https://teams.microsoft.com/l/message/19:2f5f@thread.v2/1765413124876?context=%7B%22contextType%22%3A%22chat%22%7D"),
            conversation("19:2f5f@thread.v2", Some("1765413124876"))
        );
        // A reply in a channel: the post it is under is where it lands.
        assert_eq!(
            TeamsLink::parse("https://teams.cloud.microsoft/l/message/19:DDIn@thread.tacv2/1785952212465?tenantId=t&groupId=g&parentMessageId=1785950000000&teamName=T"),
            conversation("19:DDIn@thread.tacv2", Some("1785950000000"))
        );
        assert_eq!(TeamsLink::parse("https://teams.microsoft.com/l/channel/19%3aDDIn%40thread.tacv2/General?groupId=g"), conversation("19:DDIn@thread.tacv2", None));
        assert_eq!(TeamsLink::parse("msteams:/l/chat/48:notes/0"), conversation("48:notes", None));
        // What `msteams` writes reads back.
        assert_eq!(TeamsLink::parse(&TeamsLink::msteams(meeting, None)), conversation(meeting, None));
        assert_eq!(TeamsLink::parse(&TeamsLink::msteams(meeting, Some("1765413124876"))), conversation(meeting, Some("1765413124876")));
    }

    #[test]
    fn a_meeting_link_is_the_join_link() {
        let join = "/l/meetup-join/19%3ameeting_abc%40thread.v2/0?context=%7b%22Tid%22%3a%22t%22%7d";
        let https = format!("https://teams.microsoft.com{join}");
        assert_eq!(TeamsLink::parse(&https), Some(TeamsLink::Meeting { url: https.clone() }));
        assert_eq!(TeamsLink::parse(&format!("msteams:{join}")), Some(TeamsLink::Meeting { url: https }));
        assert_eq!(TeamsLink::parse("https://teams.microsoft.com/meet/123456?p=x"), Some(TeamsLink::Meeting { url: "https://teams.microsoft.com/meet/123456?p=x".into() }));
    }

    #[test]
    fn app_links_use_the_web_install_dialog_in_the_requested_tenant() {
        let app = "00000000-0000-4000-8000-000000000123";
        let tenant = "10000000-0000-4000-8000-000000000456";
        for origin in ["msteams:", "msteams://teams.microsoft.com", "https://teams.microsoft.com", "https://teams.cloud.microsoft"] {
            let link = format!("{origin}/l/app/{app}?tenantId={tenant}");
            let expected = format!("https://teams.microsoft.com/v2/?tenantId={tenant}#/l/app/{app}?tenantId={tenant}");
            assert_eq!(TeamsLink::parse(&link), Some(TeamsLink::App { url: expected }));
        }
        assert_eq!(TeamsLink::parse(&format!("msteams:/l/app/{app}")), Some(TeamsLink::App {
            url: format!("https://teams.microsoft.com/v2/#/l/app/{app}"),
        }));
        for link in [
            "msteams:/l/app/".to_string(),
            "msteams:/l/app/not-an-id".to_string(),
            format!("msteams:/l/app/{app}/other"),
            format!("msteams:/l/app/{app}?tenantId=bad"),
            format!("msteams:/l/app/{app}?tenantId={tenant}&tenantId={app}"),
            format!("msteams://larkspur.example/l/app/{app}"),
            format!("https://teams.microsoft.com@larkspur.example/l/app/{app}"),
        ] {
            assert_eq!(TeamsLink::parse(&link), None);
        }
    }

    #[test]
    fn other_links_are_not_the_apps() {
        for link in [
            "https://example.com/l/chat/19:abc@thread.v2/0",
            "msteams://example.com/l/chat/19:abc@thread.v2/0",
            "http://teams.microsoft.com/l/chat/19:abc@thread.v2/0",
            "https://teams.microsoft.com/l/chat/0/0?users=someone@example.com",
            "https://teams.microsoft.com/l/file/ABC",
            "https://teams.microsoft.com/l/chat/19%3Aabc%2Fdef/0",
            "https://teams.microsoft.com/l/chat/19%zz/0",
            "19:abc@thread.v2",
            "--help",
        ] {
            assert_eq!(TeamsLink::parse(link), None, "{link}");
        }
        // A message link without a usable message id still opens its chat.
        assert_eq!(TeamsLink::parse("https://teams.microsoft.com/l/message/19:abc@thread.v2/latest"), conversation("19:abc@thread.v2", None));
        assert_eq!(TeamsLink::parse("https://teams.microsoft.com/l/message/19:abc@thread.v2"), conversation("19:abc@thread.v2", None));
    }
}
