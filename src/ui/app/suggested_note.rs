//! A note to whoever wrote a suggested draft, from the person it was
//! written for: once a draft has been sent, or dismissed by hand, a line
//! over its chat's box takes a few words ("too long", "wrong person"),
//! which go to the feed as the draft's `feedback` (`Told`). The draft's
//! outcome has been told already; the note is a second report of the same
//! outcome, which a feed takes for a draft it has closed (Larkspur Studio's
//! word, 2026-12-03, whose agents are told what was sent in place of
//! their words and why).
//!
//! The line asks nothing: it goes by itself after a minute with nothing
//! typed, and the cross or Escape puts it away. Nothing typed in it is
//! posted to the chat, which its button and its tip say.

use super::*;
use gpui_component::Sizable as _;
use teams_core::draft_feed::{Outcome, Told, FEEDBACK_LIMIT};

/// How long the line stands with nothing typed in it.
const NOTE_STAYS: Duration = Duration::from_secs(60);

/// A draft just sent or dismissed, whose writer can be told why.
pub(in crate::ui) struct Note {
    draft: String,
    /// The chat or thread whose box the line stands over.
    conversation: String,
    outcome: Outcome,
    /// The message the draft went out as.
    sent_message: Option<String>,
    /// The note is on its way to the feed.
    sending: bool,
    /// Which line this is, for what was started for it and ends later.
    serial: u64,
}

impl AppRoot {
    fn suggested_note_words(&self, cx: &App) -> String {
        self.suggested_note_input.read(cx).value().trim().to_string()
    }

