use super::*;
use crate::util::term_spans;
use gpui::{HighlightStyle, StyledText};

impl AppRoot {
    pub(in crate::ui) fn open_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_scroll.set_offset(gpui::Point::default());
        self.search_mode = SearchMode::All;
        self.search_focus_pending = true;
        cx.notify();
    }

    /// The "New chat" flow: the same overlay narrowed to people.
    pub(in crate::ui) fn open_new_chat(&mut self, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_mode = SearchMode::People;
        self.search_focus_pending = true;
        cx.notify();
    }

    pub(super) fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = false;
        // Focus was on the palette's field; hand it back so the next
        // shortcut lands (the composer in a chat, else the window itself).
        chat!(self).composer_focus_pending = true;
        self.search_mode = SearchMode::All;
        self.search_query.clear();
        self.search_clear_pending = true;
        self.search_in_flight = 0;
        self.people_results.clear();
        self.message_hits.clear();
        cx.notify();
    }

    pub(super) fn run_people_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_query.trim().to_string();
        if q.len() < 2 {
            self.search_in_flight = 0;
            return;
        }
        self.search_in_flight = 2;
        let client = self.client.clone();
        let asked = q.clone();
        let q2 = q.clone();
        self.spawn_api(
            cx,
            // The picker's own search, whose results are accounts a chat
            // can take; an address it doesn't know is looked up as one.
            // An address is also asked of the organisation it belongs to:
            // where the tenant has a guest for it, the search knows the
            // guest alone, and the person is at their own account.
            async move {
                let mut people = client.search_users(&q).await?;
                if !q.contains('@') {
                    return Ok((people, Vec::new()));
                }
                if people.is_empty() {
                    people = client.accounts_by_email(std::slice::from_ref(&q)).await?;
                }
                let outside = client.federated_by_email(std::slice::from_ref(&q)).await.unwrap_or_else(|e| {
                    log::warn!("looking an address up at its own organisation failed: {e:#}");
                    Vec::new()
                });
                Ok((people, outside))
            },
            // A reply to an earlier, shorter query can land after the
            // current one's: only the current query's results are shown.
            move |this, result: anyhow::Result<(Vec<Person>, Vec<(String, crate::api::models::Profile)>)>, cx| {
                if this.search_query.trim() != asked {
                    return;
                }
                this.search_in_flight = this.search_in_flight.saturating_sub(1);
                if let Ok((mut people, outside)) = result {
                    // Their own account heads the list, said to be whose
                    // it is by the directory's record of it.
                    for (id, profile) in outside.into_iter().rev() {
                        people.retain(|p| p.object_id != id);
                        people.insert(0, Person { object_id: id.clone(), display_name: profile.name.clone(), email: profile.email.clone() });
                        this.names.entry(id.clone()).or_insert_with(|| profile.name.clone());
                        this.directory.insert(id, profile);
                    }
                    this.people_results = people;
                }
                cx.notify();
            },
        );
        let client = self.client.clone();
        let asked = q2.clone();
        self.spawn_api(
            cx,
            async move { client.search_messages(&q2).await },
            move |this, result, cx| {
                if this.search_query.trim() != asked {
                    return;
                }
                this.search_in_flight = this.search_in_flight.saturating_sub(1);
                if let Ok(hits) = result {
                    this.message_hits = hits;
                }
                cx.notify();
            },
        );
    }

    /// What the palette lists as people for `q` (lowercased): the search's
    /// answers, then the people of other organisations already in a chat
    /// here whose name or address has every word of it. The search knows
    /// the tenant's own accounts alone, so someone outside it could not be
    /// found by name, only by the chats they were in (2026-12-01). Only
    /// accounts the directory has answered for this session are listed: a
    /// chat's partner whose account is gone is not offered again.
    fn people_found(&self, q: &str) -> Vec<Person> {
        let mut people = self.people_results.clone();
        let known = outside_people_matching(&self.directory, q, |id| id == self.my_id || people.iter().any(|p| p.object_id == id));
        people.extend(known);
        people
    }

    /// The line under a person in the palette: their address, and for
    /// someone of another organisation its name, which is what tells their
    /// own account from a guest of the same name here.
    fn person_subtitle(&self, p: &Person) -> Option<String> {
        let known = self.directory.get(&p.object_id);
        let email = p.email.clone().or_else(|| known.and_then(|k| k.email.clone()));
        let organisation = known.and_then(|k| k.organisation.clone());
        let parts: Vec<String> = email.into_iter().chain(organisation).collect();
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// Open (or start) a 1:1 chat with a person by their object id.
    pub(super) fn open_person_chat(&mut self, person: &Person, cx: &mut Context<Self>) {
        let id = one_on_one_thread_id(&self.my_id, &person.object_id);
        // Ensure we have their avatar and a stable color for the new row.
        if self.avatars_requested.insert(person.object_id.clone()) {
            let client = self.client.clone();
            let uid = person.object_id.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_avatar(&uid).await },
                {
                    let uid = person.object_id.clone();
                    move |this, result, cx| {
                        if let Ok(Some(bytes)) = result {
                            let fmt = guess_image_format(&bytes);
                            Arc::make_mut(&mut this.avatars)
                                .insert(uid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                            cx.notify();
                        }
                    }
                },
            );
        }
        self.close_search(cx);
        self.select_conversation(id, person.display_name.clone(), cx);
    }

    /// Waku-style search / new-chat command palette overlay.
    /// Change what the palette is for, from the root or back to it, and
    /// start with an empty field.
    pub(super) fn enter_search_mode(&mut self, mode: SearchMode, window: &mut Window, cx: &mut Context<Self>) {
        self.search_mode = mode;
        self.group_draft.clear();
        self.search.update(cx, |state, cx| state.set_value("", window, cx));
        self.search_query.clear();
        self.people_results.clear();
        self.message_hits.clear();
        self.search_ix = 0;
        self.search_focus_pending = true;
        cx.notify();
    }

    /// What the palette lists for its mode and query: the groups in order,
    /// like T3 Code's command palette. Empty at the root: actions and the
    /// recent chats; typing searches actions, chats, people and messages,
    /// and a leading `>` keeps to actions.
    fn palette_groups(&self, cx: &mut Context<Self>) -> Vec<PaletteGroup> {
        let t = Theme::current(cx);
        let raw = self.search_query.trim();
        let actions_only = raw.starts_with('>');
        let q = raw.trim_start_matches('>').trim().to_lowercase();
        let mut groups: Vec<PaletteGroup> = Vec::new();
        let chat_item = |this: &Self, c: &ChatVm, action: PaletteAction| PaletteItem {
            id: SharedString::from(format!("sr-c-{}", c.id)),
            leading: this.look().chat_avatar_el(c, 26.),
            title: this.chat_title_el(c),
            subtitle: this.chat_description(c),
            trailing: c.last_time.as_deref().and_then(rel_time),
            action,
        };
        match &self.search_mode {
            SearchMode::People | SearchMode::AddMember(_) | SearchMode::AddToCall | SearchMode::NewGroup => {
                let mode = self.search_mode.clone();
                let action_for = move |p: Person| match mode {
                    SearchMode::AddMember(_) => PaletteAction::AddMember(p),
                    SearchMode::AddToCall => PaletteAction::AddToCall(p),
                    SearchMode::NewGroup => PaletteAction::PickForGroup(p),
                    _ => PaletteAction::OpenPerson(p),
                };
                // A new group: the making of it heads the list once two
                // are picked (one would be a 1:1); the picked are left out
                // of the people below.
                let picked: HashSet<String> = if self.search_mode == SearchMode::NewGroup {
                    if self.group_draft.len() >= 2 {
                        let names = self.group_draft.iter().map(|p| p.display_name.as_str()).collect::<Vec<_>>().join(", ");
                        let badge = |glyph: &'static str| div().size(px(26.)).rounded_full().bg(t.accent).flex().items_center().justify_center().child(icon(glyph, 14., gpui::white())).into_any_element();
                        let mut items = Vec::new();
                        // The group these people already share comes first;
                        // a new one anyway is the next row down.
                        let existing = self.existing_group_of(&self.group_draft);
                        if let Some((id, title)) = existing.clone() {
                            items.push(PaletteItem {
                                id: SharedString::from("new-group-open"),
                                leading: badge("message-square"),
                                title: div().child(format!("Open the group with {names}")).into_any_element(),
                                subtitle: Some("You already share a group with them".into()),
                                trailing: None,
                                action: PaletteAction::OpenChat { id, title },
                            });
                        }
                        items.push(PaletteItem {
                            id: SharedString::from("new-group-create"),
                            leading: badge("users"),
                            title: div().child(if existing.is_some() { format!("Start a new group with {names} anyway") } else { format!("New group with {names}") }).into_any_element(),
                            subtitle: Some(format!("{} people and you; made when you send the first message", self.group_draft.len())),
                            trailing: None,
                            action: PaletteAction::CreateGroup,
                        });
                        groups.push(PaletteGroup { label: "New group", items });
                    }
                    self.group_draft.iter().map(|p| p.object_id.clone()).chain(std::iter::once(self.my_id.clone())).collect()
                } else {
                    HashSet::new()
                };
                if q.is_empty() {
                    // The people from the recent 1:1 chats, newest first.
                    let mut seen: HashSet<String> = HashSet::new();
                    let items: Vec<PaletteItem> = self
                        .recent
                        .iter()
                        .filter_map(|c| c.user_id.clone().map(|uid| (uid, c)))
                        .filter(|(uid, _)| !picked.contains(uid) && seen.insert(uid.clone()))
                        .take(12)
                        .map(|(uid, c)| {
                            let person = Person { object_id: uid.clone(), display_name: c.title.clone(), email: None };
                            PaletteItem {
                                id: SharedString::from(format!("sr-p-{uid}")),
                                leading: self.avatar_el(&self.shown_name(&c.title), &uid, Some(&uid), 26., cx),
                                title: self.name_el(&c.title),
                                subtitle: Some(availability_label(self.presence_by_id.get(&uid).map(String::as_str)).to_string()),
                                trailing: c.last_time.as_deref().and_then(rel_time),
                                action: action_for(person),
                            }
                        })
                        .collect();
                    groups.push(PaletteGroup { label: "Recent people", items });
                } else {
                    let items: Vec<PaletteItem> = self
                        .people_found(&q)
                        .iter()
                        .filter(|p| !picked.contains(&p.object_id))
                        .map(|p| PaletteItem {
                            id: SharedString::from(format!("sr-p-{}", p.object_id)),
                            leading: self.avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 26., cx),
                            title: self.name_el(&p.display_name),
                            subtitle: self.person_subtitle(p),
                            trailing: None,
                            action: action_for(p.clone()),
                        })
                        .collect();
                    groups.push(PaletteGroup { label: "People", items });
                }
            }
            SearchMode::Status => {
                let current = self.my_presence.as_ref().and_then(|p| p.availability.as_deref());
                let items: Vec<PaletteItem> = AVAILABILITIES
                    .iter()
                    .filter(|(_, label)| q.is_empty() || label.to_lowercase().contains(&q))
                    .map(|(key, label)| PaletteItem {
                        id: SharedString::from(format!("sr-s-{key}")),
                        leading: div()
                            .size(px(26.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(px(10.)).rounded_full().bg(presence_color(Some(key), &t)))
                            .into_any_element(),
                        title: (*label).into_any_element(),
                        subtitle: (current == Some(key)).then(|| "Current status".to_string()),
                        trailing: None,
                        action: PaletteAction::SetStatus(key),
                    })
                    .collect();
                groups.push(PaletteGroup { label: "Set status", items });
            }
            SearchMode::All => {
                use crate::ui::keymap::Command;
                let keys = |command: Command| self.prefs.keybindings.label(command);
                let theme_title = if self.dark { "Switch to the light theme" } else { "Switch to the dark theme" };
                let actions: [(&str, &str, AnyElement, Option<String>, PaletteAction); 8] = [
                    ("act-new", "New chat", icon("square-pen", 15., t.text_secondary).into_any_element(), keys(Command::ChatNew), PaletteAction::Submenu(SearchMode::People)),
                    ("act-new-group", "New group", icon("users", 15., t.text_secondary).into_any_element(), None, PaletteAction::Submenu(SearchMode::NewGroup)),
                    ("act-calendar", "Calendar", Icon::new(IconName::Calendar).size(px(15.)).text_color(t.text_secondary).into_any_element(), keys(Command::ViewCalendar), PaletteAction::Calendar),
                    ("act-activity", "Activity", Icon::new(IconName::Bell).size(px(15.)).text_color(t.text_secondary).into_any_element(), keys(Command::ViewActivity), PaletteAction::Activity),
                    ("act-meeting", "New meeting", icon("meeting", 15., t.text_secondary).into_any_element(), None, PaletteAction::NewMeeting),
                    ("act-status", "Set status…", icon("clock", 15., t.text_secondary).into_any_element(), None, PaletteAction::Submenu(SearchMode::Status)),
                    ("act-theme", theme_title, icon("appearance", 15., t.text_secondary).into_any_element(), None, PaletteAction::ToggleTheme),
                    ("act-settings", "Open settings", Icon::new(IconName::Settings).size(px(15.)).text_color(t.text_secondary).into_any_element(), keys(Command::SettingsOpen), PaletteAction::Settings),
                ];
                let items: Vec<PaletteItem> = actions
                    .into_iter()
                    .filter(|(_, title, _, _, _)| q.is_empty() || title.to_lowercase().contains(&q))
                    .map(|(id, title, glyph, shortcut, action)| PaletteItem {
                        id: SharedString::from(id),
                        leading: div().size(px(26.)).flex().items_center().justify_center().child(glyph).into_any_element(),
                        title: title.into_any_element(),
                        subtitle: None,
                        trailing: shortcut,
                        action,
                    })
                    .collect();
                if !items.is_empty() {
                    groups.push(PaletteGroup { label: "Actions", items });
                }
                if actions_only {
                    return groups;
                }
                let chats: Vec<PaletteItem> = self
                    .chats_matching(&q, if q.is_empty() { 12 } else { 8 })
                    .iter()
                    .map(|c| chat_item(self, c, PaletteAction::OpenChat { id: c.id.clone(), title: c.title.clone() }))
                    .collect();
                if !chats.is_empty() {
                    groups.push(PaletteGroup { label: if q.is_empty() { "Recent chats" } else { "Chats" }, items: chats });
                }
                let people = if q.is_empty() { Vec::new() } else { self.people_found(&q) };
                if !people.is_empty() {
                    let items: Vec<PaletteItem> = people
                        .iter()
                        .map(|p| PaletteItem {
                            id: SharedString::from(format!("sr-p-{}", p.object_id)),
                            leading: self.avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 26., cx),
                            title: self.name_el(&p.display_name),
                            subtitle: self.person_subtitle(p),
                            trailing: None,
                            action: PaletteAction::OpenPerson(p.clone()),
                        })
                        .collect();
                    groups.push(PaletteGroup { label: "People", items });
                }
                if !q.is_empty() && !self.message_hits.is_empty() {
                    let items: Vec<PaletteItem> = self
                        .message_hits
                        .iter()
                        .map(|hit| {
                            let preview = html_to_text(&hit.preview).replace('\n', " ");
                            let chat = self.find_chat(&hit.conversation_id);
                            let chat_title = chat.map(|c| c.title.clone()).unwrap_or_else(|| hit.to.clone());
                            let sender = if hit.sender.is_empty() { "Message".to_string() } else { hit.sender.clone() };
                            let mut title = h_flex().gap_1().child(self.name_el(&sender));
                            if !chat_title.is_empty() && chat_title != sender {
                                let to = if hit.conversation_id.ends_with("@unq.gbl.spaces") { "to" } else { "in" };
                                title = title.child(format!("{to} {chat_title}"));
                            }
                            let color_key = hit.sender_id.clone().unwrap_or_else(|| sender.clone());
                            PaletteItem {
                                id: SharedString::from(format!("sr-m-{}-{}", hit.conversation_id, hit.message_id)),
                                leading: self.avatar_el(&self.shown_name(&sender), &color_key, hit.sender_id.as_deref(), 26., cx),
                                title: title.into_any_element(),
                                subtitle: Some(preview.chars().take(120).collect()),
                                trailing: hit.time.as_deref().and_then(rel_time),
                                action: PaletteAction::OpenMessage {
                                    conv: hit.conversation_id.clone(),
                                    msg_id: hit.message_id.clone(),
                                    root: hit.parent_id.clone(),
                                    title: chat_title,
                                },
                            }
                        })
                        .collect();
                    groups.push(PaletteGroup { label: "Messages", items });
                }
            }
        }
        groups
    }

    /// Chats and channels whose title has `q` (all of the recent ones when
    /// it is empty), newest first, without repeats.
    pub(super) fn chats_matching(&self, q: &str, limit: usize) -> Vec<ChatVm> {
        let mut seen: HashSet<String> = HashSet::new();
        self.folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|tm| tm.channels.iter()))
            .filter(|c| q.is_empty() || c.title.to_lowercase().contains(q))
            .filter(|c| seen.insert(c.id.clone()))
            .take(limit)
            .cloned()
            .collect()
    }

    /// A chat's second line in the palette: what kind of place it is.
    pub(super) fn chat_description(&self, c: &ChatVm) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(team) = self.teams.iter().find(|t| t.channels.iter().any(|ch| ch.id == c.id)) {
            parts.push(format!("Channel in {}", team.name));
        } else if c.is_meeting() {
            parts.push("Meeting chat".into());
        } else if c.user_id.is_some() {
            if let Some(a) = c.user_id.as_ref().and_then(|uid| self.presence_by_id.get(uid)) {
                parts.push(availability_label(Some(a)).to_string());
            }
        } else if !c.members_label.is_empty() && c.titled {
            parts.push(c.members_label.clone());
        } else {
            parts.push(format!("Group · {} members", c.member_ids.len() + 1));
        }
        if chat!(self).selected.as_deref() == Some(c.id.as_str()) {
            parts.push("Current chat".into());
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    pub(super) fn palette_item_count(&self, cx: &mut Context<Self>) -> usize {
        self.palette_groups(cx).iter().map(|g| g.items.len()).sum()
    }

    /// Keep the highlighted row in view after the arrow keys move it: the
    /// results column scrolls the least it can to show the row, and,
    /// stepping up onto a group's first row, the group's label above it.
    pub(super) fn follow_palette_selection(&mut self, up: bool, cx: &mut Context<Self>) {
        let groups = self.palette_groups(cx);
        let total: usize = groups.iter().map(|g| g.items.len()).sum();
        let highlighted = self.search_ix.min(total.saturating_sub(1));
        // The column's children are each group's label and then its rows.
        let mut child_ix = 0;
        let mut flat = 0;
        for g in groups.iter().filter(|g| !g.items.is_empty()) {
            if highlighted < flat + g.items.len() {
                let within = highlighted - flat;
                let target = if within == 0 && up { child_ix } else { child_ix + 1 + within };
                if target == 0 {
                    // The first label, and the padding above it.
                    self.search_scroll.set_offset(gpui::Point::default());
                } else {
                    self.search_scroll.scroll_to_item(target);
                }
                return;
            }
            flat += g.items.len();
            child_ix += 1 + g.items.len();
        }
    }

    pub(super) fn run_highlighted_palette_item(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let action = self
            .palette_groups(cx)
            .into_iter()
            .flat_map(|g| g.items)
            .nth(self.search_ix)
            .map(|item| item.action);
        if let Some(action) = action {
            self.run_palette_action(action, window, cx);
        }
    }

    fn run_palette_action(&mut self, action: PaletteAction, window: &mut Window, cx: &mut Context<Self>) {
        // The palette is the main window's: what it opens, opens there,
        // whichever pane the keyboard was last in (a thread's composer
        // leaves the cursor on the thread pane).
        self.enter(Pane::Main);
        match action {
            PaletteAction::OpenChat { id, title } => {
                self.close_search(cx);
                self.select_conversation(id, title, cx);
            }
            PaletteAction::OpenMessage { conv, msg_id, root, title } => {
                self.close_search(cx);
                let in_channel = conv.ends_with("@thread.tacv2") || conv.ends_with("@thread.skype");
                let target = if in_channel { root.clone().unwrap_or_else(|| msg_id.clone()) } else { msg_id.clone() };
                self.jump_to_message(conv, Some(target), title, cx);
                if in_channel && root.is_some() {
                    self.set_open_thread(root, cx);
                }
            }
            PaletteAction::OpenPerson(person) => {
                self.open_person_chat(&person, cx);
                if self.search_open {
                    self.close_search(cx);
                }
            }
            PaletteAction::AddMember(person) => {
                if let SearchMode::AddMember(conv) = self.search_mode.clone() {
                    self.close_search(cx);
                    self.open_add_member_dialog(conv, person, cx);
                }
            }
            PaletteAction::AddToCall(person) => {
                self.close_search(cx);
                self.add_to_call(person, cx);
            }
            PaletteAction::PickForGroup(person) => {
                if !self.group_draft.iter().any(|p| p.object_id == person.object_id) {
                    self.group_draft.push(person);
                }
                // Back to an empty field for the next name, the mode kept.
                self.search.update(cx, |state, cx| state.set_value("", window, cx));
                self.search_query.clear();
                self.people_results.clear();
                self.search_ix = 0;
                self.search_focus_pending = true;
                cx.notify();
            }
            PaletteAction::CreateGroup => {
                let picked = std::mem::take(&mut self.group_draft);
                self.close_search(cx);
                self.start_group_draft(picked, cx);
            }
            PaletteAction::NewMeeting => {
                self.close_search(cx);
                self.show_calendar(cx);
                self.open_new_event(window, cx);
            }
            PaletteAction::Submenu(mode) => self.enter_search_mode(mode, window, cx),
            PaletteAction::Calendar => {
                self.close_search(cx);
                self.show_calendar(cx);
            }
            PaletteAction::Activity => {
                self.close_search(cx);
                self.show_activity(cx);
            }
            PaletteAction::Settings => {
                self.close_search(cx);
                self.open_settings(crate::ui::settings::SettingsPage::General, cx);
            }
            PaletteAction::ToggleTheme => {
                self.close_search(cx);
                let pref = if self.dark { crate::theme::ThemePreference::Light } else { crate::theme::ThemePreference::Dark };
                self.set_theme_preference(pref, window, cx);
            }
            PaletteAction::SetStatus(key) => {
                self.close_search(cx);
                self.set_my_availability(key, PresenceDuration::UntilReset, cx);
            }
        }
    }

    pub(super) fn render_search_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let q = self.search_query.trim();
        let groups = self.palette_groups(cx);
        let total: usize = groups.iter().map(|g| g.items.len()).sum();
        let highlighted = self.search_ix.min(total.saturating_sub(1));
        let in_submenu = self.search_mode != SearchMode::All;
        let crumb: Option<&str> = match &self.search_mode {
            SearchMode::All => None,
            SearchMode::People => Some("New chat"),
            SearchMode::NewGroup => Some("New group"),
            SearchMode::Status => Some("Set status"),
            SearchMode::AddMember(_) => Some("Add people"),
            SearchMode::AddToCall => Some("Add to call"),
        };

        let mut results = v_flex()
            .id("search-results")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.search_scroll)
            .p(px(6.))
            .gap(px(1.));
        let mut flat_ix = 0usize;
        for group in groups {
            if group.items.is_empty() {
                continue;
            }
            results = results.child(overlay_section_label(group.label, t));
            for item in group.items {
                let selected = flat_ix == highlighted;
                flat_ix += 1;
                let action = item.action.clone();
                // The words searched for stand out in a row's second line,
                // as the official client has them.
                let subtitle = item.subtitle.map(|s| {
                    let hits = term_spans(&s, self.search_query.trim().trim_start_matches('>'));
                    let mark = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(t.text), ..Default::default() };
                    StyledText::new(s).with_highlights(hits.into_iter().map(|r| (r, mark))).into_any_element()
                });
                let row = overlay_row(item.id, item.leading, item.title, subtitle, t, self.prefs.streamer_mode)
                    .when(selected, |d| d.bg(t.sidebar_item_background))
                    .when_some(item.trailing, |d, hint| {
                        d.child(div().flex_none().text_size(px(11.)).text_color(t.text_ghost).child(hint))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.run_palette_action(action.clone(), window, cx)));
                results = results.child(row);
            }
        }
        if total == 0 && self.search_in_flight > 0 {
            results = results.child(
                h_flex()
                    .p(px(16.))
                    .gap(px(8.))
                    .text_size(px(13.))
                    .text_color(t.text_tertiary)
                    .child(crate::ui::motion::spinner("search-waiting", 13., t.text_tertiary))
                    .child("Searching…"),
            );
        } else if total == 0 {
            results = results.child(
                div()
                    .p(px(16.))
                    .text_size(px(13.))
                    .text_color(t.text_tertiary)
                    .child(match (&self.search_mode, q.is_empty()) {
                        (SearchMode::People | SearchMode::AddMember(_) | SearchMode::NewGroup, true) => "Type a name to find someone",
                        (SearchMode::People | SearchMode::AddMember(_) | SearchMode::NewGroup, false) if q.len() < 2 => "Keep typing…",
                        (_, false) => "No matches",
                        _ => "Nothing here yet",
                    }),
            );
        }
        let kbd = |keys: &'static str, what: &'static str| {
            h_flex()
                .gap(px(5.))
                .items_center()
                .child(
                    div()
                        .px(px(5.))
                        .h(px(18.))
                        .rounded(px(4.))
                        .border_1()
                        .border_color(t.border)
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .text_color(t.text_secondary)
                        .child(keys),
                )
                .child(div().text_size(px(11.)).text_color(t.text_ghost).child(what))
        };

        div()
            .id("search-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .map(|d| t.glass_backdrop(d))
            .flex()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| this.close_search(cx)))
            .child(
                v_flex()
                    .id("search-panel")
                    .mt(px(90.))
                    .w(px(560.))
                    .max_h(px(460.))
                    .map(|d| t.glass_dialog(d))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border_strong)
                    .overflow_hidden()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .px(px(12.))
                            .h(px(44.))
                            .gap(px(8.))
                            .items_center()
                            .border_b_1()
                            .border_color(t.border)
                            .child(Icon::new(IconName::Search).size(px(16.)).text_color(t.text_tertiary))
                            .when_some(crumb, |d, crumb| {
                                d.child(
                                    div()
                                        .px(px(7.))
                                        .h(px(22.))
                                        .rounded(px(6.))
                                        .bg(t.sidebar_item_background)
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .text_color(t.text_secondary)
                                        .child(crumb),
                                )
                            })
                            .child(div().flex_1().child(Input::new(&self.search).appearance(false)))
                            .when(self.search_in_flight > 0, |d| {
                                d.child(crate::ui::motion::spinner("search-loading", 14., t.text_tertiary))
                            }),
                    )
                    // The people picked for the new group, each with a way out.
                    .when(self.search_mode == SearchMode::NewGroup && !self.group_draft.is_empty(), |d| {
                        let mut row = h_flex().px(px(12.)).py(px(6.)).gap(px(6.)).flex_wrap().items_center().border_b_1().border_color(t.border);
                        for (ix, p) in self.group_draft.iter().enumerate() {
                            row = row.child(
                                h_flex()
                                    .id(SharedString::from(format!("group-pick-{}", p.object_id)))
                                    .h(px(24.))
                                    .pl(px(4.))
                                    .pr(px(6.))
                                    .gap(px(5.))
                                    .items_center()
                                    .rounded_full()
                                    .bg(t.sidebar_item_background)
                                    .text_size(px(12.))
                                    .text_color(t.text)
                                    .cursor_pointer()
                                    .hover(|d| d.bg(t.overlay_strong))
                                    .child(self.avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 18., cx))
                                    .child(self.name_el(&p.display_name))
                                    .child(icon("x", 11., t.text_tertiary))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if ix < this.group_draft.len() {
                                            this.group_draft.remove(ix);
                                        }
                                        cx.notify();
                                    })),
                            );
                        }
                        d.child(row)
                    })
                    .child(results)
                    .child(
                        h_flex()
                            .h(px(32.))
                            .px(px(12.))
                            .gap(px(14.))
                            .items_center()
                            .border_t_1()
                            .border_color(t.border)
                            .child(kbd("↑↓", "Navigate"))
                            .child(kbd("↵", "Open"))
                            .when(in_submenu, |d| d.child(kbd("⌫", "Back")))
                            .child(kbd("Esc", "Close")),
                    ),
            )
    }
}

