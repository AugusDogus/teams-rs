//! Whether a new message gets a desktop notification, and what it says:
//! the GPUI app's `maybe_notify` rules, for either app. The app gathers
//! what it knows of the conversation ([`Facts`]), [`decide`] weighs it,
//! and the app shows ([`text`]), skips (logging why) or first fetches a
//! channel's own settings and asks again.

use teams_core::api::models::ChannelNotifySettings;
use teams_core::realtime::PushMessage;

use crate::ChatVm;

/// A notification level set on this computer for a channel or its team
/// (the apps' prefs keep it as their own `NotifyLevel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Every post and reply.
    All,
    /// A mention of me, the channel or the team.
    Mentions,
    /// Not even a mention.
    Nothing,
}

/// What the app knows of the conversation a message arrived in.
#[derive(Clone, Copy, Debug)]
pub struct Facts<'a> {
    /// Notifications are on: the setting, and not turned off for the
    /// process (`TEAMS_NO_NOTIFY`).
    pub enabled: bool,
    /// The user, as the service names people (`8:orgid:<id>`).
    pub me: &'a str,
    /// The conversation is open in a pane: the message is on screen.
    pub open: bool,
    /// Muted, by the service or on this computer.
    pub muted: bool,
    /// The user is on Do not disturb.
    pub do_not_disturb: bool,
    /// A channel's level set here (its own, else its team's).
    pub level: Option<Level>,
    /// A channel's team, when the sidebar knows it.
    pub team_id: Option<&'a str>,
    /// A channel's own notification settings from the service, when
    /// fetched and still fresh.
    pub settings: Option<&'a ChannelNotifySettings>,
}

/// What to do with a new message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Show it. A channel post shown for a mention says which.
    Show { because: Option<&'static str> },
    /// Don't, and why (for the log).
    Skip(Why),
    /// A channel post with no level set here, so its channel's settings
    /// decide, and they aren't known: fetch them (under `team_id`) and
    /// decide again once they come.
    FetchSettings { team_id: String },
}

/// Why a message isn't announced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    Off,
    Ours,
    Open,
    /// Not a kind a chat shows (a call's or a member's event).
    Kind(String),
    Muted,
    DoNotDisturb,
    LevelNothing,
    LevelMentions,
    /// A channel of no team the sidebar knows.
    NoTeam,
    /// Its channel's settings are on their way already.
    Fetching,
    /// Its channel's settings don't announce it.
    SettingsSay,
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::Off => write!(f, "notifications are off"),
            Why::Ours => write!(f, "our own message"),
            Why::Open => write!(f, "the chat is open"),
            Why::Kind(kind) => write!(f, "message type {kind}"),
            Why::Muted => write!(f, "the chat is muted"),
            Why::DoNotDisturb => write!(f, "do not disturb"),
            Why::LevelNothing => write!(f, "its level here is nothing"),
            Why::LevelMentions => write!(f, "its level here is mentions only"),
            Why::NoTeam => write!(f, "a channel of no team the sidebar knows"),
            Why::Fetching => write!(f, "its notification settings are still being fetched"),
            Why::SettingsSay => write!(f, "the channel's settings do not announce it"),
        }
    }
}

/// Whether `msg`, new in `conv_id`, is announced: not when notifications
/// are off, it is ours, the chat is open (in any pane: a notification for
/// it would only nag), it isn't a kind a chat shows, the chat is muted or
/// we're on Do not disturb. A channel post is announced as the channel's
/// notification settings say, as the official client has it: a mention
/// of me always, a mention of the channel or team unless turned off, any
/// other post only when "all new posts" is on (a reply, when thread
/// replies are included too). A level set here decides instead of the
/// service's settings.
pub fn decide(conv_id: &str, msg: &PushMessage, facts: &Facts<'_>) -> Decision {
    if !facts.enabled {
        return Decision::Skip(Why::Off);
    }
    if msg.sender_mri == facts.me {
        return Decision::Skip(Why::Ours);
    }
    if facts.open {
        return Decision::Skip(Why::Open);
    }
    if !matches!(msg.message_type.as_str(), "RichText/Html" | "Text" | "RichText/Media_Card") {
        return Decision::Skip(Why::Kind(msg.message_type.clone()));
    }
    if facts.muted {
        return Decision::Skip(Why::Muted);
    }
    if facts.do_not_disturb {
        return Decision::Skip(Why::DoNotDisturb);
    }
    if !crate::is_channel(conv_id) {
        return Decision::Show { because: None };
    }
    if facts.level == Some(Level::Nothing) {
        return Decision::Skip(Why::LevelNothing);
    }
    if msg.mentions.iter().any(|m| m == facts.me) {
        return Decision::Show { because: Some("mentions me") };
    }
    let channel_mentioned = |team_id: Option<&str>| msg.mentions.iter().any(|m| m == conv_id || Some(m.as_str()) == team_id);
    if let Some(level) = facts.level {
        if level == Level::Mentions && !channel_mentioned(facts.team_id) {
            return Decision::Skip(Why::LevelMentions);
        }
        return Decision::Show { because: None };
    }
    let Some(team_id) = facts.team_id else { return Decision::Skip(Why::NoTeam) };
    let Some(settings) = facts.settings else { return Decision::FetchSettings { team_id: team_id.to_owned() } };
    if channel_mentioned(Some(team_id)) && settings.banners_channel_mention() {
        return Decision::Show { because: Some("mentions the channel") };
    }
    if !settings.banners_post(msg.reply_to.is_some()) {
        return Decision::Skip(Why::SettingsSay);
    }
    Decision::Show { because: None }
}

