//! The panel beside the call's stage, as the GPUI app's (`call_chat.rs`,
//! `render_call_people_panel`, `call_notes.rs`): the meeting's chat (the
//! conversation itself in the meeting pane, a chat of its own with its
//! transcript and composer, so the main pane stays as it was), the
//! people in the call, or the meeting's notes; one at a time, under a
//! header with its close, in the call shell's inspector: its left edge
//! drags it between teams-model's limits (`SidePanel::CallSide`), never
//! closing it (a strip of ours over the shell's grip, [`edge`]), a double
//! click puts it back to the GPUI app's width, and the width is kept as a
//! setting when the drag ends (`Teams::sync_call_pane`).
//!
//! The notes are the meeting's Loop page, read through teams-core's
//! `notes` (its link from the meeting's chat, the container, its latest
//! snapshot) and shown as its text. Typing into it and the page's live op
//! stream (joining the page's session, which the others see) are the
//! GPUI app's and not in this copy yet: the panel says it is read only.

use std::time::Duration;

use rune::{Cursor, Drag, El, Phase, Tx, col, el, row, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};

use crate::call::ActiveCall;
use crate::call::controls::CallSide;
use crate::look::{self, Look};
use crate::state::{Pane, Teams};

const NOTE: rune::TextStyle = look::NOTE;

/// The meeting's notes, as read for the call's thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallNotes {
    pub thread: String,
    pub state: NotesState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotesState {
    Loading,
    /// The meeting has no notes page.
    Absent,
    /// The page's text, a paragraph a line.
    Ready(String),
    Failed(String),
}

/// The panel `which` beside the stage.
/// Kit overlays it builds go into `floating`.
pub fn view(s: &Teams, call: &ActiveCall, which: CallSide, t: &Look, floating: &mut Vec<El>) -> El {
    let (title, close_key) = match which {
        CallSide::Chat => ("Chat", "call-chat-close"),
        CallSide::People => ("Participants", "call-people-close"),
        CallSide::Notes => ("Notes", "call-notes-close"),
    };
    let read_only = which == CallSide::Notes && s.m.read().call.ui.notes.as_ref().is_some_and(|n| matches!(n.state, NotesState::Ready(_)));
    let k = &t.kit;
    let close = IconButton::new(k.glyph.close).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Regular).label(format!("Close {}", title.to_lowercase())).help("Close");
    let close = close.on_press(move |s: &mut Teams| s.toggle_call_side(which)).build(k).key(close_key);
    let header = row()
        .key("call-side-header")
        .w_full()
        .h(39.0)
        .px(14.0)
        .gap(8.0)
        .items_center()
        .child(text(title).font(look::TITLE).color(t.text))
        .children(read_only.then(|| text("read only").font(look::META).color(t.tertiary)))
        .child(el().grow(1.0))
        .child(close);
    let body = match which {
        CallSide::Chat => chat(s, t, floating),
        CallSide::People => crate::call::people::view(s, call, t),
        CallSide::Notes => notes(s, t),
    };
    // The shell's inspector holds it (its width, its edge's drag and its
    // spring are the kit's): the header over the body, on the window's
    // deep ground beside the stage's card. A press in it is its own, not
    // the surface's.
    col()
        .key(format!("call-side-{}", title.to_lowercase()))
        .w_full()
        .h_full()
        .child(header)
        .child(el().w_full().h(1.0).fill(t.kit.c.border_muted))
        .child(col().key("call-side-body").w_full().grow(1.0).min_h(0.0).child(body))
        .on_press(|_: &mut Teams| {})
}

/// Half the GPUI app's 8 point strip over the panel's edge, outside it.
const EDGE_OUT: f32 = 4.0;
/// rune-kit's inspector grip, inside the panel's edge.
const KIT_GRIP: f32 = 6.0;

