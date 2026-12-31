//! The sidebar's sections, as the GPUI app's (`src/ui/app/folders.rs`):
//! the folder service's tree, read at the network's start, which names the
//! user's sections and the version every change to them names; filing a
//! chat under a section or out of its own ("Move to section"), a new
//! section with its first chat ("New section…"), and what a drag in the
//! sidebar lets go of (a chat onto a row, a section onto another's
//! header: `sidebar_drag`). The actions are
//! teams-model's (`teams_model::folders`), as the official client sends
//! them. Each is a change on the service, through the write gate: an
//! observer's is held, the notice saying so, and nothing changes. A change
//! that goes is followed by a whole `/updates`, whose tree the sidebar
//! draws (a delta doesn't carry it).

use teams_core::api::Change;
use teams_core::api::models::FoldersResponse;
use teams_model::ChatDrop;
use teams_model::folders::DropPlan;

use crate::state::Teams;

/// What the notice says when a change needs the tree before it has come.
const NOT_LOADED: &str = "Sections haven't loaded yet, so nothing changed; try again in a moment.";

impl Teams {
    /// Read the folder tree (the GPUI app's `refresh_folders`).
    pub fn load_folders(&mut self) {
        self.svc.spawn(|client| async move { client.get_folders().await }, |s: &mut Teams, result, _| s.on_folders(result));
    }

    /// The folder tree came (or why not).
    pub fn on_folders(&mut self, result: anyhow::Result<FoldersResponse>) -> bool {
        match result {
            Ok(tree) => {
                log::info!("sections: {} folders, version {}", tree.conversation_folders.len(), tree.folder_hierarchy_version);
                self.m.write().folders = Some(tree);
                true
            }
            Err(e) => {
                log::warn!("sections not read (a move to one waits for them): {e:#}");
                false
            }
        }
    }

    /// The user's sections, by id and name, in the sidebar's order: the
    /// folder service's own and its Favorites (the GPUI app's `sections`);
    /// until its tree has come, the sections the sidebar lists.
    pub fn sections(&self) -> Vec<(String, String)> {
        match &self.m.read().folders {
            Some(tree) => teams_model::folders::sections(tree, &self.m.read().sidebar.folders),
            None => self.m.read().sidebar.folders.iter().map(|f| (f.id.clone(), f.name.clone())).collect(),
        }
    }

    /// The section a chat is filed under, if any.
    pub fn section_of(&self, id: &str) -> Option<String> {
        match &self.m.read().folders {
            Some(tree) => teams_model::folders::section_of(tree, &self.m.read().sidebar.folders, id),
            None => self.m.read().sidebar.folders.iter().find(|f| f.chats.iter().any(|c| c.id == id)).map(|f| f.id.clone()),
        }
    }

    /// The tree's version, when this copy may change it and it has come;
    /// else the notice says why `what` didn't happen.
    fn folders_version(&mut self, what: &'static str) -> Option<u64> {
        if let Some(why) = self.held(Change::Other) {
            self.hold(what, why);
            return None;
        }
        let version = self.m.read().folders.as_ref().map(|t| t.folder_hierarchy_version);
        if version.is_none() {
            self.notify(NOT_LOADED);
        }
        version
    }

