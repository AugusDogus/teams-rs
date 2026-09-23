//! The meeting's notes beside a call, as the official client's Notes tab
//! shows them: the Loop page the meeting's notes live in, read through
//! `crate::notes` and edited in place, in the chat's slot beside the stage.
//! The page is kept live over the container's op stream (`notes::socket`)
//! while the panel is open, a fresh snapshot taken whenever the socket
//! reconnects; what is typed goes out as the web client's ops
//! (`notes::edit`), and what others type lands in the editor around the
//! cursor. The editor holds the page's plain text, a paragraph a line.

use super::*;
use crate::api::client::LoopFile;
use crate::notes::edit::Attribution;
use crate::notes::socket::NotesEvent;
use crate::notes::LoopText;

/// The notes of the call's meeting.
pub(super) struct CallNotes {
    /// The meeting thread the notes were looked up for.
    pub thread: String,
    pub state: NotesState,
    /// A read in flight (a refresh waits for it).
    pub busy: bool,
    /// Dropping it closes the op stream.
    pub stop: Option<tokio::sync::watch::Sender<bool>>,
    /// Ops to submit go here (the socket sends them).
    pub outgoing: Option<tokio::sync::mpsc::UnboundedSender<serde_json::Value>>,
    /// Whether the connection may write, and who the service says we are.
    pub writable: bool,
    pub who: Option<Attribution>,
    /// The editor, made once the page is read, and the text it was last
    /// synced to (the page's plain text at that moment).
    pub editor: Option<Entity<TextareaState>>,
    pub shown: String,
    pub editor_sub: Option<gpui::Subscription>,
}

