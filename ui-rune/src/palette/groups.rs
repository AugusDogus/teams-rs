//! Build the ordered result groups and their actions for the command palette.
use rune::Icon;
use teams_core::api::models::{MessageHit, Person};
use teams_model::ChatVm;

use super::{Action, Group, Item, Leading, SearchMode, shown};
use crate::icons;
use crate::state::{Pane, Teams};

impl Teams {
    /// What the palette lists for its mode and query: the groups in order,
    /// as T3 Code's command palette. Empty at the root: actions and the
    /// recent chats; typing searches actions, chats, people and messages,
    /// and a leading `>` keeps to actions.
    pub fn palette_groups(&self) -> Vec<Group> {
        let model = self.m.read();
        let p = &self.ui.palette;
        let raw = p.field.text.trim();
        let actions_only = raw.starts_with('>');
        let q = raw.trim_start_matches('>').trim().to_lowercase();
        let limit = if q.is_empty() { 12 } else { 8 };
        let chats_label = if q.is_empty() { "Recent chats" } else { "Chats" };
        let mut groups = Vec::new();
        match &p.mode {
            SearchMode::People | SearchMode::AddMember(_) | SearchMode::AddToCall | SearchMode::NewGroup => self.people_groups(&q, &mut groups),
            SearchMode::Status => {
                let current = model.people.mine.as_deref();
                let items = crate::menus::AVAILABILITIES
                    .iter()
                    .filter(|(_, label)| q.is_empty() || label.to_lowercase().contains(&q))
                    .map(|(key, label)| Item {
                        key: format!("sr-s-{key}"),
                        leading: Leading::Dot(key),
                        title: (*label).to_owned(),
                        named: false,
                        title_rest: None,
                        subtitle: (current == Some(*key)).then(|| "Current status".to_owned()),
                        trailing: None,
                        action: Action::SetStatus(key),
                    })
                    .collect();
                groups.push(Group { label: "Set status", items });
            }
            SearchMode::All => {
                // Fuzzy actions belong to the explicit command mode. A partial name in
                // ordinary search must not put an unrelated action ahead of a chat.
                let items: Vec<Item> = if actions_only && !q.is_empty() {
                    let mut ranked: Vec<_> = actions(self).into_iter().filter_map(|item| {
                        let found = anomaly_rune_ui::palette::rank(&q, &item.title, item.trailing.as_slice())?;
                        Some((std::cmp::Reverse(found.score), item))
                    }).collect();
                    ranked.sort_by_key(|(score, _)| *score);
                    ranked.into_iter().map(|(_, item)| item).collect()
                } else {
                    actions(self).into_iter().filter(|item| q.is_empty() || item.title.to_lowercase().contains(&q)).collect()
                };
                if !items.is_empty() {
                    groups.push(Group { label: "Actions", items });
                }
                if actions_only {
                    return groups;
                }
                let chats: Vec<Item> = self
                    .chats_matching(&q, limit)
                    .iter()
                    .map(|c| self.chat_item(c, Action::OpenChat { id: c.id.clone(), title: c.title.clone() }))
                    .collect();
                if !chats.is_empty() {
                    groups.push(Group { label: chats_label, items: chats });
                }
                let people = if q.is_empty() { Vec::new() } else { self.people_found(&q) };
                if !people.is_empty() {
                    groups.push(Group { label: "People", items: people.iter().map(|person| self.person_item(person, Action::OpenPerson(person.clone()))).collect() });
                }
                if !q.is_empty() && !p.hits.is_empty() {
                    groups.push(Group { label: "Messages", items: p.hits.iter().map(|hit| self.hit_item(hit)).collect() });
                }
            }
        }
        groups
    }

