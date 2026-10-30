//! The app's side of the MCP server: the questions about in-app state
//! (what the sidebar holds) come over a channel and are answered here,
//! on the UI thread, where the state lives.

use super::*;
use crate::mcp::{AppQuery, ApprovalRequest, ChatInfo, LinkedAgent, TeamInfo};

impl AppRoot {
    /// Start the MCP server for this app, unless Settings has it off or
    /// this is a headless test copy (`TEAMS_NO_PERSIST`), which must not
    /// take the port from the user's own; one given a port of its own
    /// (`TEAMS_MCP_PORT`) serves.
    pub(super) fn start_mcp(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.mcp_server || self.mcp.is_some() || !Self::mcp_allowed_here() {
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
        let (approvals_tx, mut approvals_rx) = tokio::sync::mpsc::unbounded_channel::<ApprovalRequest>();
        cx.spawn(async move |this, cx| {
            while let Some(request) = approvals_rx.recv().await {
                if this.update(cx, |this, cx| this.on_mcp_approval(request, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        self.mcp = Some(crate::mcp::serve(&self.rt, self.client.clone(), tx, approvals_tx));
    }

    /// Whether this copy of the app may serve at all (see `start_mcp`).
    pub(in crate::ui) fn mcp_allowed_here() -> bool {
        std::env::var_os("TEAMS_NO_PERSIST").is_none() || std::env::var_os("TEAMS_MCP_PORT").is_some()
    }

    /// Settings > Agents: serve, or stop serving. Stopping drops the
    /// server, which closes the listener and every open connection; the
    /// agents let in stay on file for the next start.
    pub(in crate::ui) fn toggle_mcp_server_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.mcp_server = !self.prefs.mcp_server;
        self.prefs.save();
        if self.prefs.mcp_server {
            self.start_mcp(cx);
        } else {
            self.mcp = None;
            self.mcp_approvals.clear();
            log::info!("mcp: stopped from Settings");
        }
        cx.notify();
    }

    /// A client wants in: queue the question and bring the window up so
    /// it is seen.
    fn on_mcp_approval(&mut self, request: ApprovalRequest, cx: &mut Context<Self>) {
        self.mcp_approvals.push_back(request);
        let _ = self.window_handle.update(cx, |_, window, _| window.activate_window());
        cx.notify();
    }

    /// The user's answer to the question at the front of the queue.
    fn decide_mcp_approval(&mut self, allow: bool, cx: &mut Context<Self>) {
        if let Some(request) = self.mcp_approvals.pop_front() {
            let _ = request.reply.send(allow);
        }
        cx.notify();
    }

    /// The agents let in so far, for Settings.
    pub(in crate::ui) fn linked_agents(&self) -> Vec<LinkedAgent> {
        self.mcp.as_ref().and_then(|m| m.store.lock().ok()).map(|s| s.agents()).unwrap_or_default()
    }

    /// Whether the server is up at all (a headless copy may not serve).
    pub(in crate::ui) fn mcp_serving(&self) -> bool {
        self.mcp.is_some()
    }

    /// Forget an agent: its token stops working at once.
    pub(in crate::ui) fn revoke_agent(&mut self, token_hash: &str, cx: &mut Context<Self>) {
        if let Some(mut store) = self.mcp.as_ref().and_then(|m| m.store.lock().ok()) {
            store.revoke(token_hash);
        }
        cx.notify();
    }

    /// The card asking whether to let an agent in, at the top of the main
    /// window like an incoming call's.
    pub(super) fn render_mcp_approval(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let request = self.mcp_approvals.front()?;
        let t = Theme::current(cx);
        let name = request.client_name.clone();
        let more = self.mcp_approvals.len() - 1;
        let button = |id: &'static str, label: &str, bg: gpui::Hsla, icon_name: &'static str| {
            h_flex()
                .id(id)
                .h(px(34.))
                .px(px(14.))
                .gap(px(8.))
                .items_center()
                .rounded(px(17.))
                .bg(bg)
                .text_color(gpui::white())
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .hover(|d| d.opacity(0.9))
                .active(|d| d.opacity(0.7))
                .child(icon(icon_name, 14., gpui::white()))
                .child(label.to_string())
        };
        Some(
            div()
                .absolute()
                .top(px(14.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    t.glass(h_flex())
                        .occlude()
                        .rounded(px(14.))
                        .px(px(16.))
                        .py(px(12.))
                        .gap(px(14.))
                        .items_center()
                        .child(div().size(px(44.)).rounded_full().bg(t.overlay).flex().items_center().justify_center().child(icon("shield", 22., t.accent)))
                        .child(
                            v_flex()
                                .gap(px(2.))
                                .max_w(px(420.))
                                .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(if more > 0 { format!("An agent wants in · {more} more waiting") } else { "An agent wants in".to_string() }))
                                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(format!("Let {name} read your Teams, calendar and mail?")))
                                .child(div().text_size(px(12.)).text_color(t.text_secondary).child("Read-only, through this app while it runs. You can remove it in Settings.")),
                        )
                        .child(
                            h_flex()
                                .ml(px(8.))
                                .gap(px(8.))
                                .child(button("mcp-deny", "Deny", gpui::rgb(0xd13438).into(), "x").on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.decide_mcp_approval(false, cx);
                                })))
                                .child(button("mcp-allow", "Allow", gpui::rgb(0x2e9e5b).into(), "check").on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.decide_mcp_approval(true, cx);
                                }))),
                        ),
                )
                .into_any_element(),
        )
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
            AppQuery::ChannelGroup { channel_id, reply } => {
                let group = self.teams.iter().flat_map(|t| t.channels.iter()).find(|c| c.id == channel_id).and_then(|c| c.group_id.clone());
                let _ = reply.send(group);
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
