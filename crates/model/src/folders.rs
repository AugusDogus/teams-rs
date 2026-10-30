//! The sidebar's sections, as the folder service holds them: which are
//! the user's (their own, and the renameable Favorites), which chat each
//! holds, and the actions a move or a drag sends (`AddItem`,
//! `RemoveItem`, `ReorderItems`, `ReorderFolders`), as the web client
//! sends them. The write itself is the app's.

use crate::api::models::FoldersResponse;
use crate::{ChatDrop, FolderVm};

/// The user's sections: the folders chats can be filed under (the ones
/// they created, and the renameable Favorites one), by id and name, in the
/// sidebar's order (`shown`; the folder service lists them differently).
/// System folders (recent, muted, meetings, ...) aren't sections.
pub fn sections(state: &FoldersResponse, shown: &[FolderVm]) -> Vec<(String, String)> {
    let mut sections: Vec<(String, String)> = state
        .conversation_folders
        .iter()
        .filter(|f| matches!(f.folder_type.as_deref(), Some("UserCreated" | "Favorites")))
        .map(|f| (f.id.clone(), f.name.clone().unwrap_or_else(|| "Section".into())))
        .collect();
    let at = |id: &str| shown.iter().position(|f| f.id == id).unwrap_or(usize::MAX);
    sections.sort_by_key(|(id, _)| at(id));
    sections
}

/// Whether folder `folder_id` holds conversation `conv_id`.
pub fn folder_has(state: &FoldersResponse, folder_id: &str, conv_id: &str) -> bool {
    state
        .conversation_folders
        .iter()
        .find(|f| f.id == folder_id)
        .is_some_and(|f| f.conversation_folder_items.iter().any(|i| i.conversation_id == conv_id))
}

/// The section a chat is filed under, if any.
pub fn section_of(state: &FoldersResponse, shown: &[FolderVm], conv_id: &str) -> Option<String> {
    sections(state, shown).into_iter().map(|(id, _)| id).find(|id| folder_has(state, id, conv_id))
}

/// Filing a chat under section `target` (or none), out of `current`: into
/// the new section at its top, then out of the old one, as the official
/// client does; `None` when it is there already.
pub fn move_actions(current: Option<&str>, target: Option<&str>, conv_id: &str) -> Option<Vec<serde_json::Value>> {
    if current == target {
        return None;
    }
    let mut actions = Vec::new();
    if let Some(to) = target {
        actions.push(serde_json::json!({ "action": "AddItem", "folderId": to, "itemId": conv_id, "itemIndex": 0 }));
    }
    if let Some(from) = current {
        actions.push(serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv_id }));
    }
    Some(actions)
}

/// What a chat dragged onto a row does: the section it lands in (`None`:
/// out of sections) at `index`, and the actions that say so.
#[derive(Clone, Debug, PartialEq)]
pub struct DropPlan {
    pub target: Option<String>,
    pub index: usize,
    pub actions: Vec<serde_json::Value>,
}

/// A chat (`conv_id`, filed under `current`) dropped at `drop`: reordered
/// within its section (one `ReorderItems` with the whole order, as the web
/// client sends), moved into another (`AddItem` at the slot, `RemoveItem`
/// from the old one), or taken out of sections. `None` when the drop
/// changes nothing.
pub fn drop_plan(state: &FoldersResponse, current: Option<&str>, conv_id: &str, drop: ChatDrop) -> Option<DropPlan> {
    let (target, index) = match drop {
        ChatDrop::OnChat { section, chat, after } => {
            if chat == conv_id {
                return None;
            }
            let folder = state.conversation_folders.iter().find(|f| f.id == section)?;
            let j = folder.conversation_folder_items.iter().position(|i| i.conversation_id == chat)?;
            // Within its own section the slot is the one `chat` holds once
            // the dragged chat is out: before it from below, after it from
            // above.
            let same = current == Some(section.as_str());
            (Some(section), if same { j } else { j + usize::from(after) })
        }
        ChatDrop::SectionTop(section) => (Some(section), 0),
        ChatDrop::OutOfSections => (None, 0),
    };
    let actions = match (current, target.as_deref()) {
        (None, None) => return None,
        (Some(from), Some(to)) if from == to => {
            let order: Vec<String> = state
                .conversation_folders
                .iter()
                .find(|f| f.id == from)
                .map(|f| f.conversation_folder_items.iter().map(|i| i.conversation_id.clone()).collect())
                .unwrap_or_default();
            let new = moved(&order, conv_id, index);
            if new == order {
                return None;
            }
            vec![serde_json::json!({ "action": "ReorderItems", "folderId": from, "newItemsOrder": new })]
        }
        (current, target) => {
            let mut actions = Vec::new();
            if let Some(to) = target {
                actions.push(serde_json::json!({ "action": "AddItem", "folderId": to, "itemId": conv_id, "itemIndex": index }));
            }
            if let Some(from) = current {
                actions.push(serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv_id }));
            }
            actions
        }
    };
    Some(DropPlan { target, index, actions })
}

/// `order` with `id` placed at `index` of the list without it.
pub fn moved(order: &[String], id: &str, index: usize) -> Vec<String> {
    let mut out: Vec<String> = order.iter().filter(|x| x.as_str() != id).cloned().collect();
    out.insert(index.min(out.len()), id.to_string());
    out
}

