//! A channel's Files tab and the sidebar's sections, offline over the
//! synthetic fixtures and an invented drive: the top bar's Files opens the
//! tab over the channel and closes it; a folder opens in place and the
//! path goes back up; a file opens in the browser; a listing for a folder
//! the tab has left is ignored; the channel opening another chat closes
//! it. Sections come from the folder service's tree once it has come, and
//! a move to one is a change the offline window holds.

use rune::Runtime;
use teams_rune::testing::{self, DESIGN_REVIEW, INCIDENTS, channel, element, files, files_folder, fixture_drive, keys, settle, tap};
use teams_rune::{Listing, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn path(rt: &Runtime<Teams>) -> Vec<String> {
    rt.state.ui.files.as_ref().map(|p| p.path.iter().map(|f| f.name.clone()).collect()).unwrap_or_default()
}

#[test]
fn the_top_bars_files_opens_the_tab_over_the_channel_and_closes_it() {
    let mut rt = shown(channel());
    tap(&mut rt, "channel-files-btn");
    settle(&mut rt);
    let panel = rt.state.ui.files.clone().expect("the tab opened");
    assert_eq!(panel.channel_id, INCIDENTS);
    assert_eq!(path(&rt), ["Incidents"]);
    assert!(matches!(panel.listing, Listing::Failed(ref why) if why.contains("offline")), "offline, nothing is asked of Graph: {:?}", panel.listing);
    // Over the channel's transcript, which stays laid out under it (so it
    // keeps its place) but isn't drawn and takes no input.
    let under = element(&rt, "chat-area");
    assert!(rt.find("files").is_some() && under.inert && under.opacity == 0.0, "in the channel's transcript's place");
    assert!(!rt.state.transcript_drawn(teams_rune::Pane::Main));
    tap(&mut rt, "channel-files-btn");
    settle(&mut rt);
    let back = element(&rt, "chat-area");
    assert!(rt.state.ui.files.is_none() && rt.find("files").is_none() && !back.inert && back.opacity == 1.0);
}

#[test]
fn a_folder_opens_in_place_and_the_path_goes_back_up() {
    let mut rt = shown(files());
    let rows = keys(&rt, "file-");
    assert_eq!(rows, fixture_drive().iter().map(|e| format!("file-{}", e.id)).collect::<Vec<_>>());
    assert_eq!(element(&rt, "files-path").key.as_deref(), Some("files-path"));
    let folder = element(&rt, "file-fx-folder-postmortems");
    assert_eq!(folder.role, "listitem");
    assert!(folder.label.as_deref().is_some_and(|name| name.starts_with("Postmortems, 3 items")));
    tap(&mut rt, "file-fx-folder-postmortems");
    settle(&mut rt);
    assert_eq!(path(&rt), ["Incidents", "Postmortems"]);
    rt.update_if(|s, _| s.on_folder_listed(INCIDENTS, "fx-folder-postmortems", Ok(testing::fixture_postmortems())));
    settle(&mut rt);
    assert_eq!(keys(&rt, "file-"), ["file-fx-file-outage"]);
    // The channel's crumb goes back up.
    tap(&mut rt, "files-crumb-0");
    settle(&mut rt);
    assert_eq!(path(&rt), ["Incidents"]);
    rt.update_if(|s, _| s.on_folder_listed(INCIDENTS, "fx-root", Ok(fixture_drive())));
    settle(&mut rt);
    assert_eq!(keys(&rt, "file-").len(), 4);
}

#[test]
fn empty_folder_keeps_its_path_and_announces_the_empty_state() {
    let mut rt = shown(files_folder());
    rt.update_if(|s, _| s.on_folder_listed(INCIDENTS, "fx-folder-postmortems", Ok(Vec::new())));
    settle(&mut rt);
    assert_eq!(element(&rt, "files-note").role, "status");
    assert!(keys(&rt, "file-").is_empty());
    tap(&mut rt, "files-crumb-0");
    assert_eq!(path(&rt), ["Incidents"]);
}

#[test]
fn a_listing_for_a_folder_the_tab_has_left_is_ignored() {
    let mut rt = shown(files_folder());
    assert_eq!(path(&rt), ["Incidents", "Postmortems"]);
    // The root's listing, late: the tab is in Postmortems.
    let changed = rt.update_if(|s, _| s.on_folder_listed(INCIDENTS, "fx-root", Ok(fixture_drive())));
    assert!(!changed);
    assert_eq!(keys(&rt, "file-"), ["file-fx-file-outage"]);
    // Another channel's: ignored too.
    assert!(!rt.update_if(|s, _| s.on_folder_listed("19:fx-eng-builds@thread.tacv2", "fx-folder-postmortems", Ok(Vec::new()))));
}

#[test]
fn a_file_opens_in_the_browser() {
    let mut rt = shown(files());
    let url = fixture_drive().into_iter().find(|e| e.id == "fx-file-rota").map(|e| e.web_url).unwrap_or_default();
    tap(&mut rt, "file-fx-file-rota");
    assert_eq!(rt.take_url_requests(), vec![url]);
    assert_eq!(path(&rt), ["Incidents"], "the tab stays where it is");
}

#[test]
fn enter_opens_the_focused_folder() {
    let mut rt = shown(files());
    rt.update(|_, tx| tx.focus("file-fx-folder-postmortems", true));
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    assert_eq!(path(&rt), ["Incidents", "Postmortems"]);
}

#[test]
fn a_folder_that_fails_to_list_says_so_and_what_is_left() {
    let mut rt = shown(files());
    tap(&mut rt, "file-fx-folder-runbooks");
    rt.update_if(|s, _| s.on_folder_listed(INCIDENTS, "fx-folder-runbooks", Err(anyhow::anyhow!("Graph answered 503"))));
    settle(&mut rt);
    let why = match rt.state.ui.files.as_ref().map(|p| p.listing.clone()) {
        Some(Listing::Failed(why)) => why,
        other => panic!("not failed: {other:?}"),
    };
    assert!(why.starts_with("Couldn't open the folder") && why.contains("Nothing changed"), "{why}");
    assert!(rt.find("files-note").is_some() && keys(&rt, "file-").is_empty());
}

#[test]
fn the_channel_opening_another_chat_closes_its_files() {
    let mut rt = shown(files());
    rt.update(|s, tx| s.open_from_sidebar(DESIGN_REVIEW, tx));
    settle(&mut rt);
    assert!(rt.state.ui.files.is_none() && rt.find("files").is_none());
}

#[test]
fn sections_come_from_the_folder_tree_once_it_has_come_and_a_move_is_held_offline() {
    let mut rt = shown(channel());
    // Before the tree: the sidebar's sections.
    assert_eq!(rt.state.sections().into_iter().map(|(id, _)| id).collect::<Vec<_>>(), ["fx-pinned"]);
    let tree: teams_core::api::models::FoldersResponse = serde_json::from_value(serde_json::json!({
        "folderHierarchyVersion": 12,
        "conversationFolders": [
            { "id": "fx-pinned", "name": "Pinned", "folderType": "UserCreated", "conversationFolderItems": [{ "conversationId": DESIGN_REVIEW }] },
            { "id": "fx-later", "name": "Later", "folderType": "UserCreated", "conversationFolderItems": [] },
            { "id": "fx-recent", "folderType": "RecentChats", "conversationFolderItems": [] }
        ]
    }))
    .expect("a folder tree");
    rt.update_if(|s, _| s.on_folders(Ok(tree)));
    let sections: Vec<String> = rt.state.sections().into_iter().map(|(id, _)| id).collect();
    assert_eq!(sections, ["fx-pinned", "fx-later"], "the user's own; no system folder");
    assert_eq!(rt.state.section_of(DESIGN_REVIEW).as_deref(), Some("fx-pinned"));
    rt.update(|s, _| s.move_to_section(DESIGN_REVIEW, Some("fx-later".to_owned())));
    assert_eq!(rt.state.notice_text(), Some(teams_rune::Held::Offline.notice("Moving a chat to a section").as_str()));
}

#[test]
fn a_folder_being_listed_shows_the_kits_loader() {
    let mut rt = shown(files());
    rt.update(|s, _| {
        if let Some(p) = s.ui.files.as_mut() {
            p.listing = Listing::Loading;
            p.entries.clear();
        }
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let loading = element(&rt, "files-loading");
    assert_eq!((loading.role, loading.label.as_deref()), ("progressbar", Some("Loading")), "the kit's Loader, as every other loading spot");
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&format!("{}/", loading.path)) && e.loop_phase.is_some()), "its arc turns");
}