    /// People modes: a new group's making once two are picked (one would
    /// be a 1:1), then the recent 1:1 chats' people with an empty query,
    /// else the people found, the picked left out.
    fn people_groups(&self, q: &str, groups: &mut Vec<Group>) {
        let model = self.m.read();
        let p = &self.ui.palette;
        let mode = p.mode.clone();
        let action_for = move |person: Person| match &mode {
            SearchMode::AddMember(_) => Action::AddMember(person),
            SearchMode::AddToCall => Action::AddToCall(person),
            SearchMode::NewGroup => Action::PickForGroup(person),
            _ => Action::OpenPerson(person),
        };
        let mut picked: Vec<&str> = Vec::new();
        if p.mode == SearchMode::NewGroup {
            if p.group_draft.len() >= 2 {
                let streamer = model.prefs.streamer_mode;
                let names = p.group_draft.iter().map(|person| shown(streamer, &person.display_name)).collect::<Vec<_>>().join(", ");
                let mut items = Vec::new();
                // The group these people already share comes first; a new
                // one anyway is the next row down.
                let existing = self.existing_group_of(&p.group_draft);
                if let Some((id, title)) = existing.clone() {
                    items.push(Item {
                        key: "new-group-open".to_owned(),
                        leading: Leading::Badge(&icons::MESSAGE_SQUARE),
                        title: format!("Open the group with {names}"),
                        named: false,
                        title_rest: None,
                        subtitle: Some("You already share a group with them".to_owned()),
                        trailing: None,
                        action: Action::OpenChat { id, title },
                    });
                }
                items.push(Item {
                    key: "new-group-create".to_owned(),
                    leading: Leading::Badge(&icons::USERS),
                    title: if existing.is_some() { format!("Start a new group with {names} anyway") } else { format!("New group with {names}") },
                    named: false,
                    title_rest: None,
                    subtitle: Some(format!("{} people and you; made when you send the first message", p.group_draft.len())),
                    trailing: None,
                    action: Action::CreateGroup,
                });
                groups.push(Group { label: "New group", items });
            }
            picked = p.group_draft.iter().map(|person| person.object_id.as_str()).chain(std::iter::once(model.me.id.as_str())).collect();
        }
        if q.is_empty() {
            // The people of the recent 1:1 chats, newest first.
            let mut seen: Vec<&str> = Vec::new();
            let items = self
                .m.read()
                .sidebar
                .recent
                .iter()
                .filter_map(|c| c.user_id.as_deref().map(|uid| (uid, c)))
                .filter(|(uid, _)| {
                    let new = !picked.contains(uid) && !seen.contains(uid);
                    seen.push(*uid);
                    new
                })
                .take(12)
                .map(|(uid, c)| Item {
                    key: format!("sr-p-{uid}"),
                    leading: Leading::Person { id: uid.to_owned(), name: c.title.clone() },
                    title: c.title.clone(),
                    named: true,
                    title_rest: None,
                    subtitle: Some(crate::people::label(model.people.of(uid)).to_owned()),
                    trailing: c.last_time.as_deref().and_then(teams_model::vm::rel_time),
                    action: action_for(Person { object_id: uid.to_owned(), display_name: c.title.clone(), email: None }),
                })
                .collect();
            groups.push(Group { label: "Recent people", items });
        } else {
            let items = self.people_found(q).iter().filter(|person| !picked.contains(&person.object_id.as_str())).map(|person| self.person_item(person, action_for(person.clone()))).collect();
            groups.push(Group { label: "People", items });
        }
    }

    /// Chats and channels whose title has `q` (all of the recent ones when
    /// it is empty), newest first, without repeats.
    pub(crate) fn chats_matching(&self, q: &str, limit: usize) -> Vec<ChatVm> {
        let m = self.m.read();
        let sidebar = &m.sidebar;
        let mut seen: Vec<&str> = Vec::new();
        sidebar
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(sidebar.recent.iter())
            .chain(sidebar.teams.iter().flat_map(|t| t.channels.iter()))
            .filter(|c| q.is_empty() || c.title.to_lowercase().contains(q))
            .filter(|c| {
                let new = !seen.contains(&c.id.as_str());
                seen.push(&c.id);
                new
            })
            .take(limit)
            .cloned()
            .collect()
    }

    fn chat_item(&self, c: &ChatVm, action: Action) -> Item {
        Item {
            key: format!("sr-c-{}", c.id),
            leading: Leading::Chat(c.id.clone()),
            title: c.title.clone(),
            named: true,
            title_rest: None,
            subtitle: self.chat_description(c),
            trailing: c.last_time.as_deref().and_then(teams_model::vm::rel_time),
            action,
        }
    }

