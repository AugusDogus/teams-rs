//! The MCP server in this copy, as the GPUI app's (`src/ui/app/mcp.rs`
//! over teams-mcp): the questions about the window's own state come over a
//! channel and are answered here from the sidebar (`teams_mcp::answers`,
//! as the GPUI app answers them), and an agent asking to be let in waits on
//! a card at the top of the window, Allow or Deny, over every layer as the
//! GPUI app draws it over everything (it isn't one of the layers Escape
//! peels: only its buttons answer it).
//!
//! The live copy serves where the GPUI app would (`TEAMS_MCP_PORT`, else
//! 7325; its agents in `mcp-auth.json`, or `TEAMS_MCP_STORE`). An observer
//! serves only as a test copy, given both a port and a store of its own
//! ([`place`]), so it never takes the user's port nor their agents; an
//! offline window never serves.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::Path;

use rune::{El, row};
pub(crate) use teams_mcp::DEFAULT_PORT;
use teams_mcp::{AppQuery, ApprovalRequest, Place};

use anomaly_rune_ui::{Button, ButtonTone, DecisionCard, ModalWidth, Tone};
use crate::look::Look;
use crate::services::{Backend, Role};
use crate::state::Teams;

/// The server, while this copy serves, and who waits to be let in.
#[derive(Default)]
pub struct Mcp {
    pub server: Option<Result<teams_mcp::McpServer, String>>,
    /// Agents asking to be let in, oldest first: the card asks of the
    /// first, and says how many more wait.
    pub approvals: VecDeque<ApprovalRequest>,
    pub(crate) keyboard_review: bool,
    pub(crate) guard: anomaly_rune_ui::SettleGuard,
}

/// Why this copy doesn't serve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotServing {
    /// An observer not given both a port and a store of its own.
    NotATestCopy,
    /// `TEAMS_MCP_PORT` isn't a port.
    BadPort(String),
    /// An observer given the user's own port.
    UsersPort,
    /// An observer given the user's own store.
    UsersStore,
}

impl std::fmt::Display for NotServing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotServing::NotATestCopy => write!(f, "an observer serves only as a test copy, with TEAMS_MCP_PORT and TEAMS_MCP_STORE both set to its own"),
            NotServing::BadPort(p) => write!(f, "TEAMS_MCP_PORT={p} isn't a port; set it to a free one"),
            NotServing::UsersPort => write!(f, "TEAMS_MCP_PORT matches the live app's port ({DEFAULT_PORT}). Give the test copy a different port."),
            NotServing::UsersStore => write!(f, "TEAMS_MCP_STORE is the user's own list of agents; give the test copy a file of its own"),
        }
    }
}

/// Where this copy serves, from the environment as `var` reads it: the
/// live copy as the GPUI app does; an observer only with both its own
/// port (never [`DEFAULT_PORT`]) and its own store (never `users_store`,
/// the user's `mcp-auth.json`).
pub fn place(live: bool, var: impl Fn(&str) -> Option<OsString>, users_store: &Path) -> Result<Place, NotServing> {
    let port = var("TEAMS_MCP_PORT").map(|p| {
        let p = p.to_string_lossy().into_owned();
        p.parse::<u16>().ok().filter(|p| *p != 0).ok_or(NotServing::BadPort(p))
    });
    let store = var("TEAMS_MCP_STORE").filter(|s| !s.is_empty()).map(std::path::PathBuf::from);
    if live {
        // As the GPUI app: a port that doesn't parse is the default one.
        let port = port.and_then(Result::ok).unwrap_or(DEFAULT_PORT);
        return Ok(Place { port, store: store.unwrap_or_else(|| users_store.to_path_buf()) });
    }
    let (Some(port), Some(store)) = (port, store) else { return Err(NotServing::NotATestCopy) };
    let port = port?;
    if port == DEFAULT_PORT {
        return Err(NotServing::UsersPort);
    }
    let same = |a: &Path, b: &Path| a == b || a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b);
    if same(&store, users_store) {
        return Err(NotServing::UsersStore);
    }
    Ok(Place { port, store })
}

/// What decodes a recording's shared screen at a moment, for
/// `recording_share_frame`: teams-call's H.264 decoder, as the GPUI app
/// hands it in, in a build with calls.
#[cfg(feature = "calls")]
pub fn share_frame() -> Option<teams_mcp::ShareFrame> {
    Some(teams_call::call::record::share_frame)
}

