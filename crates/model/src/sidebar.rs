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
        let trimmed = self.filter.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let q = trimmed.to_lowercase();
        let ascii = q.is_ascii();
        let mut seen: HashSet<&str> = HashSet::new();
        self.folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            .filter(|c| contains_case_insensitive(&c.title, &q, ascii))
            .filter(|c| seen.insert(c.id.as_str()))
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
            if !c.muted && muted(&c.id) {
                c.muted = true;
            }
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
        let recent_expanded = self.is_expanded("__recent");
        let recent_shown = self.recent.len().min(self.recent_shown);
        let remaining = self.recent.len().saturating_sub(self.recent_shown);
        let teams_expanded = !self.teams.is_empty() && self.expanded_or("__teams", true);

        let mut cap = 1 + usize::from(!self.teams.is_empty());
        for f in self.folders {
            cap += 1;
            if self.is_expanded(&f.id) {
                cap += f.chats.len();
            }
        }
        if recent_expanded {
            cap += recent_shown + usize::from(remaining > 0);
        }
        if teams_expanded {
            for t in self.teams {
                cap += 1;
                if self.expanded_or(&t.id, false) {
                    cap += t.channels.len();
                }
            }
        }
        let mut rows = Vec::with_capacity(cap);

        for f in self.folders {
            let expanded = self.is_expanded(&f.id);
            rows.push(SideRow::Section {
                key: f.id.clone(),
                label: f.name.clone(),
                expanded,
            });
            if expanded {
                rows.extend(f.chats.iter().cloned().map(SideRow::Conv));
            }
        }
        rows.push(SideRow::Section {
            key: "__recent".into(),
            label: "Other chats".into(),
            expanded: recent_expanded,
        });
        if recent_expanded {
            rows.extend(
                self.recent
                    .iter()
                    .take(self.recent_shown)
                    .cloned()
                    .map(SideRow::Conv),
            );
            if remaining > 0 {
                rows.push(SideRow::ShowMore { remaining });
            }
        }

        if !self.teams.is_empty() {
            rows.push(SideRow::Section {
                key: "__teams".into(),
                label: "Teams and channels".into(),
                expanded: teams_expanded,
            });
            if teams_expanded {
                for t in self.teams {
                    let expanded = self.expanded_or(&t.id, false);
                    let is_team_muted = team_muted(&t.id);
                    if expanded {
                        let team_ix = rows.len();
                        rows.push(SideRow::Team {
                            id: t.id.clone(),
                            name: t.name.clone(),
                            expanded: true,
                            unread: false,
                            muted: is_team_muted,
                        });
                        let mut any_unread = false;
                        for c in &t.channels {
                            let c = with_local_mute(c.clone());
                            any_unread |= c.unread && !c.muted;
                            rows.push(SideRow::Channel(c));
                        }
                        if any_unread {
                            if let SideRow::Team { unread, .. } = &mut rows[team_ix] {
                                *unread = true;
                            }
                        }
                    } else {
                        let unread = t.channels.iter().any(|c| c.unread && !c.muted && !muted(&c.id));
                        rows.push(SideRow::Team {
                            id: t.id.clone(),
                            name: t.name.clone(),
                            expanded: false,
                            unread,
                            muted: is_team_muted,
                        });
                    }
                }
            }
        }
        rows
    }
}

