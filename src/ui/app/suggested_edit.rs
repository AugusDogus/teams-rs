//! Changes a draft feed proposes to messages already sent
//! (`teams_model::suggested::SuggestedEdit`, the feed's `edits`): each is
//! shown under the message it would change, the proposed words with what
//! is new in them marked, the reason, a check and a cross. The check
//! edits the message at once, as an edit by hand does, and the feed is
//! told it is done; the cross dismisses it for good. Augie asked for it
//! on 2026-12-03 (an agent had been handing him corrected words to paste
//! over his own), and chose this layout of three and the check's acting
//! at once.
//!
//! A proposal is shown only for a message of ours that nobody has reacted
//! to or answered: after that it is too late to change it quietly (his
//! rule, the same day, of a correction offered for a message Elliot had
//! already reacted to). One that becomes too late is dismissed here and
//! the feed told, and the check looks again before it edits.

use super::*;
use gpui::{HighlightStyle, StyledText};
use teams_core::draft_feed::Outcome;
use teams_model::suggested::{added_ranges, SuggestedEdit};

impl AppRoot {
    /// The edit proposed for `msg` in the pane being drawn, where it may
    /// still be shown.
    fn suggested_edit_for(&self, msg: &MessageVm) -> Option<&SuggestedEdit> {
        if self.suggested.edits.is_empty() || !msg.from_me || msg.pending {
            return None;
        }
        let selected = chat!(self).selected.as_deref()?;
        let edit = self.suggested.edits.iter().find(|edit| edit.message == msg.id && edit.is_in(selected) && !self.suggested.settled.contains(&edit.id))?;
        (!self.too_late_to_edit(msg)).then_some(edit)
    }

    /// Whether `msg`, in the current pane, has been reacted to or
    /// answered: quoted by another message of its chat, or, a channel's
    /// post, replied to in its thread.
    fn too_late_to_edit(&self, msg: &MessageVm) -> bool {
        let chat = &chat!(self);
        let quoted = format!("itemid=\"{}\"", msg.id);
        let answered = chat.messages.iter().any(|other| other.id != msg.id && other.reply.as_ref().is_some_and(|reply| reply.quote.contains(&quoted)));
        let thread = self.chat_at(Pane::Main).channel_threads.get(&msg.id).is_some_and(|replies| replies.iter().any(|reply| reply.id != msg.id));
        // (In its own thread's pane: the post, with anything after it.)
        let post_with_replies = self.pane == Pane::Thread && msg.thread_root.as_deref() == Some(msg.id.as_str()) && chat.messages.iter().any(|other| other.id != msg.id);
        !msg.reactions.is_empty() || answered || thread || post_with_replies
    }

    /// Each frame, for the pane being drawn: a proposal whose message has
    /// been reacted to or answered since is dismissed, and the feed told.
    pub(super) fn retire_late_edits(&mut self, cx: &mut Context<Self>) {
        if self.suggested.edits.is_empty() {
            return;
        }
        let Some(selected) = chat!(self).selected.clone() else { return };
        let late: Vec<String> = self
            .suggested
            .edits
            .iter()
            .filter(|edit| edit.is_in(&selected) && !self.suggested.settled.contains(&edit.id))
            .filter(|edit| chat!(self).messages.iter().find(|msg| msg.id == edit.message).is_some_and(|msg| self.too_late_to_edit(msg)))
            .map(|edit| edit.id.clone())
            .collect();
        for id in late {
            log::info!("draft feed: proposed edit {id} is dismissed: its message has a reaction or a reply");
            self.dismiss_suggested(&id, cx);
        }
    }

    /// A message as the words an edit of it starts from (as `start_edit`
    /// lifts them): its markdown, whom its `@names` stand for, and its
    /// pictures' tags.
    fn message_source(msg: &MessageVm) -> (String, Vec<crate::util::Mention>, Vec<String>) {
        let (html, pictures) = super::html::lift_pictures(&msg.html, &msg.images);
        let (html, mentions) = super::html::lift_mentions(&html, &msg.mentions);
        (crate::util::message_markdown(&html), mentions, pictures)
    }