/// Without calls there is no decoder: `recording_share_frame` says this
/// copy can't.
#[cfg(not(feature = "calls"))]
pub fn share_frame() -> Option<teams_mcp::ShareFrame> {
    None
}

impl Teams {
    /// Serve, once the network runs: unless Settings has the server off,
    /// it already serves, or this copy may not ([`place`]).
    pub fn start_mcp(&mut self) {
        if self.svc.canary().is_some() || teams_core::store::profile_config().is_some() {
            return;
        }
        if !self.m.read().prefs.mcp_server || matches!(self.svc.mcp.server, Some(Ok(_))) {
            return;
        }
        let Backend::Online(online) = &self.svc.backend else { return };
        let users_store = teams_core::store::data_root().join(crate::settings::agents::FILE);
        let live = online.role == Role::Live;
        let place = match place(live, |name| std::env::var_os(name), &users_store) {
            Ok(place) => place,
            Err(why) => return log::info!("mcp: not serving: {why}"),
        };
        let (queries, mut asked) = tokio::sync::mpsc::unbounded_channel::<AppQuery>();
        let app = online.app.clone();
        online.rt.spawn(async move {
            while let Some(query) = asked.recv().await {
                app.update_if(move |s, _| {
                    s.answer_mcp(query);
                    false
                });
            }
        });
        let (approvals, mut waiting) = tokio::sync::mpsc::unbounded_channel::<ApprovalRequest>();
        let app = online.app.clone();
        online.rt.spawn(async move {
            while let Some(request) = waiting.recv().await {
                app.update_if(move |s, _| s.on_mcp_approval(request));
            }
        });
        let port = place.port;
        let clients = self
            .mcp_account_clients()
            .unwrap_or_else(|| teams_mcp::AccountClients::single(online.client.clone()));
        self.svc.mcp.server = Some(teams_mcp::serve_accounts_at(place, &online.rt, clients, queries, approvals, share_frame()).map_err(|e| {
            log::warn!("mcp: cannot listen on port {port}: {e}");
            format!("Couldn’t listen on port {port} ({e}). Check that the port is free, then turn the server off and on again.")
        }));
    }

    /// Stop serving: the listener and every open connection close, and
    /// whoever waited to be let in is told no; the agents let in stay on
    /// file for the next start.
    pub fn stop_mcp(&mut self) {
        if let Some(Ok(_)) = self.svc.mcp.server.take() {
            log::info!("mcp: stopped from Settings");
        }
        self.svc.mcp.approvals.clear();
        self.svc.mcp.keyboard_review = false;
        self.svc.mcp.guard.reset();
    }

    /// Advertise only the port owned by this copy.
    pub fn mcp_endpoint(&self) -> Option<Result<u16, &str>> {
        self.svc.mcp.server.as_ref().map(|result| result.as_ref().map(|server| server.port).map_err(String::as_str))
    }

