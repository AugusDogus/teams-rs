//! The app's side of the MCP server: the questions about in-app state
//! (what the sidebar holds) come over a channel and are answered here,
//! on the UI thread, where the state lives.

use super::*;
use crate::mcp::{AppQuery, ChatInfo, TeamInfo};

impl AppRoot {
    /// Start the MCP server for this app, unless this is a headless test
    /// copy (`TEAMS_NO_PERSIST`), which must not take the port from the
    /// user's own; one given a port of its own (`TEAMS_MCP_PORT`) serves.
    pub(super) fn start_mcp(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os("TEAMS_NO_PERSIST").is_some() && std::env::var_os("TEAMS_MCP_PORT").is_none() {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<AppQuery>();
        cx.spawn(async move |this, cx| {
            while let Some(query) = rx.recv().await {
                if this.update(cx, |this, _| this.answer_mcp(query)).is_err() {
                    break;
                }
            }
        })
        .detach();
        crate::mcp::serve(&self.rt, self.client.clone(), tx);
    }

    fn answer_mcp(&self, query: AppQuery) {
        match query {
            AppQuery::ListChats { reply } => {
                // The folders' chats first, then the rest, as the sidebar has them.
                let chats = self.folders.iter().flat_map(|f| f.chats.iter()).chain(self.recent.iter()).map(|c| self.chat_info(c)).collect();
                let _ = reply.send(chats);
            }
            AppQuery::ListTeams { reply } => {
                let teams = self
                    .teams
                    .iter()
                    .map(|t| TeamInfo { id: t.id.clone(), name: t.name.clone(), channels: t.channels.iter().map(|c| self.chat_info(c)).collect() })
                    .collect();
                let _ = reply.send(teams);
            }
        }
    }

    fn chat_info(&self, c: &ChatVm) -> ChatInfo {
        ChatInfo {
            id: c.id.clone(),
            title: c.title.clone(),
            kind: if sync::is_channel(&c.id) {
                "channel"
            } else if c.is_meeting() {
                "meeting"
            } else {
                "chat"
            },
            preview: c.preview.clone(),
            unread: c.unread,
            muted: c.muted || self.locally_muted(&c.id),
            last_time: c.last_time.clone(),
        }
    }
}
