//! Desktop multi-account lifecycle: booting every signed-in account in parallel,
//! spawning `--add-account <staging>` for live sign-in without interrupting calls,
//! per-account sign-out, background Trouter + polling ticks, and MCP sync.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use rune::Tx;
use teams_core::api::{Change, Mode, TeamsClient};
use teams_core::auth::{AccountMeta, AccountRegistry, Session, SessionLocation, TokenManager};
use teams_core::realtime::{ActivityReporting, TrouterEvent, run_trouter};

use super::slot::{AccountSlot, SlotInit};
use super::{AccountSummary, Accounts};
use crate::layers::Layer;
use crate::notice::Held;
use crate::services::{Backend, Cache, Role};
use crate::state::{Me, Pane, Teams};
use crate::status::{Link, Status};

/// Burst coalescing window for Trouter pushes.
const BURST: Duration = Duration::from_millis(30);

/// CLI entry point for `--add-account <staging-dir>`: runs a clean interactive
/// sign-in window isolated to `<staging-dir>` without touching the primary
/// account or taking the single-instance lock.
pub fn run_add_account_cli(staging_dir: &Path) -> Result<(), String> {
    if std::env::var_os("TEAMS_NO_PERSIST").is_some() {
        return Err("Cannot add an account while TEAMS_NO_PERSIST is set.".into());
    }
    let location = teams_core::auth::accounts::staging_location(staging_dir).map_err(|e| format!("{e:#}"))?;
    teams_core::store::set_read_only(false);
    let _already_installed = rustls::crypto::ring::default_provider().install_default();
    let session = teams_core::auth::interactive_login_to(&location)
        .map_err(|e| format!("Sign-in did not finish: {e:#}"))?;
    session
        .save_to(&location.session)
        .map_err(|e| format!("Could not save new account session: {e:#}"))?;
    Ok(())
}

/// Build an authenticated `TeamsClient` for one account under `role`/`policy`.
pub fn build_client(session: Session, location: SessionLocation, role: &Role, policy: Mode) -> Arc<TeamsClient> {
    let tokens = match role {
        Role::Live => Arc::new(TokenManager::for_account(session, location)),
        Role::Observer { .. } => Arc::new(TokenManager::ephemeral_for_account(session, location)),
    };
    let client = match role {
        Role::Live => TeamsClient::with_mode(tokens, policy),
        Role::Observer { .. } => TeamsClient::new_observer(tokens),
    };
    Arc::new(client)
}

/// Status value for a secondary account slot matching `role`.
fn slot_status(role: &Role) -> Status {
    match role {
        Role::Live => Status::Live(Link::default()),
        Role::Observer { live_refused } => Status::Observer(Link { live_refused: live_refused.clone(), ..Link::default() }),
    }
}

/// Resolved startup accounts: the active account (mounted immediately) plus any
/// additional signed-in accounts (booted into parked `AccountSlot`s).
pub struct StartupAccounts {
    pub active_meta: AccountMeta,
    pub active_session: Session,
    pub active_location: SessionLocation,
    pub others: Vec<(AccountMeta, Session, SessionLocation)>,
}

impl StartupAccounts {
    /// Resolve active and secondary accounts from `accounts.json` and the
    /// primary `session`. Always succeeds with at least the active account.
    pub fn resolve(session: Session) -> Self {
        let reg = AccountRegistry::load_or_init(&session);
        let loaded = reg.load_sessions();
        let active_id = reg.active.clone();
        let mut active = None;
        let mut others = Vec::new();
        for (meta, sess, loc) in loaded {
            if meta.id == active_id && active.is_none() {
                active = Some((meta, sess, loc));
            } else {
                others.push((meta, sess, loc));
            }
        }
        let (active_meta, active_session, active_location) = active.unwrap_or_else(|| {
            let meta = AccountMeta::from_session(&session, true);
            let loc = Session::default_location().unwrap_or_else(|_| SessionLocation::in_dir(Path::new(".")));
            (meta, session, loc)
        });
        Self { active_meta, active_session, active_location, others }
    }
}

