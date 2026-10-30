//! Scenes of a channel's thread panel and its Files tab (`--scene`), and
//! the fixtures their tests share: the fixtures' Incidents channel (its
//! posts, one post's replies and that thread's own conversation are
//! fixture files) and an invented drive listing, every person and chat in
//! them invented.

use teams_core::api::models::DriveEntry;

use crate::files::Folder;
use crate::state::{Pane, Teams};

/// The fixtures' channel with posts: Engineering's Incidents.
pub const INCIDENTS: &str = "19:fx-eng-incidents@thread.tacv2";
/// Its first post, whose thread has three replies (and is followed).
pub const INCIDENT_POST: &str = "1761740000000";
/// Its second post, with no replies.
pub const QUIET_POST: &str = "1761743600000";
/// The Engineering team's group, which the drive listing is asked of.
pub const ENGINEERING_GROUP: &str = "fx-engineering-group";

/// The fixtures signed in, their people named, Incidents (a channel of a
/// team with a group, so it has a Files tab) open, and its first post's
/// thread followed.
pub fn channel() -> Teams {
    let mut s = crate::scenes::fixtures();
    s.m.me = crate::testing::fixture_me();
    for (id, name) in [("fx-lena", "Lena Hoffmann"), ("fx-tomas", "Tomas Varga"), ("fx-priya", "Priya Raman"), ("fx-sam", "Sam Adeyemi"), ("fx-mira", "Mira Okafor")] {
        s.m.sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    for team in s.m.sidebar.teams.iter_mut().filter(|t| t.channels.iter().any(|c| c.id == INCIDENTS)) {
        for c in team.channels.iter_mut() {
            c.group_id = Some(ENGINEERING_GROUP.to_owned());
        }
    }
    s.refresh_sidebar();
    s.open(Pane::Main, INCIDENTS, None);
    s.m.follows.insert(INCIDENT_POST.to_owned(), teams_model::vm::ThreadFollow { state: "explicitFollow".to_owned(), read_until: 0 });
    s
}

/// [`channel`] with its first post's thread open beside it, as its
/// replies pill opens it.
pub fn thread() -> Teams {
    let mut s = channel();
    s.open_thread(INCIDENT_POST);
    s
}

/// The channel's folder as an invented drive lists it.
pub fn fixture_drive() -> Vec<DriveEntry> {
    let entry = |id: &str, name: &str, folder: bool, size: u64, children: u64, modified: &str| DriveEntry {
        id: id.to_owned(),
        name: name.to_owned(),
        size,
        is_folder: folder,
        modified: modified.to_owned(),
        web_url: format!("https://fixture.sharepoint.example/sites/engineering/Shared%20Documents/Incidents/{}", name.replace(' ', "%20")),
        download_url: None,
        child_count: children,
    };
    vec![
        entry("fx-folder-postmortems", "Postmortems", true, 0, 3, "2025-10-27T16:20:00Z"),
        entry("fx-folder-runbooks", "Runbooks", true, 0, 1, "2025-10-20T09:05:00Z"),
        entry("fx-file-rota", "on-call rota.xlsx", false, 18_432, 0, "2025-10-29T08:40:00Z"),
        entry("fx-file-template", "incident template.docx", false, 1_610_612, 0, "2025-09-30T14:00:00Z"),
    ]
}

/// The Postmortems folder's entries.
pub fn fixture_postmortems() -> Vec<DriveEntry> {
    vec![DriveEntry {
        id: "fx-file-outage".to_owned(),
        name: "last week's outage.md".to_owned(),
        size: 4_210,
        is_folder: false,
        modified: "2025-10-27T16:20:00Z".to_owned(),
        web_url: "https://fixture.sharepoint.example/sites/engineering/Shared%20Documents/Incidents/Postmortems/outage.md".to_owned(),
        download_url: None,
        child_count: 0,
    }]
}

/// [`channel`] with its Files tab open on the invented listing.
pub fn files() -> Teams {
    let mut s = channel();
    s.toggle_channel_files();
    s.on_channel_folder(INCIDENTS, Ok(("fx-drive".to_owned(), "fx-root".to_owned(), fixture_drive())));
    s
}

/// [`files`] gone into its Postmortems folder.
pub fn files_folder() -> Teams {
    let mut s = files();
    s.open_files_folder(1, Some(Folder { name: "Postmortems".to_owned(), item: "fx-folder-postmortems".to_owned() }));
    s.on_folder_listed(INCIDENTS, "fx-folder-postmortems", Ok(fixture_postmortems()));
    s
}

pub fn scene_thread(s: &mut Teams) {
    *s = thread();
}

pub fn scene_files(s: &mut Teams) {
    *s = files();
}

pub fn scene_files_folder(s: &mut Teams) {
    *s = files_folder();
}