/// One row of the palette.
struct PaletteItem {
    id: SharedString,
    leading: AnyElement,
    title: AnyElement,
    subtitle: Option<String>,
    /// A shortcut or a time, at the right.
    trailing: Option<String>,
    action: PaletteAction,
}

struct PaletteGroup {
    label: &'static str,
    items: Vec<PaletteItem>,
}

/// What choosing a palette row does.
#[derive(Clone)]
enum PaletteAction {
    OpenChat { id: String, title: String },
    /// A found message: its chat, scrolled to it; a channel reply's
    /// post, with the reply's thread open.
    OpenMessage { conv: String, msg_id: String, root: Option<String>, title: String },
    OpenPerson(Person),
    AddMember(Person),
    AddToCall(Person),
    /// Into the new group's draft (the palette stays open).
    PickForGroup(Person),
    /// The group of the draft and me.
    CreateGroup,
    NewMeeting,
    Submenu(SearchMode),
    Calendar,
    Activity,
    Settings,
    ToggleTheme,
    SetStatus(&'static str),
}

/// The people of other organisations in `directory` whose name or address
/// has every word of `q` (lowercased), by name, eight at most; `skip` leaves
/// out by object id.
fn outside_people_matching(directory: &HashMap<String, crate::api::models::Profile>, q: &str, skip: impl Fn(&str) -> bool) -> Vec<Person> {
    let words: Vec<&str> = q.split_whitespace().collect();
    if q.len() < 2 || words.is_empty() {
        return Vec::new();
    }
    let mut known: Vec<Person> = directory
        .iter()
        .filter(|(id, profile)| profile.organisation.is_some() && !skip(id))
        .filter(|(_, profile)| {
            let text = format!("{} {}", profile.name, profile.email.as_deref().unwrap_or("")).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .map(|(id, profile)| Person { object_id: id.clone(), display_name: profile.name.clone(), email: profile.email.clone() })
        .collect();
    known.sort_by(|a, b| a.display_name.cmp(&b.display_name).then_with(|| a.object_id.cmp(&b.object_id)));
    known.truncate(8);
    known
}

#[cfg(test)]
mod outside_people_tests {
    use super::*;
    use crate::api::models::Profile;

    #[test]
    fn someone_of_another_organisation_is_found_by_the_chats_they_are_in() {
        let person = |name: &str, email: &str, organisation: Option<&str>| Profile {
            name: name.into(),
            email: Some(email.into()),
            organisation: organisation.map(str::to_string),
            ..Default::default()
        };
        let directory: HashMap<String, Profile> = [
            ("outside", person("Rowan Vance", "rowan.vance@partner.example", Some("Partner Ltd"))),
            ("colleague", person("Rowan Vance", "rowan.vance@home.example", None)),
            ("other", person("Theo Moor", "alex@partner.example", Some("Partner Ltd"))),
            ("me", person("Robin Me", "me@elsewhere.example", Some("Elsewhere"))),
        ]
        .into_iter()
        .map(|(id, p)| (id.to_string(), p))
        .collect();
        let found = |q: &str| outside_people_matching(&directory, q, |id| id == "me").into_iter().map(|p| p.object_id).collect::<Vec<_>>();
        // Every word, in any order, in the name or the address; a
        // colleague is the search's to answer for, not this list's.
        assert_eq!(found("rowan vance"), ["outside"]);
        assert_eq!(found("vance row"), ["outside"]);
        assert_eq!(found("partner.example"), ["outside", "other"]);
        assert_eq!(found("rowan moor"), Vec::<String>::new());
        assert_eq!(found("r"), Vec::<String>::new());
    }
}
