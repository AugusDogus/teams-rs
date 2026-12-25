//! The meeting's notes beside a call, as the GPUI app's `call_notes.rs`:
//! the Loop page the meeting's notes live in, read through teams-core's
//! `notes` (its link from the meeting's chat, the container, its latest
//! snapshot), kept live over the page's op stream (`notes::socket`) while
//! the call lasts, a fresh snapshot taken whenever the socket comes back,
//! and edited in place. What is typed goes out as the web client's ops
//! (`notes::edit`), and what others type lands around the caret. The
//! editor holds the page's display form: a paragraph a line, a bullet led
//! by `• ` at its level and a heading by `# `s; a lead typed at a line's
//! start makes the paragraph a bullet or a heading, deleting it unmakes
//! it, and Return breaks the paragraph keeping its list and style.
//!
//! The network runs on the runtime and tells the window through an inbox
//! the poll drains ([`Teams::call_notes_poll`]), waking the window the
//! call is drawn in. Each window has its editor of its own (rune reaches a
//! field through a `fn(&mut Teams) -> &mut TextEdit`, which can't borrow
//! through the shared model's guard), brought to the page whenever the
//! page changed under it, the caret carried past what changed before it.
//!
//! Writes go through teams-core's gate: the session an observer joins
//! carries the gate's refusal, its socket follows the page for reading
//! only, and the panel says so. The editor takes no typing while the
//! connection can't write (the GPUI app's `disabled(!writable)`).

#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc;

#[cfg(not(target_arch = "wasm32"))]
use futures::StreamExt as _;
use rune::{El, ScrollSpec, TextEdit, Tx, col, text};
use rune_kit::TextArea;
#[cfg(not(target_arch = "wasm32"))]
use teams_core::api::TeamsClient;
use teams_core::api::client::LoopFile;
use teams_core::notes::edit::Attribution;
#[cfg(not(target_arch = "wasm32"))]
use teams_core::notes::socket::NotesEvent;
use teams_core::notes::{Doc, LoopText};

use crate::look::{self, Look};
#[cfg(not(target_arch = "wasm32"))]
use crate::services::Backend;
use crate::state::Teams;

/// What the panel says when this copy may not write the notes (the gate
/// refused an observer's edit).
pub const REFUSED: &str =
    "Meeting notes are read-only here. You can still see updates from others. Use the live app to edit the notes.";

/// The meeting's notes, as read for the call's thread.
pub struct CallNotes {
    pub thread: String,
    pub state: NotesState,
    /// These notes among every read this run, and a count bumped whenever
    /// the page's text changes: each window's editor comes to the page
    /// when either moved since it last did.
    id: u64,
    rev: u64,
    /// A snapshot read in flight (a refresh waits for it).
    #[cfg(not(target_arch = "wasm32"))]
    busy: bool,
    /// What the network tells the window, and its sender for the tasks.
    #[cfg(not(target_arch = "wasm32"))]
    inbox: mpsc::Receiver<Heard>,
    #[cfg(not(target_arch = "wasm32"))]
    tell: Tell,
    /// The op stream, once opened: dropping it closes the socket.
    #[cfg(not(target_arch = "wasm32"))]
    stream: Option<Stream>,
    /// Whether the connection may write (the service's word, as it
    /// connected), and who it says we are.
    pub writable: bool,
    who: Option<Attribution>,
    /// The gate refused this copy's writes: the stream follows the page
    /// for reading only.
    pub refused: bool,
    /// Why the page couldn't be followed live, if it couldn't.
    pub unfollowed: Option<String>,
    /// The socket went down since it last connected.
    #[cfg(not(target_arch = "wasm32"))]
    was_down: bool,
    /// Writability held back after a reconnect until the fresh snapshot lands.
    #[cfg(not(target_arch = "wasm32"))]
    pending_writable: Option<bool>,
    /// The socket went down again while that was being read: it is read
    /// once more.
    #[cfg(not(target_arch = "wasm32"))]
    stale: bool,
    /// How many times in a row that failed.
    #[cfg(not(target_arch = "wasm32"))]
    failures: u32,
    /// What others typed since the reconnect, for the page it brings.
    #[cfg(not(target_arch = "wasm32"))]
    meanwhile: Vec<serde_json::Value>,
}