impl Teams {
    /// Populate `Model.accounts` and build parked `AccountSlot`s for every
    /// secondary signed-in account during `run_online` init.
    pub(crate) fn attach_startup_accounts(
        &mut self,
        root_cache: Cache,
        active_meta: AccountMeta,
        others: Vec<(AccountMeta, Session, SessionLocation)>,
        policy: Mode,
    ) {
        let (role, wake, prefs) = {
            let role = match &self.svc.backend {
                Backend::Online(online) => online.role.clone(),
                Backend::Offline => return,
            };
            (role, self.ui.wake.clone(), self.m.read().prefs.clone())
        };
        let live = role == Role::Live && teams_core::store::persists();
        self.svc.accounts.root_cache = Some(root_cache.clone());
        self.svc.accounts.active_id = active_meta.id.clone();
        self.svc.accounts.active_is_primary = active_meta.is_primary;

        let mut entries = vec![AccountSummary::from_meta(&active_meta)];
        for (meta, sess, loc) in others {
            let cache = match root_cache.for_account(&meta.id, meta.is_primary, live) {
                Ok(c) => c,
                Err(e) => {
                    log::warn!("account {}: could not open cache dir ({e}); skipping", meta.id);
                    continue;
                }
            };
            let client = build_client(sess.clone(), loc, &role, policy.clone());
            let me = Me { id: sess.user_id.clone(), name: sess.display_name.clone().unwrap_or_default() };
            let mut slot = AccountSlot::from_cache(SlotInit {
                id: meta.id.clone(),
                is_primary: meta.is_primary,
                tenant: sess.tenant_id.clone(),
                me,
                cache,
                client,
                status: slot_status(&role),
                wake: wake.clone(),
                prefs: &prefs,
            });
            let mut summary = AccountSummary::from_meta(&meta);
            let unread = teams_model::activity::badge_count(
                teams_model::sidebar::SidebarTree {
                    folders: &slot.model.sidebar.folders,
                    recent: &slot.model.sidebar.recent,
                    teams: &slot.model.sidebar.teams,
                    expanded: &slot.model.sidebar.expanded,
                    recent_shown: slot.ui.recent_shown,
                    filter: "",
                }
                .unread_chats(&|_| false)
                .len(),
                &slot.model.activity.rows,
                &slot.model.activity.followed,
            ) as usize;
            summary.unread = unread;
            slot.svc.started = false;
            self.svc.accounts.slots.insert(meta.id.clone(), slot);
            entries.push(summary);
        }
        self.m.write().accounts = Accounts { active: 0, entries, adding: false };
        self.sync_mounted_account_summary();
    }

    /// Spawn a Trouter push channel and burst reader for the currently mounted
    /// account (`account_id`), storing its command channel on `Online`.
    pub(crate) fn spawn_trouter_for_mounted(&mut self, account_id: String) {
        let Backend::Online(online) = &mut self.svc.backend else { return };
        let reporting = match online.client.mode() {
            Mode::Live => ActivityReporting::Commanded { initial_active: true },
            _ => ActivityReporting::NeverActive,
        };
        let (push_tx, mut push_rx) = futures::channel::mpsc::unbounded::<TrouterEvent>();
        let (commands, command_rx) = tokio::sync::mpsc::unbounded_channel();
        online.push_commands = Some(commands);
        let epid = uuid::Uuid::new_v4().to_string();
        online.push_endpoint = Some(epid.clone());
        online.rt.spawn(run_trouter(online.client.tokens().clone(), epid, push_tx, command_rx, reporting));
        let app = online.app.clone();
        online.rt.spawn(async move {
            while let Some(first) = push_rx.next().await {
                let mut batch = vec![first];
                tokio::time::sleep(BURST).await;
                while let Ok(ev) = push_rx.try_recv() {
                    batch.push(ev);
                }
                let acct = account_id.clone();
                app.update_if(move |s, tx| s.on_pushes_for(&acct, batch, tx));
            }
        });
    }

    /// Route a burst of Trouter events to whichever account `account_id` belongs to
    /// (active or parked).
    pub fn on_pushes_for(&mut self, account_id: &str, batch: Vec<TrouterEvent>, tx: &mut Tx) -> bool {
        if account_id.is_empty() || self.svc.accounts.active_id == account_id {
            let changed = self.on_pushes(batch);
            self.sync_mounted_account_summary();
            self.ui.timers.wake(self.ui.clock.now(), tx);
            changed
        } else {
            self.with_account_slot(account_id, tx, |s, _| s.on_pushes(batch))
        }
    }