    /// The question answered from the active or a parked account's sidebar,
    /// without switching the user's UI.
    pub fn answer_mcp(&self, query: AppQuery) {
        if let AppQuery::ListAccounts { reply } = query {
            let m = self.m.read();
            let accounts: Vec<teams_mcp::AccountInfo> = if m.accounts.entries.is_empty() {
                vec![teams_mcp::AccountInfo {
                    id: if self.svc.accounts.active_id.is_empty() { "primary".into() } else { self.svc.accounts.active_id.clone() },
                    org: String::new(),
                    email: String::new(),
                    name: m.me.name.clone(),
                    tenant_id: m.tenant.clone(),
                    active: true,
                    unread: self.unread_badge_count() as usize,
                }]
            } else {
                m.accounts
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(ix, a)| teams_mcp::AccountInfo {
                        id: a.id.clone(),
                        org: a.org.clone(),
                        email: a.email.clone(),
                        name: a.name.clone(),
                        tenant_id: a.tenant_id.clone(),
                        active: ix == m.accounts.active,
                        unread: if ix == m.accounts.active { self.unread_badge_count() as usize } else { a.unread },
                    })
                    .collect()
            };
            let _client_may_have_disconnected = reply.send(accounts);
            return;
        }
        let target_account = match &query {
            AppQuery::ListChats { account, .. }
            | AppQuery::ListTeams { account, .. }
            | AppQuery::ChannelGroup { account, .. } => account.as_deref(),
            AppQuery::ListAccounts { .. } => None,
        };
        if let Some(acct_id) = target_account
            && acct_id != self.svc.accounts.active_id
            && let Some(slot) = self.svc.accounts.slots.get(acct_id)
        {
            let prefs = &self.m.read().prefs;
            let now = chrono::Utc::now().timestamp();
            let bar = &slot.model.sidebar;
            let muted = |id: &str| {
                !prefs.mutes.is_empty()
                    && (prefs.muted_at(id, now)
                        || bar.team_of(id).is_some_and(|team| prefs.muted_at(&crate::prefs::Prefs::team_key(team), now)))
            };
            let sidebar = teams_mcp::answers::Sidebar { folders: &bar.folders, recent: &bar.recent, teams: &bar.teams, locally_muted: &muted };
            teams_mcp::answers::answer(query, &sidebar);
            return;
        }
        let muted = |id: &str| self.muted_here(id);
        let bar = &self.m.read().sidebar;
        let sidebar = teams_mcp::answers::Sidebar { folders: &bar.folders, recent: &bar.recent, teams: &bar.teams, locally_muted: &muted };
        teams_mcp::answers::answer(query, &sidebar);
    }

    /// An agent wants in: the card asks, and the window comes up so it is
    /// seen.
    pub fn on_mcp_approval(&mut self, request: ApprovalRequest) -> bool {
        self.svc.mcp.approvals.push_back(request);
        if let Backend::Online(online) = &self.svc.backend {
            online.app.focus();
        }
        true
    }

    // Start the delay for the visible queue head only, including when a
    // previously masked identity becomes visible. Denial is always immediate.
    pub(crate) fn poll_approval(&mut self, tx: &mut rune::Tx) -> bool {
        let mcp = &mut self.svc.mcp;
        if mcp.approvals.is_empty() || !self.ui.focused || self.m.read().prefs.streamer_mode {
            mcp.keyboard_review = false;
            mcp.guard.reset();
            return false;
        }
        if mcp.guard.phase() == anomaly_rune_ui::SettlePhase::Idle {
            mcp.guard.arm_tx(tx);
        }
        mcp.guard.tick(tx.clock())
    }

    /// The user's answer to the card's question.
    pub fn decide_mcp_approval(&mut self, allow: bool) {
        if allow && (!self.ui.focused || self.m.read().prefs.streamer_mode || !self.svc.mcp.guard.is_ready()) {
            return;
        }
        if let Some(request) = self.svc.mcp.approvals.pop_front() {
            self.svc.mcp.keyboard_review = false;
            self.svc.mcp.guard.reset();
            log::info!("mcp: {} {}", request.client_name, if allow { "allowed in" } else { "denied" });
            let _client_may_have_disconnected = request.reply.send(allow);
        }
    }

    /// Settings > Agents' Remove while this copy serves: the agent's token
    /// stops working at once. `false` when this copy doesn't serve (the
    /// list is teams-client's) or no such agent is let in.
    pub fn revoke_served_agent(&mut self, client_name: &str, linked_at: &str) -> bool {
        let Some(Ok(server)) = &self.svc.mcp.server else { return false };
        let Ok(mut store) = server.store.lock() else { return false };
        let Some(hash) = store.agents().into_iter().find(|a| a.client_name == client_name && a.linked_at == linked_at).map(|a| a.token_hash) else { return false };
        store.revoke(&hash);
        true
    }
}

/// Agents named `names` waiting to be let in, for a scene: nobody hears
/// the answer.
pub(crate) fn waiting(s: &mut Teams, names: &[&str]) {
    for name in names {
        let (reply, _) = tokio::sync::oneshot::channel();
        s.svc.mcp.approvals.push_back(ApprovalRequest { client_name: (*name).to_owned(), reply });
    }
}