pub enum NotesState {
    Loading,
    /// The meeting has no notes page.
    Absent,
    /// The page as read and kept since.
    Ready(Page),
    Failed(String),
}

/// The page: where it is and its text.
pub struct Page {
    pub file: LoopFile,
    pub text: LoopText,
}

/// The open op stream.
#[cfg(not(target_arch = "wasm32"))]
struct Stream {
    /// Dropping it closes the socket.
    _stop: tokio::sync::watch::Sender<bool>,
    /// Ops to submit (the socket sends them, given the gate's leave).
    out: tokio::sync::mpsc::UnboundedSender<serde_json::Value>,
}

/// What the network tells the window.
#[cfg(not(target_arch = "wasm32"))]
enum Heard {
    /// The page as read (none when the meeting has no notes), with its op
    /// stream's epoch.
    Read(Result<Option<(LoopFile, LoopText, Option<String>)>, String>),
    /// A fresh snapshot, for after the stream was down.
    Refreshed(Result<LoopText, String>),
    /// The session joined: whether the gate refused this copy's writes.
    Joined(Result<bool, String>),
    /// The op stream's own.
    Stream(NotesEvent),
}

/// The inbox's sender, waking the window the call is drawn in.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
struct Tell {
    tx: mpsc::Sender<Heard>,
    wake: Option<rune::Waker>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Tell {
    /// Whether the window still listens.
    fn send(&self, heard: Heard) -> bool {
        let sent = self.tx.send(heard).is_ok();
        if let Some(wake) = &self.wake {
            wake();
        }
        sent
    }
}

/// A window's editor of the notes.
#[derive(Default)]
pub struct NotesEditor {
    pub edit: TextEdit,
    /// The page's display form as the editor last came to it.
    shown: String,
    /// The notes (their id) and the rev it came to.
    seen: Option<(u64, u64)>,
}

/// How long a page's snapshot may take, and when one that failed is asked
/// for again.
#[cfg(not(target_arch = "wasm32"))]
const REFRESH_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);
#[cfg(not(target_arch = "wasm32"))]
const REFRESH_AGAIN: std::time::Duration = std::time::Duration::from_secs(5);
#[cfg(not(target_arch = "wasm32"))]
const REFRESH_AT_MOST: std::time::Duration = std::time::Duration::from_secs(60);

/// The next notes' id.
static NEXT_NOTES: AtomicU64 = AtomicU64::new(1);

impl CallNotes {
    fn new(thread: String, state: NotesState) -> CallNotes {
        #[cfg(not(target_arch = "wasm32"))]
        let (tx, inbox) = mpsc::channel();
        CallNotes {
            thread,
            state,
            id: NEXT_NOTES.fetch_add(1, Ordering::Relaxed),
            rev: 0,
            #[cfg(not(target_arch = "wasm32"))]
            busy: false,
            #[cfg(not(target_arch = "wasm32"))]
            inbox,
            #[cfg(not(target_arch = "wasm32"))]
            tell: Tell { tx, wake: None },
            #[cfg(not(target_arch = "wasm32"))]
            stream: None,
            writable: false,
            who: None,
            refused: false,
            unfollowed: None,
            #[cfg(not(target_arch = "wasm32"))]
            was_down: false,
            #[cfg(not(target_arch = "wasm32"))]
            pending_writable: None,
            #[cfg(not(target_arch = "wasm32"))]
            stale: false,
            #[cfg(not(target_arch = "wasm32"))]
            failures: 0,
            #[cfg(not(target_arch = "wasm32"))]
            meanwhile: Vec::new(),
        }
    }

    /// Notes shown as read and followed, for scenes and tests: `doc` the
    /// page's text (its canvas store `fx-canvas`), as a connection that
    /// may write (as `who`) or one the gate refused.
    pub fn shown(thread: String, doc: Doc, who: Option<Attribution>) -> CallNotes {
        let file = LoopFile { host: String::new(), drive_id: String::new(), item_id: String::new(), name: String::new(), share_link: String::new() };
        let page = Page { file, text: LoopText { store: "fx-canvas".into(), doc, sequence: 0 } };
        let mut notes = CallNotes::new(thread, NotesState::Ready(page));
        notes.writable = who.is_some();
        notes.refused = who.is_none();
        notes.who = who;
        notes
    }

