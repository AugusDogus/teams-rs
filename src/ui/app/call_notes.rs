//! The meeting's notes beside a call, as the official client's Notes tab
//! shows them: the Loop page the meeting's notes live in, read through
//! `crate::notes` and shown as paragraphs (headings, bullets, text) in the
//! chat's slot beside the stage. Read-only; kept live over the container's
//! op stream (`notes::socket`) while the panel is open, a fresh snapshot
//! taken whenever the socket reconnects. The text is selectable, the
//! panel a selection group of its own (a drag can't spill into the stage
//! or the chat), and a copy keeps the bullets and line breaks.

use super::*;
use crate::api::client::LoopFile;
use crate::notes::socket::NotesEvent;
use crate::notes::{LoopText, Paragraph, Style};
use gpui_base::ElementExt as _;

/// The notes of the call's meeting.
pub(super) struct CallNotes {
    /// The meeting thread the notes were looked up for.
    pub thread: String,
    pub state: NotesState,
    /// A read in flight (a refresh waits for it).
    pub busy: bool,
    /// The panel's text selection, apart from any other's.
    pub group: gpui_base::TextSelectionGroupId,
    /// Dropping it closes the op stream.
    pub stop: Option<tokio::sync::watch::Sender<bool>>,
}

impl CallNotes {
    fn new(thread: String, state: NotesState, busy: bool) -> Self {
        CallNotes { thread, state, busy, group: gpui_base::TextSelectionGroupId::new(), stop: None }
    }
}

pub(super) enum NotesState {
    Loading,
    /// The meeting has no notes page.
    Absent,
    Ready { file: LoopFile, text: LoopText },
    Failed(String),
}

/// The page as read: where it is, its text, and the op stream's epoch.
pub(super) struct NotesRead {
    file: LoopFile,
    text: LoopText,
    epoch: Option<String>,
}

impl AppRoot {
    /// The notes panel, in the chat's slot beside the stage.
    pub(super) fn toggle_call_notes(&mut self, cx: &mut Context<Self>) {
        self.call_notes_open = !self.call_notes_open;
        if self.call_notes_open {
            self.call_chat_open = false;
            self.call_people_open = false;
            self.load_call_notes(cx);
        }
        cx.notify();
    }

    /// Read the meeting's notes page, unless already read for this thread.
    fn load_call_notes(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.call_chat_conv() else { return };
        if self.call_notes.as_ref().is_some_and(|n| n.thread == thread) {
            return;
        }
        let chat = self.find_chat(&thread);
        let ical = chat.and_then(|c| c.meeting_ical_uid.clone());
        let organizer = chat.and_then(|c| c.meeting_organizer_id.clone());
        let (Some(ical), Some(organizer)) = (ical, organizer) else {
            // The chat list from before the uid was kept lacks it until
            // the next sync; nothing was looked up, so say that.
            let state = NotesState::Failed("the meeting's calendar id isn't known yet; it comes with the next chat sync".into());
            self.call_notes = Some(CallNotes::new(thread, state, false));
            return;
        };
        self.call_notes = Some(CallNotes::new(thread.clone(), NotesState::Loading, true));
        let client = self.client.clone();
        let for_thread = thread.clone();
        self.spawn_api(
            cx,
            async move {
                let Some(link) = client.meeting_notes_link(&thread, &ical, &organizer).await? else {
                    return Ok(None);
                };
                let file = client.resolve_share(&link).await?;
                let snapshot = client.loop_snapshot(&file).await?;
                let text = crate::notes::text_from_snapshot(&snapshot.bytes)?;
                Ok(Some(NotesRead { file, text, epoch: snapshot.epoch }))
            },
            move |this, result, cx| {
                let Some(notes) = this.call_notes.as_mut().filter(|n| n.thread == for_thread) else { return };
                notes.busy = false;
                let mut stream = None;
                notes.state = match result {
                    Ok(Some(NotesRead { file, text, epoch })) => {
                        stream = Some((file.clone(), epoch));
                        NotesState::Ready { file, text }
                    }
                    Ok(None) => NotesState::Absent,
                    Err(e) => {
                        log::warn!("reading the meeting's notes: {e:#}");
                        NotesState::Failed(format!("{e}"))
                    }
                };
                if let Some((file, epoch)) = stream {
                    this.open_notes_stream(for_thread.clone(), file, epoch, cx);
                }
                cx.notify();
            },
        );
    }