    /// Markdown as the plain words it reads as, for holding one version
    /// against another.
    fn plain_words(markdown: &str) -> String {
        crate::util::html_to_text(&crate::util::compose_html(markdown.trim())).trim().to_string()
    }

    /// The proposal under `msg`: "Suggested edit", why, the check and the
    /// cross; the proposed words, what is new in them marked; and, where
    /// the message names people, that they will be told again.
    pub(super) fn render_suggested_edit(&self, msg: &MessageVm, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.suggested_edit_for(msg)?;
        let (source, mentions, _) = Self::message_source(msg);
        // (Its pictures stay; their tokens are no words of it.)
        let mut now = source;
        for (range, _) in crate::util::image_tokens(&now).into_iter().rev() {
            now.replace_range(range, "");
        }
        let (now, proposed) = (Self::plain_words(&now), Self::plain_words(&edit.text));
        let mark = HighlightStyle { background_color: Some(t.success.opacity(0.24)), ..Default::default() };
        let words: AnyElement = match &self.body_smudge {
            Some(_) => div().text_color(t.text_secondary).child("Hidden while the screen is being shown.").into_any_element(),
            None => {
                let marks: Vec<_> = added_ranges(&now, &proposed).into_iter().map(|range| (range, mark)).collect();
                StyledText::new(proposed).with_highlights(marks).into_any_element()
            }
        };
        let busy = self.suggested.applying.contains(&edit.id);
        let (apply_id, dismiss_id) = (edit.id.clone(), edit.id.clone());
        let pane = self.pane;
        let (hover_bg, line) = (t.overlay_strong, t.border);
        let named: Vec<String> = mentions.iter().map(|mention| mention.name.trim_start_matches('@').to_string()).collect();
        Some(
            v_flex()
                .id(SharedString::from(format!("suggested-edit-{}", edit.id)))
                .a11y_group("Suggested edit")
                .mt(px(6.))
                .w_full()
                .max_w(px(560.))
                .rounded(px(10.))
                .border_1()
                .border_color(line)
                .bg(t.overlay)
                .text_size(px(12.5))
                .line_height(px(18.))
                // (A press here is not one on the message it is under.)
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    h_flex()
                        .min_h(px(34.))
                        .pl(px(12.))
                        .pr(px(4.))
                        .gap(px(8.))
                        .items_center()
                        .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child("Suggested edit"))
                        .child(div().flex_1().min_w_0().truncate().text_color(t.text_secondary).children(edit.reason.clone()))
                        .child(
                            div()
                                .id(SharedString::from(format!("suggested-edit-apply-{}", edit.id)))
                                .flex_none()
                                .size(px(26.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(t.success)
                                .cursor_pointer()
                                .when(busy, |d| d.opacity(0.5))
                                .hover(|d| d.opacity(0.85))
                                .a11y_button("Apply the suggested edit to your message")
                                .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Change your message to this now. Everyone in the chat sees the change.").build(window, cx))
                                .child(icon("check", 15., gpui::white()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.enter(pane);
                                    this.apply_suggested_edit(&apply_id, cx);
                                })),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("suggested-edit-dismiss-{}", edit.id)))
                                .flex_none()
                                .size(px(26.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover_bg))
                                .a11y_button("Dismiss the suggested edit for good")
                                .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Dismiss this suggestion for good. Your message stays as it is.").build(window, cx))
                                .child(icon("x", 14., t.text_secondary))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.dismiss_suggested(&dismiss_id, cx);
                                })),
                        ),
                )
                .child(div().px(px(12.)).py(px(8.)).border_t_1().border_color(line).text_size(px(15.)).line_height(px(22.)).text_color(t.text).child(words))
                .when(!named.is_empty(), |d| {
                    d.child(div().px(px(12.)).py(px(6.)).border_t_1().border_color(line).text_size(px(12.)).text_color(t.warning).child(format!("Applying this notifies {} again.", named.join(", "))))
                })
                .into_any_element(),
        )
    }

    /// The check: the current pane's message is edited to the proposal's
    /// words, as an edit by hand would send them (its quote, title, files
    /// and link previews kept, its pictures after the words, the people it
    /// named and any the new words name tagged), and the feed is told it
    /// is done. Nothing is edited where the message has been reacted to or
    /// answered since.
    pub(in crate::ui) fn apply_suggested_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(edit) = self.suggested.edits.iter().find(|edit| edit.id == id).cloned() else { return };
        let Some(conv_id) = chat!(self).selected.clone() else { return };
        if self.suggested.settled.contains(id) || !self.suggested.applying.insert(edit.id.clone()) {
            return;
        }
        // What the edit sends, worked out while the message is in hand:
        // `None` where it is gone from the pane, `Err` where it is too late.
        let sent = chat!(self).messages.iter().find(|msg| msg.id == edit.message).map(|msg| {
            if self.too_late_to_edit(msg) {
                return Err(());
            }
            let (_, mut mentions, pictures) = Self::message_source(msg);
            for named in self.mentions_in(&edit.text) {
                if !mentions.iter().any(|known| known.name == named.name) {
                    mentions.push(named);
                }
            }
            let (body, mentions) = self.outgoing_markup(edit.text.trim(), &mentions);
            let properties = crate::util::edit_properties(&msg.kept_properties, msg.links_raw.as_deref(), &body, mentions);
            // A reply stays one: its quote goes back before the new words.
            let mut html = match msg.reply.as_ref().map(|reply| reply.quote.clone()).filter(|quote| !quote.is_empty()) {
                Some(quote) => format!("{quote}\r\n{body}"),
                None => body,
            };
            let mut ids: Vec<String> = Vec::new();
            for tag in &pictures {
                html.push_str(&format!("<p>{tag}</p>"));
                ids.extend(super::html::attr(tag, "src").as_deref().and_then(super::html::ams_object_id));
            }
            Ok((html, properties, ids))
        });
        let (html, properties, ids) = match sent {
            Some(Ok(sent)) => sent,
            Some(Err(())) => {
                self.suggested.applying.remove(id);
                self.dismiss_suggested(id, cx);
                self.status = Some("The suggested edit was not applied: the message has a reaction or a reply now. It was dismissed, and your message is as it was.".into());
                return;
            }
            None => {
                self.suggested.applying.remove(id);
                return;
            }
        };
        let (client, pane, message_id, edit_id) = (self.client.clone(), self.pane, edit.message.clone(), edit.id.clone());
        cx.notify();
        self.spawn_api(cx, async move { client.edit_message(&conv_id, &message_id, &html, properties, &ids).await }, move |this, result, cx| {
            this.enter(pane);
            this.suggested.applying.remove(&edit_id);
            match result {
                Ok(()) => {
                    log::info!("draft feed: proposed edit {edit_id} was applied to its message");
                    this.suggested.settled.insert(edit_id.clone());
                    this.report_suggested(edit_id, Outcome::Done, Default::default(), cx);
                    this.load_messages(true, cx);
                }
                Err(e) => {
                    log::warn!("draft feed: proposed edit {edit_id} was not applied: {e:#}");
                    this.status = Some(format!("The suggested edit was not applied: {e:#}. Your message is as it was, and the suggestion is still under it; press the check to try again."));
                }
            }
            cx.notify();
        });
    }

    /// The proposal a row of the sidebar's Drafts goes to in `conversation`:
    /// the message to land on, and its thread where it is a channel reply.
    pub(super) fn suggested_edit_target(&self, conversation: &str) -> Option<(String, Option<String>)> {
        let edit = self.suggested.edits.iter().find(|edit| edit.conversation == conversation && !self.suggested.settled.contains(&edit.id))?;
        let thread = edit.thread.clone().filter(|thread| *thread != edit.message);
        Some((thread.clone().unwrap_or_else(|| edit.message.clone()), thread))
    }
}