    /// The page's display form, while it is read.
    pub fn page_text(&self) -> Option<String> {
        match &self.state {
            NotesState::Ready(page) => Some(teams_core::notes::edit::display(&page.text.doc).0),
            _ => None,
        }
    }

    /// The editor went from `shown` to `value`, its caret `caret`
    /// characters in: the difference goes out as ops, applied to the page
    /// here first, unless the connection may not write.
    fn edit(&mut self, shown: &str, value: &str, caret: usize) -> Edited {
        use teams_core::notes::edit::{Change, change, display, display_edit_at, display_to_doc, doc_to_display};
        let NotesState::Ready(page) = &mut self.state else { return Edited::NotSent };
        let (Some(who), true) = (self.who.as_ref(), self.writable) else { return Edited::NotSent };
        #[cfg(not(target_arch = "wasm32"))]
        let Some(stream) = &self.stream else { return Edited::NotSent };
        let doc = &mut page.text.doc;
        // What changed, placed by the caret (a line break typed at a
        // bullet's end splits that bullet, keeping its list), and where in
        // the tree, for where the caret lands.
        let Change { prefix, removed, inserted } = change(shown, value, Some(caret));
        let (_, lines) = display(doc);
        let (from, to) = (display_to_doc(&lines, prefix), display_to_doc(&lines, prefix + removed));
        let before = doc.length();
        let op = display_edit_at(doc, shown, value, Some(caret), who);
        #[cfg(target_arch = "wasm32")]
        drop(op);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(op) = op && stream.out.send(teams_core::notes::edit::wrap_op(&page.text.store, op)).is_err() {
            log::warn!("notes: the op stream has closed; the edit shows here but wasn't sent");
        }
        self.rev += 1;
        // A caret at the end of what was typed stays at its end in the
        // tree: past a lead the page put before it (a bullet carried onto
        // the line Return made, a lead pasted becoming a bullet), where
        // what is typed next goes.
        let caret = (caret == prefix + inserted).then(|| {
            let grown = doc.length() as i64 - before as i64 + to.saturating_sub(from) as i64;
            doc_to_display(&display(doc).1, (from as i64 + grown).max(from as i64) as usize)
        });
        Edited::Sent(caret)
    }
}

/// What an edit in the editor came to.
enum Edited {
    /// The connection may not write: nothing went, and the page is put
    /// back.
    NotSent,
    /// It went: the caret's place in the page's display, in characters,
    /// when it was at the end of what was typed.
    Sent(Option<usize>),
}

/// Where the caret goes in `page` that was at byte `cursor` of `shown`,
/// as the GPUI app carries it when the page changed under the editor:
/// kept before the first change, moved by the change's length past it.
pub fn carry_caret(shown: &str, page: &str, cursor: usize) -> usize {
    let cursor_chars = shown.get(..cursor).map(|p| p.chars().count()).unwrap_or(0);
    let prefix = shown.chars().zip(page.chars()).take_while(|(a, b)| a == b).count();
    let new_cursor = if cursor_chars <= prefix {
        cursor_chars
    } else {
        let delta = page.chars().count() as i64 - shown.chars().count() as i64;
        (cursor_chars as i64 + delta).max(prefix as i64) as usize
    };
    page.char_indices().nth(new_cursor).map(|(i, _)| i).unwrap_or(page.len())
}

/// Read the meeting's notes page: its link from the collab service, the
/// container, its latest snapshot and the text in it.
#[cfg(not(target_arch = "wasm32"))]
async fn read_page(client: &TeamsClient, thread: &str, ical: &str, organizer: &str) -> anyhow::Result<Option<(LoopFile, LoopText, Option<String>)>> {
    let Some(link) = client.find_meeting_notes_link(thread, ical, organizer).await? else { return Ok(None) };
    let file = client.loop_file(&link).await?;
    let snapshot = client.loop_snapshot(&file).await?;
    let text = teams_core::notes::text_from_snapshot(&snapshot.bytes)?;
    Ok(Some((file, text, snapshot.epoch)))
}