/// A notification's title and body for `msg`, in `chat` when the sidebar
/// has it: the sender, "in" the chat's name for any but a 1:1; the
/// message as one line of text, cut at 160 characters.
pub fn text(chat: Option<&ChatVm>, msg: &PushMessage) -> (String, String) {
    text_shown(chat, msg, str::to_owned)
}

/// [`text`], with the sender's name and the chat's as `shown` gives them
/// (streamer mode's scrambled stand-ins).
pub fn text_shown(chat: Option<&ChatVm>, msg: &PushMessage, shown: impl Fn(&str) -> String) -> (String, String) {
    let sender = if msg.sender_name.is_empty() { "Someone".to_owned() } else { shown(&msg.sender_name) };
    let title = match chat {
        Some(c) if c.user_id.is_none() => format!("{sender} in {}", shown(&c.title)),
        _ => sender,
    };
    let mut body: String = teams_core::util::html_to_text(&msg.content).trim().replace('\n', " ");
    if body.is_empty() {
        body = "Sent a message".into();
    }
    if body.chars().count() > 160 {
        body = body.chars().take(157).collect::<String>() + "…";
    }
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "8:orgid:fx-me";
    const CHANNEL: &str = "19:fx-chan@thread.tacv2";

    fn msg(mentions: &[&str], reply_to: Option<&str>) -> PushMessage {
        PushMessage {
            id: "1761800000000".into(),
            sender_name: "Fixture Person".into(),
            sender_mri: "8:orgid:fx-other".into(),
            content: "<p>Hello <b>there</b></p>".into(),
            message_type: "RichText/Html".into(),
            mentions: mentions.iter().map(|m| m.to_string()).collect(),
            reply_to: reply_to.map(str::to_owned),
        }
    }

    fn facts() -> Facts<'static> {
        Facts { enabled: true, me: ME, open: false, muted: false, do_not_disturb: false, level: None, team_id: Some("fx-team"), settings: None }
    }

    #[test]
    fn a_chat_message_is_announced_unless_something_quiets_it() {
        let chat = "19:fx-group@thread.v2";
        assert_eq!(decide(chat, &msg(&[], None), &facts()), Decision::Show { because: None });
        assert_eq!(decide(chat, &msg(&[], None), &Facts { enabled: false, ..facts() }), Decision::Skip(Why::Off));
        let ours = PushMessage { sender_mri: ME.into(), ..msg(&[], None) };
        assert_eq!(decide(chat, &ours, &facts()), Decision::Skip(Why::Ours));
        assert_eq!(decide(chat, &msg(&[], None), &Facts { open: true, ..facts() }), Decision::Skip(Why::Open));
        let event = PushMessage { message_type: "Event/Call".into(), ..msg(&[], None) };
        assert_eq!(decide(chat, &event, &facts()), Decision::Skip(Why::Kind("Event/Call".into())));
        assert_eq!(decide(chat, &msg(&[], None), &Facts { muted: true, ..facts() }), Decision::Skip(Why::Muted));
        assert_eq!(decide(chat, &msg(&[], None), &Facts { do_not_disturb: true, ..facts() }), Decision::Skip(Why::DoNotDisturb));
        // The first reason wins: off before ours before open.
        assert_eq!(decide(chat, &ours, &Facts { enabled: false, open: true, ..facts() }), Decision::Skip(Why::Off));
    }

    #[test]
    fn a_level_set_here_decides_a_channel_post() {
        let all = Facts { level: Some(Level::All), ..facts() };
        let mentions = Facts { level: Some(Level::Mentions), ..facts() };
        let nothing = Facts { level: Some(Level::Nothing), ..facts() };
        assert_eq!(decide(CHANNEL, &msg(&[], None), &all), Decision::Show { because: None });
        assert_eq!(decide(CHANNEL, &msg(&[], None), &mentions), Decision::Skip(Why::LevelMentions));
        assert_eq!(decide(CHANNEL, &msg(&[CHANNEL], None), &mentions), Decision::Show { because: None });
        assert_eq!(decide(CHANNEL, &msg(&["fx-team"], None), &mentions), Decision::Show { because: None });
        assert_eq!(decide(CHANNEL, &msg(&[ME], None), &mentions), Decision::Show { because: Some("mentions me") });
        // Nothing means not even a mention of me.
        assert_eq!(decide(CHANNEL, &msg(&[ME], None), &nothing), Decision::Skip(Why::LevelNothing));
    }

    #[test]
    fn otherwise_the_channels_own_settings_decide_once_fetched() {
        assert_eq!(decide(CHANNEL, &msg(&[], None), &facts()), Decision::FetchSettings { team_id: "fx-team".into() });
        assert_eq!(decide(CHANNEL, &msg(&[], None), &Facts { team_id: None, ..facts() }), Decision::Skip(Why::NoTeam));
        // A mention of me needs no settings.
        assert_eq!(decide(CHANNEL, &msg(&[ME], None), &facts()), Decision::Show { because: Some("mentions me") });
        let defaults = ChannelNotifySettings::default();
        let with = |settings| Facts { settings: Some(settings), ..facts() };
        assert_eq!(decide(CHANNEL, &msg(&[], None), &with(&defaults)), Decision::Skip(Why::SettingsSay));
        assert_eq!(decide(CHANNEL, &msg(&[CHANNEL], None), &with(&defaults)), Decision::Show { because: Some("mentions the channel") });
        let quiet = ChannelNotifySettings { channel_mentions: Some("Off".into()), ..Default::default() };
        assert_eq!(decide(CHANNEL, &msg(&["fx-team"], None), &with(&quiet)), Decision::Skip(Why::SettingsSay));
        let posts = ChannelNotifySettings { all_new_posts: Some("BannerAndFeed".into()), ..Default::default() };
        assert_eq!(decide(CHANNEL, &msg(&[], None), &with(&posts)), Decision::Show { because: None });
        assert_eq!(decide(CHANNEL, &msg(&[], Some("1761700000000")), &with(&posts)), Decision::Skip(Why::SettingsSay));
        let replies = ChannelNotifySettings { include_replies: Some(true), ..posts.clone() };
        assert_eq!(decide(CHANNEL, &msg(&[], Some("1761700000000")), &with(&replies)), Decision::Show { because: None });
    }

    #[test]
    fn the_text_names_the_sender_and_a_groups_chat() {
        let chat = |user: Option<&str>| ChatVm {
            id: "19:fx@thread.v2".into(),
            title: "Fixture Group".into(),
            preview: String::new(),
            preview_icon: None,
            unread: false,
            read_until: None,
            user_id: user.map(str::to_owned),
            bot_mri: None,
            member_ids: Vec::new(),
            titled: true,
            members_label: String::new(),
            last_time: None,
            last_id: None,
            muted: false,
            private_channel: false,
            group_id: None,
            meeting_join_url: None,
            meeting_organizer_id: None,
            meeting_ical_uid: None,
        };
        assert_eq!(text(Some(&chat(None)), &msg(&[], None)), ("Fixture Person in Fixture Group".into(), "Hello there".into()));
        assert_eq!(text(Some(&chat(Some("fx-other"))), &msg(&[], None)).0, "Fixture Person");
        assert_eq!(text(None, &msg(&[], None)).0, "Fixture Person");
        let nameless = PushMessage { sender_name: String::new(), content: "<p> </p>".into(), ..msg(&[], None) };
        assert_eq!(text(None, &nameless), ("Someone".into(), "Sent a message".into()));
        let long = PushMessage { content: "x".repeat(200), ..msg(&[], None) };
        let body = text(None, &long).1;
        assert_eq!((body.chars().count(), body.ends_with('…')), (158, true));
    }
}