    /// Open the page's live op stream: the session joined, the socket run
    /// on the runtime, its events applied here. A reconnect takes a fresh
    /// snapshot for what passed while the socket was down.
    fn open_notes_stream(&mut self, thread: String, file: LoopFile, epoch: Option<String>, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        let client = self.client.clone();
        let rt = self.rt.clone();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        if let Some(notes) = self.call_notes.as_mut().filter(|n| n.thread == thread) {
            notes.stop = Some(stop_tx);
        }
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<NotesEvent>();
        rt.spawn(async move {
            match client.loop_join_session(&file, epoch.as_deref()).await {
                Ok(session) => crate::notes::socket::run(session, tx, stop_rx).await,
                Err(e) => log::warn!("joining the notes session: {e:#}"),
            }
        });
        cx.spawn(async move |this, cx| {
            let mut was_down = false;
            while let Some(ev) = rx.next().await {
                let keep = this.update(cx, |this, cx| {
                    let Some(notes) = this.call_notes.as_mut().filter(|n| n.thread == thread) else { return false };
                    match ev {
                        NotesEvent::Ops(msgs) => {
                            if let NotesState::Ready { text, .. } = &mut notes.state {
                                for m in &msgs {
                                    crate::notes::apply_message(text, m);
                                }
                                cx.notify();
                            }
                        }
                        NotesEvent::Disconnected => was_down = true,
                        NotesEvent::Connected { .. } => {
                            if std::mem::take(&mut was_down) {
                                this.refresh_call_notes(cx);
                            }
                        }
                    }
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// A fresh snapshot of the page, for after the op stream was down.
    fn refresh_call_notes(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = self.call_notes.as_mut() else { return };
        if notes.busy {
            return;
        }
        let NotesState::Ready { file, .. } = &notes.state else { return };
        let file = file.clone();
        let for_thread = notes.thread.clone();
        notes.busy = true;
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move {
                let snapshot = client.loop_snapshot(&file).await?;
                crate::notes::text_from_snapshot(&snapshot.bytes)
            },
            move |this, result, cx| {
                let Some(notes) = this.call_notes.as_mut().filter(|n| n.thread == for_thread) else { return };
                notes.busy = false;
                let NotesState::Ready { text, .. } = &mut notes.state else { return };
                match result {
                    Ok(new) => *text = new,
                    // Left as last read; the stream carries on from here.
                    Err(e) => log::warn!("refreshing the meeting's notes: {e:#}"),
                }
                cx.notify();
            },
        );
    }

    /// The notes panel: the page's paragraphs under a header.
    pub(super) fn render_call_notes_panel(&self, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let note = |msg: &str| div().px(px(14.)).py(px(12.)).text_size(px(13.)).text_color(t.text_secondary).child(msg.to_string());
        let body: AnyElement = match self.call_notes.as_ref() {
            None => note("Loading notes…").into_any_element(),
            Some(notes) => match &notes.state {
                NotesState::Loading => note("Loading notes…").into_any_element(),
                NotesState::Absent => note("This meeting has no notes.").into_any_element(),
                NotesState::Failed(e) => note(&format!("Couldn't load the notes: {e}")).into_any_element(),
                NotesState::Ready { text, .. } => {
                    let mut list = v_flex().px(px(14.)).py(px(10.));
                    for (i, p) in text.doc.paragraphs().iter().enumerate() {
                        list = list.child(Self::render_note_paragraph(i, p, t));
                    }
                    list.text_selection_group(notes.group).into_any_element()
                }
            },
        };
        v_flex()
            .w(px(self.prefs.call_panel_w))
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
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Notes"))
                    .child(
                        div()
                            .id("call-notes-close")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_call_notes(cx))),
                    ),
            )
            .child(div().id("call-notes-scroll").flex_1().min_h_0().overflow_y_scroll().child(body))
            .into_any_element()
    }

    /// One paragraph: a heading, a bullet at its level, or body text; an
    /// empty one is the blank line it is on the page. Selectable, the
    /// bullet part of the text so a copy keeps it.
    fn render_note_paragraph(index: usize, p: &Paragraph, t: Theme) -> AnyElement {
        if p.text.trim().is_empty() && p.list_level.is_none() {
            return div().h(px(10.)).into_any_element();
        }
        let selectable = |text: String| TextView::html(SharedString::from(format!("notes-{index}")), escape_text(&text)).selectable(true);
        match (&p.style, p.list_level) {
            (Style::Heading(n), _) => {
                let size = match n {
                    1 => 18.,
                    2 => 16.,
                    _ => 14.,
                };
                div().pt(px(10.)).pb(px(4.)).text_size(px(size)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(selectable(p.text.clone())).into_any_element()
            }
            (Style::Body, Some(level)) => div()
                .pl(px(level as f32 * 16.))
                .py(px(2.))
                .text_size(px(13.))
                .text_color(t.text)
                .child(selectable(format!("• {}", p.text)))
                .into_any_element(),
            (Style::Body, None) => div().py(px(2.)).text_size(px(13.)).text_color(t.text).child(selectable(p.text.clone())).into_any_element(),
        }
    }
}
