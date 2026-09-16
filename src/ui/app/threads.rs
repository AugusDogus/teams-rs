use super::*;

impl AppRoot {
    /// A thread just opened: make sure its replies' pictures are on their way.
    pub(super) fn fetch_thread_images(&mut self, root_id: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = chat!(self)
            .channel_threads
            .get(root_id)
            .map(|replies| replies.iter().flat_map(|m| m.images.iter().map(|i| i.id.clone())).collect())
            .unwrap_or_default();
        self.fetch_message_images(ids, cx);
    }

    /// The team a channel belongs to, when the conversation is a channel.
    pub(super) fn channel_team(&self, conv_id: &str) -> Option<String> {
        self.teams
            .iter()
            .find(|t| t.channels.iter().any(|c| c.id == conv_id))
            .map(|t| t.id.clone())
    }

    /// Channels: load the whole threads view (every root with its replies).
    /// Replies move threads around, so each refresh rebuilds the list; the
    /// generic transcript sync turns that into a splice.
    pub(super) fn load_channel_posts(&mut self, conv_id: String, team_id: String, silent: bool, cx: &mut Context<Self>) {
        if !silent {
            Self::begin_loading(&mut chat!(self).loading_messages_since, cx);
            cx.notify();
        }
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        let conv_for_check = conv_id.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.get_channel_posts(&conv_id, &team_id).await },
            move |this, result, cx| {
                this.enter(pane);
                if chat!(this).selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                match result {
                    Ok(page) => {
                        let (roots, threads, follows) = build_thread_view(&my_id, page.posts);
                        this.thread_follow.extend(follows);
                        let changed = roots != chat!(this).messages || threads != chat!(this).channel_threads;
                        if !silent {
                            chat!(this).loading_messages_since = None;
                        }
                        if changed || !silent {
                            let image_ids = roots
                                .iter()
                                .chain(threads.values().flatten())
                                .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
                                .collect();
                            chat!(this).messages = roots;
                            chat!(this).channel_threads = threads;
                            if chat!(this).open_thread.as_ref().is_some_and(|root| !chat!(this).messages.iter().any(|m| &m.id == root)) {
                                chat!(this).open_thread = None;
                            }
                            store::save(&format!("msg-{}.json", store::conv_key(&conv_for_check)), &chat!(this).messages);
                            store::save(&format!("threads-{}.json", store::conv_key(&conv_for_check)), &chat!(this).channel_threads);
                            this.fetch_message_images(image_ids, cx);
                            this.fetch_recording_thumbs(cx);
                            this.fetch_emoji_anims(cx);
                            this.fetch_reaction_art(cx);
                            this.learn_names_from_messages();
                            if !silent {
                                chat!(this).transcript_reset = true;
                            }
                            chat!(this).last_message_id = chat!(this).messages.last().map(|m| m.time.clone());
                            this.mark_open_conversation_read(cx);
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        if !silent {
                            chat!(this).loading_messages_since = None;
                        }
                        this.status = Some(format!("Couldn't load posts: {e}"));
                        cx.notify();
                    }
                }
            },
        );
    }

    /// The "N replies" pill under a channel root, opening its thread panel.
    pub(super) fn render_thread_pill(&self, msg: &MessageVm, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let root = msg.thread_root.as_deref()?;
        if root != msg.id {
            return None;
        }
        let replies = chat!(self).channel_threads.get(root);
        let count = replies.map(|r| r.len()).unwrap_or(0);
        let label = match count {
            0 => "Reply".to_string(),
            1 => "1 reply".to_string(),
            n => format!("{n} replies"),
        };
        let last_time = replies.and_then(|r| r.last()).map(|m| m.time.clone());
        let open = chat!(self).open_thread.as_deref() == Some(root);
        let id = msg.id.clone();
        let hover_bg = t.overlay;
        let pill = h_flex()
            .id(SharedString::from(format!("th-{}", msg.id)))
            .gap(px(6.))
            .mt(px(4.))
            .px(px(10.))
            .py(px(3.))
            .rounded(px(8.))
            .border_1()
            .border_color(if open { t.accent } else { t.border })
            .cursor_pointer()
            .hover(move |d| d.bg(hover_bg))
            .active(|d| d.opacity(0.65))
            .child(icon("reply", 13., t.accent))
            .child(div().text_size(px(12.5)).text_color(t.accent).child(label))
            .children(last_time.map(|time| div().text_size(px(11.)).text_color(t.text_tertiary).child(time)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if chat!(this).open_thread.is_none() && !crate::ui::motion::reduced() {
                    chat!(this).thread_slide = Some(WidthTween::new(0.));
                }
                chat!(this).open_thread = Some(id.clone());
                this.mark_thread_read_if_followed(&id, cx);
            this.fetch_thread_images(&chat!(this).open_thread.clone().unwrap_or_default(), cx);
                chat!(this).thread_focus_pending = true;
                cx.notify();
            }));
        Some(pill.into_any_element())
    }

    /// One message inside the thread panel: avatar, name and time, body.
    pub(super) fn render_thread_message(&self, m: &MessageVm, loc: MsgLoc, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let color_key = m.sender_id.clone().unwrap_or_else(|| m.sender.clone());
        let name = if m.from_me { self.my_name.clone() } else { m.sender.clone() };
        let hovered = chat!(self).hovered_msg.as_ref() == Some(&loc);
        // The same hover bar and menu as the transcript's, on the whole row.
        let toolbar = (hovered && self.lightbox.is_none()).then(|| self.render_msg_toolbar(loc.clone(), cx));
        let (l_hover, l_move, l_menu) = (loc.clone(), loc.clone(), loc.clone());
        h_flex()
            .id(SharedString::from(format!("thread-msg-{}", loc.key())))
            .relative()
            .pt(px(8.))
            .mt(px(-8.))
            .when(hovered, |d| d.child(zone_recorder(&chat!(self).msg_hover.anchor_zone)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.note_hover(l_hover.clone(), *h, cx)))
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_hover(l_move.clone(), true, cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_msg_menu(l_menu.clone(), e.position, cx)),
            )
            .children(toolbar)
            .items_start()
            .gap(px(8.))
            .child(div().pt(px(2.)).child(self.look().avatar_el(&self.shown_name(&name), &color_key, m.sender_id.as_deref(), 26.)))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(self.name_el(&name)))
                            .child(div().text_size(px(10.5)).text_color(t.text_ghost).child(m.time.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .child(
                                TextView::html(SharedString::from(format!("tp-{}", m.id)), m.html.clone())
                                    .selectable(true)
                                    .style(Self::body_text_style(t))
                                    .spanning_copy_text(format!("{}{}", self.message_copy_context(m), crate::util::html_to_markdown(&m.html))),
                            ),
                    )
                    // The panel's column: its width less padding, avatar and gap.
                    .children(self.render_msg_images(m, t, self.prefs.thread_panel_w - 28. - 26. - 8. - 4., None, cx))
                    .when(!m.reactions.is_empty(), |d| {
                        d.child(self.render_reactions(m, *t, cx))
                    }),
            )
            .into_any_element()
    }

    /// The thread panel: the root post and its replies with a reply box,
    /// beside the feed like the official client's.
    pub(super) fn render_thread_panel(&self, root_id: &str, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let root = chat!(self).messages.iter().find(|m| m.id == root_id);
        let replies = chat!(self).channel_threads.get(root_id);
        // Room above the first row for its hover bar, which sits above the
        // message it belongs to.
        let mut items = v_flex().gap(px(14.)).px(px(14.)).pt(px(34.)).pb(px(14.));
        if let Some(root) = root {
            items = items.child(self.render_thread_message(root, MsgLoc::ThreadRoot { root: root_id.to_string() }, &t, cx));
            if replies.is_some_and(|r| !r.is_empty()) {
                items = items.child(div().h(px(1.)).bg(t.border));
            }
        }
        for (ix, reply) in replies.into_iter().flatten().enumerate() {
            let loc = MsgLoc::Thread { root: root_id.to_string(), ix };
            items = items.child(self.render_thread_message(reply, loc, &t, cx));
        }
        let hover_bg = t.overlay;
        // Clipped to the sliding width while opening; the content keeps its
        // resting width so nothing reflows mid-slide.
        // Dragging the panel's edge resizes it; the width is kept in prefs.
        let resize_handle = div()
            .id("thread-resize")
            .absolute()
            .left(px(-4.))
            .top_0()
            .bottom_0()
            .w(px(8.))
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    chat!(this).thread_resize = Some((f32::from(e.position.x), this.prefs.thread_panel_w));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let panel = v_flex()
            .w(px(self.prefs.thread_panel_w))
            .relative()
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.))
                    .h(px(40.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Thread"))
                    .child(div().flex_1())
                    .child({
                        let following = self.thread_follow.get(root_id).is_some_and(|f| f.following());
                        let root = root_id.to_string();
                        div()
                            .id("thread-follow")
                            .px(px(8.))
                            .py(px(3.))
                            .mr(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if following { t.accent } else { t.border })
                            .text_size(px(12.))
                            .text_color(if following { t.accent } else { t.text_secondary })
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(if following { "Following" } else { "Follow" })
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_thread_follow(&root, cx)))
                    })
                    .child(
                        div()
                            .id("thread-close")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                chat!(this).open_thread = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("thread-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&chat!(self).thread_scroll)
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        chat!(this).thread_smooth.on_wheel(&ScrollTarget::from(&chat!(this).thread_scroll), e, window.viewport_size(), true);
                        cx.notify();
                    }))
                    .map(|d| self.autoscroll_on_middle_click(d, &ScrollTarget::from(&chat!(self).thread_scroll), cx))
                    .child(items),
            )
            .child(
                div()
                    .relative()
                    .p(px(10.))
                    .border_t_1()
                    .border_color(t.border)
                    // The @mention picker over the box while an `@query` is typed.
                    .when_some(chat!(self).mention_picker.as_ref().filter(|p| p.target == MentionBox::Thread), |d, state| {
                        let look = self.look();
                        let cx_ref: &Context<Self> = cx;
                        let list = super::super::composer::mention_picker_list(&t, &look, state, &|ix| {
                            Box::new(cx_ref.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.pick_mention(ix, cx);
                            }))
                        });
                        d.child(div().absolute().left(px(10.)).bottom(gpui::relative(1.)).pb(px(2.)).w(px(280.)).occlude().child(list))
                    })
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border)
                            .bg(t.raised)
                            .child(Textarea::new(&chat!(self).thread_input).appearance(false)),
                    ),
            );
        div().w(px(width)).flex_none().h_full().overflow_hidden().child(panel.child(resize_handle)).into_any_element()
    }

    /// Send the thread panel's reply: to the chain's own conversation
    /// (`…;messageid=<root>`), as classic clients post channel replies.
    pub(super) fn send_thread_reply(&mut self, cx: &mut Context<Self>) {
        if chat!(self).thread_sending {
            return;
        }
        let (Some(conv_id), Some(root)) = (chat!(self).selected.clone(), chat!(self).open_thread.clone()) else { return };
        let text = chat!(self).thread_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let picked = std::mem::take(&mut chat!(self).thread_mentions);
        let (html, mentions) = crate::util::compose_html_mentions(&text, &picked);
        chat!(self).thread_sending = true;
        chat!(self).thread_clear_pending = true;
        chat!(self).mention_picker = None;
        cx.notify();
        let client = self.client.clone();
        let target = format!("{conv_id};messageid={root}");
        // Editing a reply: the thread's box sends the edit instead.
        if let Some(edit_id) = chat!(self).thread_editing.take() {
            let pane = self.pane;
            self.spawn_api(
                cx,
                async move { client.edit_message(&target, &edit_id, &html, mentions.as_deref()).await },
                move |this, result, cx| {
                    this.enter(pane);
                    chat!(this).thread_sending = false;
                    if let Err(e) = result {
                        this.status = Some(format!("Edit failed: {e}"));
                    }
                    this.load_messages(true, cx);
                },
            );
            return;
        }
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move {
                let mut properties = serde_json::Map::new();
                if let Some(m) = mentions {
                    properties.insert("mentions".into(), serde_json::Value::String(m));
                }
                client.send_message_with(&target, &html, serde_json::Value::Object(properties), &[]).await
            },
            move |this, result, cx| {
                this.enter(pane);
                chat!(this).thread_sending = false;
                match result {
                    Ok(()) => this.load_messages(true, cx),
                    Err(e) => this.status = Some(format!("Reply failed: {e}")),
                }
                cx.notify();
            },
        );
    }
}
