//! Sending, editing and deleting, as the GPUI app's composer does
//! (`send_current_message`, `show_pending_message`, `send_payload`,
//! `retry_failed_send`, `start_edit`, `start_reply`, `delete_own_message`):
//! a message shows at once as a pending row, which the service's copy
//! replaces when the next page lands; a send that fails offers Retry in a
//! toast, its row marked "Not sent" and kept (another send waits until it
//! is retried or given up, so its text is never lost). A send, edit or
//! delete the client refuses (an observer's, anywhere but the notes chat)
//! is caught before anything changes and said under the box, the text
//! left where it was; should the client refuse one anyway, or an edit
//! fail, the box gets it back.
//!
//! A delete goes at once, as the GPUI app's: from the message's menu, or
//! an edit emptied out and sent. Forward is the service's own forward
//! call, from the palette's chats.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rune::Tx;
use teams_core::api::{Change, Refused};
use teams_core::util::{compose_html_mentions, message_markdown, renumber_image_tokens};
use teams_model::composer::{ReplyTo, image_tokens_to_slots, pictures_in_their_own_paragraphs};
use teams_model::html::{custom_emoji_to_teams_markup, mark_emoticons, emoji_to_teams_markup, lift_pictures};
use teams_model::send::{Delivered, Outgoing, OutgoingImage, deliver, deliver_edit, draft_members, pending_id, pending_image_id, pending_message};

use super::{Context, Editing, FailedSend, Note, Staged, TOAST_FOR, Toast, Unsent};
use crate::media::Pic;
use crate::state::{History, Pane, Teams};
use crate::timers::Timer;

/// A send, edit or delete on its way from a composer.
#[derive(Clone)]
pub enum Sending {
    /// What went, and what the box held in case we quit before confirmation.
    Message { outgoing: Outgoing, unsent: Unsent, suggestion: Option<super::suggested::Submission> },
    /// An edit of our message `id` in `conv`, what the box held, and the
    /// previous row for rollback if the edit fails.
    Edit { conv: String, id: String, unsent: Unsent, previous: Option<Box<teams_model::MessageVm>> },
}

/// What the line under the box says to a send while one that failed is
/// still offered for Retry.
/// What the box says of a send pressed while its draft's files are being
/// fetched.
pub const WAIT_FOR_FILES: &str = "Getting the draft's attachments. Send again once they are in; nothing was sent.";
pub const WAIT_FOR_FAILED: &str = "Your last message wasn't sent: retry it or close its toast first. Your text is still here.";

/// A file's upload's key: its pending message's id and its name.
fn upload_key(pending: &str, name: &str) -> String {
    format!("{pending}/{name}")
}

/// What the line under the box says when this copy may not send here.
pub fn read_only_note() -> String {
    "Read-only copy: an observer can send only to your notes chat. Nothing was sent. Your text is still here.".to_owned()
}

impl super::Composer {
    pub(super) fn unsent(&self) -> Unsent {
        let staged = match self.context {
            Context::Edit(_) => Staged { images: self.staged.images.clone(), files: Vec::new() },
            _ => self.staged.clone(),
        };
        Unsent { text: self.edit.text.clone(), mentions: self.mentions.clone(), staged, context: self.context.clone() }
    }

    /// The failed send is retried or given up: the line saying to do so
    /// first goes.
    fn clear_wait_note(&mut self) {
        if matches!(&self.note, Some(Note::Problem(why)) if why == WAIT_FOR_FAILED) {
            self.note = None;
        }
    }
}

impl Teams {
    /// Why the client would refuse `what` in `conv` (an observer's gate:
    /// a message anywhere but the notes chat, and anything else, files and
    /// new groups included, everywhere), before anything is asked of it.
    fn refusal(&self, what: &'static str, change: Change<'_>, other: bool) -> Option<Refused> {
        let mode = self.svc.write_mode();
        mode.refusal(what, change)
            .or_else(|| if other { mode.refusal(what, Change::Other) } else { None })
    }

    /// The refusal said under `pane`'s box, and the whole of it logged.
    fn say_refused(&mut self, pane: Pane, refused: &Refused) {
        log::warn!("composer: {refused}");
        let note = if refused.canary { refused.to_string() } else { read_only_note() };
        self.composer_mut(pane).note = Some(Note::Refused(note));
    }

    /// Whether `pane`'s conversation takes messages from this copy (an
    /// observer's only the notes chat).
    pub fn can_send_here(&self, pane: Pane) -> bool {
        !self.notification_only(pane) && self.open_id(pane).is_some_and(|conv| self.svc.permits(Change::Message(&conv)))
    }

    /// Enter in the box, or its send button: the message goes as the
    /// official client sends it, shown at once as pending, and the
    /// transcript goes to its foot. With nothing in the box, an edit
    /// emptied out asks to delete its message.
    pub fn send(&mut self, pane: Pane, tx: &mut Tx) {
        if pane == Pane::Forward {
            self.submit_forward(tx);
            return;
        }
        if self.send_now(pane) {
            self.list_to_end(crate::scrollbar::Surface::Transcript(pane), tx);
        }
    }

