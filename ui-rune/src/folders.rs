//! The sidebar's sections, as the GPUI app's (`src/ui/app/folders.rs`):
//! the folder service's tree, read at the network's start, which names the
//! user's sections and the version every change to them names; filing a
//! chat under a section or out of its own ("Move to section"), and a new
//! section with its first chat ("New section…"). The actions are
//! teams-model's (`teams_model::folders`), as the official client sends
//! them. Each is a change on the service, through the write gate: an
//! observer's is held, the notice saying so, and nothing changes. A change
//! that goes is followed by a whole `/updates`, whose tree the sidebar
//! draws (a delta doesn't carry it).

use teams_core::api::Change;
use teams_core::api::models::FoldersResponse;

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
                self.m.folders = Some(tree);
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
        match &self.m.folders {
            Some(tree) => teams_model::folders::sections(tree, &self.m.sidebar.folders),
            None => self.m.sidebar.folders.iter().map(|f| (f.id.clone(), f.name.clone())).collect(),
        }
    }

    /// The section a chat is filed under, if any.
    pub fn section_of(&self, id: &str) -> Option<String> {
        match &self.m.folders {
            Some(tree) => teams_model::folders::section_of(tree, &self.m.sidebar.folders, id),
            None => self.m.sidebar.folders.iter().find(|f| f.chats.iter().any(|c| c.id == id)).map(|f| f.id.clone()),
        }
    }

    /// The tree's version, when this copy may change it and it has come;
    /// else the notice says why `what` didn't happen.
    fn folders_version(&mut self, what: &'static str) -> Option<u64> {
        if let Some(why) = self.held(Change::Other) {
            self.hold(what, why);
            return None;
        }
        let version = self.m.folders.as_ref().map(|t| t.folder_hierarchy_version);
        if version.is_none() {
            self.notify(NOT_LOADED);
        }
        version
    }

    /// File chat `id` under `section`, or under none (the GPUI app's
    /// `move_to_section`): into the new one at its top, then out of the
    /// old one.
    pub fn move_to_section(&mut self, id: &str, section: Option<String>) {
        let Some(version) = self.folders_version("Moving a chat to a section") else { return };
        let current = self.section_of(id);
        let Some(actions) = teams_model::folders::move_actions(current.as_deref(), section.as_deref(), id) else { return };
        self.folder_actions("Moving a chat to a section", version, actions);
    }

    /// The "New section" dialog's Create: the section named in it, with
    /// its chat inside, taken out of the section it was in (the GPUI app's
    /// `create_section`).
    pub fn create_section(&mut self) {
        let name = self.ui.menus.section.text.trim().to_owned();
        if name.is_empty() {
            return self.notify("Give the section a name first.".to_owned());
        }
        let Some(conv) = self.ui.layers.new_section_dialog.as_ref().map(|d| d.conv.clone()) else { return };
        self.close_layer(crate::layers::Layer::NewSectionDialog);
        let Some(version) = self.folders_version("Making a section") else { return };
        let previous = self.section_of(&conv);
        let asked = conv.clone();
        self.write(
            "Making a section",
            Change::Other,
            move |client| async move { client.create_folder(version, &name, &asked).await },
            move |s: &mut Teams, result, _| {
                let Ok(made) = result else { return true };
                let version = made.folder_hierarchy_version;
                s.merge_folders(made);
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
        match self.m.folders.as_mut() {
            Some(tree) => tree.merge(update),
            None => self.m.folders = Some(update),
        }
    }

    /// The sections changed on the service: a whole `/updates`, whose tree
    /// the sidebar draws.
    fn sections_changed(&mut self) {
        self.m.sync.updates.cold_wanted = true;
        self.load_updates(true);
    }
}