/// The panel's edge as the GPUI app's (`resize.rs`: a strip over its left
/// edge dragging it between 300 and 640 points, never closing it): ours
/// over the shell's inspector grip and the GPUI app's strip outside it, so
/// no press reaches the grip, which closes a pane dragged past half its
/// narrowest. The width follows the drag in this window and is kept once
/// it ends (`Teams::sync_call_pane`); a double click puts the GPUI app's
/// width back. None while the panel is closed.
pub(super) fn edge(s: &Teams) -> Option<El> {
    if !s.ui.call_here.pane.is_open() {
        return None;
    }
    let [x, y, _, h] = rune::memo::layout("inspector-pane")?;
    Some(
        el().key("call-side-resize")
            .pin(Some(x - EDGE_OUT), Some(y), None, None)
            .size(EDGE_OUT + KIT_GRIP, h)
            .cursor(Cursor::ResizeColumn)
            .on_drag(|s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
                let here = &mut s.ui.call_here;
                match d.phase {
                    Phase::Down => {
                        d.data = here.pane.width();
                        here.edge_drag = true;
                    }
                    Phase::Move => {
                        tx.instant();
                        here.edge_drag = true;
                        // Left widens it; `set_width` keeps it in its range.
                        here.pane.set_width(d.data - d.dx);
                    }
                    Phase::Up => {
                        if d.cancelled() {
                            here.pane.set_width(d.data);
                        }
                        here.edge_drag = false;
                        // The poll keeps the width it ended at.
                        tx.wake_after(Duration::ZERO);
                    }
                }
            })
            .on_double_press(|s: &mut Teams| s.ui.call_here.pane.reset_width())
            // A release lost to the window's losing focus ends the drag too.
            .on_window_focus(|s: &mut Teams, focused, _| {
                if !focused {
                    s.ui.call_here.edge_drag = false;
                }
            }),
    )
}

/// The meeting pane's transcript and composer, or that the call has no
/// chat yet.
fn chat(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    match s.open_id(Pane::Meeting) {
        Some(_) => crate::transcript::view(s, Pane::Meeting, floating),
        None => col().padding(14.0).child(text("This call has no chat yet.").key("call-chat-none").font(NOTE).color(t.tertiary)),
    }
}

fn notes(s: &Teams, t: &Look) -> El {
    let note = |msg: String| col().px(14.0).py(12.0).child(text(msg).key("call-notes-note").font(NOTE).color(t.secondary).wrap().w_full());
    match s.m.read().call.ui.notes.as_ref().map(|n| &n.state) {
        None | Some(NotesState::Loading) => note("Loading notes…".to_owned()),
        Some(NotesState::Absent) => note("This meeting has no notes.".to_owned()),
        Some(NotesState::Failed(e)) => note(format!("Couldn't load the notes: {e}")),
        Some(NotesState::Ready(page)) => {
            let lines = page.lines().map(|l| text(l.to_owned()).font(NOTE).color(t.text).wrap().w_full().selectable(true));
            let page = col().key("call-notes-page").w_full().h_full().scroll(rune::ScrollSpec { stick_bottom: false }).px(14.0).py(10.0).gap(4.0).children(lines);
            crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::CallNotes), page)
        }
    }
}

impl Teams {
    /// The meeting pane on the call's chat, when the call knows it (a
    /// meeting's thread may only be known once the call is; the tick opens
    /// it as it comes). Its box takes the keyboard.
    pub fn open_call_chat(&mut self) {
        let Some(conv) = self.call_chat_conv() else { return };
        if self.open_id(Pane::Meeting).as_deref() != Some(conv.as_str()) {
            let title = self.m.read().call.call.as_ref().map(|c| c.title.clone());
            self.open(Pane::Meeting, &conv, title);
            self.load_messages(Pane::Meeting, false);
        }
        self.focus_composer(Pane::Meeting);
    }

    /// The chat's panel closed while the call goes on: its box lets the
    /// keyboard go; the conversation stays open in the meeting pane.
    pub fn call_chat_closed(&mut self) {
        self.composer_mut(Pane::Meeting).edit.focused = false;
    }

