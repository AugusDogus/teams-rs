use super::*;

impl AppRoot {
    pub(in crate::ui) fn open_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = true;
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
        self.search_mode = SearchMode::All;
        self.search_query.clear();
        self.people_results.clear();
        self.message_hits.clear();
        cx.notify();
    }

    pub(super) fn run_people_search(&self, cx: &mut Context<Self>) {
        let q = self.search_query.trim().to_string();
        if q.len() < 2 {
            return;
        }
        let client = self.client.clone();
        let q2 = q.clone();
        self.spawn_api(
            cx,
            async move { client.search_people(&q).await },
            |this, result, cx| {
                if let Ok(people) = result {
                    this.people_results = people;
                    cx.notify();
                }
            },
        );
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.search_messages(&q2).await },
            |this, result, cx| {
                if let Ok(hits) = result {
                    this.message_hits = hits;
                    cx.notify();
                }
            },
        );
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
    pub(super) fn render_search_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let q = self.search_query.trim().to_lowercase();
        let people_only = self.search_mode == SearchMode::People;
        let forward_msg = match &self.search_mode {
            SearchMode::Forward(id) => Some(id.clone()),
            _ => None,
        };

        let chat_matches: Vec<ChatVm> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|tm| tm.channels.iter()))
            .filter(|c| q.is_empty() || c.title.to_lowercase().contains(&q))
            .take(8)
            .cloned()
            .collect();
        let chat_matches = if people_only { Vec::new() } else { chat_matches };
        let has_chats = !chat_matches.is_empty();

        let mut results = v_flex().p(px(6.)).gap(px(1.));
        if !chat_matches.is_empty() {
            results = results.child(overlay_section_label("Chats", t));
            for c in chat_matches {
                let avatar = self.look().chat_avatar_el(&c, 26.);
                let (id, title) = (c.id.clone(), c.title.clone());
                let fwd = forward_msg.clone();
                results = results.child(
                    overlay_row(SharedString::from(format!("sr-c-{}", c.id)), avatar, self.chat_title_el(&c), None, t, self.prefs.streamer_mode)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match &fwd {
                                Some(msg_id) => {
                                    let msg_id = msg_id.clone();
                                    this.forward_to(id.clone(), &msg_id, cx);
                                }
                                None => {
                                    this.close_search(cx);
                                    this.select_conversation(id.clone(), title.clone(), cx);
                                }
                            }
                        })),
                );
            }
        }
        if !self.people_results.is_empty() && forward_msg.is_none() {
            results = results.child(overlay_section_label("People", t));
            for p in &self.people_results {
                let avatar = self.avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 26., cx);
                let person = p.clone();
                results = results.child(
                    overlay_row(
                        SharedString::from(format!("sr-p-{}", p.object_id)),
                        avatar,
                        self.name_el(&p.display_name),
                        p.email.as_deref(),
                        t,
                        self.prefs.streamer_mode,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_person_chat(&person, cx))),
                );
            }
        }
        if !self.message_hits.is_empty() && !people_only && forward_msg.is_none() {
            results = results.child(overlay_section_label("Messages", t));
            for hit in &self.message_hits {
                let preview = html_to_text(&hit.preview).replace('\n', " ");
                let title = if hit.sender.is_empty() {
                    preview.clone().into_any_element()
                } else {
                    h_flex().child(self.name_el(&hit.sender)).child(format!(": {preview}")).into_any_element()
                };
                let conv = hit.conversation_id.clone();
                let sender = if hit.sender.is_empty() {
                    "Message".to_string()
                } else {
                    hit.sender.clone()
                };
                let subtitle: String = preview.chars().take(80).collect();
                results = results.child(
                    overlay_row(
                        SharedString::from(format!("sr-m-{}", conv)),
                        self.avatar_el(&self.shown_name(&sender), &conv, None, 26., cx),
                        title,
                        Some(subtitle.as_str()),
                        t,
                        self.prefs.streamer_mode,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_search(cx);
                        this.select_conversation(conv.clone(), "Chat".into(), cx);
                    })),
                );
            }
        }
        let empty = !has_chats
            && self.people_results.is_empty()
            && (people_only || self.message_hits.is_empty());
        if empty {
            results = results.child(
                div()
                    .p(px(16.))
                    .text_size(px(13.))
                    .text_color(t.text_tertiary)
                    .child(match (q.is_empty(), people_only) {
                        (true, true) => "Type a name to start a chat",
                        (true, false) => "Type to search messages, people, and chats",
                        (false, _) => "No matches",
                    }),
            );
        }

        div()
            .id("search-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.45))
            .flex()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| this.close_search(cx)))
            .child(
                v_flex()
                    .id("search-panel")
                    .mt(px(90.))
                    .w(px(560.))
                    .max_h(px(460.))
                    .bg(t.raised)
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
                            .child(
                                Icon::new(if people_only { IconName::Plus } else { IconName::Search })
                                    .size(px(16.))
                                    .text_color(t.text_tertiary),
                            )
                            .child(div().flex_1().child(Input::new(&self.search).appearance(false)))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(t.text_ghost)
                                    .child(if forward_msg.is_some() {
                                        "forward to · esc closes"
                                    } else if people_only {
                                        "new chat · esc closes"
                                    } else {
                                        "esc closes"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("search-results")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(results),
                    ),
            )
    }
}
