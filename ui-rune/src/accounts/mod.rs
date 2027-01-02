//! Multi-account model, live account switching, and background slot routing.
//!
//! All signed-in accounts stay connected at once (separate auth tokens, Trouter
//! push channels, and polling backstops). The active account is mounted on
//! `Model`/`WinUi`/`Services`; inactive accounts stay parked in `AccountSlot`s
//! inside `Services.accounts` so switching is instant, active calls stay live,
//! and inactive accounts keep delivering org-labeled desktop notifications and
//! answering MCP queries.

#[cfg(not(target_arch = "wasm32"))]
pub mod live;
pub mod manage;
pub mod slot;

use std::collections::HashMap;

use rune::Tx;
use teams_model::overlay::Layer;

use crate::services::Cache;
use crate::state::{Pane, Teams};

pub use manage::ManageAccountsDialog;
pub use slot::AccountSlot;

/// One signed-in Microsoft Teams account shown in the profile switcher and
/// Manage accounts modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSummary {
    pub id: String,
    pub org: String,
    pub email: String,
    pub name: String,
    pub user_id: String,
    pub tenant_id: String,
    pub availability: Option<String>,
    pub unread: usize,
    pub is_primary: bool,
}

impl AccountSummary {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_meta(meta: &teams_core::auth::AccountMeta) -> Self {
        Self {
            id: meta.id.clone(),
            org: meta.display_org(),
            email: meta.email.clone().unwrap_or_default(),
            name: meta.display_name.clone().unwrap_or_default(),
            user_id: meta.user_id.clone(),
            tenant_id: meta.tenant_id.clone(),
            availability: None,
            unread: 0,
            is_primary: meta.is_primary,
        }
    }
}

/// Shared summary of all signed-in accounts on `Model` (never swapped).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accounts {
    pub active: usize,
    pub entries: Vec<AccountSummary>,
    /// True while an interactive `--add-account` sign-in window is open.
    pub adding: bool,
}

impl Accounts {
    pub fn active(&self) -> Option<&AccountSummary> {
        self.entries.get(self.active)
    }

    pub fn active_mut(&mut self) -> Option<&mut AccountSummary> {
        self.entries.get_mut(self.active)
    }

    pub fn has_multiple(&self) -> bool {
        self.entries.len() > 1
    }

    pub fn find_index(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|a| a.id == id)
    }

    pub fn by_id(&self, id: &str) -> Option<&AccountSummary> {
        self.entries.iter().find(|a| a.id == id)
    }

    pub fn by_id_mut(&mut self, id: &str) -> Option<&mut AccountSummary> {
        self.entries.iter_mut().find(|a| a.id == id)
    }

    /// Total unread count across all inactive (non-active) accounts.
    pub fn other_unread(&self) -> usize {
        self.entries
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.active)
            .map(|(_, a)| a.unread)
            .sum()
    }
}

/// Per-window runtime storage for parked accounts (never swapped with a slot).
#[derive(Default)]
pub struct AccountManager {
    pub active_id: String,
    pub active_is_primary: bool,
    pub root_cache: Option<Cache>,
    pub slots: HashMap<String, AccountSlot>,
    /// Set to the parked account's id while a background callback temporarily
    /// mounts its slot, so notifications add its org tag and `panes_showing`
    /// treats its chats as off-screen.
    pub in_background_for: Option<String>,
}

impl AccountManager {
    pub fn has_slot(&self, id: &str) -> bool {
        self.slots.contains_key(id)
    }

    pub fn slot_ids(&self) -> Vec<String> {
        self.slots.keys().cloned().collect()
    }
}

impl Teams {
    /// Whether the currently mounted account state is running inside a
    /// temporary background slot callback for an inactive account.
    pub fn in_background_account(&self) -> bool {
        self.svc.accounts.in_background_for.is_some()
    }

    /// Active account id, if initialized.
    pub fn active_account_id(&self) -> &str {
        &self.svc.accounts.active_id
    }

    /// Refresh the `AccountSummary` entry for whichever account is currently
    /// mounted (`active_id`, or `in_background_for` inside a slot callback).
    pub fn sync_mounted_account_summary(&mut self) {
        let mounted_id = self
            .svc
            .accounts
            .in_background_for
            .clone()
            .unwrap_or_else(|| self.svc.accounts.active_id.clone());
        if mounted_id.is_empty() {
            return;
        }
        let unread = self.unread_badge_count() as usize;
        let mut m = self.m.write();
        let name = m.me.name.clone();
        let user_id = m.me.id.clone();
        let tenant_id = m.tenant.clone();
        let availability = m.people.mine.clone();
        if let Some(entry) = m.accounts.by_id_mut(&mounted_id) {
            entry.unread = unread;
            if !name.is_empty() {
                entry.name = name;
            }
            if !user_id.is_empty() {
                entry.user_id = user_id;
            }
            if !tenant_id.is_empty() {
                entry.tenant_id = tenant_id;
            }
            if availability.is_some() {
                entry.availability = availability;
            }
        }
    }