#[cfg(target_arch = "wasm32")]
impl Teams {
    pub fn load_call_notes(&mut self) {
        let Some(thread) = self.call_chat_conv() else { return };
        if self.m.read().call.ui.notes.as_ref().is_none_or(|notes| notes.thread != thread) {
            self.show_call_notes(CallNotes::shown(thread, crate::call::scenes::fixture_notes_doc(), Some(crate::call::scenes::fixture_writer())));
        }
    }
    pub fn call_notes_poll(&mut self) -> bool {
        self.sync_notes_editor()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Teams {
    /// The network the notes go through: the runtime and the client.
    fn notes_net(&self) -> Option<(tokio::runtime::Handle, Arc<TeamsClient>)> {
        match &self.svc.backend {
            Backend::Online(online) => Some((online.rt.clone(), online.client.clone())),
            Backend::Offline => None,
        }
    }

    /// Read the meeting's notes page, unless it is read, or being read,
    /// for this thread (one that failed or had none is looked for again).
    pub fn load_call_notes(&mut self) {
        let Some(thread) = self.call_chat_conv() else { return };
        if self.m.read().call.ui.notes.as_ref().is_some_and(|n| n.thread == thread && matches!(n.state, NotesState::Loading | NotesState::Ready(_))) {
            return;
        }
        let found = self.m.read().sidebar.find(&thread).map(|c| (c.meeting_ical_uid.clone(), c.meeting_organizer_id.clone()));
        let (Some(ical), Some(organizer)) = found.unwrap_or_default() else {
            // The chat list from before the uid was kept lacks it until
            // the next sync; nothing was looked up, so say that.
            let state = NotesState::Failed("the meeting's calendar id isn't known yet; it comes with the next chat sync".into());
            self.m.write().call.ui.notes = Some(CallNotes::new(thread, state));
            return;
        };
        let Some((rt, client)) = self.notes_net() else {
            self.m.write().call.ui.notes = Some(CallNotes::new(thread, NotesState::Failed("this window is offline".into())));
            return;
        };
        let mut notes = CallNotes::new(thread.clone(), NotesState::Loading);
        notes.tell.wake = self.m.read().call.wake.clone();
        notes.busy = true;
        let tell = notes.tell.clone();
        self.m.write().call.ui.notes = Some(notes);
        rt.spawn(async move {
            let read = read_page(&client, &thread, &ical, &organizer).await.map_err(|e| {
                log::warn!("reading the meeting's notes: {e:#}");
                crate::status::whole(&e)
            });
            tell.send(Heard::Read(read));
        });
    }

    /// Open the page's live op stream: the session joined, the socket run
    /// on the runtime (for writing when the gate allows it), its events
    /// told to the window.
    fn open_notes_stream(&mut self, file: LoopFile, epoch: Option<String>) {
        let Some((rt, client)) = self.notes_net() else { return };
        let (stop, stop_rx) = tokio::sync::watch::channel(false);
        let (out, out_rx) = tokio::sync::mpsc::unbounded_channel();
        let tell = {
            let mut g = self.m.write();
            let Some(notes) = g.call.ui.notes.as_mut() else { return };
            notes.stream = Some(Stream { _stop: stop, out });
            notes.tell.clone()
        };
        rt.spawn(async move {
            let session = match client.loop_join_session(&file, epoch.as_deref()).await {
                Ok(session) => session,
                Err(e) => {
                    log::warn!("joining the notes session: {e:#}");
                    tell.send(Heard::Joined(Err(crate::status::whole(&e))));
                    return;
                }
            };
            if !tell.send(Heard::Joined(Ok(session.write.is_err()))) {
                return;
            }
            let (tx, mut rx) = futures::channel::mpsc::unbounded::<NotesEvent>();
            tokio::spawn(teams_core::notes::socket::run(session, tx, out_rx, stop_rx));
            while let Some(ev) = rx.next().await {
                if !tell.send(Heard::Stream(ev)) {
                    break;
                }
            }
        });
    }

    /// A fresh snapshot of the page in `after`, for after the op stream was
    /// down.
    fn refresh_call_notes(&mut self, after: std::time::Duration) {
        let Some((rt, client)) = self.notes_net() else {
            if let Some(notes) = self.m.write().call.ui.notes.as_mut()
                && let Some(w) = notes.pending_writable.take()
            {
                notes.writable = w;
            }
            return;
        };
        let (file, tell) = {
            let mut g = self.m.write();
            let Some(notes) = g.call.ui.notes.as_mut() else { return };
            let NotesState::Ready(page) = &notes.state else {
                if let Some(w) = notes.pending_writable.take() {
                    notes.writable = w;
                }
                return;
            };
            if notes.busy {
                notes.stale = true;
                return;
            }
            notes.busy = true;
            notes.stale = false;
            (page.file.clone(), notes.tell.clone())
        };
        rt.spawn(async move {
            tokio::time::sleep(after).await;
            let read = async {
                let snapshot = tokio::time::timeout(REFRESH_WITHIN, client.loop_snapshot(&file)).await??;
                teams_core::notes::text_from_snapshot(&snapshot.bytes)
            };
            tell.send(Heard::Refreshed(read.await.map_err(|e| {
                log::warn!("refreshing the meeting's notes: {e:#}");
                crate::status::whole(&e)
            })));
        });
    }

    /// The poll's part: what the network told the notes since, applied,
    /// and this window's editor brought to the page. Whether that changed
    /// what this window draws.
    pub fn call_notes_poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            let heard = self.m.read().call.ui.notes.as_ref().and_then(|n| n.inbox.try_recv().ok());
            let Some(heard) = heard else { break };
            self.on_notes_heard(heard);
            changed = true;
        }
        changed | self.sync_notes_editor()
    }