    /// Start Trouter and initial sync for every parked secondary account once
    /// the main window is ready.
    pub(crate) fn start_secondary_accounts(&mut self) {
        let ids = self.svc.accounts.slot_ids();
        let mut tx = Tx::default();
        for id in ids {
            let acct_id = id.clone();
            self.with_account_slot(&id, &mut tx, move |s, _| {
                if let Backend::Online(online) = &mut s.svc.backend {
                    if online.started {
                        return false;
                    }
                    online.started = true;
                } else {
                    return false;
                }
                s.spawn_trouter_for_mounted(acct_id);
                s.report_activity(false);
                s.register_presence_endpoint();
                s.load_updates(false);
                s.refresh_presence();
                s.load_activity();
                s.refresh_followed_threads();
                s.load_folders();
                false
            });
        }
    }

    /// Periodic background sync for parked accounts (called from `on_tick`).
    pub(crate) fn tick_parked_accounts(&mut self, n: u64, tx: &mut Tx) {
        let ids = self.svc.accounts.slot_ids();
        if ids.is_empty() {
            return;
        }
        let updates = n.is_multiple_of(10);
        let presence = n.is_multiple_of(20);
        let activity = n.is_multiple_of(crate::activity::FEED_TICKS) && n > 0;
        let heartbeat = n.is_multiple_of(100) && n > 0;
        if !updates && !presence && !activity && !heartbeat {
            return;
        }
        for id in ids {
            self.with_account_slot(&id, tx, |s, _| {
                if updates {
                    s.load_updates(true);
                }
                if presence {
                    s.refresh_presence();
                    s.subscribe_presence(false);
                }
                if activity {
                    s.load_activity();
                }
                if heartbeat {
                    s.register_presence_endpoint();
                    s.report_activity(true);
                }
                false
            });
        }
    }

    /// Persist `active` to `accounts.json` when running live.
    pub(crate) fn persist_active_account(&self, id: &str) {
        if !self.svc.live() || !teams_core::store::persists() {
            return;
        }
        if let Ok(Some(mut reg)) = AccountRegistry::load()
            && reg.set_active(id)
            && let Err(e) = reg.save()
        {
            log::warn!("could not save active account in accounts.json: {e:#}");
        }
    }

    /// Keep the running MCP server's `AccountClients` in sync with active switches.
    pub(crate) fn sync_mcp_active_account(&self, id: &str) {
        if let Some(Ok(server)) = &self.svc.mcp.server {
            server.accounts.set_active(id);
        }
    }

    /// Build the initial `AccountClients` table for the MCP server containing
    /// the active account and every parked account.
    pub(crate) fn mcp_account_clients(&self) -> Option<teams_mcp::AccountClients> {
        let Backend::Online(online) = &self.svc.backend else { return None };
        let m = self.m.read();
        let active_id = if self.svc.accounts.active_id.is_empty() {
            "primary".to_owned()
        } else {
            self.svc.accounts.active_id.clone()
        };
        let mut entries = Vec::new();
        if let Some(active) = m.accounts.active() {
            entries.push(teams_mcp::AccountEntry {
                id: active.id.clone(),
                org: active.org.clone(),
                email: active.email.clone(),
                name: active.name.clone(),
                tenant_id: active.tenant_id.clone(),
                client: online.client.clone(),
            });
        } else {
            entries.push(teams_mcp::AccountEntry {
                id: active_id.clone(),
                org: String::new(),
                email: String::new(),
                name: m.me.name.clone(),
                tenant_id: m.tenant.clone(),
                client: online.client.clone(),
            });
        }
        for (slot_id, slot) in &self.svc.accounts.slots {
            let Some(client) = slot.svc.client.clone() else { continue };
            let summary = m.accounts.by_id(slot_id);
            entries.push(teams_mcp::AccountEntry {
                id: slot_id.clone(),
                org: summary.map(|a| a.org.clone()).unwrap_or_default(),
                email: summary.map(|a| a.email.clone()).unwrap_or_default(),
                name: summary.map(|a| a.name.clone()).unwrap_or_else(|| slot.model.me.name.clone()),
                tenant_id: slot.model.tenant.clone(),
                client,
            });
        }
        Some(teams_mcp::AccountClients::new(active_id, entries))
    }