    /// A chat's second line: what kind of place it is, its team's and its
    /// members' names scrambled in streamer mode.
    pub(crate) fn chat_description(&self, c: &ChatVm) -> Option<String> {
        let streamer = self.m.read().prefs.streamer_mode;
        let mut parts: Vec<String> = Vec::new();
        if let Some(team) = self.m.read().sidebar.teams.iter().find(|t| t.channels.iter().any(|ch| ch.id == c.id)) {
            parts.push(format!("Channel in {}", shown(streamer, &team.name)));
        } else if c.is_meeting() {
            parts.push("Meeting chat".to_owned());
        } else if let Some(uid) = &c.user_id {
            if let Some(availability) = self.m.read().people.of(uid) {
                parts.push(crate::people::label(Some(availability)).to_owned());
            }
        } else if c.bot_mri.is_some() {
            parts.push("Bot".to_owned());
        } else if !c.members_label.is_empty() && c.titled {
            parts.push(c.members_label.split(", ").map(|n| shown(streamer, n)).collect::<Vec<_>>().join(", "));
        } else {
            parts.push(format!("Group · {} members", c.member_ids.len() + 1));
        }
        if self.open_id(Pane::Main).as_deref() == Some(c.id.as_str()) {
            parts.push("Current chat".to_owned());
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    fn hit_item(&self, hit: &MessageHit) -> Item {
        let model = self.m.read();
        let chat_title = model.sidebar.title_of(&hit.conversation_id).map(str::to_owned).unwrap_or_else(|| hit.to.clone());
        let subtitle = (!model.prefs.streamer_mode).then(|| {
            teams_core::util::html_to_text(&hit.preview).replace('\n', " ").chars().take(120).collect()
        });
        let sender = if hit.sender.is_empty() { "Message".to_owned() } else { hit.sender.clone() };
        let to = if hit.conversation_id.ends_with("@unq.gbl.spaces") { "to" } else { "in" };
        Item {
            key: format!("sr-m-{}-{}", hit.conversation_id, hit.message_id),
            leading: Leading::Person { id: hit.sender_id.clone().unwrap_or_else(|| sender.clone()), name: sender.clone() },
            title_rest: (!chat_title.is_empty() && chat_title != sender).then(|| format!("{to} {chat_title}")),
            title: sender,
            named: true,
            subtitle,
            trailing: hit.time.as_deref().and_then(teams_model::vm::rel_time),
            action: Action::OpenMessage { conv: hit.conversation_id.clone(), msg_id: hit.message_id.clone(), root: hit.parent_id.clone(), title: chat_title },
        }
    }

    /// The unnamed group of exactly `people` and me, if one is listed.
    pub fn existing_group_of(&self, people: &[Person]) -> Option<(String, String)> {
        let sidebar = &self.m.read().sidebar;
        sidebar
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(sidebar.recent.iter())
            .find(|c| {
                c.user_id.is_none()
                    && !c.id.starts_with(teams_model::send::DRAFT_PREFIX)
                    && !c.titled
                    && !c.is_meeting()
                    && c.member_ids.len() == people.len()
                    && c.member_ids.iter().all(|id| people.iter().any(|p| p.object_id == *id))
            })
            .map(|c| (c.id.clone(), c.title.clone()))
    }
}

/// The root's actions, with their shortcuts.
fn actions(s: &Teams) -> Vec<Item> {
    let theme = if crate::look::Look::current().dark { "Switch to the light theme" } else { "Switch to the dark theme" };
    let list: [(&str, &str, &'static Icon, Action); 8] = [
        ("pal-act-new", "New chat", &icons::SQUARE_PEN, Action::Submenu(SearchMode::People)),
        ("pal-act-new-group", "New group", &icons::USERS, Action::Submenu(SearchMode::NewGroup)),
        ("pal-act-calendar", "Calendar", &icons::component::CALENDAR, Action::Calendar),
        ("pal-act-activity", "Activity", &icons::component::BELL, Action::Activity),
        ("pal-act-meeting", "New meeting", &icons::MEETING, Action::NewMeeting),
        ("pal-act-status", "Set status…", &icons::CLOCK, Action::Submenu(SearchMode::Status)),
        ("pal-act-theme", theme, &icons::APPEARANCE, Action::ToggleTheme),
        ("pal-act-settings", "Open settings", &icons::component::SETTINGS, Action::Settings),
    ];
    let mut out: Vec<Item> = list
        .into_iter()
        .map(|(key, title, glyph, action)| Item {
            key: key.to_owned(),
            leading: Leading::Glyph(glyph),
            title: title.to_owned(),
            named: false,
            title_rest: None,
            subtitle: None,
            trailing: action.shortcut().and_then(|command| s.shortcut_label(command)),
            action,
        })
        .collect();
    let model = s.m.read();
    let streamer = model.prefs.streamer_mode;
    for (ix, acct) in model.accounts.entries.iter().enumerate() {
        if ix == model.accounts.active {
            continue;
        }
        let org = shown(streamer, &acct.org);
        let subtitle = (!acct.email.is_empty()).then(|| shown(streamer, &acct.email));
        let trailing = (acct.unread > 0).then(|| format!("{} unread", acct.unread));
        out.push(Item {
            key: format!("pal-act-acct-{}", acct.id),
            leading: Leading::Glyph(&icons::USERS),
            title: format!("Switch account: {org}"),
            named: false,
            title_rest: None,
            subtitle,
            trailing,
            action: Action::SwitchAccount(acct.id.clone()),
        });
    }
    if !model.accounts.entries.is_empty() {
        out.push(Item {
            key: "pal-act-manage-accounts".to_owned(),
            leading: Leading::Glyph(&icons::USER_COG),
            title: "Manage accounts".to_owned(),
            named: false,
            title_rest: None,
            subtitle: None,
            trailing: None,
            action: Action::ManageAccounts,
        });
    }
    out
}
