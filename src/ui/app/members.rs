//! A group chat's membership: adding and removing people, naming the
//! group, leaving it. The requests are the official client's.

use super::*;

impl AppRoot {
    /// Reload the group after a change: the roster, and the system message
    /// the service posts about it.
    fn after_membership_change(&mut self, cx: &mut Context<Self>) {
        self.updates_sync_token = None;
        self.load_updates(true, cx);
        self.load_messages(true, cx);
        self.refresh_presence(cx);
    }

    /// Add people to `conv`. A 1:1 can't take a third: as the official
    /// client does, a new group of the pair and whoever is picked is made
    /// instead (the 1:1's history stays where it is), so the palette opens
    /// on the new-group pick with the other person already in it.
    pub(super) fn open_add_people(&mut self, conv: String, window: &mut Window, cx: &mut Context<Self>) {
        chat!(self).members_menu = None;
        self.search_open = true;
        let other = self.find_chat(&conv).and_then(|c| c.user_id.clone().map(|uid| (uid, c.title.clone())));
        match other {
            Some((uid, name)) => {
                self.enter_search_mode(SearchMode::NewGroup, window, cx);
                self.group_draft.push(Person { object_id: uid, display_name: name, email: None });
            }
            None => self.enter_search_mode(SearchMode::AddMember(conv), window, cx),
        }
    }

    pub(super) fn add_member(&mut self, conv: String, person: Person, cx: &mut Context<Self>) {
        let share = chat!(self).add_history.share_history_time();
        let client = self.client.clone();
        let name = person.display_name.clone();
        let ids = vec![person.object_id.clone()];
        let pane = self.pane;
        self.spawn_api(cx, async move { client.add_members(&conv, &ids, share).await }, move |this, result, cx| {
            this.enter(pane);
            match result {
                Ok(()) => this.status = Some(format!("Added {name}")),
                Err(e) => this.status = Some(format!("Couldn't add {name}: {e:#}")),
            }
            this.after_membership_change(cx);
            cx.notify();
        });
    }

    /// A new group chat of `people` and me, opened once made; an unnamed
    /// group of exactly these people that already exists is opened
    /// instead, as Teams does rather than making a second.
    pub(super) fn create_group(&mut self, people: Vec<Person>, cx: &mut Context<Self>) {
        if people.len() < 2 {
            return;
        }
        let wanted: HashSet<&str> = people.iter().map(|p| p.object_id.as_str()).collect();
        let existing = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .find(|c| {
                c.user_id.is_none()
                    && !c.titled
                    && !c.is_meeting()
                    && c.member_ids.len() == wanted.len()
                    && c.member_ids.iter().all(|id| wanted.contains(id.as_str()))
            })
            .map(|c| (c.id.clone(), c.title.clone()));
        if let Some((id, title)) = existing {
            self.select_conversation(id, title, cx);
            return;
        }
        let client = self.client.clone();
        let names: Vec<String> = people.iter().map(|p| p.display_name.clone()).collect();
        let title = names.join(", ");
        let mut members = vec![self.my_id.clone()];
        members.extend(people.iter().map(|p| p.object_id.clone()));
        let pane = self.pane;
        self.status = Some(format!("Starting a group with {title}…"));
        cx.notify();
        let member_ids = members.clone();
        self.spawn_api(cx, async move { client.create_group_chat(&members).await }, move |this, result, cx| {
            this.enter(pane);
            match result {
                Ok(thread) => {
                    this.status = None;
                    // The sidebar learns the group only with the next sync:
                    // a row for it now, so it opens as a chat of its own
                    // (its header, composer and members) the moment it exists.
                    let mut row = super::vm::synthesize_chat(&thread, &this.my_id, &this.my_name);
                    row.title = title.clone();
                    row.titled = false;
                    row.member_ids = member_ids.iter().filter(|id| **id != this.my_id).cloned().collect();
                    row.last_time = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
                    this.recent.retain(|c| c.id != thread);
                    this.recent.insert(0, row);
                    this.select_conversation(thread, title.clone(), cx);
                }
                Err(e) => {
                    log::warn!("creating a group: {e:#}");
                    this.status = Some(format!("Couldn't start the group: {e:#}"));
                }
            }
            this.after_membership_change(cx);
            cx.notify();
        });
    }

    pub(super) fn remove_member(&mut self, conv: String, object_id: String, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let name = self.names.get(&object_id).cloned().unwrap_or_else(|| "them".into());
        let leaving = object_id == self.my_id;
        chat!(self).members_menu = None;
        chat!(self).leave_armed = false;
        let pane = self.pane;
        self.spawn_api(cx, async move { client.remove_member(&conv, &object_id).await }, move |this, result, cx| {
            this.enter(pane);
            match result {
                Ok(()) if leaving => this.status = Some("You left the chat".into()),
                Ok(()) => this.status = Some(format!("Removed {name}")),
                Err(e) => this.status = Some(format!("Couldn't remove {name}: {e:#}")),
            }
            this.after_membership_change(cx);
            cx.notify();
        });
    }

    pub(super) fn open_rename_dialog(&mut self, conv: String, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.find_chat(&conv).filter(|c| c.titled).map(|c| c.title.clone()).unwrap_or_default();
        chat!(self).members_menu = None;
        self.rename_input.update(cx, |state, cx| state.set_value(current, window, cx));
        self.rename_dialog = Some(conv);
        self.rename_focus_pending = true;
        cx.notify();
    }

    /// Save the name in the dialog (empty takes the name away).
    pub(super) fn rename_group(&mut self, cx: &mut Context<Self>) {
        let Some(conv) = self.rename_dialog.take() else { return };
        let topic = self.rename_input.read(cx).value().trim().to_string();
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.set_topic(&conv, &topic).await }, move |this, result, cx| {
            this.enter(pane);
            if let Err(e) = result {
                this.status = Some(format!("Couldn't rename the group: {e:#}"));
            }
            this.after_membership_change(cx);
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn render_rename_dialog(&self, conv: String, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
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
        let _ = conv;
        let panel = v_flex()
            .w(px(400.))
            .max_w_full()
            .map(|d| t.glass_dialog(d))
            .rounded(px(12.))
            .border_1()
            .border_color(t.border_strong)
            .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px(px(20.)).pt(px(16.)).pb(px(4.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Name the group"))
            .child(
                div()
                    .px(px(20.))
                    .pb(px(10.))
                    .text_size(px(12.))
                    .text_color(t.text_tertiary)
                    .child("Everyone in the chat sees the name. Leave it empty to go back to the members' names."),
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
                    .child(Input::new(&self.rename_input).appearance(false)),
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
                        cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::RenameDialog, cx)),
                    ))
                    .child(button("Save", true).on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.rename_group(cx)))),
            );
        overlay::Overlay::modal("rename-dialog").render(panel.into_any_element(), overlay::Layer::RenameDialog, cx)
    }
}