/// The service's full folder order with the user's sections in `sections`'
/// order and the other folders keeping their slots; `None` when a section
/// isn't in the full list (it is from an older sync).
pub fn with_sections_ordered(full: &[String], sections: &[String]) -> Option<Vec<String>> {
    if sections.iter().any(|s| !full.contains(s)) {
        return None;
    }
    let mut next = sections.iter();
    Some(full.iter().map(|id| if sections.contains(id) { next.next().cloned().unwrap_or_else(|| id.clone()) } else { id.clone() }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{Folder, FolderItem};

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn folder(id: &str, kind: &str, chats: &[&str]) -> Folder {
        Folder {
            id: id.into(),
            name: Some(format!("Folder {id}")),
            folder_type: Some(kind.into()),
            is_expanded: true,
            conversation_folder_items: chats.iter().map(|c| FolderItem { conversation_id: c.to_string() }).collect(),
        }
    }

    fn state() -> FoldersResponse {
        FoldersResponse {
            folder_hierarchy_version: 7,
            conversation_folders: vec![folder("~Recent", "RecentChats", &["x"]), folder("u1", "UserCreated", &["a", "b", "c"]), folder("fav", "Favorites", &["d"])],
            is_partial_response: false,
        }
    }

    #[test]
    fn a_chat_dragged_down_lands_after_the_row_it_was_dropped_on() {
        // The dropped-on row's slot, once the dragged one is out: c is at 1
        // without a, so index 2 puts a after c.
        assert_eq!(moved(&ids(&["a", "b", "c", "d"]), "a", 2), ids(&["b", "c", "a", "d"]));
    }

    #[test]
    fn a_chat_dragged_up_lands_before_the_row_it_was_dropped_on() {
        assert_eq!(moved(&ids(&["a", "b", "c", "d"]), "d", 1), ids(&["a", "d", "b", "c"]));
    }

    #[test]
    fn dropping_a_chat_where_it_already_is_changes_nothing() {
        let order = ids(&["a", "b", "c"]);
        assert_eq!(moved(&order, "b", 1), order);
        assert_eq!(moved(&order, "c", 5), order);
    }

    #[test]
    fn sections_are_permuted_within_their_slots_of_the_full_order() {
        let full = ids(&["~QuickViews", "u1", "~Favorites", "u2", "u3", "~RecentChats"]);
        assert_eq!(with_sections_ordered(&full, &ids(&["u3", "u1", "u2"])), Some(ids(&["~QuickViews", "u3", "~Favorites", "u1", "u2", "~RecentChats"])));
        // A section the full order doesn't know yet: refuse rather than drop it.
        assert_eq!(with_sections_ordered(&full, &ids(&["u3", "u4"])), None);
    }

    #[test]
    fn sections_are_the_users_own_in_the_sidebars_order() {
        let shown = vec![FolderVm { id: "fav".into(), name: "Favorites".into(), chats: Vec::new() }, FolderVm { id: "u1".into(), name: "Mine".into(), chats: Vec::new() }];
        let s = state();
        assert_eq!(sections(&s, &shown).into_iter().map(|(id, _)| id).collect::<Vec<_>>(), ids(&["fav", "u1"]));
        assert_eq!(section_of(&s, &shown, "b").as_deref(), Some("u1"));
        assert_eq!(section_of(&s, &shown, "x"), None, "a system folder isn't a section");
    }

    #[test]
    fn a_move_goes_in_at_the_top_then_out_of_the_old_section() {
        assert_eq!(move_actions(Some("u1"), Some("u1"), "a"), None);
        let actions = move_actions(Some("u1"), Some("fav"), "a").unwrap_or_default();
        assert_eq!(actions[0]["action"], "AddItem");
        assert_eq!(actions[0]["folderId"], "fav");
        assert_eq!(actions[1]["action"], "RemoveItem");
        assert_eq!(move_actions(Some("u1"), None, "a").map(|a| a.len()), Some(1));
    }

    #[test]
    fn a_drop_reorders_within_a_section_or_moves_between_them() {
        let s = state();
        // a dropped after c in its own section: one ReorderItems.
        let plan = drop_plan(&s, Some("u1"), "a", ChatDrop::OnChat { section: "u1".into(), chat: "c".into(), after: true });
        let plan = plan.unwrap_or_else(|| panic!("a reorder"));
        assert_eq!(plan.actions.len(), 1);
        assert_eq!(plan.actions[0]["newItemsOrder"], serde_json::json!(["b", "c", "a"]));
        // d from Favorites onto b: into u1 at b's slot, out of Favorites.
        let plan = drop_plan(&s, Some("fav"), "d", ChatDrop::OnChat { section: "u1".into(), chat: "b".into(), after: false });
        let plan = plan.unwrap_or_else(|| panic!("a move"));
        assert_eq!((plan.target.as_deref(), plan.index), (Some("u1"), 1));
        assert_eq!(plan.actions.iter().map(|a| a["action"].as_str().unwrap_or_default()).collect::<Vec<_>>(), ["AddItem", "RemoveItem"]);
        assert_eq!(drop_plan(&s, None, "z", ChatDrop::OutOfSections), None);
        assert_eq!(drop_plan(&s, Some("u1"), "a", ChatDrop::OnChat { section: "u1".into(), chat: "a".into(), after: false }), None);
    }
}
