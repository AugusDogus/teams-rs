use super::*;

impl AppRoot {
    pub(in crate::ui) fn open_sidebar_menu(&mut self, id: String, target: MenuTarget, unread: bool, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let section = self.section_of(&id);
        let muted = match target {
            MenuTarget::Team => self.team_muted(&id),
            MenuTarget::Chat | MenuTarget::Channel => self.is_muted(&id),
        };
        self.sidebar_menu = Some(SidebarMenu { id, target, unread, section, open: None, muted, pos });
        cx.notify();
    }

    pub(super) fn refresh_folders(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.get_folders().await }, |this, result, cx| match result {
            Ok(f) => {
                this.folders_state = Some(f);
                cx.notify();
            }
            Err(e) => log::warn!("folders: {e:#}"),
        });
    }

    /// The user's sections: the folders chats can be filed under (the ones
    /// they created, and the renameable Favorites one), in the sidebar's
    /// order (the folder service lists them differently). System folders
    /// (recent, muted, meetings, ...) aren't sections.
    pub(super) fn sections(&self) -> Vec<(String, String)> {
        let Some(state) = self.folders_state.as_ref() else { return Vec::new() };
        let mut sections: Vec<(String, String)> = state
            .conversation_folders
            .iter()
            .filter(|f| matches!(f.folder_type.as_deref(), Some("UserCreated" | "Favorites")))
            .map(|f| (f.id.clone(), f.name.clone().unwrap_or_else(|| "Section".into())))
            .collect();
        let shown = |id: &str| self.folders.iter().position(|f| f.id == id).unwrap_or(usize::MAX);
        sections.sort_by_key(|(id, _)| shown(id));
        sections
    }

    /// The section a chat is filed under, if any.
    pub(super) fn section_of(&self, conv_id: &str) -> Option<String> {
        self.sections().into_iter().map(|(id, _)| id).find(|id| self.folder_has(id, conv_id))
    }

    pub(super) fn folder_has(&self, folder_id: &str, conv_id: &str) -> bool {
        self.folders_state
            .as_ref()
            .and_then(|s| s.conversation_folders.iter().find(|f| f.id == folder_id))
            .is_some_and(|f| f.conversation_folder_items.iter().any(|i| i.conversation_id == conv_id))
    }

    /// Muted by the service, or here (a channel's own mute or its team's).
    pub(super) fn is_muted(&self, conv_id: &str) -> bool {
        self.find_chat(conv_id).is_some_and(|c| c.muted) || self.locally_muted(conv_id)
    }

    pub(super) fn set_chat_muted(&mut self, id: &str, muted: bool) {
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
        {
            if c.id == id {
                c.muted = muted;
            }
        }
    }

    /// File a chat under a section (taking it out of the one it's in), or
    /// under none; then refresh the sidebar from a full `/updates` (deltas
    /// don't carry the folder tree).
    pub(super) fn move_to_section(&mut self, conv_id: &str, target: Option<String>, cx: &mut Context<Self>) {
        let Some(state) = self.folders_state.as_ref() else {
            self.status = Some("Sections haven't loaded yet; try again in a moment.".into());
            cx.notify();
            return;
        };
        let current = self.section_of(conv_id);
        if current == target {
            return;
        }
        let version = state.folder_hierarchy_version;
        let mut actions = Vec::new();
        // As the official client does: into the new section at its top,
        // then out of the old one.
        if let Some(to) = target {
            actions.push(serde_json::json!({ "action": "AddItem", "folderId": to, "itemId": conv_id, "itemIndex": 0 }));
        }
        if let Some(from) = current {
            actions.push(serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv_id }));
        }
        self.run_folder_actions(version, actions, cx);
    }

    /// A chat dragged onto a row: reordered within its section (one
    /// `ReorderItems` with the whole order, as the web client sends), moved
    /// into another (`AddItem` at the slot, `RemoveItem` from the old one),
    /// or taken out of sections. The sidebar moves the row at once; the
    /// write's reload settles it.
    pub(in crate::ui) fn drop_chat(&mut self, conv_id: String, drop: ChatDrop, cx: &mut Context<Self>) {
        let Some(state) = self.folders_state.as_ref() else {
            self.status = Some("Sections haven't loaded yet; try again in a moment.".into());
            cx.notify();
            return;
        };
        let version = state.folder_hierarchy_version;
        let current = self.section_of(&conv_id);
        let (target, index) = match drop {
            ChatDrop::OnChat { section, chat, after } => {
                if chat == conv_id {
                    return;
                }
                let Some(folder) = state.conversation_folders.iter().find(|f| f.id == section) else { return };
                let Some(j) = folder.conversation_folder_items.iter().position(|i| i.conversation_id == chat) else { return };
                // Within its own section the slot is the one `chat` holds
                // once the dragged chat is out: before it from below, after
                // it from above.
                let same = current.as_deref() == Some(section.as_str());
                (Some(section), if same { j } else { j + usize::from(after) })
            }
            ChatDrop::SectionTop(section) => (Some(section), 0),
            ChatDrop::OutOfSections => (None, 0),
        };
        let actions = match (&current, &target) {
            (None, None) => return,
            (Some(from), Some(to)) if from == to => {
                let order: Vec<String> = state
                    .conversation_folders
                    .iter()
                    .find(|f| &f.id == from)
                    .map(|f| f.conversation_folder_items.iter().map(|i| i.conversation_id.clone()).collect())
                    .unwrap_or_default();
                let new = moved(&order, &conv_id, index);
                if new == order {
                    return;
                }
                vec![serde_json::json!({ "action": "ReorderItems", "folderId": from, "newItemsOrder": new })]
            }
            _ => {
                let mut actions = Vec::new();
                if let Some(to) = &target {
                    actions.push(serde_json::json!({ "action": "AddItem", "folderId": to, "itemId": conv_id, "itemIndex": index }));
                }
                if let Some(from) = &current {
                    actions.push(serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv_id }));
                }
                actions
            }
        };
        self.move_chat_row(&conv_id, target.as_deref(), index);
        cx.notify();
        self.run_folder_actions(version, actions, cx);
    }

    /// Move a chat's sidebar row: out of wherever it is, into section `to`
    /// at `index`, or to the top of Recent. A section the sidebar isn't
    /// showing (it was empty) gets its row on the reload.
    fn move_chat_row(&mut self, conv_id: &str, to: Option<&str>, index: usize) {
        let mut taken = None;
        for list in self.folders.iter_mut().map(|f| &mut f.chats).chain(std::iter::once(&mut self.recent)) {
            if let Some(pos) = list.iter().position(|c| c.id == conv_id) {
                taken = Some(list.remove(pos));
                break;
            }
        }
        let Some(chat) = taken else { return };
        match to {
            Some(id) => {
                if let Some(folder) = self.folders.iter_mut().find(|f| f.id == id) {
                    folder.chats.insert(index.min(folder.chats.len()), chat);
                }
            }
            None => self.recent.insert(0, chat),
        }
    }

    /// A section's header dragged onto another's: the user's sections take
    /// that order, with the system folders keeping their slots in the
    /// service's list (`ReorderFolders`, as the web client sends).
    pub(in crate::ui) fn drop_section(&mut self, key: String, onto: String, cx: &mut Context<Self>) {
        if key == onto {
            return;
        }
        let Some(state) = self.folders_state.as_ref() else {
            self.status = Some("Sections haven't loaded yet; try again in a moment.".into());
            cx.notify();
            return;
        };
        let version = state.folder_hierarchy_version;
        let shown: Vec<String> = self.folders.iter().map(|f| f.id.clone()).collect();
        let Some(j) = shown.iter().position(|id| *id == onto) else { return };
        let new = moved(&shown, &key, j);
        if new == shown {
            return;
        }
        let Some(full) = with_sections_ordered(&self.folder_order, &new) else {
            self.status = Some("The section order hasn't synced yet; try again in a moment.".into());
            cx.notify();
            return;
        };
        self.folders.sort_by_key(|f| new.iter().position(|id| *id == f.id));
        cx.notify();
        self.run_folder_actions(version, vec![serde_json::json!({ "action": "ReorderFolders", "newFoldersOrder": full })], cx);
    }

    /// Open the "New section" dialog for a chat.
    pub(super) fn open_new_section_dialog(&mut self, conv_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_menu = None;
        self.section_name_input.update(cx, |state, cx| state.set_value("", window, cx));
        self.new_section_dialog = Some(conv_id);
        self.new_section_focus_pending = true;
        cx.notify();
    }

    /// Create the section named in the dialog with its chat inside (taken
    /// out of the section it was in, if any).
    pub(super) fn create_section(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = self.new_section_dialog.clone() else { return };
        let name = self.section_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.status = Some("Give the section a name first.".into());
            cx.notify();
            return;
        }
        let Some(state) = self.folders_state.as_ref() else {
            self.status = Some("Sections haven't loaded yet; try again in a moment.".into());
            cx.notify();
            return;
        };
        let version = state.folder_hierarchy_version;
        let previous = self.section_of(&conv_id);
        self.new_section_dialog = None;
        cx.notify();
        let client = self.client.clone();
        let conv = conv_id.clone();
        self.spawn_api(cx, async move { client.create_folder(version, &name, &conv).await }, move |this, result, cx| match result {
            Ok(f) => {
                let version = f.folder_hierarchy_version;
                match this.folders_state.as_mut() {
                    Some(state) => state.merge(f),
                    None => this.folders_state = Some(f),
                }
                match previous {
                    Some(from) => this.run_folder_actions(
                        version,
                        vec![serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv_id })],
                        cx,
                    ),
                    None => {
                        this.updates_sync_token = None;
                        this.load_updates(true, cx);
                    }
                }
            }
            Err(e) => {
                this.status = Some(format!("Couldn't create the section: {e}"));
                cx.notify();
            }
        });
    }

    /// The "New section" dialog: a name, Cancel, Create.
    pub(super) fn render_new_section_dialog(&self, conv_id: String, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let chat_title = self.find_chat(&conv_id).map(|c| c.title.clone()).unwrap_or_default();
        let button = move |text: &str, primary: bool| {
            div()
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if primary { t.accent } else { t.border })
                .when(primary, |d| d.bg(t.accent).text_color(gpui::white()))
                .when(!primary, |d| d.hover(move |d| d.bg(hover_bg)))
                .child(text.to_string())
        };
        let panel = v_flex()
                    .w(px(400.))
                    .max_w_full()
                    .map(|d| t.glass_dialog(d))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border_strong)
                    .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().px(px(20.)).pt(px(16.)).pb(px(4.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("New section"))
                    .child(
                        div()
                            .px(px(20.))
                            .pb(px(10.))
                            .text_size(px(12.))
                            .text_color(t.text_tertiary)
                            .child(self.text_with_names(&format!("{chat_title} will be the first chat in it."))),
                    )
                    .child(
                        div()
                            .mx(px(20.))
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(t.border)
                            .bg(t.canvas)
                            .child(Input::new(&self.section_name_input).appearance(false)),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(20.))
                            .pt(px(14.))
                            .pb(px(16.))
                            .child(button("Cancel", false).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.close_layer(overlay::Layer::NewSectionDialog, cx);
                                }),
                            ))
                            .child(button("Create", true).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.create_section(cx)),
                            )),
                    );
        overlay::Overlay::modal("new-section-dialog").render(
            panel.into_any_element(),
            overlay::Layer::NewSectionDialog,
            cx,
        )
    }

    pub(super) fn run_folder_actions(&mut self, version: u64, actions: Vec<serde_json::Value>, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.folder_actions(version, actions).await }, |this, result, cx| match result {
            Ok(f) => {
                // The response carries only the folders the actions touched.
                match this.folders_state.as_mut() {
                    Some(state) => state.merge(f),
                    None => this.folders_state = Some(f),
                }
                this.updates_sync_token = None;
                this.load_updates(true, cx);
            }
            Err(e) => {
                this.status = Some(format!("Couldn't update folders: {e}"));
                // The sidebar may have moved ahead of the write: put it back.
                this.updates_sync_token = None;
                this.load_updates(true, cx);
                cx.notify();
            }
        });
    }

    pub(super) fn mark_chat_unread(&mut self, conv_id: &str, cx: &mut Context<Self>) {
        self.set_chat_unread(conv_id, true);
        if chat!(self).selected.as_deref() == Some(conv_id) {
            // Reading it here would flip it straight back.
            chat!(self).read_sent = None;
        }
        cx.notify();
        let client = self.client.clone();
        let id = conv_id.to_string();
        self.spawn_api(cx, async move { client.mark_unread(&id).await }, |this, result, cx| {
            if let Err(e) = result {
                this.status = Some(format!("Couldn't mark unread: {e}"));
                cx.notify();
            }
        });
    }

    pub(super) fn toggle_chat_mute(&mut self, conv_id: &str, cx: &mut Context<Self>) {
        let muted = !self.is_muted(conv_id);
        self.set_chat_muted(conv_id, muted);
        cx.notify();
        let client = self.client.clone();
        let id = conv_id.to_string();
        let id_back = id.clone();
        self.spawn_api(cx, async move { client.set_muted(&id, muted).await }, move |this, result, cx| match result {
            Ok(()) => this.load_updates(true, cx),
            Err(e) => {
                this.set_chat_muted(&id_back, !muted);
                this.status = Some(format!("Couldn't change mute: {e}"));
                cx.notify();
            }
        });
    }

    pub(super) fn hide_chat(&mut self, conv_id: &str, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let id = conv_id.to_string();
        self.spawn_api(cx, async move { client.hide_chat(&id).await }, |this, result, cx| match result {
            Ok(()) => {
                this.updates_sync_token = None;
                this.load_updates(true, cx);
            }
            Err(e) => {
                this.status = Some(format!("Couldn't hide chat: {e}"));
                cx.notify();
            }
        });
    }

    /// The sidebar row's right-click menu, themed like the message menus.
    /// A chat's: its section, read state, mute, a group's name and hiding. A channel's and
    /// a team's: Discord's, a mute for a while or for good and a
    /// notification level, each behind a submenu that opens beside the
    /// row on hover and closes when another row is hovered.
    pub(super) fn render_sidebar_menu(&self, m: SidebarMenu, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let pos = m.pos;
        let row = |id: &'static str, label: &str| menu::row(&t, id, label.to_string());
        // Hovering any plain row puts the submenu away.
        let close_subs = || {
            cx.listener(|this, hovered: &bool, _, cx| {
                if let Some(m) = this.sidebar_menu.as_mut() {
                    if *hovered && m.open.is_some() {
                        m.open = None;
                        cx.notify();
                    }
                }
            })
        };
        // A row a submenu hangs off: lit while it is out, opened by a hover
        // or a press, its bounds recorded for the submenu's place.
        let sub_row = |which: SubMenu, row: gpui::Stateful<gpui::Div>| {
            let zone = match which {
                SubMenu::Sections => &self.section_row_zone,
                SubMenu::Mute => &self.mute_row_zone,
                SubMenu::Notify => &self.notify_row_zone,
            };
            row.relative()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .when(m.open == Some(which), |d| d.bg(hover_bg))
                .child(icon("chevron-right", 13., t.text_tertiary))
                .child(zone_recorder(zone))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if let Some(m) = this.sidebar_menu.as_mut() {
                        if *hovered && m.open != Some(which) {
                            m.open = Some(which);
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(m) = this.sidebar_menu.as_mut() {
                            m.open = if m.open == Some(which) { None } else { Some(which) };
                            cx.notify();
                        }
                    }),
                )
        };
        let mut menu = menu::panel(&t).min_w(px(170.));
        let sections = self.sections();
        if m.target == MenuTarget::Chat && !sections.is_empty() {
            menu = menu.child(sub_row(SubMenu::Sections, row("sidebar-menu-sections", "Move to section")));
        }
        if m.target != MenuTarget::Team {
            let id = m.id.clone();
            let unread = m.unread;
            menu = menu.child(
                row("sidebar-menu-read", if unread { "Mark as read" } else { "Mark as unread" })
                    .on_hover(close_subs())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.close_layer(overlay::Layer::SidebarMenu, cx);
                            if unread {
                                this.mark_chat_read(&id, cx);
                            } else {
                                this.mark_chat_unread(&id, cx);
                            }
                        }),
                    ),
            );
        }
        match m.target {
            MenuTarget::Chat => {
                let id = m.id.clone();
                menu = menu.child(
                    row("sidebar-menu-mute", if m.muted { "Unmute" } else { "Mute" })
                        .on_hover(close_subs())
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.close_layer(overlay::Layer::SidebarMenu, cx);
                                this.toggle_chat_mute(&id, cx);
                            }),
                        ),
                );
                if self.find_chat(&m.id).is_some_and(|c| c.is_group()) {
                    let id = m.id.clone();
                    menu = menu.child(row("sidebar-menu-rename", "Rename").on_hover(close_subs()).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.close_layer(overlay::Layer::SidebarMenu, cx);
                            this.open_rename_dialog(id.clone(), window, cx);
                        }),
                    ));
                }
                menu = menu.child(menu::separator(&t));
                let id = m.id.clone();
                menu = menu.child(row("sidebar-menu-hide", "Hide").on_hover(close_subs()).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.close_layer(overlay::Layer::SidebarMenu, cx);
                        this.hide_chat(&id, cx);
                    }),
                ));
            }
            MenuTarget::Channel | MenuTarget::Team => {
                let what = if m.target == MenuTarget::Team { "team" } else { "channel" };
                if m.muted {
                    let (id, target) = (m.id.clone(), m.target);
                    menu = menu.child(
                        row("sidebar-menu-unmute", &format!("Unmute {what}"))
                            .on_hover(close_subs())
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.close_layer(overlay::Layer::SidebarMenu, cx);
                                    this.unmute(&id, target, cx);
                                }),
                            ),
                    );
                } else {
                    menu = menu.child(sub_row(SubMenu::Mute, row("sidebar-menu-mute", &format!("Mute {what}"))));
                }
                let summary = self.notify_summary(&m.id, m.target);
                let notify_row = menu::item(&t, "sidebar-menu-notify").child(
                    v_flex()
                        .gap(px(1.))
                        .child("Notification settings")
                        .child(div().text_size(px(11.)).text_color(t.text_tertiary).child(summary)),
                );
                menu = menu.child(sub_row(SubMenu::Notify, notify_row));
                let link = self
                    .find_chat(&m.id)
                    .filter(|_| m.target == MenuTarget::Channel)
                    .and_then(|c| Some(channel_link(&c.id, &c.title, c.group_id.as_deref()?, &self.tenant_id)));
                if let Some(link) = link {
                    menu = menu.child(menu::separator(&t));
                    menu = menu.child(row("sidebar-menu-copy-link", "Copy link").on_hover(close_subs()).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.close_layer(overlay::Layer::SidebarMenu, cx);
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(link.clone()));
                        }),
                    ));
                }
            }
        }
        let panel = |menu: gpui::Stateful<gpui::Div>| menu.on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()));

        // The submenu, beside the row it hangs off (its bounds come from the
        // frame that opened it).
        let submenu = m
            .open
            .and_then(|which| {
                let zone = match which {
                    SubMenu::Sections => &self.section_row_zone,
                    SubMenu::Mute => &self.mute_row_zone,
                    SubMenu::Notify => &self.notify_row_zone,
                };
                zone.get().map(|bounds| (which, bounds))
            })
            .map(|(which, row_bounds)| {
                let sub = match which {
                    SubMenu::Sections => self.render_sections_submenu(&m, &sections, &t, cx),
                    SubMenu::Mute => self.render_mute_submenu(&m, &t, cx),
                    SubMenu::Notify => self.render_notify_submenu(&m, &t, cx),
                };
                gpui::deferred(
                    gpui::anchored()
                        .position(gpui::point(row_bounds.right() - px(2.), row_bounds.top() - px(5.)))
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(crate::ui::motion::pop_in("section-submenu-in", panel(sub), -4., 0.)),
                )
                .with_priority(61)
            });

        overlay::Overlay::popover("sidebar-menu", pos, 60)
            .sibling(submenu.map(gpui::IntoElement::into_any_element))
            .render(
                panel(menu).into_any_element(),
                overlay::Layer::SidebarMenu,
                cx,
            )
    }

    /// The "Move to section" submenu: the sections, the chat's ticked, a
    /// new one, and out of its section.
    fn render_sections_submenu(&self, m: &SidebarMenu, sections: &[(String, String)], t: &Theme, cx: &Context<Self>) -> gpui::Stateful<gpui::Div> {
        let mut sub = menu::panel(t).min_w(px(150.));
        for (sid, name) in sections {
            let on = m.section.as_deref() == Some(sid.as_str());
            let (id, sid) = (m.id.clone(), sid.clone());
            sub = sub.child(
                menu::row(t, SharedString::from(format!("sidebar-section-{sid}")), name.clone())
                    .child(div().flex_1())
                    .when(on, |d| d.child(icon("check", 13., t.accent)))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.close_layer(overlay::Layer::SidebarMenu, cx);
                            this.move_to_section(&id, Some(sid.clone()), cx);
                        }),
                    ),
            );
        }
        sub = sub.child(menu::separator(t)).child(
            menu::row(t, "sidebar-section-new", "New section…")
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener({
                        let id = m.id.clone();
                        move |this, _, window, cx| this.open_new_section_dialog(id.clone(), window, cx)
                    }),
                ),
        );
        if m.section.is_some() {
            let id = m.id.clone();
            sub = sub.child(
                menu::row(t, "sidebar-section-remove", "Remove from section")
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.close_layer(overlay::Layer::SidebarMenu, cx);
                            this.move_to_section(&id, None, cx);
                        }),
                    ),
            );
        }
        sub
    }
}

