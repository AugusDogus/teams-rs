//! The questions about the app's own state ([`AppQuery`]), answered from
//! the sidebar's view models. The app calls [`answer`] on its UI thread,
//! where that state lives.

use teams_model::{ChatVm, FolderVm, TeamVm};

use crate::{AppQuery, ChatInfo, TeamInfo};

/// What the app's sidebar holds.
pub struct Sidebar<'a> {
    /// The user's sections, each with its chats.
    pub folders: &'a [FolderVm],
    pub recent: &'a [ChatVm],
    pub teams: &'a [TeamVm],
    /// Whether a conversation is muted on this computer (a mute kept in
    /// the app's prefs, the channel's own or its team's).
    pub locally_muted: &'a dyn Fn(&str) -> bool,
}

/// Answer `query` from `sidebar`. An answer nobody waits for any more
/// (the agent hung up) is dropped.
pub fn answer(query: AppQuery, sidebar: &Sidebar<'_>) {
    match query {
        AppQuery::ListAccounts { reply } => {
            let _ = reply.send(Vec::new());
        }
        AppQuery::ListChats { reply, .. } => {
            // The folders' chats first, then the rest, as the sidebar has them.
            let chats = sidebar.folders.iter().flat_map(|f| f.chats.iter()).chain(sidebar.recent.iter()).map(|c| chat_info(c, sidebar.locally_muted)).collect();
            let _ = reply.send(chats);
        }
        AppQuery::ListTeams { reply, .. } => {
            let teams = sidebar
                .teams
                .iter()
                .map(|t| TeamInfo { id: t.id.clone(), name: t.name.clone(), channels: t.channels.iter().map(|c| chat_info(c, sidebar.locally_muted)).collect() })
                .collect();
            let _ = reply.send(teams);
        }
        AppQuery::ChannelGroup { channel_id, reply, .. } => {
            let group = sidebar.teams.iter().flat_map(|t| t.channels.iter()).find(|c| c.id == channel_id).and_then(|c| c.group_id.clone());
            let _ = reply.send(group);
        }
    }
}

/// A chat or channel as an agent is told of it.
pub fn chat_info(c: &ChatVm, locally_muted: &dyn Fn(&str) -> bool) -> ChatInfo {
    ChatInfo {
        id: c.id.clone(),
        title: c.title.clone(),
        kind: if teams_model::is_channel(&c.id) {
            "channel"
        } else if c.is_meeting() {
            "meeting"
        } else {
            "chat"
        },
        preview: c.preview.clone(),
        unread: c.unread,
        muted: c.muted || locally_muted(&c.id),
        last_time: c.last_time.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    fn chat(id: &str, title: &str) -> ChatVm {
        ChatVm {
            id: id.into(),
            title: title.into(),
            preview: format!("last in {title}"),
            preview_icon: None,
            unread: id.contains("unread"),
            read_until: None,
            user_id: None,
            bot_mri: None,
            member_ids: Vec::new(),
            titled: true,
            members_label: String::new(),
            last_time: Some("2026-10-30T09:00:00.000Z".into()),
            last_id: None,
            muted: false,
            private_channel: false,
            group_id: id.starts_with("19:fx-chan").then(|| "fx-group".into()),
            meeting_join_url: None,
            meeting_organizer_id: None,
            meeting_ical_uid: None,
        }
    }

    #[test]
    fn the_sections_chats_come_first_then_recent_and_channels_under_their_team() {
        let folders = [FolderVm { id: "f".into(), name: "Pinned".into(), chats: vec![chat("19:fx-a-unread@thread.v2", "Alpha")] }];
        let recent = [chat("19:meeting_fx@thread.v2", "Standup"), chat("8:orgid:fx-b", "Bea")];
        let teams = [TeamVm { id: "fx-team".into(), name: "Fixtures".into(), channels: vec![chat("19:fx-chan@thread.tacv2", "General")] }];
        let muted = |id: &str| id == "8:orgid:fx-b";
        let sidebar = Sidebar { folders: &folders, recent: &recent, teams: &teams, locally_muted: &muted };

        let (reply, mut rx) = oneshot::channel();
        answer(AppQuery::ListChats { account: None, reply }, &sidebar);
        let chats = rx.try_recv().expect("answered");
        let shown: Vec<_> = chats.iter().map(|c| (c.title.as_str(), c.kind, c.unread, c.muted)).collect();
        assert_eq!(shown, [("Alpha", "chat", true, false), ("Standup", "meeting", false, false), ("Bea", "chat", false, true)]);

        let (reply, mut rx) = oneshot::channel();
        answer(AppQuery::ListTeams { account: None, reply }, &sidebar);
        let teams = rx.try_recv().expect("answered");
        assert_eq!((teams[0].name.as_str(), teams[0].channels[0].kind), ("Fixtures", "channel"));

        let (reply, mut rx) = oneshot::channel();
        answer(AppQuery::ChannelGroup { account: None, channel_id: "19:fx-chan@thread.tacv2".into(), reply }, &sidebar);
        assert_eq!(rx.try_recv().expect("answered").as_deref(), Some("fx-group"));
        let (reply, mut rx) = oneshot::channel();
        answer(AppQuery::ChannelGroup { account: None, channel_id: "19:nowhere".into(), reply }, &sidebar);
        assert_eq!(rx.try_recv().expect("answered"), None);
    }
}