    fn on_notes_heard(&mut self, heard: Heard) {
        let mut open = None;
        let mut refresh = None;
        {
            let mut g = self.m.write();
            let Some(notes) = g.call.ui.notes.as_mut() else { return };
            match heard {
                Heard::Read(read) => {
                    notes.busy = false;
                    notes.rev += 1;
                    notes.state = match read {
                        Ok(Some((file, text, epoch))) => {
                            open = Some((file.clone(), epoch));
                            NotesState::Ready(Page { file, text })
                        }
                        Ok(None) => NotesState::Absent,
                        Err(e) => NotesState::Failed(e),
                    };
                    if let Some(w) = notes.pending_writable.take() {
                        notes.writable = w;
                    }
                }
                Heard::Refreshed(read) => {
                    notes.busy = false;
                    // A failure leaves the page as last read, which lacks
                    // what passed while the socket was down: typing in it
                    // would land elsewhere, so it stays locked until one
                    // comes.
                    let failed = read.is_err();
                    if let (Ok(text), NotesState::Ready(page)) = (read, &mut notes.state) {
                        page.text = text;
                        for m in &notes.meanwhile {
                            teams_core::notes::apply_message(&mut page.text, m);
                        }
                        notes.rev += 1;
                    }
                    if failed {
                        // Every 5 s at first, a minute apart at most.
                        refresh = Some((REFRESH_AGAIN * 2u32.pow(notes.failures.min(4))).min(REFRESH_AT_MOST));
                        notes.failures += 1;
                        notes.unfollowed = Some("the page couldn't be read again after the connection dropped; trying again".into());
                    } else {
                        notes.failures = 0;
                        notes.unfollowed = None;
                    }
                    if !failed && notes.stale {
                        refresh = Some(std::time::Duration::ZERO);
                    } else if !failed {
                        notes.meanwhile.clear();
                        if let Some(w) = notes.pending_writable.take() {
                            notes.writable = w;
                        }
                    }
                }
                Heard::Joined(Ok(refused)) => notes.refused = refused,
                Heard::Joined(Err(e)) => notes.unfollowed = Some(e),
                Heard::Stream(NotesEvent::Ops(msgs)) => {
                    if let NotesState::Ready(page) = &mut notes.state {
                        for m in &msgs {
                            teams_core::notes::apply_message(&mut page.text, m);
                        }
                        notes.rev += 1;
                    }
                    if notes.pending_writable.is_some() {
                        notes.meanwhile.extend(msgs);
                    }
                }
                Heard::Stream(NotesEvent::Acked { sequence }) => {
                    if let NotesState::Ready(page) = &mut notes.state {
                        page.text.sequence = page.text.sequence.max(sequence);
                    }
                }
                Heard::Stream(NotesEvent::Disconnected) => {
                    // What is typed until the page is read again would go
                    // out at places it no longer has.
                    notes.was_down = true;
                    notes.pending_writable = None;
                    notes.writable = false;
                    notes.meanwhile.clear();
                }
                Heard::Stream(NotesEvent::Connected { writable, who, .. }) => {
                    notes.who = who;
                    if std::mem::take(&mut notes.was_down) {
                        refresh = Some(std::time::Duration::ZERO);
                        notes.pending_writable = Some(writable);
                        notes.writable = false;
                    } else {
                        notes.writable = writable;
                    }
                }
            }
        }
        if let Some((file, epoch)) = open {
            self.open_notes_stream(file, epoch);
        }
        if let Some(after) = refresh {
            self.refresh_call_notes(after);
        }
    }
}