    /// Launch a separate interactive sign-in window (`--add-account <staging>`)
    /// so the user can add another Microsoft Teams account while this window
    /// (and any active call) keeps running.
    pub fn start_add_account(&mut self) {
        if self.svc.canary().is_some() {
            return self.notify("Adding accounts is disabled during the guarded live test.");
        }
        if !self.svc.live() || !teams_core::store::persists() {
            let why = self.held(Change::Other).unwrap_or(Held::Observer);
            return self.hold("Adding an account", why);
        }
        if self.m.read().accounts.adding {
            return;
        }
        let Backend::Online(online) = &self.svc.backend else { return };
        let app = online.app.clone();
        self.m.write().accounts.adding = true;
        online.rt.spawn(async move {
            let result = run_add_account_subprocess().await;
            app.update_if(move |s, tx| s.on_account_added(result, tx));
        });
    }

    fn on_account_added(
        &mut self,
        result: Result<(AccountMeta, Session, SessionLocation, bool), String>,
        tx: &mut Tx,
    ) -> bool {
        self.m.write().accounts.adding = false;
        let (meta, session, location, is_new) = match result {
            Ok(added) => added,
            Err(err) => {
                if !err.contains("closed before") {
                    self.notify(err);
                }
                return true;
            }
        };
        let (role, policy, wake, prefs) = {
            let Backend::Online(online) = &self.svc.backend else { return true };
            (online.role.clone(), online.client.mode().clone(), self.ui.wake.clone(), self.m.read().prefs.clone())
        };
        let client = build_client(session.clone(), location, &role, policy);
        let summary = AccountSummary::from_meta(&meta);
        if let Some(Ok(server)) = &self.svc.mcp.server {
            server.accounts.upsert(teams_mcp::AccountEntry {
                id: meta.id.clone(),
                org: summary.org.clone(),
                email: summary.email.clone(),
                name: summary.name.clone(),
                tenant_id: summary.tenant_id.clone(),
                client: client.clone(),
            });
        }
        let existing_ix = self.m.read().accounts.find_index(&meta.id);
        if !is_new && let Some(ix) = existing_ix {
            // Existing account re-authenticated: refresh its client and metadata.
            if self.svc.accounts.active_id == meta.id {
                if let Backend::Online(online) = &mut self.svc.backend {
                    online.client = client;
                }
            } else if let Some(slot) = self.svc.accounts.slots.get_mut(&meta.id) {
                slot.svc.client = Some(client);
            }
            if let Some(entry) = self.m.write().accounts.entries.get_mut(ix) {
                entry.org = summary.org.clone();
                entry.email = summary.email.clone();
                entry.name = summary.name.clone();
            }
            self.switch_account_tx(&meta.id, tx);
            self.notify(format!("Signed in to {}.", summary.org));
            return true;
        }
        let root_cache = self
            .svc
            .accounts
            .root_cache
            .clone()
            .unwrap_or_else(|| self.svc.cache.clone());
        let cache = match root_cache.for_account(&meta.id, meta.is_primary, true) {
            Ok(c) => c,
            Err(e) => {
                self.notify(format!("Could not prepare storage for {}: {e}.", summary.org));
                return true;
            }
        };
        let me = Me { id: session.user_id.clone(), name: session.display_name.clone().unwrap_or_default() };
        let slot = AccountSlot::from_cache(SlotInit {
            id: meta.id.clone(),
            is_primary: meta.is_primary,
            tenant: session.tenant_id.clone(),
            me,
            cache,
            client,
            status: slot_status(&role),
            wake,
            prefs: &prefs,
        });
        self.svc.accounts.slots.insert(meta.id.clone(), slot);
        self.m.write().accounts.entries.push(summary.clone());
        let new_id = meta.id.clone();
        self.switch_account_tx(&new_id, tx);
        // Boot Trouter + initial fetches for the freshly added active account.
        if let Backend::Online(online) = &mut self.svc.backend {
            online.started = true;
        }
        self.spawn_trouter_for_mounted(new_id);
        self.report_activity(false);
        self.register_presence_endpoint();
        self.load_updates(false);
        for pane in Pane::ALL {
            self.load_messages(pane, false);
        }
        self.refresh_presence();
        self.load_emoji();
        self.load_activity();
        self.refresh_followed_threads();
        self.load_folders();
        self.load_calendar();
        self.load_reminders();
        self.notify(format!("Added account {}.", summary.org));
        true
    }

