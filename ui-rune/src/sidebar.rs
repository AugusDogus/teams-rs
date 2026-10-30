//! The sidebar the GPUI app last cached (`sidebar.json`), counted. Only the
//! ids are read; the rows themselves wait for teams-core to hold their types.

use std::collections::HashSet;

use serde::Deserialize;
use teams_core::store;

/// How many conversations a sidebar lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarCount {
    /// Chats, each once, whether in a folder or among the recent ones.
    pub chats: usize,
    pub channels: usize,
    pub teams: usize,
}

/// The parts of the GPUI app's `SidebarSnapshot` that are counted.
#[derive(Deserialize)]
struct Snapshot {
    #[serde(default)]
    folders: Vec<Folder>,
    #[serde(default)]
    recent: Vec<Row>,
    #[serde(default)]
    teams: Vec<Team>,
}

#[derive(Deserialize)]
struct Folder {
    #[serde(default)]
    chats: Vec<Row>,
}

#[derive(Deserialize)]
struct Team {
    #[serde(default)]
    channels: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    id: String,
}

impl SidebarCount {
    /// The cached sidebar's count, or `None` when there is no cache or it
    /// doesn't parse. Only reads.
    pub fn cached() -> Option<SidebarCount> {
        store::load::<Snapshot>("sidebar.json").map(|s| SidebarCount::of(&s))
    }

    fn of(snapshot: &Snapshot) -> SidebarCount {
        let folders = snapshot.folders.iter().flat_map(|f| &f.chats);
        let chats: HashSet<&str> = folders.chain(&snapshot.recent).map(|c| c.id.as_str()).collect();
        SidebarCount {
            chats: chats.len(),
            channels: snapshot.teams.iter().map(|t| t.channels.len()).sum(),
            teams: snapshot.teams.len(),
        }
    }

    /// One line for the window: "17 conversations in the cached sidebar: …".
    pub fn summary(count: Option<&SidebarCount>) -> String {
        let Some(c) = count else {
            return "No cached sidebar to read (sidebar.json is missing or doesn't parse)".to_owned();
        };
        format!(
            "{} in the cached sidebar: {}, {} in {}",
            plural(c.chats + c.channels, "conversation"),
            plural(c.chats, "chat"),
            plural(c.channels, "channel"),
            plural(c.teams, "team"),
        )
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_in_a_folder_and_among_the_recent_ones_counts_once() {
        let json = r#"{
            "folders": [{"id": "f1", "name": "Pinned", "chats": [{"id": "19:a", "title": "A"}]}],
            "recent": [{"id": "19:a", "unread": true}, {"id": "19:b"}, {"id": "48:notes"}],
            "teams": [{"id": "t1", "name": "T", "channels": [{"id": "19:c1"}, {"id": "19:c2"}]}, {"id": "t2", "channels": []}],
            "names": {"8:orgid:x": "X"},
            "selected": "19:a"
        }"#;
        let snapshot: Snapshot = serde_json::from_str(json).expect("the fixture parses");
        let count = SidebarCount::of(&snapshot);
        assert_eq!(count, SidebarCount { chats: 3, channels: 2, teams: 2 });
        assert_eq!(
            SidebarCount::summary(Some(&count)),
            "5 conversations in the cached sidebar: 3 chats, 2 channels in 2 teams"
        );
    }

    #[test]
    fn an_empty_snapshot_counts_nothing() {
        let snapshot: Snapshot = serde_json::from_str("{}").expect("the fixture parses");
        assert_eq!(SidebarCount::of(&snapshot), SidebarCount { chats: 0, channels: 0, teams: 0 });
    }

    #[test]
    fn one_of_a_kind_reads_in_the_singular() {
        let count = SidebarCount { chats: 1, channels: 0, teams: 1 };
        assert_eq!(
            SidebarCount::summary(Some(&count)),
            "1 conversation in the cached sidebar: 1 chat, 0 channels in 1 team"
        );
    }
}