/// `order` with `id` placed at `index` of the list without it.
fn moved(order: &[String], id: &str, index: usize) -> Vec<String> {
    let mut out: Vec<String> = order.iter().filter(|x| x.as_str() != id).cloned().collect();
    out.insert(index.min(out.len()), id.to_string());
    out
}

/// The service's full folder order with the user's sections in `sections`'
/// order and the other folders keeping their slots; `None` when a section
/// isn't in the full list (it is from an older sync).
fn with_sections_ordered(full: &[String], sections: &[String]) -> Option<Vec<String>> {
    if sections.iter().any(|s| !full.contains(s)) {
        return None;
    }
    let mut next = sections.iter();
    Some(
        full.iter()
            .map(|id| if sections.contains(id) { next.next().cloned().unwrap_or_else(|| id.clone()) } else { id.clone() })
            .collect(),
    )
}

#[cfg(test)]
mod drag_order_tests {
    use super::*;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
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
        assert_eq!(
            with_sections_ordered(&full, &ids(&["u3", "u1", "u2"])),
            Some(ids(&["~QuickViews", "u3", "~Favorites", "u1", "u2", "~RecentChats"]))
        );
        // A section the full order doesn't know yet: refuse rather than drop it.
        assert_eq!(with_sections_ordered(&full, &ids(&["u3", "u4"])), None);
    }
}