/// Case-insensitive substring check against an already-lowercased needle,
/// avoiding per-title heap allocations for the common ASCII case while
/// preserving full Unicode case folding otherwise.
fn contains_case_insensitive(haystack: &str, needle_lower: &str, needle_is_ascii: bool) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_is_ascii && haystack.is_ascii() {
        let needle = needle_lower.as_bytes();
        haystack.len() >= needle.len()
            && haystack
                .as_bytes()
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle))
    } else {
        haystack.to_lowercase().contains(needle_lower)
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
            .filter(|c| c.unread && !c.muted && seen.insert(c.id.as_str()) && !muted(&c.id))
            .collect();
        chats.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        chats
    }

    /// Whether any shown chat or channel is unread and not muted. Equivalent
    /// to `!unread_chats(...).is_empty()`, without deduplicating, allocating,
    /// sorting, or scanning muted teams' channels.
    pub fn has_unread_chat(
        &self,
        chat_muted: &dyn Fn(&str) -> bool,
        channel_muted: &dyn Fn(&str) -> bool,
        team_muted: &dyn Fn(&str) -> bool,
    ) -> bool {
        self.folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter().take(self.recent_shown))
            .any(|c| c.unread && !c.muted && !chat_muted(&c.id))
            || self.teams.iter().any(|t| {
                !team_muted(&t.id)
                    && t.channels
                        .iter()
                        .any(|c| c.unread && !c.muted && !channel_muted(&c.id))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn chat(id: &str, unread: bool, muted: bool, last: &str) -> ChatVm {
        let json = serde_json::json!({
            "id": id, "title": id, "preview": "", "unread": unread, "user_id": null, "member_ids": [],
            "muted": muted, "last_time": last,
        });
        serde_json::from_value(json).unwrap_or_else(|e| panic!("a fixture chat: {e}"))
    }

    fn titled(id: &str, title: &str) -> ChatVm {
        let mut c = chat(id, false, false, "2026-01-01");
        c.title = title.into();
        c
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

    #[test]
    fn collapsed_teams_skip_read_channel_mute_checks_and_expanded_teams_apply_local_mutes() {
        let teams = vec![
            TeamVm {
                id: "t-collapsed".into(),
                name: "Platform".into(),
                channels: vec![
                    chat("ch-read@thread.tacv2", false, false, "2026-01-01"),
                    chat("ch-muted-srv@thread.tacv2", true, true, "2026-01-02"),
                    chat("ch-unread@thread.tacv2", true, false, "2026-01-03"),
                    chat("ch-after@thread.tacv2", true, false, "2026-01-04"),
                ],
            },
            TeamVm {
                id: "t-open".into(),
                name: "Larkspur Ops".into(),
                channels: vec![
                    chat("ch-local-mute@thread.tacv2", true, false, "2026-01-05"),
                    chat("ch-live@thread.tacv2", true, false, "2026-01-06"),
                ],
            },
        ];
        let mut expanded = HashMap::new();
        expanded.insert("t-open".into(), true);
        let tree = SidebarTree { folders: &[], recent: &[], teams: &teams, expanded: &expanded, recent_shown: 20, filter: "" };
        let mute_calls = Cell::new(0usize);
        let rows = tree.rows(
            &|id| {
                mute_calls.set(mute_calls.get() + 1);
                id == "ch-local-mute@thread.tacv2"
            },
            &|tid| tid == "t-collapsed",
        );
        // Collapsed team stops at ch-unread without touching ch-read, ch-muted-srv, or ch-after.
        // Expanded team checks both non-service-muted channels.
        assert_eq!(mute_calls.get(), 3);
        assert!(matches!(&rows[2], SideRow::Team { id, expanded: false, unread: true, muted: true, .. } if id == "t-collapsed"));
        assert!(matches!(&rows[3], SideRow::Team { id, expanded: true, unread: true, muted: false, .. } if id == "t-open"));
        assert!(matches!(&rows[4], SideRow::Channel(c) if c.id == "ch-local-mute@thread.tacv2" && c.muted));
        assert!(matches!(&rows[5], SideRow::Channel(c) if c.id == "ch-live@thread.tacv2" && !c.muted));
        assert_eq!(rows.len(), 6);
    }

    #[test]
    fn matches_preserves_order_dedup_limit_and_case_folding_for_ascii_and_unicode() {
        let folders = vec![FolderVm {
            id: "f1".into(),
            name: "Pinned".into(),
            chats: vec![titled("c1", "Clara Whitmore"), titled("c2", "Café Larkspur")],
        }];
        let mut recent = vec![titled("c1", "Clara Whitmore")];
        for i in 0..50 {
            recent.push(titled(&format!("r{i}"), &format!("Larkspur Thread {i}")));
        }
        let teams = vec![TeamVm {
            id: "t1".into(),
            name: "Design".into(),
            channels: vec![titled("ch1@thread.tacv2", "LARKSPUR General"), titled("ch2@thread.tacv2", "İstanbul Desk")],
        }];
        let expanded = HashMap::new();

        let ascii_tree = SidebarTree { folders: &folders, recent: &recent, teams: &teams, expanded: &expanded, recent_shown: 5, filter: "  larkspur  " };
        let found = ascii_tree.matches();
        assert_eq!(found.len(), 40);
        assert_eq!(found[0].id, "c2");
        assert_eq!(found[1].id, "r0");

        let dedup_tree = SidebarTree { folders: &folders, recent: &recent, teams: &teams, expanded: &expanded, recent_shown: 5, filter: "CLARA" };
        let ids: Vec<_> = dedup_tree.matches().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["c1"]);

        let unicode_tree = SidebarTree { folders: &folders, recent: &recent, teams: &teams, expanded: &expanded, recent_shown: 5, filter: "CAFÉ" };
        let ids: Vec<_> = unicode_tree.matches().into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["c2"]);

        let dotted_i_tree = SidebarTree { folders: &folders, recent: &recent, teams: &teams, expanded: &expanded, recent_shown: 5, filter: "i" };
        assert!(dotted_i_tree.matches().iter().any(|c| c.id == "ch2@thread.tacv2"));
    }

    #[test]
    fn has_unread_chat_matches_unread_chats_non_emptiness() {
        let folders = vec![FolderVm { id: "f1".into(), name: "Mine".into(), chats: vec![chat("c-muted", true, false, "2026-01-02")] }];
        let recent = vec![chat("c-read", false, false, "2026-01-03"), chat("c-past-cutoff", true, false, "2026-01-01")];
        let teams = vec![
            TeamVm { id: "t-muted".into(), name: "Quiet".into(), channels: vec![chat("ch-in-muted", true, false, "2026-01-04")] },
            TeamVm { id: "t-live".into(), name: "Active".into(), channels: vec![chat("ch-live", true, false, "2026-01-05")] },
        ];
        let expanded = HashMap::new();
        let tree = SidebarTree { folders: &folders, recent: &recent, teams: &teams, expanded: &expanded, recent_shown: 1, filter: "" };

        assert!(tree.has_unread_chat(&|id| id == "c-muted", &|_| false, &|tid| tid == "t-muted"));
        assert!(!tree.has_unread_chat(&|id| id == "c-muted", &|id| id == "ch-live", &|tid| tid == "t-muted"));
        assert!(!tree.has_unread_chat(&|id| id == "c-muted", &|_| false, &|_| true));
    }
}