    /// [`Teams::send`] without its scroll: whether a message was shown
    /// pending.
    pub fn send_now(&mut self, pane: Pane) -> bool {
        if self.notification_only(pane) { return false; }
        let Some(conv) = self.open_id(pane) else { return false };
        let c = self.composer(pane);
        if c.sending.is_some() {
            return false;
        }
        if !c.has_content() {
            // An edit emptied out and sent is a delete.
            if let Context::Edit(e) = &c.context {
                let id = e.id.clone();
                self.request_message_delete(pane, &id, false);
            }
            return false;
        }
        // A draft's files on their way in are waited for: sent now, the
        // message would go with its `[image N]` words and no pictures.
        if c.fetching_suggestion.is_some() || self.suggestion_files_owed(pane).is_some() {
            self.composer_mut(pane).note = Some(Note::Problem(WAIT_FOR_FILES.to_owned()));
            return false;
        }
        let editing = matches!(c.context, Context::Edit(_));
        // A send that failed is retried or given up first: a second one
        // would leave its row to be settled away with its text.
        if !editing && c.failed.is_some() {
            self.composer_mut(pane).note = Some(Note::Problem(WAIT_FOR_FAILED.to_owned()));
            return false;
        }
        let what = if editing { "editing a message" } else { "sending a message" };
        let change = match &c.context {
            Context::Edit(edit) => Change::OnMessage { conv: &conv, id: &edit.id },
            _ => Change::Message(&conv),
        };
        // An edit takes the staged pictures only; the files stay staged
        // for the next message, as the GPUI app's.
        let other = (!editing && !c.staged.files.is_empty()) || draft_members(&conv).is_some();
        let refused = self.refusal(what, change, other).or_else(|| {
            if c.staged.images.is_empty() { return None; }
            self.svc.write_mode().refusal(what, Change::Picture(&conv))
        });
        if let Some(refused) = refused {
            self.say_refused(pane, &refused);
            return false;
        }
        let model = self.m.read();
        let custom = &model.compose.emoji.custom;
        let c = &mut self.ui.composer[pane.ix()];
        let unsent = c.unsent();
        // Sending ends this typing spell; the next keystroke tells again.
        c.typing_sent = None;
        // A picture's token becomes a slot: an edit's kept pictures first,
        // then the staged ones the upload fills in.
        let text = image_tokens_to_slots(c.text(), c.kept_images() + c.staged.images.len());
        let (body, mentions) = if text.is_empty() { (String::new(), None) } else { compose_html_mentions(&text, &c.mentions) };
        let body = pictures_in_their_own_paragraphs(&body);
        // Emoji go out as the official clients' pictures.
        let body = custom_emoji_to_teams_markup(&emoji_to_teams_markup(&body), custom);
        drop(model);
        c.mentions.clear();
        c.picker = None;
        c.note = None;
        c.refocus = c.edit.focused;
        c.set_text("");
        let images: Vec<OutgoingImage> = std::mem::take(&mut c.staged.images).iter().map(|i| (i.bytes.to_vec(), i.name.upload().to_owned(), i.dims)).collect();
        let html = match std::mem::take(&mut c.context) {
            Context::Edit(Editing { id, images: kept, .. }) => {
                let message = self.message_in(pane, &id);
                let mut body = body;
                if let Some(reply) = message.as_ref().and_then(|message| message.reply.as_ref()).filter(|reply| !reply.quote.is_empty()) {
                    body = format!("{}\r\n{body}", reply.quote);
                }
                let previous = if kept.is_empty() && images.is_empty() {
                    message.clone().map(Box::new)
                } else {
                    None
                };
                let optimistic = previous.is_some();
                self.composer_mut(pane).sending = Some(Sending::Edit { conv: conv.clone(), id: id.clone(), unsent, previous });
                self.restyle_composer(pane);
                self.show_staged(pane);
                if optimistic {
                    self.update_message_html(&conv, &id, body.clone());
                }
                let properties = message.as_ref().map_or_else(
                    || teams_core::util::edit_properties(&Default::default(), None, &body, mentions.clone()),
                    |message| teams_core::util::edit_properties(&message.kept_properties, message.links_raw.as_deref(), &body, mentions.clone()),
                );
                #[cfg(target_arch = "wasm32")]
                if !self.svc.online() {
                    self.edit_sample(pane, &id, body);
                    self.on_edited(pane, &id, Ok(()));
                    return false;
                }
                let (conv_id, edit_id) = (conv.clone(), id.clone());
                self.svc.spawn(
                    move |client| async move { deliver_edit(&client, &conv_id, &edit_id, body, properties, kept, images).await },
                    move |s: &mut Teams, result, _| s.on_edited(pane, &id, result),
                );
                return false;
            }
            // The quote block official clients render as a reply card.
            Context::Reply(r) => r.quote(&body),
            Context::New => body,
        };
        let files: Vec<(Vec<u8>, String)> = std::mem::take(&mut c.staged.files).iter().map(|f| (f.bytes.to_vec(), f.name.upload().to_owned())).collect();
        let pending = self.show_pending(pane, &html, &images, &files);
        let suggestion = self.m.read().compose.suggested.submission(&conv, &unsent);
        let topic = suggestion.as_ref().and_then(|draft| draft.new_chat.as_ref()?.topic.clone());
        let group = teams_model::send::NewGroup::for_chat(&conv, &self.m.read().me.id, topic);
        let outgoing = Outgoing { conv_id: conv.clone(), group, html, images, files, mentions, pending_id: pending };
        {
            let mut model = self.m.write();
            model.compose.drafts.forget(&conv);
            model.compose.note_reply(&conv, None);
        }
        self.begin_send(pane, &outgoing, unsent, suggestion);
        self.restyle_composer(pane);
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.send_sample(pane, &outgoing.pending_id, conv, outgoing.files);
            return true;
        }
        self.deliver(pane, outgoing);
        true
    }

    /// The pending message replaces its draft immediately, including on retry.
    fn begin_send(&mut self, pane: Pane, outgoing: &Outgoing, unsent: Unsent, suggestion: Option<super::suggested::Submission>) {
        if let Some(draft) = &suggestion {
            draft.start(&mut self.m.write().compose.suggested);
            self.refresh_sidebar();
        } else {
            self.refresh_team_drafts();
        }
        self.composer_mut(pane).sending = Some(Sending::Message { outgoing: outgoing.clone(), unsent, suggestion });
    }

    /// Hand `outgoing` to the client; its answer comes to
    /// [`Teams::on_delivery`]. Offline nothing goes, and the row stays pending.
    fn deliver(&mut self, pane: Pane, outgoing: Outgoing) {
        let pending = outgoing.pending_id.clone();
        let Outgoing { conv_id, group, html, images, files, mentions, .. } = outgoing;
        // Each file's upload counts what it has sent, for its card's bar.
        let uploads = &mut self.composer_mut(pane).uploads;
        let files = files
            .into_iter()
            .map(|(bytes, name)| {
                let done = Arc::new(AtomicU64::new(0));
                uploads.insert(upload_key(&pending, &name), (done.clone(), bytes.len() as u64));
                (bytes, name, Some(done))
            })
            .collect();
        self.svc.spawn(
            move |client| async move { deliver(&client, group, conv_id, html, images, files, mentions).await },
            move |s, result, _| s.on_delivery(pane, &pending, result),
        );
    }

    /// Put the message just sent into `pane`'s transcript at once, marked
    /// pending (the GPUI app's `show_pending_message`), its pictures
    /// handed to the image loader under their pending ids. Its id.
    pub(crate) fn show_pending(&mut self, pane: Pane, html: &str, images: &[OutgoingImage], files: &[(Vec<u8>, String)]) -> String {
        let now = chrono::Utc::now();
        let id = pending_id(now.timestamp_millis());
        let dims: Vec<Option<(f32, f32)>> = images.iter().map(|(_, _, d)| *d).collect();
        // Straight to the loader: a picture of ours on its way isn't the
        // service's, so it isn't kept.
        let at = self.ui.clock.now();
        for (n, (bytes, ..)) in images.iter().enumerate() {
            self.m.write().media.fetched(&Pic::Message(pending_image_id(&id, n)), Ok(Some(bytes.clone())), at);
        }
        let names: Vec<String> = files.iter().map(|(_, name)| name.clone()).collect();
        let mut row = pending_message(&id, (&self.m.read().me.id, &self.m.read().me.name), now, html, &dims, &names);
        if let Some(conv) = self.m.write().conv_mut(pane) {
            // Its copy is a message of ours later than any the service
            // has given so far.
            row.sent_after = teams_model::send::newest_own(conv.messages());
            match &mut conv.history {
                History::Known(messages) => messages.push(row),
                History::NotCached => conv.history = History::Known(vec![row]),
            }
        }
        self.m.write().panes[pane.ix()].rev += 1;
        id
    }

    /// A simulated send without a server-assigned message id.
    pub fn on_sent(&mut self, pane: Pane, pending: &str, result: anyhow::Result<String>) -> bool {
        self.on_delivery(pane, pending, result.map(|conversation| Delivered { conversation, message: None }))
    }

    /// The client's answer to the message shown as `pending`: the
    /// conversation it went to, or why not. Gone, the page is asked for
    /// again (its copy replaces the pending row); refused, the box gets its
    /// text back and says why; failed, the toast offers Retry.
    fn on_delivery(&mut self, pane: Pane, pending: &str, result: anyhow::Result<Delivered>) -> bool {
        let prefix = upload_key(pending, "");
        let c = self.composer_mut(pane);
        let active = c.sending.take_if(|s| matches!(s, Sending::Message { outgoing, .. } if outgoing.pending_id == pending));
        let Some(Sending::Message { outgoing, unsent, suggestion }) = active else {
            return self.on_background_delivery(pane, pending, &prefix, result);
        };
        c.uploads.retain(|key, _| !key.starts_with(&prefix));
        self.sending_landed(pane);
        if let Some(draft) = &suggestion {
            draft.finish(&mut self.m.write().compose.suggested);
            if result.is_err() {
                self.refresh_sidebar();
            }
        }
        match result {
            // A send that failed before stays offered for Retry: this one
            // isn't it (a retry takes it), so it is still unsent.
            Ok(Delivered { conversation: sent_to, message }) => {
                if let Some(id) = &message {
                    self.settle_sent(pane, pending, id);
                }
                if let Some(draft) = suggestion {
                    self.suggested_sent(pane, &outgoing.conv_id, draft, &sent_to, message);
                }
                log::info!("composer: message sent to {sent_to} (shown as {pending} until the next page)");
                // A draft group's first message made its thread, which
                // takes the draft's place.
                if sent_to != outgoing.conv_id {
                    self.draft_became(&outgoing.conv_id, &sent_to);
                }
                self.load_messages(pane, false);
            }
            // A newer draft can occupy the box during a retry. In that
            // case keep this send available for Retry like any failure.
            Err(e) if e.downcast_ref::<Refused>().is_some() && self.m.read().compose.drafts.get(&outgoing.conv_id).is_none() => {
                self.drop_pending(pane, pending);
                self.put_back(pane, &outgoing.conv_id, unsent);
                let refused = e.downcast_ref::<Refused>().cloned();
                if let Some(refused) = refused {
                    self.say_refused(pane, &refused);
                }
            }
            Err(e) => {
                log::warn!("send to {} failed: {e:#}", outgoing.conv_id);
                let text = format!("Send failed: {}", crate::status::whole(&e));
                let c = self.composer_mut(pane);
                c.failed = Some(FailedSend { outgoing, unsent, suggestion });
                self.show_toast(pane, text, Some("Send failed. Details hidden in streamer mode."));
            }
        }
        true
    }

    /// Delivery answer for a send whose conversation was switched away from
    /// before the upload or request finished.
    fn on_background_delivery(&mut self, pane: Pane, pending: &str, prefix: &str, result: anyhow::Result<Delivered>) -> bool {
        let key = self.composer(pane).in_flight.iter().find_map(|(conv, flight)| {
            matches!(&flight.sending, Some(Sending::Message { outgoing, .. }) if outgoing.pending_id == pending).then(|| conv.clone())
        });
        let Some(conv_key) = key else { return false };
        let Some(mut flight) = self.composer_mut(pane).in_flight.remove(&conv_key) else { return false };
        let Some(Sending::Message { outgoing, unsent, suggestion }) = flight.sending.take() else {
            self.composer_mut(pane).in_flight.insert(conv_key, flight);
            return false;
        };
        flight.uploads.retain(|k, _| !k.starts_with(prefix));
        if let Some(draft) = &suggestion {
            draft.finish(&mut self.m.write().compose.suggested);
            if result.is_err() {
                self.refresh_sidebar();
            }
        }
        match result {
            Ok(Delivered { conversation: sent_to, message }) => {
                if let Some(draft) = suggestion {
                    self.suggested_sent(pane, &outgoing.conv_id, draft, &sent_to, message.clone());
                }
                log::info!("composer: background message sent to {sent_to} (shown as {pending} until opened)");
                if sent_to != outgoing.conv_id {
                    self.draft_became(&outgoing.conv_id, &sent_to);
                }
                let showing = self.panes_showing(&sent_to);
                if showing.is_empty() {
                    if !flight.is_empty() {
                        self.composer_mut(pane).in_flight.insert(sent_to, flight);
                    }
                } else {
                    for open_pane in showing {
                        if let Some(id) = &message {
                            self.settle_sent(open_pane, pending, id);
                        }
                        self.load_messages(open_pane, false);
                    }
                }
            }
            Err(e) if e.downcast_ref::<Refused>().is_some() && self.m.read().compose.drafts.get(&outgoing.conv_id).is_none() => {
                flight.pending_rows.retain(|m| m.id != pending);
                if !flight.is_empty() {
                    self.composer_mut(pane).in_flight.insert(conv_key, flight);
                }
                self.restore_draft(&outgoing.conv_id, &unsent);
                self.stash_unsent_attachments(&outgoing.conv_id, unsent);
                if let Some(refused) = e.downcast_ref::<Refused>() {
                    let note = if refused.canary { refused.to_string() } else { read_only_note() };
                    self.notify(note);
                }
            }
            Err(e) => {
                log::warn!("background send to {} failed: {e:#}", outgoing.conv_id);
                let text = format!("Send failed: {}", crate::status::whole(&e));
                let now = self.ui.clock.now();
                flight.failed = Some(FailedSend { outgoing, unsent, suggestion });
                flight.toast = Some(Toast {
                    text: text.clone(),
                    masked: Some("Send failed. Details hidden in streamer mode.".to_owned()),
                    at: now,
                    copy: rune_kit::CopyButtonState::new(),
                });
                self.composer_mut(pane).in_flight.insert(conv_key, flight);
                self.notify_private(text, "Send failed. Details hidden in streamer mode.");
            }
        }
        true
    }

    fn stash_unsent_attachments(&mut self, conv: &str, unsent: Unsent) {
        if unsent.staged.is_empty() && unsent.mentions.is_empty() {
            return;
        }
        let mut model = self.m.write();
        let entry = model.compose.stashed.entry(conv.to_owned()).or_default();
        let Staged { mut images, mut files } = unsent.staged;
        images.append(&mut entry.staged.images);
        files.append(&mut entry.staged.files);
        entry.staged = Staged { images, files };
        let mut mentions = unsent.mentions;
        mentions.append(&mut entry.mentions);
        entry.mentions = mentions;
    }

    /// The service answered the send shown as `pending` with the message's
    /// id: where its copy is in the transcript already (a push brought it
    /// and another row was taken for its own), the pending row goes.
    pub fn settle_sent(&mut self, pane: Pane, pending: &str, id: &str) {
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane) else { return };
        let History::Known(messages) = &mut conv.history else { return };
        if messages.iter().any(|m| m.id == id) && messages.iter().any(|m| m.id == pending) {
            messages.retain(|m| m.id != pending);
            g.panes[pane.ix()].rev += 1;
        }
    }

    /// How far file `name` of the pending message `pending` in `pane` has
    /// gone up, from 0 to 1, while it goes (the GPUI app's card's bar).
    pub fn upload_progress(&self, pane: Pane, pending: &str, name: &str) -> Option<f32> {
        let (done, total) = self.composer(pane).uploads.get(&upload_key(pending, name))?;
        let done = done.load(Ordering::Relaxed);
        Some(if *total == 0 { 1.0 } else { (done as f32 / *total as f32).clamp(0.0, 1.0) })
    }

    /// At each frame's start: while a file goes up, the window looks again
    /// a tenth of a second on, and its card's bar is drawn afresh (the
    /// GPUI app draws every frame meanwhile). Whether any is going up.
    pub fn uploads_poll(&mut self, tx: &mut Tx) -> bool {
        let going = self.ui.composer.iter().any(|c| !c.uploads.is_empty());
        if going {
            tx.wake_after(std::time::Duration::from_millis(100));
        }
        going
    }

    /// `pane`'s send or edit landed: its box takes typing again, and the
    /// keyboard when it had it as the send went, unless the palette has
    /// taken it since.
    fn sending_landed(&mut self, pane: Pane) {
        let palette = self.ui.palette.open;
        let c = self.composer_mut(pane);
        if std::mem::take(&mut c.refocus) && !palette {
            c.edit.focused = true;
        }
    }

    /// The toast's Retry: the failed send goes again, as it was.
    pub fn retry_failed_send(&mut self, pane: Pane) {
        if self.notification_only(pane) { return; }
        let c = self.composer_mut(pane);
        if c.sending.is_some() {
            return;
        }
        let Some(FailedSend { outgoing, unsent, suggestion }) = c.failed.take() else { return };
        c.toast = None;
        c.clear_wait_note();
        self.begin_send(pane, &outgoing, unsent, suggestion);
        // Its copy is a message of ours later than any the service has
        // given by now (one sent from elsewhere since it failed is not it).
        if let Some(conv) = self.m.write().conv_mut(pane)
            && let History::Known(messages) = &mut conv.history
        {
            let newest = teams_model::send::newest_own(messages);
            if let Some(row) = messages.iter_mut().find(|m| m.id == outgoing.pending_id) {
                row.sent_after = row.sent_after.max(newest);
            }
        }
        self.deliver(pane, outgoing);
    }

    /// The toast's close: it goes, and a failed send is given up, its row
    /// with it.
    pub fn close_toast(&mut self, pane: Pane) {
        let c = self.composer_mut(pane);
        c.toast = None;
        if let Some(failed) = c.failed.take() {
            c.clear_wait_note();
            self.drop_pending(pane, &failed.outgoing.pending_id);
        }
    }

    /// The pending row no copy from the service answers: that of the send
    /// that failed, which the service doesn't have (a message of ours it
    /// gives meanwhile is one sent after it, from elsewhere).
    pub(crate) fn failed_row(&self, pane: Pane) -> Option<&str> {
        self.composer(pane).failed.as_ref().map(|f| f.outgoing.pending_id.as_str())
    }

    /// A pending message whose attachments are still uploading (not yet
    /// posted to the service, so no server message can settle it yet).
    pub(crate) fn uploading_row(&self, pane: Pane) -> Option<&str> {
        let c = self.composer(pane);
        if c.uploads.is_empty() {
            return None;
        }
        match &c.sending {
            Some(Sending::Message { outgoing, .. }) => Some(outgoing.pending_id.as_str()),
            _ => None,
        }
    }

    /// Any pending row in `pane` that must stay unsettled while pages or
    /// pushes arrive: a failed send or an actively uploading message.
    pub(crate) fn unsettled_row(&self, pane: Pane) -> Option<&str> {
        self.failed_row(pane).or_else(|| self.uploading_row(pane))
    }

    /// Show `text` in `pane`'s toast for a while: [`TOAST_FOR`], or
    /// longer where it takes reading (`notice::shown_for`).
    pub(super) fn show_toast(&mut self, pane: Pane, text: String, masked: Option<&str>) {
        let text = teams_model::failure::sanitize_error_text(&text);
        let now = self.ui.clock.now();
        let shown_for = crate::notice::shown_for(&text).max(TOAST_FOR);
        self.composer_mut(pane).toast = Some(Toast { text, masked: masked.map(str::to_owned), at: now, copy: rune_kit::CopyButtonState::new() });
        self.ui.timers.arm(now + shown_for + 0.05, Timer::ToastOver(pane));
    }

    /// A toast offering Retry stays until the user acts.
    pub fn toast_over(&mut self, pane: Pane, now: f64) -> bool {
        let c = self.composer_mut(pane);
        let over = c.failed.is_none() && c.toast.as_ref().is_some_and(|t| now - t.at >= crate::notice::shown_for(&t.text).max(TOAST_FOR));
        if over {
            c.toast = None;
        }
        over
    }

    pub(crate) fn drop_pending(&mut self, pane: Pane, pending: &str) {
        if let Some(conv) = self.m.write().conv_mut(pane)
            && let History::Known(messages) = &mut conv.history
        {
            messages.retain(|m| m.id != pending);
        }
        self.m.write().panes[pane.ix()].rev += 1;
    }

    /// Replace message `id`'s HTML locally across open panes for `conv_id`.
    pub(crate) fn update_message_html(&mut self, conv_id: &str, id: &str, html: String) {
        let mut g = self.m.write();
        for pane in Pane::ALL {
            if let Some(conv) = g.conv_mut(pane).filter(|c| c.id == conv_id)
                && let History::Known(rows) = &mut conv.history
                && let Some(row) = rows.iter_mut().find(|r| r.id == id)
            {
                row.html.clone_from(&html);
                g.panes[pane.ix()].rev += 1;
            }
        }
    }

    fn restore_message(&mut self, conv_id: &str, previous: teams_model::MessageVm) {
        let mut g = self.m.write();
        for pane in Pane::ALL {
            if let Some(conv) = g.conv_mut(pane).filter(|c| c.id == conv_id)
                && let History::Known(rows) = &mut conv.history
                && let Some(row) = rows.iter_mut().find(|r| r.id == previous.id)
            {
                *row = previous.clone();
                g.panes[pane.ix()].rev += 1;
            }
        }
    }

    /// A poll may already have saved the emptied box. Return unconfirmed
    /// messages to their original chats at shutdown, without sending them.
    /// A newer draft keeps its box and reply. The stash can keep files too.
    pub(crate) fn recover_unsent_messages(&mut self) {
        if !self.svc.live() || !teams_core::store::persists() {
            return;
        }
        let mut pending = Vec::new();
        for pane in Pane::ALL {
            let c = self.composer_mut(pane);
            if let Some(Sending::Message { outgoing, unsent, .. }) = c.sending.take_if(|s| matches!(s, Sending::Message { .. })) {
                pending.push((outgoing, unsent));
            } else if let Some(FailedSend { outgoing, unsent, .. }) = c.failed.take() {
                pending.push((outgoing, unsent));
            }
            for (_, mut flight) in std::mem::take(&mut c.in_flight) {
                if let Some(Sending::Message { outgoing, unsent, .. }) = flight.sending.take_if(|s| matches!(s, Sending::Message { .. })) {
                    pending.push((outgoing, unsent));
                } else if let Some(FailedSend { outgoing, unsent, .. }) = flight.failed.take() {
                    pending.push((outgoing, unsent));
                }
            }
        }
        for (outgoing, unsent) in pending {
            let conv = outgoing.conv_id;
            let newer = self.m.read().compose.drafts.get(&conv).map(str::to_owned);
            if newer.is_some() || !unsent.staged.is_empty() {
                match self.stash_unsent(&unsent, super::stash::StashRequest::Recovery) {
                    Ok(_) => continue,
                    Err(error) => log::warn!("unconfirmed message could not be stashed, only text can be recovered: {error}"),
                }
            }
            if let Some(newer) = newer {
                let both = teams_model::stash::Stash::restored_text(&newer, &unsent.text, 0);
                self.m.write().compose.drafts.note(&conv, &both);
            } else {
                self.restore_draft(&conv, &unsent);
            }
        }
    }

    fn restore_draft(&mut self, conv: &str, unsent: &Unsent) {
        let reply = match &unsent.context {
            Context::Reply(reply) => Some(reply.clone()),
            Context::New => None,
            Context::Edit(_) => return,
        };
        let mut model = self.m.write();
        model.compose.drafts.note(conv, &unsent.text);
        model.compose.note_reply(conv, reply);
        drop(model);
        self.refresh_team_drafts();
    }

    /// What the box held before a send the client refused, or an edit
    /// that failed, back in it (when the box is still on that conversation
    /// and holds nothing new), and in the drafts. What was staged since
    /// stays, after what comes back. Whether the box has it.
    fn put_back(&mut self, pane: Pane, conv: &str, unsent: Unsent) -> bool {
        self.restore_draft(conv, &unsent);
        let c = self.composer(pane);
        if self.open_id(pane).as_deref() != Some(conv) || !c.edit.text.trim().is_empty() || matches!(c.context, Context::Edit(_)) {
            return false;
        }
        let c = self.composer_mut(pane);
        if matches!(unsent.context, Context::Edit(_)) {
            c.set_draft_aside();
        }
        c.set_text(&unsent.text);
        c.mentions = unsent.mentions;
        let Staged { mut images, mut files } = unsent.staged;
        images.append(&mut c.staged.images);
        files.append(&mut c.staged.files);
        c.staged = Staged { images, files };
        c.context = unsent.context;
        self.restyle_composer(pane);
        self.show_staged(pane);
        true
    }

    /// An edit that failed, for the box to send again or, where the box
    /// has gone on to something else, for the stash. Whether the box has
    /// it, and what to say of it.
    fn keep_failed_edit(&mut self, pane: Pane, conv: &str, unsent: Unsent) -> (bool, String) {
        if self.put_back(pane, conv, unsent.clone()) {
            return (true, "Your edit is back in the box.".to_owned());
        }
        // The message's own pictures are still in it, not in the stash.
        let kept = if let Context::Edit(edit) = &unsent.context { edit.images.len() } else { 0 };
        let text = (1..=kept).rev().fold(unsent.text.clone(), |text, n| renumber_image_tokens(&text, n));
        let said = match self.stash_unsent(&Unsent { text: text.clone(), ..unsent }, super::stash::StashRequest::Recovery) {
            Ok(_) => "Your edit is in the stash.".to_owned(),
            Err(error) => {
                log::warn!("a failed edit could not be stashed: {error}");
                format!("Your edit was: {text}")
            }
        };
        (false, said)
    }

    /// The edit on its way from `pane`'s box was answered: the box is the
    /// draft's again, unless it has that edit back or another begun since.
    fn edit_over(&mut self, pane: Pane) {
        if !matches!(self.composer(pane).context, Context::Edit(_)) {
            self.end_edit(pane);
        }
    }

    /// The client's answer to the edit of our message `id`: refused or
    /// failed, the box gets the edit back to send again.
    pub fn on_edited(&mut self, pane: Pane, id: &str, result: anyhow::Result<()>) -> bool {
        let c = self.composer_mut(pane);
        let active = c.sending.take_if(|s| matches!(s, Sending::Edit { id: sent, .. } if sent == id));
        let (conv, unsent, previous, is_active) = match active {
            Some(Sending::Edit { conv, unsent, previous, .. }) => (conv, unsent, previous, true),
            _ => {
                let key = c.in_flight.iter().find_map(|(k, f)| {
                    matches!(&f.sending, Some(Sending::Edit { id: sent, .. }) if sent == id).then(|| k.clone())
                });
                let Some(conv_key) = key else { return false };
                let Some(mut flight) = c.in_flight.remove(&conv_key) else { return false };
                let Some(Sending::Edit { conv, unsent, previous, .. }) = flight.sending.take() else {
                    c.in_flight.insert(conv_key, flight);
                    return false;
                };
                if !flight.is_empty() {
                    c.in_flight.insert(conv_key, flight);
                }
                (conv, unsent, previous, false)
            }
        };
        if is_active {
            self.sending_landed(pane);
        }
        match result {
            Ok(()) => {
                if let Context::Edit(edit) = &unsent.context
                    && edit.original.trim() != unsent.text.trim()
                {
                    self.sent_draft_edited(pane, &conv, id);
                }
                if is_active {
                    self.edit_over(pane);
                    self.load_messages(pane, true);
                }
            }
            Err(e) => {
                if let Some(prev) = previous {
                    self.restore_message(&conv, *prev);
                }
                let (back, kept) = self.keep_failed_edit(pane, &conv, unsent);
                if is_active {
                    self.edit_over(pane);
                }
                match e.downcast_ref::<Refused>().cloned() {
                    Some(refused) if back => self.say_refused(pane, &refused),
                    Some(refused) => {
                        let note = if refused.canary { refused.to_string() } else { read_only_note() };
                        self.notify_private(format!("{note} {kept}"), note);
                    }
                    None => {
                        log::warn!("edit of {id} failed: {e:#}");
                        let text = format!("Edit failed: {}\n{kept}", crate::status::whole(&e));
                        if is_active {
                            self.show_toast(pane, text, Some("Edit failed. Your edit was kept."));
                        } else {
                            self.notify_private(text, "Edit failed.");
                        }
                    }
                }
            }
        }
        true
    }

    /// Edit our message `id` in `pane`'s box (the GPUI app's `start_edit`):
    /// its markdown in the box (quotes as `> ` lines, every blank line
    /// kept), its pictures as `[image N]` tokens that go back as they were
    /// (or out, when the token is), its emoji the ones it was sent with.
    pub fn start_edit(&mut self, pane: Pane, id: &str) {
        let Some(m) = self.message_in(pane, id) else { return };
        if !m.from_me {
            return;
        }
        let (html, images) = lift_pictures(&mark_emoticons(&m.html), &m.images);
        let (html, mentions) = teams_model::html::lift_mentions(&html, &m.mentions);
        let text = message_markdown(&html);

        // (Tag for picture, in order: `lift_pictures` makes one of each.)
        let shown = m.images.iter().take(images.len()).map(crate::media::Pic::of_image).collect();
        let c = self.composer_mut(pane);
        c.set_draft_aside();
        c.context = Context::Edit(Editing { id: id.to_owned(), original: Arc::from(text.as_str()), images, shown });
        c.mentions = mentions;
        c.staged.images.clear();
        c.picker = None;
        c.set_text(&text);
        c.edit.focused = true;
        self.restyle_composer(pane);
        self.show_staged(pane);
    }

    /// Reply to message `id` (the GPUI app's `start_reply`): quoted over
    /// the box, which takes the keyboard. In a channel, replying is
    /// answering the post's thread, which opens beside it; inside the
    /// thread, it quotes the reply as a chat's would.
    pub fn start_reply(&mut self, pane: Pane, id: &str) {
        let me = (self.m.read().me.id.clone(), self.m.read().me.name.clone());
        let Some(m) = self.message_in(pane, id) else { return };
        if pane != Pane::Thread
            && let Some(root) = m.thread_root.clone()
        {
            self.open_thread(&root);
            return;
        }
        let reply = ReplyTo::to(&m, (&me.0, &me.1));
        self.end_edit(pane);
        let c = self.composer_mut(pane);
        c.context = Context::Reply(reply);
        c.edit.focused = true;
        if let Some(conv) = self.open_id(pane) {
            let reply = match &self.composer(pane).context {
                Context::Reply(reply) => Some(reply.clone()),
                _ => None,
            };
            self.m.write().compose.note_reply(&conv, reply);
        }
    }

    /// Whether `pane`'s composer has an edit, a reply or a staged
    /// attachment: Escape's step before the open thread.
    pub fn in_compose_context(&self, pane: Pane) -> bool {
        let c = self.composer(pane);
        !matches!(c.context, Context::New) || !c.staged.is_empty()
    }

    /// The edit, reply or staged attachments let go (the GPUI app's
    /// `cancel_compose_context`): an edit leaves the box, the chat's draft
    /// from before it coming back; a draft keeps its words.
    pub fn cancel_compose_context(&mut self, pane: Pane) {
        if self.composer(pane).editing() {
            return self.end_edit(pane);
        }
        let c = self.composer_mut(pane);
        c.context = Context::New;
        c.staged = Staged::default();
        // (Taking a picture's token out is a change of the draft's words.)
        if c.drop_orphan_tokens() {
            self.composer_changed(pane);
        } else {
            self.restyle_composer(pane);
        }
        self.show_staged(pane);
        if let Some(conversation) = self.open_id(pane) {
            self.m.write().compose.note_reply(&conversation, None);
        }
    }

    /// Delete our message `id` (the menu's Delete, or an edit emptied out
    /// and sent): it goes at once (soft deleted, as the official client
    /// deletes), dropped here, the sidebar's row following the
    /// transcript's newest left (the GPUI app's `delete_own_message`).
    /// Someone else's, or one still on its way, isn't ours to delete.
    pub fn delete_own_message(&mut self, pane: Pane, id: &str) {
        let ours = self.m.read().panes[pane.ix()].conv.as_ref().is_some_and(|c| c.messages().iter().any(|m| m.id == id && m.from_me && !m.pending));
        if !ours {
            return;
        }
        let id = id.to_owned();
        let Some(conv) = self.open_id(pane) else { return };
        if let Some(refused) = self.refusal("deleting a message", Change::OnMessage { conv: &conv, id: &id }, false) {
            return self.say_refused(pane, &refused);
        }
        if matches!(&self.composer(pane).context, Context::Edit(e) if e.id == id) {
            self.cancel_compose_context(pane);
        }
        if let Some(c) = self.m.write().conv_mut(pane)
            && let History::Known(messages) = &mut c.history
        {
            messages.retain(|m| m.id != id);
        }
        self.m.write().panes[pane.ix()].rev += 1;
        self.refresh_chat_preview(pane, &conv);
        #[cfg(target_arch = "wasm32")]
        self.persist_sample(pane, &id);
        let (conv_id, msg) = (conv.clone(), id.clone());
        self.svc.spawn(
            move |client| async move { client.delete_message(&conv_id, &msg).await },
            move |s: &mut Teams, result, _| s.on_deleted(pane, &conv, &id, result),
        );
    }

    /// The sidebar row of `conv` shows the transcript's newest message
    /// left, or nothing.
    pub(crate) fn refresh_chat_preview(&mut self, pane: Pane, conv: &str) {
        let newest = self.m.read().panes[pane.ix()].conv.as_ref().and_then(|c| c.messages().last()).map(|m| (crate::sync::preview_of_message(m), m.id.clone(), m.iso.clone()));
        for c in self.m.write().sidebar.rows_of_mut(conv) {
            match &newest {
                Some((p, last_id, iso)) => {
                    c.preview = p.text.clone();
                    c.preview_icon = p.icon;
                    c.last_id = Some(last_id.clone());
                    if !iso.is_empty() {
                        c.last_time = Some(iso.clone());
                    }
                }
                None => {
                    c.preview.clear();
                    c.preview_icon = None;
                    c.last_id = None;
                }
            }
        }
        self.m.write().sidebar.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        self.refresh_sidebar();
    }

    /// The client's answer to the delete of `id`: the page and the sidebar
    /// are asked for again either way; a failure says so.
    pub fn on_deleted(&mut self, pane: Pane, conv: &str, id: &str, result: anyhow::Result<()>) -> bool {
        match result {
            Ok(()) => {}
            Err(e) if e.downcast_ref::<Refused>().is_some() => {
                log::warn!("delete of {id} in {conv}: {e:#}");
                self.composer_mut(pane).note = Some(Note::Refused(read_only_note()));
            }
            Err(e) => {
                log::warn!("delete of {id} in {conv} failed: {e:#}");
                self.show_toast(pane, format!("Delete failed: {}", crate::status::whole(&e)),
                    Some("Delete failed. Details hidden in streamer mode."));
            }
        }
        self.load_messages(pane, true);
        self.load_updates(true);
        true
    }

    /// The composer changed: tell the chat we are typing, no more than
    /// once every 20 s, as the official client does, where the client
    /// takes it (an observer's, only in the notes chat).
    pub(crate) fn maybe_send_typing(&mut self, pane: Pane) {
        if self.notification_only(pane) { return; }
        let Some(conv) = self.open_id(pane) else { return };
        let now = self.ui.clock.now();
        let c = self.composer(pane);
        let last = c.typing_sent.as_ref().map(|(to, at)| (to.as_str(), std::time::Duration::from_secs_f64((now - at).max(0.0))));
        if !teams_model::typing::notify_due(&conv, &c.edit.text, last) || !self.svc.permits(Change::Message(&conv)) {
            return;
        }
        self.composer_mut(pane).typing_sent = Some((conv.clone(), now));
        self.svc.spawn(
            move |client| async move { client.send_typing(&conv).await.map_err(|e| (conv, e)) },
            |_: &mut Teams, result, _| {
                if let Err((conv, e)) = result {
                    log::debug!("typing notification for {conv} failed: {e:#}");
                }
                false
            },
        );
    }
}