    /// File chat `id` under `section`, or under none (the GPUI app's
    /// `move_to_section`): into the new one at its top, then out of the
    /// old one.
    pub fn move_to_section(&mut self, id: &str, section: Option<String>) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.drop_sample_chat(id, section.map_or(ChatDrop::OutOfSections, ChatDrop::SectionTop));
        }
        let Some(version) = self.folders_version("Moving a chat to a section") else { return };
        let current = self.section_of(id);
        let Some(actions) = teams_model::folders::move_actions(current.as_deref(), section.as_deref(), id) else { return };
        self.move_chat_row(id, section.as_deref(), 0);
        self.folder_actions("Moving a chat to a section", version, actions);
    }

    /// The "New section" dialog's Create: the section named in it, with
    /// its chat inside, taken out of the section it was in (the GPUI app's
    /// `create_section`).
    pub fn create_section(&mut self) {
        let Some((conv, creating)) = self.ui.layers.new_section_dialog.as_ref().map(|d| (d.conv.clone(), d.creating)) else { return };
        if creating {
            return;
        }
        let name = self.ui.menus.section.text.trim().to_owned();
        if name.is_empty() {
            return self.notify("Give the section a name first.".to_owned());
        }
        // Before the tree has come the dialog stays, the name in it kept,
        // as the GPUI app's does; it closes once the section lands or the
        // gate holds it.
        if self.held(Change::Other).is_none() && self.m.read().folders.is_none() {
            return self.notify(NOT_LOADED);
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.close_layer(crate::layers::Layer::NewSectionDialog);
            let id = format!("fx-section-{}", self.m.read().sidebar.folders.len());
            self.m.write().sidebar.folders.push(teams_model::FolderVm { id: id.clone(), name, chats: Vec::new() });
            return self.move_chat_row(&conv, Some(&id), 0);
        }
        let Some(version) = self.folders_version("Making a section") else {
            self.close_layer(crate::layers::Layer::NewSectionDialog);
            return;
        };
        let previous = self.section_of(&conv);
        let asked = conv.clone();
        let went = self.write(
            "Making a section",
            Change::Other,
            move |client| async move { client.create_folder(version, &name, &asked).await },
            move |s: &mut Teams, result, _| {
                if let Some(d) = s.ui.layers.new_section_dialog.as_mut() {
                    d.creating = false;
                }
                let Ok(made) = result else { return true };
                let version = made.folder_hierarchy_version;
                s.merge_folders(made);
                s.close_layer(crate::layers::Layer::NewSectionDialog);
                match previous {
                    Some(from) => {
                        let out = vec![serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv })];
                        s.folder_actions("Moving a chat out of its section", version, out);
                    }
                    None => s.sections_changed(),
                }
                true
            },
        );
        if went {
            if let Some(d) = self.ui.layers.new_section_dialog.as_mut() {
                d.creating = true;
            }
        } else {
            self.close_layer(crate::layers::Layer::NewSectionDialog);
        }
    }

    /// A chat dragged onto a row (the GPUI app's `drop_chat`): reordered
    /// within its section (one `ReorderItems` with the whole order, as the
    /// web client sends), moved into another (`AddItem` at the slot,
    /// `RemoveItem` from the old one), or taken out of sections. Where the
    /// change goes, the row moves at once and the write's reload settles
    /// it; where it is held, nothing moves.
    pub fn drop_chat(&mut self, id: &str, drop: ChatDrop) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.drop_sample_chat(id, drop);
        }
        const WHAT: &str = "Moving a chat";
        let Some(version) = self.folders_version(WHAT) else { return };
        let current = self.section_of(id);
        let plan = self.m.read().folders.as_ref().and_then(|tree| teams_model::folders::drop_plan(tree, current.as_deref(), id, drop));
        let Some(DropPlan { target, index, actions }) = plan else { return };
        self.move_chat_row(id, target.as_deref(), index);
        self.folder_actions(WHAT, version, actions);
    }

    /// Move chat `id`'s sidebar row out of wherever it is, into section
    /// `to` at `index`, or to the top of Recent (the GPUI app's
    /// `move_chat_row`). A section the sidebar isn't showing (it was
    /// empty) gets its row on the reload.
    pub(crate) fn move_chat_row(&mut self, id: &str, to: Option<&str>, index: usize) {
        {
            let sidebar = &mut self.m.write().sidebar;
            let lists = sidebar.folders.iter_mut().map(|f| &mut f.chats).chain(std::iter::once(&mut sidebar.recent));
            let Some(chat) = lists.into_iter().find_map(|list| list.iter().position(|c| c.id == id).map(|at| list.remove(at))) else { return };
            match to {
                Some(to) => {
                    if let Some(folder) = sidebar.folders.iter_mut().find(|f| f.id == to) {
                        folder.chats.insert(index.min(folder.chats.len()), chat);
                    }
                }
                None => sidebar.recent.insert(0, chat),
            }
        }
        self.refresh_sidebar();
    }

    /// A section's header dragged onto another's (the GPUI app's
    /// `drop_section`): the user's sections take that order, the system
    /// folders keeping their slots in the service's list
    /// (`ReorderFolders`, as the web client sends). Where it goes, the
    /// sidebar takes the order at once.
    pub fn drop_section(&mut self, key: &str, onto: &str) {
        const WHAT: &str = "Reordering sections";
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            {
                let folders = &mut self.m.write().sidebar.folders;
                let Some(from) = folders.iter().position(|f| f.id == key) else { return };
                let Some(to) = folders.iter().position(|f| f.id == onto) else { return };
                let folder = folders.remove(from);
                folders.insert(to, folder);
            }
            return self.refresh_sidebar();
        }
        if key == onto {
            return;
        }
        let Some(version) = self.folders_version(WHAT) else { return };
        let shown: Vec<String> = self.m.read().sidebar.folders.iter().map(|f| f.id.clone()).collect();
        let Some(j) = shown.iter().position(|id| id == onto) else { return };
        let new = teams_model::folders::moved(&shown, key, j);
        if new == shown {
            return;
        }
        let Some(full) = teams_model::folders::with_sections_ordered(&self.m.read().sidebar.folder_order, &new) else {
            self.sections_changed();
            return self.notify("The sections' order hasn't come from the service yet, so nothing changed; try again in a moment.");
        };
        self.m.write().sidebar.folders.sort_by_key(|f| new.iter().position(|id| *id == f.id));
        self.refresh_sidebar();
        self.folder_actions(WHAT, version, vec![serde_json::json!({ "action": "ReorderFolders", "newFoldersOrder": full })]);
    }

    /// Send `actions` against the tree at `version` (the GPUI app's
    /// `run_folder_actions`): the answer, which carries only the folders
    /// they touched, goes over the tree, and the sidebar is read again.
    fn folder_actions(&mut self, what: &'static str, version: u64, actions: Vec<serde_json::Value>) {
        self.write(
            what,
            Change::Other,
            move |client| async move { client.folder_actions(version, actions).await },
            |s: &mut Teams, result, _| {
                if let Ok(changed) = result {
                    s.merge_folders(changed);
                }
                // Either way the sidebar is read whole again: what it shows
                // is the service's tree.
                s.sections_changed();
                true
            },
        );
    }

    fn merge_folders(&mut self, update: FoldersResponse) {
        let mut m = self.m.write();
        match m.folders.as_mut() {
            Some(tree) => tree.merge(update),
            None => m.folders = Some(update),
        }
    }

    /// The sections changed on the service: a whole `/updates`, whose tree
    /// the sidebar draws.
    fn sections_changed(&mut self) {
        self.m.write().sync.updates.cold_wanted = true;
        self.load_updates(true);
    }
}
