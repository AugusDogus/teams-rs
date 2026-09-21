//! The meeting's notes beside a call, as the official client's Notes tab
//! shows them: the Loop page the meeting's notes live in, read through
//! `crate::notes` and shown as paragraphs (headings, bullets, text) in the
//! chat's slot beside the stage. Read-only; brought forward every few
//! seconds while the panel is open. The text is selectable, the panel a
//! selection group of its own (a drag can't spill into the stage or the
//! chat), and a copy keeps the bullets and line breaks.

use super::*;
use crate::api::client::LoopFile;
use gpui_base::ElementExt as _;
use crate::notes::{LoopText, Paragraph, Style};

/// How often the open panel asks for what changed, and how many of those
/// turns pass between fresh snapshots (which cover an ops read that missed).
const REFRESH: Duration = Duration::from_secs(10);
const SNAPSHOT_EVERY: u32 = 6;

/// The notes of the call's meeting.
pub(super) struct CallNotes {
    /// The meeting thread the notes were looked up for.
    pub thread: String,
    pub state: NotesState,
    /// A read in flight (a refresh waits for it).
    pub busy: bool,
    pub ticks: u32,
    /// The panel's text selection, apart from any other's.
    pub group: gpui_base::TextSelectionGroupId,
}

impl CallNotes {
    fn new(thread: String, state: NotesState, busy: bool) -> Self {
        CallNotes { thread, state, busy, ticks: 0, group: gpui_base::TextSelectionGroupId::new() }
    }
}

pub(super) enum NotesState {
    Loading,
    /// The meeting has no notes page.
    Absent,
    Ready { file: LoopFile, text: LoopText },
    Failed(String),
}

/// The page as read: where it is and its text.
pub(super) struct NotesRead {
    file: LoopFile,
    text: LoopText,
}

impl AppRoot {
    /// The notes panel, in the chat's slot beside the stage.
    pub(super) fn toggle_call_notes(&mut self, cx: &mut Context<Self>) {
        self.call_notes_open = !self.call_notes_open;
        if self.call_notes_open {
            self.call_chat_open = false;
            self.call_people_open = false;
            self.load_call_notes(cx);
            self.start_call_notes_refresh(cx);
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
                let bytes = client.loop_snapshot(&file).await?;
                let text = crate::notes::text_from_snapshot(&bytes)?;
                Ok(Some(NotesRead { file, text }))
            },
            move |this, result, cx| {
                let Some(notes) = this.call_notes.as_mut().filter(|n| n.thread == for_thread) else { return };
                notes.busy = false;
                notes.state = match result {
                    Ok(Some(NotesRead { file, text })) => NotesState::Ready { file, text },
                    Ok(None) => NotesState::Absent,
                    Err(e) => {
                        log::warn!("reading the meeting's notes: {e:#}");
                        NotesState::Failed(format!("{e}"))
                    }
                };
                cx.notify();
            },
        );
    }

    /// Bring the page forward while the panel is open: the ops after what
    /// we have, and now and then a fresh snapshot.
    fn start_call_notes_refresh(&mut self, cx: &mut Context<Self>) {
        if self.call_notes_refreshing {
            return;
        }
        self.call_notes_refreshing = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(REFRESH).await;
            let keep = this.update(cx, |this, cx| {
                let open = this.call_notes_open && this.call.is_some();
                if open {
                    this.refresh_call_notes(cx);
                } else {
                    this.call_notes_refreshing = false;
                }
                open
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    fn refresh_call_notes(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = self.call_notes.as_mut() else { return };
        if notes.busy {
            return;
        }
        let NotesState::Ready { file, text } = &notes.state else { return };
        notes.ticks += 1;
        let fresh = notes.ticks % SNAPSHOT_EVERY == 0;
        let file = file.clone();
        let since = text.sequence;
        let for_thread = notes.thread.clone();
        notes.busy = true;
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move {
                if fresh {
                    let bytes = client.loop_snapshot(&file).await?;
                    Ok(Refresh::Snapshot(crate::notes::text_from_snapshot(&bytes)?))
                } else {
                    Ok(Refresh::Ops(client.loop_ops(&file, since).await?))
                }
            },
            move |this, result, cx| {
                let Some(notes) = this.call_notes.as_mut().filter(|n| n.thread == for_thread) else { return };
                notes.busy = false;
                let NotesState::Ready { text, .. } = &mut notes.state else { return };
                match result {
                    Ok(Refresh::Snapshot(new)) => *text = new,
                    Ok(Refresh::Ops(ops)) => {
                        for op in &ops {
                            crate::notes::apply_message(text, op);
                        }
                    }
                    // A missed refresh leaves the page as last read; the
                    // next snapshot turn catches up.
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

enum Refresh {
    Snapshot(LoopText),
    Ops(Vec<serde_json::Value>),
}
