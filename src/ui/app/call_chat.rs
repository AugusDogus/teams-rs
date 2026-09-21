//! The meeting chat beside a call, as the official client's Chat button
//! opens it: the conversation itself, with everything the main chat has
//! (the hover bar, reactions, replies, pictures, GIFs, mentions), drawn
//! from the meeting pane (see `pane.rs`), a chat of its own, so the main
//! window's chat stays as it was.

use super::*;

pub(super) const CALL_CHAT_W: f32 = 380.;

impl AppRoot {
    /// The conversation a call's chat is: a direct call's 1:1 chat, or the
    /// meeting's thread once the call knows it.
    pub(super) fn call_chat_conv(&self) -> Option<String> {
        self.call_chat_direct.clone().or_else(|| self.call.as_ref().and_then(|c| c.thread_id()))
    }

    /// The meeting pane on the call's chat, when the call knows it.
    fn open_call_chat(&mut self, cx: &mut Context<Self>) {
        let Some(conv) = self.call_chat_conv() else { return };
        let prev = self.pane;
        self.enter(Pane::Meeting);
        if chat!(self).selected.as_deref() != Some(conv.as_str()) {
            let title = self.find_chat(&conv).map(|c| c.title.clone()).unwrap_or_else(|| self.call_title.clone());
            self.select_conversation(conv, title, cx);
        }
        self.enter(prev);
    }

    pub(super) fn toggle_call_chat(&mut self, cx: &mut Context<Self>) {
        self.call_chat_open = !self.call_chat_open;
        if self.call_chat_open {
            self.call_people_open = false;
            self.call_notes_open = false;
            self.call_chat_unseen = 0;
            self.open_call_chat(cx);
            self.panes[Pane::Meeting as usize].composer_focus_pending = true;
        }
        cx.notify();
    }

    /// A push for some conversation: while the panel is closed, count a
    /// message to the call's chat from someone else.
    pub(super) fn note_call_chat_push(&mut self, conv_id: &str, sender_mri: Option<&str>, cx: &mut Context<Self>) {
        if self.call.is_none() || self.call_chat_open || self.call_chat_conv().as_deref() != Some(conv_id) {
            return;
        }
        if sender_mri.is_some_and(|s| s != format!("8:orgid:{}", self.my_id)) {
            self.call_chat_unseen += 1;
            cx.notify();
        }
    }

    pub(super) fn render_call_chat_panel(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        // A meeting's thread may only be known once the call is: open it as it comes.
        self.open_call_chat(cx);
        let prev = self.pane;
        self.enter(Pane::Meeting);
        let body: AnyElement = if chat!(self).selected.is_some() {
            self.render_transcript(cx).into_any_element()
        } else {
            div().p(px(14.)).text_size(px(12.5)).text_color(t.text_tertiary).child("This call has no chat yet.").into_any_element()
        };
        let panel = v_flex()
            .w(px(self.prefs.call_panel_w))
            .flex_none()
            .h_full()
            .min_h_0()
            .relative()
            .border_l_1()
            .border_color(t.border)
            // What happens in the panel happens to the meeting pane.
            .child(self.pane_scope(Pane::Meeting, cx))
            .capture_key_down(cx.listener(|this, _: &gpui::KeyDownEvent, _, _| this.enter(Pane::Meeting)))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.))
                    .h(px(40.))
                    .flex_none()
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
            .child(div().flex_1().min_h_0().min_w_0().child(body))
            .into_any_element();
        self.enter(prev);
        panel
    }
}
