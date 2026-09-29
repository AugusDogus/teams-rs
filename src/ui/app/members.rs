//! A group chat's membership: adding and removing people, naming the
//! group, leaving it. The requests are the official client's.

use super::*;

/// A group not yet made: the others' object ids after this, sorted.
pub(super) const DRAFT_PREFIX: &str = "draft:";

/// The others in a draft group's id, or `None` for a real conversation.
pub(super) fn draft_members(conv_id: &str) -> Option<Vec<String>> {
    conv_id.strip_prefix(DRAFT_PREFIX).map(|rest| rest.split(',').filter(|s| !s.is_empty()).map(String::from).collect())
}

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

    /// Ask how much history the person is to see, then add them: the
    /// official client's dialog on a pick (none, the last so many days, all).
    pub(super) fn open_add_member_dialog(&mut self, conv: String, person: Person, cx: &mut Context<Self>) {
        chat!(self).add_history = HistoryShare::None;
        self.add_member_dialog = Some((conv, person));
        cx.notify();
    }

    pub(super) fn render_add_member_dialog(&self, conv: String, person: Person, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let mode = chat!(self).add_history;
        let days = match mode {
            HistoryShare::Days(n) => n,
            _ => 7,
        };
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
        // A choice: a radio dot and its words, the whole row a target.
        let choice = |id: &'static str, label: AnyElement, on: bool| {
            h_flex()
                .id(id)
                .gap(px(10.))
                .items_center()
                .px(px(20.))
                .py(px(7.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(
                    div()
                        .size(px(16.))
                        .rounded_full()
                        .border_2()
                        .border_color(if on { t.accent } else { t.border_strong })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(on, |d| d.child(div().size(px(8.)).rounded_full().bg(t.accent))),
                )
                .child(div().text_size(px(13.)).text_color(t.text).child(label))
        };
        let stepper = |id: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .size(px(20.))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .text_color(t.text_secondary)
                .cursor_pointer()
                .border_1()
                .border_color(t.border)
                .hover(move |d| d.bg(hover_bg))
                .child(glyph)
        };
        let days_label = h_flex()
            .gap(px(6.))
            .items_center()
            .child("Include history from the past")
            .child(stepper("hist-less", "−").on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                chat!(this).add_history = HistoryShare::Days(days.saturating_sub(1).max(1));
                cx.notify();
            })))
            .child(div().min_w(px(20.)).text_align(gpui::TextAlign::Center).child(format!("{days}")))
            .child(stepper("hist-more", "+").on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                chat!(this).add_history = HistoryShare::Days((days + 1).min(365));
                cx.notify();
            })))
            .child(if days == 1 { "day" } else { "days" })
            .into_any_element();
        let (conv_add, person_add) = (conv.clone(), person.clone());
        let panel = v_flex()
            .w(px(440.))
            .max_w_full()
            .map(|d| t.glass_dialog(d))
            .rounded(px(12.))
            .border_1()
            .border_color(t.border_strong)
            .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(20.))
                    .pt(px(16.))
                    .pb(px(4.))
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Add {} to the chat", person.display_name)),
            )
            .child(div().px(px(20.)).pb(px(10.)).text_size(px(12.)).text_color(t.text_tertiary).child("How much of the chat's history should they see?"))
            .child(choice("hist-none", div().child("Don't include chat history").into_any_element(), mode == HistoryShare::None).on_click(cx.listener(|this, _, _, cx| {
                chat!(this).add_history = HistoryShare::None;
                cx.notify();
            })))
            .child(choice("hist-days", days_label, matches!(mode, HistoryShare::Days(_))).on_click(cx.listener(move |this, _, _, cx| {
                if !matches!(chat!(this).add_history, HistoryShare::Days(_)) {
                    chat!(this).add_history = HistoryShare::Days(days);
                    cx.notify();
                }
            })))
            .child(choice("hist-all", div().child("Include all chat history").into_any_element(), mode == HistoryShare::All).on_click(cx.listener(|this, _, _, cx| {
                chat!(this).add_history = HistoryShare::All;
                cx.notify();
            })))
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(16.))
                    .child(button("Cancel", false).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::AddMemberDialog, cx)),
                    ))
                    .child(button("Add", true).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.add_member_dialog = None;
                            this.add_member(conv_add.clone(), person_add.clone(), cx);
                        }),
                    )),
            );
        overlay::Overlay::modal("add-member-dialog").render(panel.into_any_element(), overlay::Layer::AddMemberDialog, cx)
    }

    /// "Augie added Iris Halden to the chat and shared all of its history":
    /// the line the official client draws for a membership change.
    pub(super) fn render_member_event(&self, msg: &MessageVm, event: &MemberEvent, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let name_of = |id: &str| -> String {
            if id == self.my_id {
                "You".to_string()
            } else {
                self.names.get(id).cloned().unwrap_or_else(|| "Someone".into())
            }
        };
        let list = |ids: &[String]| -> String {
            let names: Vec<String> = ids.iter().map(|id| name_of(id).to_string()).collect();
            match names.len() {
                0 => "someone".into(),
                1 => names[0].clone(),
                n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
            }
        };
        let by = event.initiator.as_deref();
        let self_service = event.targets.len() == 1 && by == Some(event.targets[0].as_str());
        let mut text = match (event.added, self_service, by) {
            (true, true, _) => format!("{} joined the chat", list(&event.targets)),
            (true, false, Some(who)) => format!("{} added {} to the chat", name_of(who), list(&event.targets)),
            (true, false, None) => format!("{} was added to the chat", list(&event.targets)),
            (false, true, _) => format!("{} left the chat", list(&event.targets)),
            (false, false, Some(who)) => format!("{} removed {} from the chat", name_of(who), list(&event.targets)),
            (false, false, None) => format!("{} was removed from the chat", list(&event.targets)),
        };
        if event.added && !self_service {
            match event.history {
                Some(-1) => text.push_str(" and shared all chat history"),
                Some(ms) if ms > 0 => {
                    if let Some(from) = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms) {
                        text.push_str(&format!(" and shared chat history from {}", from.with_timezone(&chrono::Local).format("%b %-d")));
                    }
                }
                _ => {}
            }
        }
        // "You" reads as "you" mid-sentence.
        let text = text.replacen(" You ", " you ", 1);
        h_flex()
            .gap(px(8.))
            .items_center()
            .pt(px(10.))
            .pb(px(2.))
            .pl(px(4.))
            .text_size(px(12.))
            .text_color(t.text_tertiary)
            .child(icon("users", 14., t.text_ghost))
            .child(div().text_color(t.text_ghost).child(msg.time.clone()))
            .child(div().child(text))
            .into_any_element()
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

    /// The unnamed group of exactly `people` and me, if one is listed.
    pub(super) fn existing_group_of(&self, people: &[Person]) -> Option<(String, String)> {
        let wanted: HashSet<&str> = people.iter().map(|p| p.object_id.as_str()).collect();
        self.folders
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
            .map(|c| (c.id.clone(), c.title.clone()))
    }

    /// A new group of `people` and me, as the web client starts one: a
    /// chat to write in now, the thread itself made when the first message
    /// is sent (`send_payload`), so a pick that is never written to leaves
    /// nothing behind and no one is added to anything.
    pub(super) fn start_group_draft(&mut self, people: Vec<Person>, cx: &mut Context<Self>) {
        if people.len() < 2 {
            return;
        }
        let mut ids: Vec<String> = people.iter().map(|p| p.object_id.clone()).collect();
        ids.sort();
        let id = format!("{DRAFT_PREFIX}{}", ids.join(","));
        let title = people.iter().map(|p| p.display_name.as_str()).collect::<Vec<_>>().join(", ");
        for p in &people {
            self.names.entry(p.object_id.clone()).or_insert_with(|| p.display_name.clone());
        }
        let mut row = super::vm::synthesize_chat(&id, &self.my_id, &self.my_name);
        row.title = title.clone();
        row.titled = false;
        row.member_ids = ids;
        row.last_time = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        self.recent.retain(|c| c.id != id);
        self.recent.insert(0, row);
        self.select_conversation(id, title, cx);
    }

    /// The thread made for a draft group's first message takes the draft's
    /// place: its row, the selection, and the message just shown as sent.
    pub(super) fn draft_became(&mut self, draft: &str, thread: String, cx: &mut Context<Self>) {
        for c in self.recent.iter_mut().chain(self.folders.iter_mut().flat_map(|f| f.chats.iter_mut())) {
            if c.id == draft {
                c.id = thread.clone();
            }
        }
        if chat!(self).selected.as_deref() == Some(draft) {
            chat!(self).selected = Some(thread.clone());
        }
        if let Some(d) = self.drafts.remove(draft) {
            self.drafts.insert(thread.clone(), d);
        }
        self.after_membership_change(cx);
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