    /// Offer the line for `draft`, over `conversation`'s box. A note being
    /// written for another draft is not thrown away for it.
    pub(super) fn offer_suggested_note(&mut self, draft: String, conversation: String, outcome: Outcome, sent_message: Option<String>, cx: &mut Context<Self>) {
        if self.suggested.source.is_none() {
            return;
        }
        if let Some(standing) = &self.suggested.note {
            if standing.sending || !self.suggested_note_words(cx).is_empty() {
                return;
            }
        }
        self.suggested.note_serial += 1;
        let serial = self.suggested.note_serial;
        self.suggested.note = Some(Note { draft, conversation, outcome, sent_message, sending: false, serial });
        let asks = match outcome {
            Outcome::Done => "Anything to do differently next time? (optional)",
            Outcome::Dismissed => "What was wrong with it? (optional)",
        };
        self.reset_suggested_note_input(Some(asks), cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTE_STAYS).await;
            let _ = this.update(cx, |this, cx| {
                let untouched = this.suggested.note.as_ref().is_some_and(|note| note.serial == serial && !note.sending) && this.suggested_note_words(cx).is_empty();
                if untouched {
                    this.suggested.note = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Empty the line's field (and say what it asks), once whatever is
    /// being done with the window now is over: the field is the window's
    /// to change.
    fn reset_suggested_note_input(&self, asks: Option<&'static str>, cx: &mut Context<Self>) {
        let (window, input) = (self.window_handle, self.suggested_note_input.clone());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                input.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                    if let Some(asks) = asks {
                        state.set_placeholder(asks, window, cx);
                    }
                });
            });
        });
    }

    pub(in crate::ui) fn suggested_note_focused(&self, window: &Window, cx: &App) -> bool {
        self.suggested.note.is_some() && self.suggested_note_input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Put the line away, the keyboard back in the box under it.
    pub(in crate::ui) fn close_suggested_note(&mut self, cx: &mut Context<Self>) {
        if self.suggested.note.take().is_some() {
            self.reset_suggested_note_input(None, cx);
            chat!(self).composer_focus_pending = true;
            cx.notify();
        }
    }

    /// Send what the line holds to the feed, as its draft's feedback. The
    /// keyboard, where the line has it, goes to the box under it once the
    /// line is gone, and not before: words meant for the note are not to
    /// land in the chat.
    pub(super) fn send_suggested_note(&mut self, window: &Window, cx: &mut Context<Self>) {
        let words = self.suggested_note_words(cx);
        let typing = self.suggested_note_focused(window, cx);
        let Some(source) = self.suggested.source.clone() else { return };
        let Some(note) = self.suggested.note.as_mut().filter(|note| !note.sending) else { return };
        if words.is_empty() {
            return;
        }
        note.sending = true;
        let (draft, outcome, serial) = (note.draft.clone(), note.outcome, note.serial);
        let told = Told { sent_message: note.sent_message.clone(), feedback: Some(words) };
        let name = if self.suggested.name.is_empty() { "the draft feed".to_string() } else { self.suggested.name.clone() };
        self.spawn_api(cx, async move { Ok(source.report(&draft, outcome, &told).await.map(|()| draft)) }, move |this, answer, cx| {
            let failed: Option<String> = match answer {
                Ok(Ok(draft)) => {
                    log::info!("draft feed: {name} was given feedback on draft {draft}");
                    None
                }
                Ok(Err(failure)) => Some(failure.to_string()),
                Err(e) => Some(format!("the request did not finish ({e:#})")),
            };
            let standing = this.suggested.note.as_mut().filter(|note| note.serial == serial);
            match (failed, standing) {
                (None, Some(note)) => {
                    let over = note.conversation.clone();
                    this.suggested.note = None;
                    this.reset_suggested_note_input(None, cx);
                    if typing {
                        if let Some(pane) = Pane::ALL.into_iter().find(|pane| this.chat_at(*pane).selected.as_deref() == Some(over.as_str())) {
                            this.panes[pane as usize].composer_focus_pending = true;
                        }
                    }
                    this.status = Some(format!("Your feedback was sent to {name}."));
                }
                (None, None) => this.status = Some(format!("Your feedback was sent to {name}.")),
                (Some(why), standing) => {
                    log::warn!("draft feed: feedback was not taken: {why}");
                    let kept = if let Some(note) = standing {
                        note.sending = false;
                        "It is still where you typed it; Send feedback tries again."
                    } else {
                        "It was not kept."
                    };
                    this.status = Some(format!("Your feedback was not sent to {name}: {why}. {kept}"));
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    /// The line over `conversation`'s box, where its draft was just sent
    /// or dismissed: what became of the draft, a field for the note, a
    /// button that sends it to the feed, and a cross.
    pub(super) fn render_suggested_note(&self, conversation: &str, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let note = self.suggested.note.as_ref().filter(|note| note.conversation == conversation)?;
        let from = if self.suggested.name.is_empty() { "the draft feed".to_string() } else { self.suggested.name.clone() };
        let (mark, said) = match note.outcome {
            Outcome::Done => ("check", "Draft sent"),
            Outcome::Dismissed => ("message-square", "Draft dismissed"),
        };
        let written = self.suggested_note_words(cx);
        let (ready, long) = (!written.is_empty() && !note.sending, written.chars().count() > FEEDBACK_LIMIT);
        let (hover_bg, button, button_hover) = (t.overlay, t.overlay, t.overlay_strong);
        let tip = SharedString::from(format!("Send this note to {from}. Nothing is posted in the chat."));
        Some(
            h_flex()
                .id("suggested-note")
                .min_h(px(24.))
                .gap(px(4.))
                .items_center()
                .child(div().flex_none().pl(px(6.)).child(icon(mark, 14., t.text_secondary)))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(t.text).child(said))
                .child(div().flex_1().min_w_0().child(Input::new(&self.suggested_note_input).appearance(false).with_size(gpui_component::Size::XSmall)))
                .children(long.then(|| div().flex_none().text_color(t.text_secondary).child(format!("Only the first {FEEDBACK_LIMIT} characters are sent"))))
                .child(
                    div()
                        .id("suggested-note-send")
                        .flex_none()
                        .h(px(24.))
                        .px(px(10.))
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .bg(button)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .when(ready, |d| d.cursor_pointer().hover(move |d| d.bg(button_hover)))
                        .when(!ready, |d| d.opacity(0.6))
                        .a11y_button(format!("Send your feedback on this draft to {from}"))
                        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .child(if note.sending { "Sending…" } else { "Send feedback" })
                        .on_click(cx.listener(|this, _, window, cx| this.send_suggested_note(window, cx))),
                )
                .child(
                    div()
                        .id("suggested-note-close")
                        .flex_none()
                        .size(px(24.))
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .a11y_button("Close without sending feedback")
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Close without sending feedback").build(window, cx))
                        .child(icon("x", 14., t.text_secondary))
                        .on_click(cx.listener(|this, _, _, cx| this.close_suggested_note(cx))),
                )
                .into_any_element(),
        )
    }
}
