use rune::{El, Key, col, text};
use anomaly_rune_ui::{Button, ButtonTone, ModalPanel, ModalWidth};

use crate::chrome;
use crate::layers::Layer;
use crate::look::{self, Look};
use crate::state::{Pane, Teams};

#[derive(Debug)]
pub(crate) struct DeleteConfirm {
    pane: Pane,
    conversation: String,
    id: String,
    preview: String,
}

impl Teams {
    pub(crate) fn request_message_delete(&mut self, pane: Pane, id: &str, skip_confirm: bool) {
        let model = self.m.read();
        let Some(conv) = model.panes[pane.ix()].conv.as_ref() else { return };
        let Some(message) = conv.messages().iter().find(|message| message.id == id && message.from_me && !message.pending) else { return };
        if skip_confirm || !model.prefs.confirm_delete.unwrap_or(true) {
            drop(model);
            self.delete_own_message(pane, id);
            return;
        }
        let preview = teams_core::util::html_to_text(&message.html);
        self.ui.layers.delete_confirm = Some(DeleteConfirm { pane, conversation: conv.id.clone(), id: message.id.clone(), preview });
    }

    fn confirm_message_delete(&mut self) {
        let Some(confirm) = self.ui.layers.delete_confirm.take() else { return };
        if self.open_id(confirm.pane).as_deref() == Some(confirm.conversation.as_str()) {
            self.delete_own_message(confirm.pane, &confirm.id);
        }
    }
}

pub(crate) fn view(s: &Teams) -> Option<El> {
    let confirmation = s.ui.layers.delete_confirm.as_ref()?;
    let t = Look::current();
    let preview = if t.streamer { crate::streamer::scramble_names(&confirmation.preview, &s.known_names(confirmation.pane)) } else { confirmation.preview.clone() };
    let close = |s: &mut Teams| s.close_layer(Layer::DeleteConfirm);
    let cancel = Button::new("Cancel").tone(ButtonTone::Ghost).on_press(close).build(t.paint()).key("delete-confirm-cancel");
    let delete = Button::new("Delete").tone(ButtonTone::Danger).on_press(Teams::confirm_message_delete)
        .build(t.paint()).key("delete-confirm-delete");
    let body = col().w_full().gap(8.0)
        .children((!preview.trim().is_empty()).then(|| text(preview).font(look::BODY).color(t.text).max_lines(3).padding(8.0).fill(t.inset)))
        .child(text("Hold Shift while choosing Delete message to skip this step.").font(look::SMALL).color(t.secondary).wrap());
    let panel = ModalPanel::alert("delete-confirm-dialog", "Delete message", ModalWidth::Narrow)
        .description("Are you sure you want to delete this message?")
        .body(body).button(cancel).button(delete).close_button(close).build(t.paint())
        .on_key(|s: &mut Teams, event, _| {
            if event.key != Key::Enter { return false; }
            s.confirm_message_delete();
            true
        });
    Some(chrome::sheet(&t, "delete-confirm", panel, close))
}