impl Teams {
    /// This window's editor brought to the page when the page changed
    /// since it last came to it (others' ops, a snapshot, a lead typed
    /// becoming a bullet), the caret carried; a new page fills it with the
    /// caret at its end. Whether it changed.
    fn sync_notes_editor(&mut self) -> bool {
        self.sync_notes_editor_to(None)
    }

    /// [`Self::sync_notes_editor`], the caret put at `caret` (characters
    /// into the page's display) rather than carried, when given.
    fn sync_notes_editor_to(&mut self, caret: Option<usize>) -> bool {
        let Some((id, rev)) = self.m.read().call.ui.notes.as_ref().map(|n| (n.id, n.rev)) else { return false };
        let ed = &self.ui.call_here.notes;
        let fresh = ed.seen.is_none_or(|(seen, _)| seen != id);
        if !fresh && ed.seen == Some((id, rev)) && ed.edit.text == ed.shown {
            return false;
        }
        let Some(page) = self.m.read().call.ui.notes.as_ref().and_then(CallNotes::page_text) else { return false };
        let ed = &mut self.ui.call_here.notes;
        ed.seen = Some((id, rev));
        if fresh {
            ed.edit.replace_text(page.clone());
            ed.shown = page;
            return true;
        }
        if page == ed.shown && ed.edit.text == page {
            return false;
        }
        // From what it shows: the page as it last came to it, or what was
        // typed that the connection couldn't send.
        let caret = match caret {
            Some(c) => page.char_indices().nth(c).map_or(page.len(), |(i, _)| i),
            None => carry_caret(&ed.edit.text, &page, ed.edit.focus),
        };
        ed.edit.replace_text(page.clone());
        ed.edit.set_caret(caret);
        ed.shown = page;
        true
    }

    /// The editor changed (typing, a paste, a cut): the difference from
    /// what it last showed goes out as ops, unless the connection can't
    /// write, when the page's text is put back. The editor then comes to
    /// the page's display form, which may not be what was typed (a lead
    /// typed becomes a bullet).
    pub fn call_notes_edited(&mut self) {
        let ed = &self.ui.call_here.notes;
        let value = ed.edit.text.clone();
        if value == ed.shown {
            return;
        }
        let caret = value.get(..ed.edit.focus).map_or(0, |p| p.chars().count());
        let edited = {
            let mut g = self.m.write();
            let Some(notes) = g.call.ui.notes.as_mut() else { return };
            notes.edit(&self.ui.call_here.notes.shown, &value, caret)
        };
        let caret = match edited {
            Edited::Sent(caret) => {
                self.ui.call_here.notes.shown = value;
                caret
            }
            Edited::NotSent => None,
        };
        self.sync_notes_editor_to(caret);
    }

    /// Show `notes` beside the call, as read and followed (scenes, tests).
    pub fn show_call_notes(&mut self, notes: CallNotes) {
        self.m.write().call.ui.notes = Some(notes);
        self.sync_notes_editor();
    }
}

/// The panel's body: the page's text in an editor, or where the page is.
pub fn view(s: &Teams, t: &Look) -> El {
    let note = |msg: String| col().px(14.0).py(12.0).child(text(msg).key("call-notes-note").font(look::NOTE).color(t.secondary).wrap().w_full());
    let m = s.m.read();
    let Some(notes) = m.call.ui.notes.as_ref() else { return note("Loading notes…".to_owned()) };
    match &notes.state {
        NotesState::Loading => note("Loading notes…".to_owned()),
        NotesState::Absent => anomaly_rune_ui::EmptyState::new("call-notes-note", &crate::icons::NOTEBOOK_PEN, "This meeting has no notes.").build(t.paint()),
        NotesState::Failed(e) => {
            let error = notes_error(s, "call-notes-note", format!("Couldn't load the notes: {e}"), t);
            col().key("call-notes-error-scroll").w_full().h_full().scroll(ScrollSpec { stick_bottom: false }).child(error.px(14.0).py(12.0))
        }
        NotesState::Ready(_) => editor(s, notes, t),
    }
}

