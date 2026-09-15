//! The meeting chat beside a call, as the official client's Chat button
//! opens it: the conversation itself, with everything the main chat has
//! (the hover bar, reactions, replies, pictures, GIFs, mentions, the
//! thread panel), because it is the main chat's transcript and composer
//! drawn in the panel. Opening the panel selects the conversation; while
//! the meeting has its own window, the main window's chat pane stands
//! aside so the transcript is drawn in one place.

use super::*;

pub(super) const CALL_CHAT_W: f32 = 380.;

impl AppRoot {
    /// The conversation a call's chat is: a direct call's 1:1 chat, or the
    /// meeting's thread once the call knows it.
    pub(super) fn call_chat_conv(&self) -> Option<String> {
        self.call_chat_direct.clone().or_else(|| self.call.as_ref().and_then(|c| c.thread_id()))
    }

    /// The main window's chat pane is showing this conversation in the
    /// meeting window instead.
    pub(super) fn call_chat_elsewhere(&self) -> bool {
        self.call_in_own_window() && self.call_chat_open && self.selected.is_some() && self.selected == self.call_chat_conv()
    }

    pub(super) fn toggle_call_chat(&mut self, cx: &mut Context<Self>) {
        self.call_chat_open = !self.call_chat_open;
        if self.call_chat_open {
            self.call_people_open = false;
            self.call_chat_unseen = 0;
            if let Some(conv) = self.call_chat_conv() {
                if self.selected.as_deref() != Some(conv.as_str()) {
                    let title = self.find_chat(&conv).map(|c| c.title.clone()).unwrap_or_else(|| self.call_title.clone());
                    self.select_conversation(conv, title, cx);
                }
            }
            self.call_chat_focus_pending = true;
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

    /// Whether the open chat is being drawn in the call's chat panel (a
    /// narrow one, so the composer keeps its buttons and drops its hint).
    pub(in crate::ui) fn call_chat_showing(&self) -> bool {
        self.call_chat_open && self.selected.is_some() && self.selected == self.call_chat_conv()
    }

    pub(super) fn render_call_chat_panel(&mut self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let showing = self.selected.is_some() && self.selected == self.call_chat_conv();
        let body: AnyElement = if showing {
            self.render_transcript(cx).into_any_element()
        } else {
            div()
                .p(px(14.))
                .text_size(px(12.5))
                .text_color(t.text_tertiary)
                .child(if self.call_chat_conv().is_some() { "Opening the chat…" } else { "This call has no chat yet." })
                .into_any_element()
        };
        v_flex()
            .w(px(CALL_CHAT_W))
            .flex_none()
            .h_full()
            .min_h_0()
            .border_l_1()
            .border_color(t.border)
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
            .into_any_element()
    }
}