impl CallNotes {
    fn new(thread: String, state: NotesState, busy: bool) -> Self {
        CallNotes { thread, state, busy, stop: None, outgoing: None, writable: false, who: None, editor: None, shown: String::new(), editor_sub: None }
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
                let Some(link) = client.find_meeting_notes_link(&thread, &ical, &organizer).await? else {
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
    /// on the runtime for writing, its events applied here. A reconnect
    /// takes a fresh snapshot for what passed while the socket was down.
    fn open_notes_stream(&mut self, thread: String, file: LoopFile, epoch: Option<String>, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        let client = self.client.clone();
        let rt = self.rt.clone();
        let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
        let (out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel();
        if let Some(notes) = self.call_notes.as_mut().filter(|n| n.thread == thread) {
            notes.stop = Some(stop_tx);
            notes.outgoing = Some(out_tx);
        }
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<NotesEvent>();
        rt.spawn(async move {
            match client.loop_join_session(&file, epoch.as_deref()).await {
                Ok(session) => crate::notes::socket::run(session, tx, out_rx, stop_rx).await,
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
                        NotesEvent::Acked { sequence } => {
                            if let NotesState::Ready { text, .. } = &mut notes.state {
                                text.sequence = text.sequence.max(sequence);
                            }
                        }
                        NotesEvent::Disconnected => was_down = true,
                        NotesEvent::Connected { writable, who, .. } => {
                            notes.writable = writable;
                            notes.who = who;
                            if std::mem::take(&mut was_down) {
                                this.refresh_call_notes(cx);
                            }
                            cx.notify();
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

    /// The editor changed: the difference from what it last showed goes
    /// out as ops (applied to the page here first), unless the connection
    /// can't write, in which case the page's text is put back.
    fn on_notes_edit(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = self.call_notes.as_mut() else { return };
        let Some(editor) = notes.editor.clone() else { return };
        let value = editor.read(cx).value().to_string();
        if value == notes.shown {
            return;
        }
        let NotesState::Ready { text, .. } = &mut notes.state else { return };
        let (Some(who), Some(out), true) = (notes.who.as_ref(), notes.outgoing.as_ref(), notes.writable) else {
            // Not ours to change: the editor shows the page again on the
            // next frame (see `render_call_notes_panel`).
            cx.notify();
            return;
        };
        if let Some(op) = crate::notes::edit::display_edit(&mut text.doc, &notes.shown, &value, who) {
            let _ = out.send(crate::notes::edit::wrap_op(&text.store, op));
        }
        // What the editor shows is the page's display form, which may not
        // be what was typed (a lead typed becomes a bullet): the render
        // brings the editor to it, the cursor carried along.
        notes.shown = value;
        cx.notify();
    }

    /// The notes panel: the page's text in an editor under a header.
    pub(super) fn render_call_notes_panel(&mut self, t: Theme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let note = |msg: &str| div().px(px(14.)).py(px(12.)).text_size(px(13.)).text_color(t.text_secondary).child(msg.to_string());
        // The editor, made once the page is read; kept to the page's text
        // whenever the page changed under it (others' ops, a snapshot),
        // the cursor carried past what changed before it.
        let mut editor_el: Option<AnyElement> = None;
        if let Some(notes) = self.call_notes.as_mut() {
            if let NotesState::Ready { text, .. } = &notes.state {
                let (page, _) = crate::notes::edit::display(&text.doc);
                let editor = match &notes.editor {
                    Some(e) => e.clone(),
                    None => {
                        // As tall as the page (the panel scrolls), never less than a few lines.
                        let e = cx.new(|cx| TextareaState::new(window, cx).placeholder("Take notes…").auto_grow(6, 4000));
                        e.update(cx, |s, cx| s.set_value(page.clone(), window, cx));
                        notes.shown = page.clone();
                        notes.editor_sub = Some(cx.subscribe(&e, |this, _, ev: &InputEvent, cx| {
                            if matches!(ev, InputEvent::Change) {
                                this.on_notes_edit(cx);
                            }
                        }));
                        notes.editor = Some(e.clone());
                        e
                    }
                };
                if page != notes.shown {
                    let shown = notes.shown.clone();
                    editor.update(cx, |s, cx| {
                        let cursor_bytes = s.cursor();
                        let cursor_chars = shown.get(..cursor_bytes).map(|p| p.chars().count()).unwrap_or(0);
                        let prefix = shown.chars().zip(page.chars()).take_while(|(a, b)| a == b).count();
                        let new_cursor_chars = if cursor_chars <= prefix {
                            cursor_chars
                        } else {
                            let delta = page.chars().count() as i64 - shown.chars().count() as i64;
                            (cursor_chars as i64 + delta).max(prefix as i64) as usize
                        };
                        s.set_value(page.clone(), window, cx);
                        let byte = page.char_indices().nth(new_cursor_chars).map(|(i, _)| i).unwrap_or(page.len());
                        s.set_selected_range(byte..byte, cx);
                    });
                    notes.shown = page;
                }
                let writable = notes.writable;
                editor_el = Some(
                    div()
                        .px(px(10.))
                        .py(px(8.))
                        .text_size(px(13.))
                        .child(Textarea::new(&editor).appearance(false).disabled(!writable))
                        .into_any_element(),
                );
            }
        }
        let body: AnyElement = match (self.call_notes.as_ref(), editor_el) {
            (_, Some(editor)) => editor,
            (None, _) | (Some(CallNotes { state: NotesState::Loading, .. }), _) => note("Loading notes…").into_any_element(),
            (Some(CallNotes { state: NotesState::Absent, .. }), _) => note("This meeting has no notes.").into_any_element(),
            (Some(CallNotes { state: NotesState::Failed(e), .. }), _) => note(&format!("Couldn't load the notes: {e}")).into_any_element(),
            (Some(_), None) => note("Loading notes…").into_any_element(),
        };
        let read_only = self.call_notes.as_ref().is_some_and(|n| matches!(n.state, NotesState::Ready { .. }) && !n.writable);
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
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Notes"))
                            .when(read_only, |d| d.child(div().text_size(px(11.)).text_color(t.text_tertiary).child("read only"))),
                    )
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
}