/// Tab can reach Review. Only deliberate entry enables the card's keyboard
/// actions, starting on Deny. Never steal focus from the composer.
pub fn approval_card(s: &Teams) -> Option<El> {
    let request = s.svc.mcp.approvals.front()?;
    let t = Look::current();
    let more = s.svc.mcp.approvals.len() - 1;
    let kicker = if more > 0 { format!("An agent wants in · {more} more waiting") } else { "An agent wants in".to_owned() };
    let ready = s.ui.focused && !t.streamer && s.svc.mcp.guard.is_ready();
    let identity = if t.streamer {
        "Turn off streamer mode to see who is requesting access before you allow it.".to_owned()
    } else {
        request.client_name.clone()
    };
    let card = DecisionCard::new("mcp-approval", kicker)
        .width(ModalWidth::Medium).icon(&crate::icons::SHIELD, Tone::Accent)
        .subtitle("This agent can read chats, calendar, mail, files and recordings, write drafts, move or delete mail and manage inbox rules. It cannot send messages. Revoke access in Settings.")
        .unverified_note("Agent name · Unverified", identity)
        .settle_ready(ready);
    let card = if s.svc.mcp.keyboard_review {
        card.approve_label("Allow")
            .on_deny(|s: &mut Teams, _| s.decide_mcp_approval(false))
            .on_approve(|s: &mut Teams, _| s.decide_mcp_approval(true))
            .build(t.paint())
            .on_key_preview(|_: &mut Teams, ev, tx| tx.key_repeat() && matches!(ev.key, rune::Key::Enter | rune::Key::Escape | rune::Key::Text(_)))
            .on_focus_within_change(|s: &mut Teams, within, _| {
                if !within { s.svc.mcp.keyboard_review = false; }
            })
    } else {
        let review = Button::new("Review").key("mcp-review").tone(ButtonTone::GhostMuted)
            .on_press(|s: &mut Teams, tx: &mut rune::Tx| {
                if !tx.key_repeat() && s.ui.focused && !s.m.read().prefs.streamer_mode {
                    s.svc.mcp.keyboard_review = true;
                    // DecisionCard assigns this key to its safe action.
                    tx.focus("deny", true);
                }
            }).disabled(t.streamer).build(t.paint()).press_on_return().label("Review agent request with the keyboard");
        let deny = Button::new("Deny").key("mcp-deny").focusable(false)
            .on_press(|s: &mut Teams| s.decide_mcp_approval(false)).build(t.paint());
        let allow = Button::new("Allow").key("mcp-allow").tone(ButtonTone::Primary).focusable(false).disabled(!ready)
            .on_press(|s: &mut Teams| s.decide_mcp_approval(true)).build(t.paint());
        card.extra_action(review).extra_action(deny).extra_action(allow).build(t.paint())
    };
    Some(row().pin(Some(0.0), Some(14.0), Some(0.0), None).justify_center().child(card.on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |name| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn an_observer_serves_only_on_a_port_and_store_of_its_own() {
        let users = Path::new("/home/fx/.local/share/teams-client/mcp-auth.json");
        let own = [("TEAMS_MCP_PORT", "47325"), ("TEAMS_MCP_STORE", "/tmp/fx-mcp-auth.json")];
        assert_eq!(place(false, env(&own), users), Ok(Place { port: 47325, store: "/tmp/fx-mcp-auth.json".into() }));
        assert_eq!(place(false, env(&[]), users), Err(NotServing::NotATestCopy));
        assert_eq!(place(false, env(&own[..1]), users), Err(NotServing::NotATestCopy));
        assert_eq!(place(false, env(&own[1..]), users), Err(NotServing::NotATestCopy));
        assert_eq!(place(false, env(&[("TEAMS_MCP_PORT", "7325"), own[1]]), users), Err(NotServing::UsersPort));
        assert_eq!(place(false, env(&[own[0], ("TEAMS_MCP_STORE", "/home/fx/.local/share/teams-client/mcp-auth.json")]), users), Err(NotServing::UsersStore));
        assert_eq!(place(false, env(&[("TEAMS_MCP_PORT", "nope"), own[1]]), users), Err(NotServing::BadPort("nope".into())));
        assert_eq!(place(false, env(&[("TEAMS_MCP_PORT", "0"), own[1]]), users), Err(NotServing::BadPort("0".into())));
    }

    #[test]
    fn the_live_copy_serves_where_the_gpui_app_would() {
        let users = Path::new("/home/fx/.local/share/teams-client/mcp-auth.json");
        assert_eq!(place(true, env(&[]), users), Ok(Place { port: DEFAULT_PORT, store: users.to_path_buf() }));
        assert_eq!(place(true, env(&[("TEAMS_MCP_PORT", "47325")]), users), Ok(Place { port: 47325, store: users.to_path_buf() }));
        assert_eq!(place(true, env(&[("TEAMS_MCP_PORT", "x")]), users), Ok(Place { port: DEFAULT_PORT, store: users.to_path_buf() }));
        assert_eq!(place(true, env(&[("TEAMS_MCP_STORE", "/tmp/fx.json")]), users), Ok(Place { port: DEFAULT_PORT, store: "/tmp/fx.json".into() }));
    }
}