    /// Combined unread count across the active account and every parked account
    /// (shown on the desktop launcher badge).
    pub fn total_unread_badge_count(&self) -> u64 {
        let active = self.unread_badge_count();
        let other = self.m.read().accounts.other_unread() as u64;
        active.saturating_add(other)
    }

    /// Switch the window instantaneously to another signed-in account `id`,
    /// preserving drafts, open chats, and any active call.
    pub fn switch_account(&mut self, id: &str) {
        if self.svc.accounts.active_id == id {
            self.close_layer(Layer::PresenceMenu);
            return;
        }
        let Some(target_ix) = self.m.read().accounts.find_index(id) else {
            return;
        };
        self.close_layer(Layer::PresenceMenu);
        self.close_layer(Layer::ManageAccounts);
        self.close_account_layers();
        self.stash_composer(Pane::Main);
        self.stash_composer(Pane::Thread);
        self.stash_composer(Pane::Forward);
        self.sync_mounted_account_summary();

        if let Some(mut slot) = self.svc.accounts.slots.remove(id) {
            let previous_id = self.svc.accounts.active_id.clone();
            slot::swap_active_with_slot(self, &mut slot);
            if !previous_id.is_empty() {
                self.svc.accounts.slots.insert(previous_id, slot);
            }
        }
        self.m.write().accounts.active = target_ix;
        self.restore_composer(Pane::Main);
        self.restore_composer(Pane::Thread);
        self.restore_composer(Pane::Forward);
        self.refresh_sidebar();
        self.sync_mounted_account_summary();
        self.ui.shell.reset_sidebar_scroll = true;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.persist_active_account(id);
            self.sync_mcp_active_account(id);
            self.update_badge();
        }
    }

    /// Same as [`Teams::switch_account`], settling scroll/layout when a `Tx` is
    /// available (e.g. clicking a notification or menu row).
    pub fn switch_account_tx(&mut self, id: &str, tx: &mut Tx) {
        tx.instant();
        self.switch_account(id);
        tx.settle();
    }

    /// Run `f` against a parked account's slot without disturbing the active
    /// account's UI layers or viewport. Returns whether the visible window
    /// needs a redraw (e.g. the footer unread badge changed).
    pub fn with_account_slot(
        &mut self,
        account_id: &str,
        tx: &mut Tx,
        f: impl FnOnce(&mut Teams, &mut Tx) -> bool,
    ) -> bool {
        if self.svc.accounts.active_id == account_id {
            let changed = f(self, tx);
            self.sync_mounted_account_summary();
            return changed;
        }
        let Some(mut slot) = self.svc.accounts.slots.remove(account_id) else {
            return false;
        };
        let before_other = self.m.read().accounts.other_unread();
        let before_avail = self.m.read().accounts.by_id(account_id).and_then(|a| a.availability.clone());
        let saved_bg = self.svc.accounts.in_background_for.replace(account_id.to_owned());
        slot::swap_active_with_slot(self, &mut slot);
        let _ = f(self, tx);
        self.sync_mounted_account_summary();
        slot::swap_active_with_slot(self, &mut slot);
        self.svc.accounts.in_background_for = saved_bg;
        self.svc.accounts.slots.insert(account_id.to_owned(), slot);
        let after_other = self.m.read().accounts.other_unread();
        let after_avail = self.m.read().accounts.by_id(account_id).and_then(|a| a.availability.clone());
        #[cfg(not(target_arch = "wasm32"))]
        self.update_badge();
        before_other != after_other || before_avail != after_avail
    }

    /// Close per-account transient popovers/viewers when switching accounts.
    fn close_account_layers(&mut self) {
        for layer in [
            Layer::MsgMenu,
            Layer::DeleteConfirm,
            Layer::SidebarMenu,
            Layer::LinkMenu,
            Layer::MembersMenu,
            Layer::ProfileCard,
            Layer::OrgModal,
            Layer::RenameDialog,
            Layer::AddMemberDialog,
            Layer::NewSectionDialog,
            Layer::Lightbox,
            Layer::ImageMenu,
            Layer::ReactionPicker,
            Layer::GifPicker,
            Layer::TextViewer,
            Layer::SheetViewer,
            Layer::CalendarsMenu,
            Layer::EventModal,
            Layer::EventMenu,
            Layer::SnoozeMenu,
        ] {
            if self.ui.layers.is_open(layer) {
                self.close_layer(layer);
            }
        }
        self.ui.forward = None;
        self.ui.palette = Default::default();
    }

    /// Open the Manage accounts modal dialog.
    pub fn open_manage_accounts(&mut self) {
        self.close_layer(Layer::PresenceMenu);
        self.ui.layers.manage_accounts = Some(ManageAccountsDialog::default());
    }

    /// Start interactive sign-in for an additional account.
    #[cfg(target_arch = "wasm32")]
    pub fn start_add_account(&mut self) {
        self.notify("Adding accounts is available in the desktop app.");
    }

    /// Sign out one specific account (used by Manage accounts and profile menu).
    #[cfg(target_arch = "wasm32")]
    pub fn sign_out_account(&mut self, _id: &str, tx: &mut Tx) {
        self.sign_out(tx);
    }

    /// Seed two synthetic accounts (`Larkspur` active, `Alder Works` parked with
    /// real chats and unreads) for offline fixtures and unit tests.
    pub fn seed_demo_accounts(&mut self) {
        let primary_id = "larkspur".to_owned();
        let secondary_id = "alder".to_owned();
        let me_id = self.m.read().me.id.clone();
        let me_name = {
            let n = self.m.read().me.name.clone();
            if n.is_empty() { "Theo Hartley".to_owned() } else { n }
        };
        let avail = self.m.read().people.mine.clone().or_else(|| Some("Available".to_owned()));
        let active_unread = self.unread_badge_count() as usize;

        self.svc.accounts.active_id = primary_id.clone();
        self.svc.accounts.active_is_primary = true;

        let mut alder_slot = slot::AccountSlot::synthetic(
            secondary_id.clone(),
            "tid-alder".into(),
            crate::state::Me { id: "fx-me-alder".into(), name: me_name.clone() },
            &self.m.read().prefs,
        );
        alder_slot.model.people.mine = Some("Busy".into());
        alder_slot.model.sidebar.recent = vec![
            teams_model::ChatVm {
                id: "19:alder-ops@thread.v2".into(),
                title: "Nora Ellison".into(),
                preview: "Can you review the Q3 rollout deck?".into(),
                preview_icon: None,
                unread: true,
                read_until: None,
                user_id: Some("fx-nora-alder".into()),
                bot_mri: None,
                member_ids: vec!["fx-nora-alder".into()],
                titled: false,
                members_label: String::new(),
                last_time: Some("2026-10-30T11:20:00.000Z".into()),
                last_id: Some("1793190000001".into()),
                muted: false,
                private_channel: false,
                group_id: None,
                meeting_join_url: None,
                meeting_organizer_id: None,
                meeting_ical_uid: None,
            },
            teams_model::ChatVm {
                id: "19:alder-eng@thread.v2".into(),
                title: "Alder Engineering".into(),
                preview: "Henry: Build green on staging".into(),
                preview_icon: None,
                unread: true,
                read_until: None,
                user_id: None,
                bot_mri: None,
                member_ids: vec!["fx-henry-alder".into(), "fx-nora-alder".into()],
                titled: true,
                members_label: "Henry Langford, Nora Ellison".into(),
                last_time: Some("2026-10-30T11:10:00.000Z".into()),
                last_id: Some("1793190000002".into()),
                muted: false,
                private_channel: false,
                group_id: None,
                meeting_join_url: None,
                meeting_organizer_id: None,
                meeting_ical_uid: None,
            },
            teams_model::ChatVm {
                id: "19:alder-design@thread.v2".into(),
                title: "Alder Design".into(),
                preview: "Clara: Assets uploaded".into(),
                preview_icon: None,
                unread: true,
                read_until: None,
                user_id: None,
                bot_mri: None,
                member_ids: vec!["fx-clara-alder".into()],
                titled: true,
                members_label: "Clara Whitmore".into(),
                last_time: Some("2026-10-30T10:45:00.000Z".into()),
                last_id: Some("1793190000003".into()),
                muted: false,
                private_channel: false,
                group_id: None,
                meeting_join_url: None,
                meeting_organizer_id: None,
                meeting_ical_uid: None,
            },
        ];
        alder_slot.model.sidebar.refresh(crate::state::RECENT_PAGE, "", &self.m.read().prefs);
        self.svc.accounts.slots.insert(secondary_id.clone(), alder_slot);

        let mut m = self.m.write();
        m.accounts = Accounts {
            active: 0,
            adding: false,
            entries: vec![
                AccountSummary {
                    id: primary_id,
                    org: "Larkspur".into(),
                    email: "theo@larkspur.example".into(),
                    name: me_name.clone(),
                    user_id: me_id,
                    tenant_id: m.tenant.clone(),
                    availability: avail,
                    unread: active_unread,
                    is_primary: true,
                },
                AccountSummary {
                    id: secondary_id,
                    org: "Alder Works".into(),
                    email: "theo@alderworks.example".into(),
                    name: me_name,
                    user_id: "fx-me-alder".into(),
                    tenant_id: "tid-alder".into(),
                    availability: Some("Busy".into()),
                    unread: 3,
                    is_primary: false,
                },
            ],
        };
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "accounts_tests.rs"]
mod tests;