    /// The call went: the meeting chat's unsent text goes to the drafts
    /// with that chat, and the pane closes.
    pub fn close_call_chat(&mut self) {
        if self.open_id(Pane::Meeting).is_none() {
            return;
        }
        self.stash_composer(Pane::Meeting);
        {
            let p = &mut self.m.write().panes[Pane::Meeting.ix()];
            p.conv = None;
            p.rev += 1;
        }
        let c = self.composer_mut(Pane::Meeting);
        c.set_text("");
        c.edit.focused = false;
        self.ui.reacts.hover[Pane::Meeting.ix()] = None;
        self.ui.transcript.jumps[Pane::Meeting.ix()] = None;
        self.ui.transcript.rows[Pane::Meeting.ix()] = 0..0;
    }

    /// Whether the call's chat panel is open, in whichever window draws it.
    pub fn call_chat_open(&self) -> bool {
        let m = self.m.read();
        m.call.call.is_some() && m.call.ui.side == Some(CallSide::Chat)
    }

    /// Whether the meeting pane is drawn in this window: in a call drawn
    /// here, its chat's panel open.
    pub fn call_chat_shown(&self) -> bool {
        self.call_chat_open() && self.call_drawn_here()
    }

    /// A message pushed to `conv` by `sender`: while the chat's panel is
    /// closed, one from someone else to the call's chat is counted on its
    /// button (the GPUI app's `note_call_chat_push`).
    pub fn note_call_chat_push(&mut self, conv: &str, sender: &str) {
        if self.call_chat_open() || self.call_chat_conv().as_deref() != Some(conv) || sender == self.m.read().me.mri() {
            return;
        }
        if let Some(call) = self.m.write().call.call.as_mut() {
            call.chat_unseen += 1;
        }
    }

    /// Read the meeting's notes page, unless already read for this thread.
    pub fn load_call_notes(&mut self) {
        let Some(thread) = self.call_chat_conv() else { return };
        if self.m.read().call.ui.notes.as_ref().is_some_and(|n| n.thread == thread) {
            return;
        }
        let found = self.m.read().sidebar.find(&thread).map(|c| (c.meeting_ical_uid.clone(), c.meeting_organizer_id.clone()));
        let (Some(ical), Some(organizer)) = found.unwrap_or_default() else {
            // The chat list from before the uid was kept lacks it until
            // the next sync; nothing was looked up, so say that.
            let state = NotesState::Failed("the meeting's calendar id isn't known yet; it comes with the next chat sync".into());
            self.m.write().call.ui.notes = Some(CallNotes { thread, state });
            return;
        };
        self.m.write().call.ui.notes = Some(CallNotes { thread: thread.clone(), state: NotesState::Loading });
        let (for_thread, offline) = (thread.clone(), thread.clone());
        let asked = self.svc.spawn(
            move |client| async move {
                let Some(link) = client.find_meeting_notes_link(&thread, &ical, &organizer).await? else { return Ok(None) };
                let file = client.loop_file(&link).await?;
                let snapshot = client.loop_snapshot(&file).await?;
                let text = teams_core::notes::text_from_snapshot(&snapshot.bytes)?;
                Ok(Some(teams_core::notes::edit::display(&text.doc).0))
            },
            move |s: &mut Teams, result: anyhow::Result<Option<String>>, _| s.on_call_notes(&for_thread, result),
        );
        if !asked {
            self.m.write().call.ui.notes = Some(CallNotes { thread: offline, state: NotesState::Failed("this window is offline".into()) });
        }
    }

    /// The meeting's notes page as read, for `thread`.
    pub fn on_call_notes(&mut self, thread: &str, result: anyhow::Result<Option<String>>) -> bool {
        let mut g = self.m.write();
        let Some(notes) = g.call.ui.notes.as_mut().filter(|n| n.thread == thread) else { return false };
        notes.state = match result {
            Ok(Some(page)) => NotesState::Ready(page),
            Ok(None) => NotesState::Absent,
            Err(e) => {
                log::warn!("reading the meeting's notes: {e:#}");
                NotesState::Failed(crate::status::short(&e))
            }
        };
        true
    }
}
