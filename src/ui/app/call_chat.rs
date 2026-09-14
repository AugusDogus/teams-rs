//! The meeting chat beside a call, as the official client's Chat button
//! opens it: the conversation's newest messages in a panel at the stage's
//! side, refreshed as pushes arrive, and a box to write into it. It keeps
//! its own copy of the messages so it works whichever chat is selected
//! behind the call, and in the meeting's own window.

use super::*;

pub(super) const CALL_CHAT_W: f32 = 340.;

impl AppRoot {
    /// The conversation a call's chat is: a direct call's 1:1 chat, or the
    /// meeting's thread once the call knows it.
    pub(super) fn call_chat_conv(&self) -> Option<String> {
        self.call_chat_direct.clone().or_else(|| self.call.as_ref().and_then(|c| c.thread_id()))
    }

    pub(super) fn toggle_call_chat(&mut self, cx: &mut Context<Self>) {
        self.call_chat_open = !self.call_chat_open;
        if self.call_chat_open {
            self.call_people_open = false;
            self.call_chat_unseen = 0;
            self.call_chat_focus_pending = true;
            self.load_call_chat(cx);
        }
        cx.notify();
    }

    /// A push for some conversation: the call's chat refreshes if it is
    /// the one, or counts the message when the panel is closed.
    pub(super) fn note_call_chat_push(&mut self, conv_id: &str, sender_mri: Option<&str>, cx: &mut Context<Self>) {
        if self.call.is_none() || self.call_chat_conv().as_deref() != Some(conv_id) {
            return;
        }
        if self.call_chat_open {
            self.load_call_chat(cx);
        } else if sender_mri.is_some_and(|s| s != format!("8:orgid:{}", self.my_id)) {
            self.call_chat_unseen += 1;
            cx.notify();
        }
    }

    /// Fetch the chat's newest page.
    pub(super) fn load_call_chat(&mut self, cx: &mut Context<Self>) {
        let Some(conv) = self.call_chat_conv() else { return };
        let client = self.client.clone();
        let my_id = self.my_id.clone();
        let conv_for_check = conv.clone();
        self.spawn_api(cx, async move { client.get_messages_page(&conv, 50).await }, move |this, result, cx| {
            if this.call.is_none() || this.call_chat_conv().as_deref() != Some(conv_for_check.as_str()) {
                return;
            }
            match result {
                Ok(page) => {
                    let msgs = build_message_list(&my_id, page.messages);
                    let senders: Vec<String> = msgs.iter().filter_map(|m| m.sender_id.clone()).collect();
                    let images: Vec<String> = msgs.iter().flat_map(|m| m.images.iter().map(|i| i.id.clone())).collect();
                    let newest_changed = msgs.last().map(|m| m.id.as_str()) != this.call_chat.last().map(|m| m.id.as_str());
                    this.call_chat = msgs;
                    this.fetch_avatars_for(senders, cx);
                    this.fetch_message_images(images, cx);
                    if newest_changed {
                        this.call_chat_scroll.scroll_to_bottom();
                    }
                    cx.notify();
                }
                Err(e) => log::warn!("meeting chat: {e:#}"),
            }
        });
    }

    /// Send the panel's box to the chat.
    pub(super) fn send_call_chat(&mut self, cx: &mut Context<Self>) {
        if self.call_chat_sending {
            return;
        }
        let Some(conv) = self.call_chat_conv() else { return };
        let text = self.call_chat_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let html = crate::util::compose_html(&text);
        self.call_chat_sending = true;
        self.call_chat_clear_pending = true;
        cx.notify();
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.send_message(&conv, &html).await }, |this, result, cx| {
            this.call_chat_sending = false;
            match result {
                Ok(()) => this.load_call_chat(cx),
                Err(e) => this.status = Some(format!("Message not sent: {e}")),
            }
            cx.notify();
        });
    }

    pub(super) fn render_call_chat_panel(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let mut items = v_flex().gap(px(14.)).px(px(14.)).py(px(14.));
        if self.call_chat.is_empty() {
            items = items.child(div().py(px(20.)).text_size(px(12.5)).text_color(t.text_tertiary).text_center().child("No messages yet"));
        }
        for m in &self.call_chat {
            items = items.child(self.render_call_chat_message(m, &t, cx));
        }
        v_flex()
            .w(px(CALL_CHAT_W))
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
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Chat"))
                    .child(
                        div()
                            .id("call-chat-close")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_call_chat(cx))),
                    ),
            )
            .child(
                div()
                    .id("call-chat-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.call_chat_scroll)
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        this.call_chat_smooth.on_wheel(&ScrollTarget::from(&this.call_chat_scroll), e, window.viewport_size(), true);
                        cx.notify();
                    }))
                    .map(|d| self.autoscroll_on_middle_click(d, &ScrollTarget::from(&self.call_chat_scroll), cx))
                    .child(items),
            )
            .child(
                div().p(px(10.)).border_t_1().border_color(t.border).child(
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.border)
                        .bg(t.raised)
                        .child(Textarea::new(&self.call_chat_input).appearance(false)),
                ),
            )
            .into_any_element()
    }

    /// One message: face, name and time, the body, its pictures. Plainer
    /// than the transcript's (no hover bar or menu): the call has the
    /// pointer's attention.
    fn render_call_chat_message(&self, m: &MessageVm, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(event) = &m.call_event {
            return self.render_call_event(m, event, cx);
        }
        let color_key = m.sender_id.clone().unwrap_or_else(|| m.sender.clone());
        let name = if m.from_me { self.my_name.clone() } else { m.sender.clone() };
        h_flex()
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
                            .child(TextView::html(SharedString::from(format!("cc-{}", m.id)), m.html.clone()).selectable(true)),
                    )
                    // The panel's column: its width less padding, avatar and gap.
                    .children(self.render_msg_images(m, t, CALL_CHAT_W - 28. - 26. - 8. - 4., cx))
                    .children(self.render_file_cards(m, t, cx)),
            )
            .into_any_element()
    }
}
