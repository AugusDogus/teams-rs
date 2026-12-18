//! Personal bot profiles come from installed apps, not the people directory.
use std::collections::HashMap;

use teams_core::api::client::{BotIcon, BotProfile};
use teams_model::ChatVm;

use crate::media::Pic;
use crate::state::{Pane, Sidebar, Teams};

impl Sidebar {
    pub(crate) fn bot_icon(&self, chat: &ChatVm) -> Option<Pic> {
        let bot = self.bots.get(chat.bot_mri.as_ref()?)?;
        match bot.icon.as_ref()? {
            BotIcon::Object(id) => Some(Pic::Message(id.clone())),
            BotIcon::Cdn(url) => Some(Pic::Remote(url.clone())),
        }
    }

    pub(crate) fn notification_only(&self, id: &str) -> bool {
        if self.bots.is_empty() { return false; }
        self.find(id).and_then(|c| c.bot_mri.as_ref()).and_then(|mri| self.bots.get(mri))
            .is_some_and(|bot| bot.notification_only)
    }
}

impl Teams {
    pub(crate) fn notification_only(&self, pane: Pane) -> bool {
        let model = self.m.read();
        model.open_id(pane).is_some_and(|id| model.sidebar.notification_only(id))
    }

    /// One request for all installed bots on a cold refresh or when a new bot appears.
    pub(super) fn resolve_bots(&mut self, cold: bool) {
        let requested = {
            let mut model = self.m.write();
            let model = &mut *model;
            let sidebar = &model.sidebar;
            let asked = &mut model.sync.bots_asked;
            if cold {
                asked.clear();
            }
            let before = asked.len();
            for mri in sidebar.folders.iter().flat_map(|f| &f.chats).chain(&sidebar.recent).filter_map(|c| c.bot_mri.as_ref()) {
                if !asked.contains(mri) { asked.insert(mri.clone()); }
            }
            asked.len() != before
        };
        if !requested || !self.m.write().sync.bot_fetch.ask() {
            return;
        }
        if self.svc.spawn(
            |client| async move { client.installed_bots().await },
            |s: &mut Teams, result, _| s.on_bots(result),
        ) {
            self.m.write().sync.bot_fetch = super::Fetch::Busy;
        }
    }

    pub(crate) fn on_bots(&mut self, result: anyhow::Result<HashMap<String, BotProfile>>) -> bool {
        let again = self.m.write().sync.bot_fetch.landed();
        if again {
            self.resolve_bots(true);
        }
        let mut profiles = match result {
            Ok(profiles) => profiles,
            Err(error) => {
                log::warn!("Could not refresh installed bot profiles: {error:#}");
                return false;
            }
        };
        let icons = {
            let mut model = self.m.write();
            profiles.retain(|mri, _| model.sync.bots_asked.contains(mri));
            let sidebar = &mut model.sidebar;
            for (mri, profile) in &profiles {
                sidebar.names.insert(mri.clone(), profile.name.clone());
            }
            sidebar.bots = profiles;
            sidebar.folders.iter().flat_map(|f| &f.chats).chain(&sidebar.recent)
                .filter_map(|chat| sidebar.bot_icon(chat)).collect::<Vec<_>>()
        };
        self.retitle_chats();
        self.retitle_panes();
        self.refresh_sidebar();
        self.persist_sidebar();
        for icon in icons {
            self.want_picture(&icon);
        }
        true
    }
}

#[cfg(test)]
#[path = "bots_tests.rs"]
mod tests;
