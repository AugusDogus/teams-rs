//! Deleting a message asks first, as Discord does: a dialog with the
//! message's words, Delete and Cancel. Holding Shift while clicking
//! "Delete message" skips the question, and a setting turns it off.

use super::*;

/// The message a pane's dialog asks about.
#[derive(Clone)]
pub(in crate::ui) struct DeleteConfirm {
    msg_id: String,
    /// The message's words, for the dialog to show which one it is.
    preview: String,
}

impl AppRoot {
    /// Delete the current pane's message at `loc`, asking first unless
    /// the setting is off or the question is skipped (`skip_confirm`:
    /// Shift was held).
    pub(in crate::ui) fn request_delete_message(&mut self, loc: MsgLoc, skip_confirm: bool, cx: &mut Context<Self>) {
        let Some(msg) = self.msg_at(&loc).filter(|m| m.from_me) else { return };
        let msg_id = msg.id.clone();
        if skip_confirm || !self.prefs.confirm_delete {
            self.delete_message_by_id(&msg_id, cx);
            return;
        }
        let preview = html_to_text(&msg.html).trim().to_string();
        chat!(self).delete_confirm = Some(DeleteConfirm { msg_id, preview });
        cx.notify();
    }

    /// The dialog's Delete (and Enter): the message it asked about goes.
    /// `pane` is the dialog's.
    pub(in crate::ui) fn confirm_delete_message(&mut self, pane: Pane, cx: &mut Context<Self>) {
        self.enter(pane);
        let Some(confirm) = chat!(self).delete_confirm.take() else { return };
        self.delete_message_by_id(&confirm.msg_id, cx);
        chat!(self).composer_focus_pending = true;
        cx.notify();
    }

    /// Enter with a delete dialog open, in whichever pane: it is
    /// confirmed. False when none is open.
    pub(super) fn confirm_open_delete(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(pane) = [Pane::Main, Pane::Thread, Pane::Meeting].into_iter().find(|p| self.chat_at(*p).delete_confirm.is_some()) else { return false };
        self.confirm_delete_message(pane, cx);
        true
    }

    /// The current pane's message with this id is deleted. An edit of it
    /// under way ends with it.
    fn delete_message_by_id(&mut self, msg_id: &str, cx: &mut Context<Self>) {
        let Some(loc) = self.locate_by_id(msg_id) else { return };
        if chat!(self).editing_msg.as_deref() == Some(msg_id) {
            self.cancel_compose_context(cx);
        }
        self.delete_own_message(loc, cx);
    }

    pub(super) fn render_delete_confirm(&self, confirm: DeleteConfirm, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let pane = self.pane;
        let hover_bg = t.overlay;
        let button = |id: &'static str, text: &'static str| div().id(id).a11y_button(text).px(px(14.)).py(px(6.)).rounded(px(6.)).text_size(px(13.)).cursor_pointer().border_1().child(text);
        let panel = v_flex()
            .w(px(420.))
            .max_w_full()
            .map(|d| t.glass_dialog(d))
            .rounded(px(12.))
            .border_1()
            .border_color(t.border_strong)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px(px(20.)).pt(px(16.)).pb(px(4.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Delete message"))
            .child(div().px(px(20.)).pb(px(10.)).text_size(px(13.)).text_color(t.text_secondary).child("Are you sure you want to delete this message?"))
            .when(!confirm.preview.is_empty(), |d| {
                d.child(
                    div()
                        .mx(px(20.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.border)
                        .bg(t.canvas)
                        .text_size(px(13.))
                        .line_height(px(19.))
                        .text_color(t.text)
                        .line_clamp(3)
                        .child(confirm.preview.clone()),
                )
            })
            .child(div().px(px(20.)).pt(px(10.)).text_size(px(12.)).text_color(t.text_tertiary).child("Tip: hold Shift while clicking Delete message to skip this."))
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(16.))
                    .child(button("delete-confirm-cancel", "Cancel").border_color(t.border).hover(move |d| d.bg(hover_bg)).on_click(cx.listener(move |this, _, _, cx| {
                        this.enter(pane);
                        this.close_layer(overlay::Layer::DeleteConfirm, cx);
                    })))
                    .child(
                        button("delete-confirm-delete", "Delete")
                            .border_color(t.danger)
                            .bg(t.danger)
                            .text_color(gpui::white())
                            .hover(|d| d.opacity(0.9))
                            .on_click(cx.listener(move |this, _, _, cx| this.confirm_delete_message(pane, cx))),
                    ),
            );
        overlay::Overlay::modal("delete-confirm").render(panel.into_any_element(), overlay::Layer::DeleteConfirm, cx)
    }

    pub(in crate::ui) fn toggle_confirm_delete_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.confirm_delete = !self.prefs.confirm_delete;
        self.prefs.save();
        cx.notify();
    }
}
