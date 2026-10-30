//! The sidebar's chat tree flattened into the rows its virtualized list
//! draws, and the chats its filter field matches.

use std::collections::{HashMap, HashSet};

use crate::{is_channel, ChatVm, FolderVm, SideRow, TeamVm};

/// What the sidebar's rows are made from: the chat tree, which of its
/// sections and teams are open, how much of Recent is shown, and the
/// filter field's text.
pub struct SidebarTree<'a> {
    pub folders: &'a [FolderVm],
    pub recent: &'a [ChatVm],
    pub teams: &'a [TeamVm],
    /// Open or closed, by section key or team id; a key not here is the
    /// row's default.
    pub expanded: &'a HashMap<String, bool>,
    /// How many of Recent's chats are shown before "Show more".
    pub recent_shown: usize,
    pub filter: &'a str,
}

impl SidebarTree<'_> {
    fn is_expanded(&self, key: &str) -> bool {
        self.expanded.get(key).copied().unwrap_or(true)
    }

    fn expanded_or(&self, key: &str, default: bool) -> bool {
        self.expanded.get(key).copied().unwrap_or(default)
    }

    fn filter_active(&self) -> bool {
        !self.filter.trim().is_empty()
    }

    /// Chats and channels whose title has the sidebar field's text, chats
    /// first, for the list while filtering and for the keyboard.
    pub fn matches(&self) -> Vec<ChatVm> {
        let q = self.filter.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut seen: HashSet<String> = HashSet::new();
        self.folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            .filter(|c| c.title.to_lowercase().contains(&q))
            .filter(|c| seen.insert(c.id.clone()))
            .take(40)
            .cloned()
            .collect()
    }

    /// Flatten the chat sidebar tree into virtualizable rows. `muted` is a
    /// mute set on this computer for a channel (its own or its team's),
    /// `team_muted` one for a team: the service knows neither.
    pub fn rows(&self, muted: &dyn Fn(&str) -> bool, team_muted: &dyn Fn(&str) -> bool) -> Vec<SideRow> {
        // A channel's row with a mute set here (its own or its team's)
        // shown as the service's would be.
        let with_local_mute = |mut c: ChatVm| {
            c.muted = c.muted || muted(&c.id);
            c
        };
        if self.filter_active() {
            // Filtering: just the matches, channels marked as such.
            return self
                .matches()
                .into_iter()
                .map(|c| if is_channel(&c.id) { SideRow::Channel(with_local_mute(c)) } else { SideRow::Conv(c) })
                .collect();
        }
        let mut rows = Vec::new();

        for f in self.folders {
            rows.push(SideRow::Section {
                key: f.id.clone(),
                label: f.name.clone(),
                expanded: self.is_expanded(&f.id),
            });
            if self.is_expanded(&f.id) {
                rows.extend(f.chats.iter().cloned().map(SideRow::Conv));
            }
        }
        rows.push(SideRow::Section {
            key: "__recent".into(),
            label: "Other chats".into(),
            expanded: self.is_expanded("__recent"),
        });
        if self.is_expanded("__recent") {
            rows.extend(
                self.recent
                    .iter()
                    .take(self.recent_shown)
                    .cloned()
                    .map(SideRow::Conv),
            );
            let remaining = self.recent.len().saturating_sub(self.recent_shown);
            if remaining > 0 {
                rows.push(SideRow::ShowMore { remaining });
            }
        }

        if !self.teams.is_empty() {
            rows.push(SideRow::Section {
                key: "__teams".into(),
                label: "Teams and channels".into(),
                expanded: self.expanded_or("__teams", true),
            });
            if self.expanded_or("__teams", true) {
                for t in self.teams {
                    let channels: Vec<ChatVm> = t.channels.iter().cloned().map(with_local_mute).collect();
                    rows.push(SideRow::Team {
                        id: t.id.clone(),
                        name: t.name.clone(),
                        expanded: self.expanded_or(&t.id, false),
                        unread: channels.iter().any(|c| c.unread && !c.muted),
                        muted: team_muted(&t.id),
                    });
                    if self.expanded_or(&t.id, false) {
                        rows.extend(channels.into_iter().map(SideRow::Channel));
                    }
                }
            }
        }
        rows
    }
}

impl<'a> SidebarTree<'a> {
    /// The unread chats the launcher's badge and the bell's dot count,
    /// newest first: the unread chats the sidebar shows (a new message
    /// lifts an old chat into the shown part of Recent, so nothing that
    /// matters is missed, while years-old meeting chats nobody opened
    /// don't add up to a number) and its unread channels, each once,
    /// leaving out what the service mutes or `muted` (a mute set on this
    /// computer) does. What the Activity view's Unread tab lists.
    pub fn unread_chats(&self, muted: &dyn Fn(&str) -> bool) -> Vec<&'a ChatVm> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut chats: Vec<&'a ChatVm> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter().take(self.recent_shown))
            .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            .filter(|c| c.unread && !c.muted && !muted(&c.id) && seen.insert(c.id.as_str()))
            .collect();
        chats.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        chats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, unread: bool, muted: bool, last: &str) -> ChatVm {
        let json = serde_json::json!({
            "id": id, "title": id, "preview": "", "unread": unread, "user_id": null, "member_ids": [],
            "muted": muted, "last_time": last,
        });
        serde_json::from_value(json).unwrap_or_else(|e| panic!("a fixture chat: {e}"))
    }

    #[test]
    fn the_unread_chats_are_the_shown_ones_once_each_newest_first_without_the_muted() {
        let folders = vec![FolderVm { id: "u1".into(), name: "Mine".into(), chats: vec![chat("a", true, false, "2026-01-02"), chat("m", true, true, "2026-01-09")] }];
        // a again in Recent, and one past the shown part.
        let recent = vec![chat("a", true, false, "2026-01-02"), chat("b", true, false, "2026-01-05"), chat("old", true, false, "2025-01-01")];
        let teams = vec![TeamVm { id: "t".into(), name: "Team".into(), channels: vec![chat("ch", true, false, "2026-01-03"), chat("here", true, false, "2026-01-04")] }];
        let expanded = HashMap::new();
        let tree = SidebarTree { folders: &folders, recent: &recent, teams: &teams, expanded: &expanded, recent_shown: 2, filter: "" };
        let ids: Vec<&str> = tree.unread_chats(&|id| id == "here").into_iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["b", "ch", "a"]);
    }
}