    /// Sign out one account. If other accounts remain, removes it live and
    /// switches away without restarting the app; if it is the last account,
    /// delegates to single-account `sign_out(tx)`.
    pub fn sign_out_account(&mut self, id: &str, tx: &mut Tx) {
        if !self.m.read().accounts.has_multiple() {
            return self.sign_out(tx);
        }
        if self.svc.canary().is_some() {
            return self.notify("Sign-out is disabled during the guarded live test.");
        }
        if !self.live_copy() {
            let why = self.held(Change::Other).unwrap_or(Held::Observer);
            return self.hold("Signing out", why);
        }
        let org = self
            .m
            .read()
            .accounts
            .by_id(id)
            .map(|a| a.org.clone())
            .unwrap_or_else(|| "account".to_owned());
        if teams_core::store::persists() {
            let config = match Session::config_dir() {
                Ok(c) => c,
                Err(e) => return self.notify(format!("Could not sign out of {org}: {e:#}")),
            };
            let mut reg = AccountRegistry::load().ok().flatten().unwrap_or_default();
            if let Err(e) = reg.remove_account_in(id, &config, &teams_core::store::data_root(), &teams_core::store::cache_root()) {
                return self.notify(format!("Could not sign out of {org}: {e:#}"));
            }
        }
        // If signing out the active account, switch to another account first.
        if self.svc.accounts.active_id == id {
            let next_id = self
                .m
                .read()
                .accounts
                .entries
                .iter()
                .find(|a| a.id != id)
                .map(|a| a.id.clone());
            if let Some(next_id) = next_id {
                self.switch_account_tx(&next_id, tx);
            }
        }
        // Dropping the slot closes its Trouter command channel & disconnects cleanly.
        self.svc.accounts.slots.remove(id);
        if let Some(Ok(server)) = &self.svc.mcp.server {
            server.accounts.remove(id);
        }
        {
            let mut m = self.m.write();
            m.accounts.entries.retain(|a| a.id != id);
            let active_id = self.svc.accounts.active_id.clone();
            m.accounts.active = m.accounts.find_index(&active_id).unwrap_or(0);
        }
        if let Some(d) = self.ui.layers.manage_accounts.as_mut()
            && d.confirming_remove.as_deref() == Some(id)
        {
            d.confirming_remove = None;
        }
        self.close_layer(Layer::PresenceMenu);
        self.update_badge();
        self.notify(format!("Signed out of {org}."));
    }
}

async fn run_add_account_subprocess() -> Result<(AccountMeta, Session, SessionLocation, bool), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Could not find the Teams executable: {e}"))?;
    let staging_dir = tokio::task::spawn_blocking(|| {
        let mut builder = tempfile::Builder::new();
        builder.prefix("teams-add-account-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        builder.tempdir()
    })
    .await
    .map_err(|e| format!("Could not create sign-in folder: {e}"))?
    .map_err(|e| format!("Could not create sign-in folder: {e}"))?;

    let staging_path = staging_dir.path().to_path_buf();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(&exe)
            .arg("--add-account")
            .arg(&staging_path)
            .output()
    })
    .await
    .map_err(|e| format!("Could not open the sign-in window: {e}"))?
    .map_err(|e| format!("Could not open the sign-in window: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let msg = if stderr.is_empty() {
            "Sign-in window was closed before sign-in finished. Your existing accounts are unchanged.".to_owned()
        } else {
            stderr
        };
        return Err(msg);
    }

    let path = staging_dir.path().to_path_buf();
    let installed = tokio::task::spawn_blocking(move || -> anyhow::Result<(AccountMeta, Session, SessionLocation, bool)> {
        let staging = SessionLocation::in_dir(&path);
        let session = Session::load_from(&staging.session)?
            .ok_or_else(|| anyhow::anyhow!("Sign-in finished without a session file"))?;
        let config_dir = Session::config_dir()?;
        let (_reg, meta, is_new) = AccountRegistry::install_staged_in(&config_dir, &staging, &session)?;
        let loc = meta.location_in(&config_dir);
        Ok((meta, session, loc, is_new))
    })
    .await
    .map_err(|e| format!("Could not install the new account: {e}"))?
    .map_err(|e| format!("Could not install the new account: {e:#}"))?;

    drop(staging_dir);
    Ok(installed)
}
