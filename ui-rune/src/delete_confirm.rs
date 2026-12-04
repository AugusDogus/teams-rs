use rune::{El, Key, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};

use crate::chrome::{self, Dialog, Tone};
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
    let cancel = Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Large)
        .on_press(|s: &mut Teams| s.close_layer(Layer::DeleteConfirm)).build(&t.kit).key("delete-confirm-cancel");
    let delete = chrome::filled(&t.kit, "Delete", None, Tone::Danger).key("delete-confirm-delete").h(30.0)
        .on_press(|s: &mut Teams| s.confirm_message_delete());
    Some(Dialog::new("delete-confirm", "Delete message", |s: &mut Teams| s.close_layer(Layer::DeleteConfirm))
        .description("Are you sure you want to delete this message?")
        .width(420.0)
        .keys(|s, event| {
            if event.key != Key::Enter { return false; }
            s.confirm_message_delete();
            true
        })
        .child(col().w_full().px(16.0).pb(16.0).gap(8.0)
            .children((!preview.trim().is_empty()).then(|| text(preview).font(look::BODY).color(t.text).wrap().max_h(62.0).clip_rounded(0.0).padding(8.0).fill(t.inset)))
            .child(text("Hold Shift while choosing Delete message to skip this step.").font(look::SMALL).color(t.secondary).wrap())
            .child(row().gap(6.0).justify_end().child(cancel).child(delete)))
        .build(&t))
}