fn notes_error(s: &Teams, key: &'static str, message: String, t: &Look) -> El {
    let shown = if t.streamer { "Could not sync meeting notes. Details hidden in streamer mode." } else { &message };
    crate::notice::error_callout(s, shown, key, "call-notes-copy-error", t)
}

/// Keep a single scroll viewport for the whole page. A read-only editor
/// still takes selection and Copy, but has no write or paste handlers.
fn editor(s: &Teams, notes: &CallNotes, t: &Look) -> El {
    let field = TextArea::new(&s.ui.call_here.notes.edit)
        .plain()
        .width(None)
        .rows(6)
        .label("Meeting notes")
        .placeholder("Take notes…")
        .on_edit(|s: &mut Teams| &mut s.ui.call_here.notes.edit)
        .on_key(Teams::call_notes_key);
    let field = if notes.writable {
        field.return_inserts_newline(true)
            .on_change(|s: &mut Teams, _| s.call_notes_edited())
            .on_secondary_press(|s: &mut Teams, p, tx| s.open_field_menu(crate::menus::field::Field::CallNotes, (p.x, p.y), tx))
            .build(&t.kit).key("call-notes-input")
    } else {
        field.read_only(true).build(&t.kit).key("call-notes-read")
    };
    let said = if notes.refused {
        Some(anomaly_rune_ui::Callout::new("call-notes-refused", anomaly_rune_ui::Tone::Neutral, REFUSED).build(t.paint()))
    } else {
        notes.unfollowed.as_ref().map(|e| notes_error(s, "call-notes-refused", format!("Couldn't follow the notes live ({e}). They show as last read and can't be edited here."), t))
    };
    let page = col()
        .key("call-notes-page")
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w_full().px(10.0).py(8.0).gap(8.0).children(said).child(field));
    crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::CallNotes), page)
}

impl Teams {
    /// A key in the editor before the field takes it: Escape goes to the
    /// window's Escape (a bar menu open, else [`Teams::escape`]) with the
    /// field keeping the keyboard, as the GPUI app's `Textarea` passes it
    /// on unblurred (a rune field would blur on it); the field menu's
    /// Paste asks for the clipboard.
    fn call_notes_key(&mut self, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
        if ev.key == rune::Key::Escape {
            if !self.call_key(ev, tx) {
                self.escape(tx);
            }
            return true;
        }
        crate::menus::field::sent_paste(ev, tx)
    }
}

#[cfg(test)]
mod tests {
    use super::carry_caret;

    #[test]
    fn the_caret_stays_before_a_change_and_moves_with_one_before_it() {
        // Others typed "My " at the start: a caret after it moves along.
        let (shown, page) = ("Agenda\nAPEX\n", "My Agenda\nAPEX\n");
        assert_eq!(carry_caret(shown, page, 9), 12);
        // They typed after the caret: it stays.
        let page = "Agenda\nAPEX 2\n";
        assert_eq!(carry_caret(shown, page, 3), 3);
        // A lead typed becomes a bullet of the same length: the caret
        // stays past it.
        assert_eq!(carry_caret("- Plain\n", "• Plain\n", 2), "• ".len());
        // Text taken out before the caret: it comes back no further than
        // where the change began.
        assert_eq!(carry_caret("Agenda\nAPEX\n", "Ag\n", 9), 2);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_dropped_socket_takes_no_typing() {
        use crate::call::scenes as fx;
        let (mut s, _) = fx::call_of(3);
        s.show_call_notes(super::CallNotes::shown(fx::MEETING_THREAD.into(), fx::fixture_notes_doc(), Some(fx::fixture_writer())));
        let tell = s.m.read().call.ui.notes.as_ref().map(|n| n.tell.clone()).expect("notes");
        assert!(tell.send(super::Heard::Stream(super::NotesEvent::Disconnected)));
        s.call_notes_poll();
        assert!(!s.m.read().call.ui.notes.as_ref().expect("notes").writable);

        // Reconnecting after a drop keeps typing locked while the fresh
        // snapshot is in flight, then restores writability when it lands.
        let net = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let client = teams_core::api::TeamsClient::test_service(9, teams_core::api::Mode::Live).expect("client");
        let mut s = crate::testing::online_with(s, client, crate::Role::Live, net.handle().clone());
        assert!(tell.send(super::Heard::Stream(super::NotesEvent::Connected {
            checkpoint: 0,
            writable: true,
            who: Some(fx::fixture_writer()),
        })));
        s.call_notes_poll();
        assert!(!s.m.read().call.ui.notes.as_ref().expect("notes").writable, "locked until refresh lands");
        let writable = |s: &crate::Teams| s.m.read().call.ui.notes.as_ref().expect("notes").writable;
        assert!(tell.send(super::Heard::Refreshed(Err("offline".into()))));
        s.call_notes_poll();
        assert!(!writable(&s), "the page is still the old one");
        assert!(s.m.read().call.ui.notes.as_ref().is_some_and(|n| n.unfollowed.is_some()), "and it says why");

        let page = |sequence| super::LoopText { store: "fx-canvas".into(), doc: fx::fixture_notes_doc(), sequence };
        assert!(tell.send(super::Heard::Refreshed(Ok(page(5)))));
        s.call_notes_poll();
        assert!(writable(&s), "the page is today's");
        assert!(s.m.read().call.ui.notes.as_ref().is_some_and(|n| n.unfollowed.is_none()));

        // Down again while that is read: what it brings is from before.
        let connected = || super::Heard::Stream(super::NotesEvent::Connected { checkpoint: 0, writable: true, who: Some(fx::fixture_writer()) });
        for heard in [super::Heard::Stream(super::NotesEvent::Disconnected), connected(), super::Heard::Stream(super::NotesEvent::Disconnected), connected(), super::Heard::Refreshed(Ok(page(6)))] {
            assert!(tell.send(heard));
        }
        s.call_notes_poll();
        assert!(!writable(&s), "read once more first");
        assert!(tell.send(super::Heard::Refreshed(Ok(page(7)))));
        s.call_notes_poll();
        assert!(writable(&s));
    }

    /// What others typed while the page was read again is in it: after what
    /// it already has, and once.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn ops_heard_while_the_page_is_read_again_are_kept() {
        use crate::call::scenes as fx;
        let (mut s, _) = fx::call_of(3);
        s.show_call_notes(super::CallNotes::shown(fx::MEETING_THREAD.into(), fx::fixture_notes_doc(), Some(fx::fixture_writer())));
        let net = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let client = teams_core::api::TeamsClient::test_service(9, teams_core::api::Mode::Live).expect("client");
        let mut s = crate::testing::online_with(s, client, crate::Role::Live, net.handle().clone());
        let tell = s.m.read().call.ui.notes.as_ref().map(|n| n.tell.clone()).expect("notes");
        let typed = |sequence: i64, words: &str| {
            let op = teams_core::notes::edit::wrap_op("fx-canvas", serde_json::json!({ "type": 0, "pos1": 0, "seg": words }));
            serde_json::json!({ "clientId": "fx-other", "sequenceNumber": sequence, "contents": op })
        };
        for heard in [
            super::Heard::Stream(super::NotesEvent::Disconnected),
            super::Heard::Stream(super::NotesEvent::Connected { checkpoint: 0, writable: true, who: Some(fx::fixture_writer()) }),
            super::Heard::Stream(super::NotesEvent::Ops(vec![typed(8, "In it. "), typed(9, "After it. ")])),
            super::Heard::Refreshed(Ok(super::LoopText { store: "fx-canvas".into(), doc: fx::fixture_notes_doc(), sequence: 8 })),
            // One the page has, late on the socket.
            super::Heard::Stream(super::NotesEvent::Ops(vec![typed(8, "In it. ")])),
        ] {
            assert!(tell.send(heard));
        }
        s.call_notes_poll();
        let text = s.m.read().call.ui.notes.as_ref().and_then(super::CallNotes::page_text).expect("a page");
        assert!(text.contains("After it. ") && !text.contains("In it. "), "{text}");
    }
}
