//! The meeting's notes beside a call, edited in place as the GPUI app's
//! (`call_notes.rs`), over teams-core's client and op stream against a
//! local stub of the collab service, the op stream and its socket
//! (`notes_stub`), on loopback and nothing else: the page is found, read
//! and joined live as the web client does it; what is typed goes out as
//! the GPUI app sends it (the goldens in `tests/fixtures/notes`); Return
//! in a bullet carries the list on; others' edits land around the caret;
//! the meeting window's panel edits the same page; and an observer's
//! client, refused by the write gate, follows the page for reading only,
//! the panel saying so and sending nothing.

use std::sync::Arc;
use std::time::Duration;

use rune::{Key, Mods, Runtime};
use serde_json::{Value, json};
use teams_core::api::TeamsClient;
use teams_core::auth::{Session, TokenManager};
use teams_model::ChatVm;
use teams_rune::call::link::CallStatus;
use teams_rune::call::notes::{NotesState, REFUSED};
use teams_rune::call::scenes::{MEETING_THREAD, MEETING_URL, fixture_notes_chunk};
use teams_rune::testing::{self, calls, element, press, settle, tap};
use teams_rune::{Role, Teams};

use crate::notes_stub::Stub;

/// A window with the notes open, its client's network on `net`, which
/// reaches only `stub`.
struct Open {
    rt: Runtime<Teams>,
    stub: Stub,
    _net: tokio::runtime::Runtime,
}

/// The meeting's chat, with the calendar id and organizer the notes are
/// looked up by.
fn meeting_chat() -> ChatVm {
    ChatVm {
        id: MEETING_THREAD.to_owned(),
        title: "Stand-up".to_owned(),
        preview: String::new(),
        preview_icon: None,
        unread: false,
        read_until: None,
        user_id: None,
        bot_mri: None,
        member_ids: Vec::new(),
        titled: true,
        members_label: String::new(),
        last_time: None,
        last_id: None,
        muted: false,
        private_channel: false,
        group_id: None,
        meeting_join_url: Some(MEETING_URL.to_owned()),
        meeting_organizer_id: Some("fx-organizer".to_owned()),
        meeting_ical_uid: Some("fx-ical".to_owned()),
    }
}

/// `role`'s client (the live copy's, or an observer's), its tokens fixed
/// and every request on the stub at `port`.
fn client(role: &Role, port: u16) -> TeamsClient {
    let session = Session { refresh_token: "fx-not-a-token".into(), tenant_id: "fx-tenant".into(), user_id: "fx-me".into(), display_name: Some("Theo Hartley".into()), email: None, org_name: None };
    let tokens = Arc::new(TokenManager::fixed(session, "fx-token"));
    let client = match role {
        Role::Live => TeamsClient::new(tokens),
        Role::Observer { .. } => TeamsClient::new_observer(tokens),
    };
    client.with_notes_stub(port).unwrap_or_else(|e| panic!("the client on the stub: {e:#}"))
}

fn network() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap_or_else(|e| panic!("the network's runtime: {e}"))
}

/// A meeting call of three, online as `role` on a stub serving the
/// fixtures' page that lets its socket do what `scopes` say, the notes
/// panel opened from the bar.
fn open_notes(role: Role, scopes: &'static [&'static str]) -> Open {
    let net = network();
    let stub = Stub::start(&net, fixture_notes_chunk(), scopes);
    let (mut s, _) = calls::call_of(3);
    s.m.write().sidebar.recent.push(meeting_chat());
    let s = testing::online_with(s, client(&role, stub.port), role, net.handle().clone());
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    tap(&mut rt, "call-notes");
    Open { rt, stub, _net: net }
}

/// Frames, a few milliseconds apart (the network's moments), until `done`.
fn until(rt: &mut Runtime<Teams>, what: &str, done: impl Fn(&Runtime<Teams>) -> bool) {
    for _ in 0..1000 {
        if done(rt) {
            return;
        }
        std::thread::sleep(Duration::from_millis(3));
        rt.frame(1.0 / 60.0);
    }
    panic!("never: {what}");
}

fn editor(rt: &Runtime<Teams>) -> String {
    rt.state.ui.call_here.notes.edit.text.clone()
}

fn caret(rt: &Runtime<Teams>) -> usize {
    rt.state.ui.call_here.notes.edit.focus
}

fn page(rt: &Runtime<Teams>) -> Option<String> {
    rt.state.m.read().call.ui.notes.as_ref().and_then(|n| n.page_text())
}

fn writable(rt: &Runtime<Teams>) -> bool {
    rt.state.m.read().call.ui.notes.as_ref().is_some_and(|n| matches!(n.state, NotesState::Ready(_)) && n.writable)
}

/// The fixtures' page in the editor's display form.
const SHOWN: &str = "# Agenda\n• Design review of the onboarding flow\n  • Copy for the empty states\n• Release timing\nSloane shares the updated mocks by Thursday.\n## Action items\n• Clara drafts the release note\n";

/// The editor focused with its caret just past `after`'s first time in it.
fn caret_after(rt: &mut Runtime<Teams>, after: &str) {
    let at = editor(rt).find(after).map(|i| i + after.len()).unwrap_or_else(|| panic!("{after:?} in the editor"));
    rt.update(|s, _| {
        let edit = &mut s.ui.call_here.notes.edit;
        edit.focused = true;
        edit.set_caret(at);
    });
    rt.frame(1.0 / 60.0);
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    for c in text.chars() {
        press(rt, Key::Text(c.to_string()), Mods::default());
    }
}

/// A `submitOp` frame with what changes from one send to the next made
/// plain: the op as JSON rather than its text, the batch's id, each
/// marker's id and the attribution's minute.
fn plain(frame: &Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(map) => {
                for (k, v) in map.iter_mut() {
                    match k.as_str() {
                        "timestamp" => {
                            assert!(v.as_u64().is_some_and(|t| t % 60_000 == 0), "stamped to the minute: {v}");
                            *v = json!("<minute>");
                        }
                        "markerId" => {
                            assert!(v.as_str().is_some_and(uuid_like), "a fresh marker id: {v}");
                            *v = json!("<uuid>");
                        }
                        _ => walk(v),
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    fn uuid_like(id: &str) -> bool {
        id.len() == 36 && id.chars().filter(|c| *c == '-').count() == 4
    }
    let mut f = frame.clone();
    let message = &mut f[2][0][0];
    let contents: Value = serde_json::from_str(message["contents"].as_str().unwrap_or_else(|| panic!("the op as JSON text: {message}"))).unwrap_or_else(|e| panic!("{e}"));
    message["contents"] = contents;
    let batch = message["metadata"]["batchId"].as_str().unwrap_or_default().to_owned();
    let (id, count) = batch.split_once('_').unwrap_or_else(|| panic!("a batch id and its count: {batch}"));
    assert!(uuid_like(id), "{batch}");
    message["metadata"]["batchId"] = json!(format!("<uuid>_{count}"));
    walk(&mut f);
    f
}

fn golden(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/notes/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn the_notes_are_found_read_and_joined_as_the_web_client_does_it() {
    let mut o = open_notes(Role::Live, &["doc:read", "doc:write"]);
    until(&mut o.rt, "the page read and its socket connected for writing", writable);
    let asked = o.stub.asked();
    let targets: Vec<_> = asked.iter().map(|a| format!("{} {}", a.method, a.target.split('?').next().unwrap_or_default())).collect();
    assert_eq!(
        targets,
        [
            "GET /api/mcps/us/contents/",
            "POST /_api/v2.1/drives/fx-drive/items/fx-item/opStream/snapshots/trees/latest",
            "POST /_api/v2.1/drives/fx-drive/items/fx-item/opStream/joinSession"
        ],
        "the collab service for the link, the snapshot, the session"
    );
    // The collab service: the organizer as <oid>@<tenant>, or it answers
    // CrossTenantRequest.
    let collab = &asked[0];
    assert_eq!(collab.target, "/api/mcps/us/contents/?threadId=19%3Ameeting_fx-standup%40thread.v2&iCalUid=fx-ical&organizerId=fx-organizer%40fx-tenant&messageId=0");
    assert_eq!((collab.header("authorization"), collab.header("x-ms-caller-name")), (Some("Bearer fx-token"), Some("CalendarMeetingDetails")));
    // The op stream: the headers inside a multipart body that ends with
    // its closing boundary and no line break, the sharing link without
    // its query as `sl`.
    for (a, method) in [(&asked[1], "GET"), (&asked[2], "POST")] {
        let boundary = a.header("content-type").and_then(|t| t.split_once("boundary=")).map(|(_, b)| b.to_owned()).unwrap_or_else(|| panic!("a boundary: {a:?}"));
        assert!(a.body.starts_with(&format!("--{boundary}\r\n")) && a.body.ends_with(&format!("\r\n--{boundary}--")), "{:?}", a.body);
        for line in ["Authorization: Bearer fx-token", &format!("X-HTTP-Method-Override: {method}"), "sl: https://fixture-my.sharepoint.com/:fl:/g/personal/fx_fixture_example/IQFxNotes"] {
            assert!(a.body.contains(&format!("{line}\r\n")), "{line:?} in {:?}", a.body);
        }
    }
    assert!(asked[2].body.contains("x-fluid-epoch: fx-epoch\r\n") && asked[2].body.contains("Prefer: FluidRemoveCheckAccess\r\n"), "the snapshot's epoch: {:?}", asked[2].body);
    // The socket: the document joined for writing with the session's own
    // token, at the snapshot's epoch.
    let c = o.stub.connected().unwrap_or_else(|| panic!("connect_document sent"));
    assert_eq!((c["mode"].as_str(), c["client"]["mode"].as_str(), c["id"].as_str()), (Some("write"), Some("write"), Some("fx-doc")));
    assert_eq!((c["token"].as_str(), c["epoch"].as_str(), c["tenantId"].as_str()), (Some("fx-socket-token"), Some("fx-epoch"), Some("fx-tenant")));
    // Whatever else the window asked (its people's pictures) went to the
    // stub as the client's proxy and was refused; none of it was the
    // notes'.
    assert!(o.stub.stray().iter().all(|s| !s.contains("sharepoint") && !s.contains("/api/mcps")), "{:?}", o.stub.stray());
    // The page in the editor, in its display form, under a header that
    // doesn't say read only.
    assert_eq!(editor(&o.rt), SHOWN);
    assert!(o.rt.find("call-notes-input").is_some());
    assert!(o.rt.find("call-notes-refused").is_none());
    assert!(!o.rt.elements().iter().any(|e| e.text.as_deref() == Some("read only")), "writable, so not read only");
}

#[test]
fn what_is_typed_goes_out_as_the_gpui_app_sends_it() {
    let mut o = open_notes(Role::Live, &["doc:read", "doc:write"]);
    until(&mut o.rt, "writable", writable);
    caret_after(&mut o.rt, "Release timing");
    typed(&mut o.rt, "!");
    until(&mut o.rt, "the op submitted", |_| !o.stub.submitted().is_empty());
    let sent = o.stub.submitted();
    assert_eq!(sent.len(), 1);
    assert_eq!(plain(&sent[0]), golden("submit-typed.json"));
    // Typed into the page here at once; the caret after it.
    assert_eq!(page(&o.rt).as_deref(), Some(editor(&o.rt).as_str()));
    assert!(editor(&o.rt).contains("\n• Release timing!\n"), "{}", editor(&o.rt));
    assert_eq!(caret(&o.rt), editor(&o.rt).find("timing!").map(|i| i + "timing!".len()).unwrap_or_default());
    // Ours comes back sequenced, and the next is sent after it.
    until(&mut o.rt, "ours acked", |rt| rt.state.m.read().call.ui.notes.as_ref().is_some_and(|n| matches!(&n.state, NotesState::Ready(p) if p.text.sequence == 8)));
    typed(&mut o.rt, "!");
    until(&mut o.rt, "the second op", |_| o.stub.submitted().len() == 2);
    let second = &o.stub.submitted()[1][2][0][0];
    assert_eq!((second["clientSequenceNumber"].as_i64(), second["referenceSequenceNumber"].as_i64()), (Some(2), Some(8)));
}

#[test]
fn return_in_a_bullet_carries_the_list_on_and_typing_goes_on_there() {
    let mut o = open_notes(Role::Live, &["doc:read", "doc:write"]);
    until(&mut o.rt, "writable", writable);
    caret_after(&mut o.rt, "Release timing");
    press(&mut o.rt, Key::Enter, Mods::default());
    until(&mut o.rt, "the paragraph break submitted", |_| !o.stub.submitted().is_empty());
    assert_eq!(plain(&o.stub.submitted()[0]), golden("submit-return.json"), "a new marker keeping the bullet's list");
    // The new line is a bullet too, the caret past its lead, so what is
    // typed next lands in it in order.
    assert!(editor(&o.rt).contains("\n• Release timing\n• \nSloane"), "{}", editor(&o.rt));
    assert_eq!(caret(&o.rt), editor(&o.rt).find("timing\n• ").map(|i| i + "timing\n• ".len()).unwrap_or_default(), "past the new bullet's lead");
    typed(&mut o.rt, "QA");
    assert!(editor(&o.rt).contains("\n• Release timing\n• QA\nSloane"), "{}", editor(&o.rt));
    // Shift+Return breaks the line too (a rune field's own line break).
    press(&mut o.rt, Key::Enter, Mods { shift: true, ..Mods::default() });
    assert!(editor(&o.rt).contains("\n• QA\n• \nSloane"), "{}", editor(&o.rt));
    // A lead pasted at a line's start makes the paragraph a bullet, as
    // the GPUI app's `typed_lead`; the page shows it as one.
    caret_after(&mut o.rt, "• \n");
    o.rt.update(|s, _| {
        s.ui.call_here.notes.edit.insert("- ");
        s.call_notes_edited();
    });
    o.rt.frame(1.0 / 60.0);
    assert!(editor(&o.rt).contains("\n• Sloane shares"), "the lead became a bullet: {}", editor(&o.rt));
    let paragraphs = o.rt.state.m.read().call.ui.notes.as_ref().and_then(|n| match &n.state {
        NotesState::Ready(p) => Some(p.text.doc.paragraphs()),
        _ => None,
    });
    assert!(paragraphs.unwrap_or_default().iter().any(|p| p.text == "Sloane shares the updated mocks by Thursday." && p.list_level == Some(0)));
}

/// The page's paragraph `text`'s list level, if it is there.
fn list_level_of(rt: &Runtime<Teams>, text: &str) -> Option<Option<u32>> {
    rt.state.m.read().call.ui.notes.as_ref().and_then(|n| match &n.state {
        NotesState::Ready(p) => p.text.doc.paragraphs().into_iter().find(|p| p.text == text).map(|p| p.list_level),
        _ => None,
    })
}

#[test]
fn return_at_a_bullets_end_taken_back_by_backspace_leaves_the_bullet_a_bullet() {
    let mut o = open_notes(Role::Live, &["doc:read", "doc:write"]);
    until(&mut o.rt, "writable", writable);
    caret_after(&mut o.rt, "Release timing");
    press(&mut o.rt, Key::Enter, Mods::default());
    assert!(editor(&o.rt).contains("\n• Release timing\n• \nSloane"), "{}", editor(&o.rt));
    // Backspace: the new line's lead goes, a plain empty line left.
    press(&mut o.rt, Key::Backspace, Mods::default());
    assert!(editor(&o.rt).contains("\n• Release timing\n\nSloane"), "{}", editor(&o.rt));
    assert_eq!(caret(&o.rt), editor(&o.rt).find("timing\n\n").map(|i| i + "timing\n".len()).unwrap_or_default(), "at the empty line's start");
    // Backspace again: the empty line goes, and the bullet before it is
    // still a bullet, as the GPUI app leaves it.
    press(&mut o.rt, Key::Backspace, Mods::default());
    assert!(editor(&o.rt).contains("\n• Release timing\nSloane"), "{}", editor(&o.rt));
    assert_eq!(list_level_of(&o.rt, "Release timing"), Some(Some(0)), "Release timing is still a bullet");
    until(&mut o.rt, "the three ops submitted", |_| o.stub.submitted().len() == 3);
    // The last took out the empty line's marker: one remove, no change to
    // any paragraph's list.
    let last: Value = serde_json::from_str(o.stub.submitted()[2][2][0][0]["contents"].as_str().unwrap_or_default()).unwrap_or_default();
    let op = &last["contents"]["contents"]["content"]["contents"];
    assert_eq!(op["type"], 1, "a remove: {op}");
    assert_eq!(op["pos2"].as_u64().zip(op["pos1"].as_u64()).map(|(b, a)| b - a), Some(1), "of one marker: {op}");
}

#[test]
fn others_edits_land_around_the_caret() {
    let mut o = open_notes(Role::Live, &["doc:read", "doc:write"]);
    until(&mut o.rt, "writable", writable);
    caret_after(&mut o.rt, "Release timing");
    let before = caret(&o.rt);
    // Someone types before the caret: it moves on with the text.
    o.stub.others_op(json!({"type": 0, "pos1": 0, "seg": {"text": "Weekly ", "props": {"attribution": {"name": "Sloane Avery"}}}}));
    until(&mut o.rt, "their text in", |rt| editor(rt).starts_with("# Weekly Agenda\n"));
    assert_eq!(caret(&o.rt), before + "Weekly ".len(), "the caret kept its place in the text");
    // And after it: it stays.
    let at = caret(&o.rt);
    let end = o.rt.state.m.read().call.ui.notes.as_ref().and_then(|n| match &n.state {
        NotesState::Ready(p) => Some(p.text.doc.length()),
        _ => None,
    });
    o.stub.others_op(json!({"type": 0, "pos1": end.unwrap_or_default(), "seg": "Thanks all"}));
    until(&mut o.rt, "theirs at the end", |rt| editor(rt).ends_with("Thanks all"));
    assert_eq!(caret(&o.rt), at);
    assert!(o.stub.submitted().is_empty(), "nothing of ours went");
}

#[test]
fn an_observer_follows_the_notes_and_the_gate_refuses_its_edits() {
    let mut o = open_notes(Role::Observer { live_refused: None }, &["doc:read", "doc:write"]);
    until(&mut o.rt, "the page read and followed", |rt| page(rt).is_some() && rt.find("call-notes-refused").is_some());
    until(&mut o.rt, "connected", |_| o.stub.connected().is_some());
    // Joined for reading: the gate refused the leave to write before the
    // socket was opened.
    assert_eq!(o.stub.connected().and_then(|c| c["mode"].as_str().map(str::to_owned)).as_deref(), Some("read"));
    assert!(o.rt.state.m.read().call.ui.notes.as_ref().is_some_and(|n| n.refused && !n.writable));
    // The panel says so plainly and stays readable: the page in the
    // muted ink, under "read only".
    assert_eq!(element(&o.rt, "call-notes-refused").label.as_deref(), Some(REFUSED));
    assert!(o.rt.elements().iter().any(|e| e.text.as_deref() == Some("read only")));
    assert_eq!(editor(&o.rt), SHOWN);
    // Typing changes nothing and sends nothing.
    caret_after(&mut o.rt, "Release timing");
    typed(&mut o.rt, "x");
    press(&mut o.rt, Key::Enter, Mods::default());
    settle_a_moment(&mut o.rt);
    assert_eq!(editor(&o.rt), SHOWN);
    // What others type still arrives.
    o.stub.others_op(json!({"type": 0, "pos1": 0, "seg": "Weekly "}));
    until(&mut o.rt, "their text in", |rt| editor(rt).starts_with("# Weekly Agenda\n"));
    assert!(o.stub.submitted().is_empty(), "nothing submitted: {:?}", o.stub.frames());
}

#[test]
fn an_observers_notes_can_still_be_selected_and_copied() {
    let mut o = open_notes(Role::Observer { live_refused: None }, &["doc:read", "doc:write"]);
    until(&mut o.rt, "the page read and followed", |rt| page(rt).is_some() && rt.find("call-notes-refused").is_some());
    settle_a_moment(&mut o.rt);
    let clipboard = rune::clipboard::memory();
    o.rt.use_clipboard(&clipboard);
    // Drag across the editor, including the page's final line break.
    let read = element(&o.rt, "call-notes-read");
    assert_eq!(read.role, "textbox");
    let input = o.rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", read.path)) && e.key.as_deref() == Some("input")).expect("notes editor");
    let [x, y, w, h] = input.rect;
    let (x0, y0) = (x + 1.0, y + 2.0);
    let (x1, y1) = (x + w - 1.0, y + h - 1.0);
    o.rt.pointer_move(x0, y0);
    o.rt.pointer_down(x0, y0);
    o.rt.pointer_move(x1, y1);
    o.rt.frame(1.0 / 60.0);
    o.rt.pointer_up(x1, y1);
    o.rt.frame(1.0 / 60.0);
    o.rt.key(rune::KeyEvent { key: Key::Command('c'), mods: Mods { cmd: true, ..Mods::default() } });
    o.rt.frame(1.0 / 60.0);
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(SHOWN), "the page as it reads");
    assert!(o.stub.submitted().is_empty(), "nothing submitted");
}

#[test]
fn escape_in_the_notes_keeps_the_keyboard_there() {
    let mut o = open_notes(Role::Live, &["doc:read", "doc:write"]);
    until(&mut o.rt, "writable", writable);
    caret_after(&mut o.rt, "Release timing");
    press(&mut o.rt, Key::Escape, Mods::default());
    o.rt.frame(1.0 / 60.0);
    assert!(o.rt.state.ui.call_here.notes.edit.focused, "still focused, as the GPUI app's Textarea passes Escape on unblurred");
    typed(&mut o.rt, "!");
    assert!(editor(&o.rt).contains("\n• Release timing!\n"), "typing goes on there: {}", editor(&o.rt));
}

#[test]
fn the_socket_coming_back_takes_a_fresh_snapshot() {
    let mut o = open_notes(Role::Live, &["doc:read", "doc:write"]);
    until(&mut o.rt, "writable", writable);
    // What passed while the socket was down is only in the next snapshot.
    let mut chunk = fixture_notes_chunk();
    chunk["segmentTexts"][0] = json!("Agenda for Monday");
    o.stub.set_page(chunk);
    o.stub.drop_socket();
    // The socket is opened again after a moment (three seconds, as the
    // GPUI app's), and the page read afresh.
    for _ in 0..800 {
        if editor(&o.rt).starts_with("# Agenda for Monday\n") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        o.rt.frame(1.0 / 60.0);
    }
    assert!(editor(&o.rt).starts_with("# Agenda for Monday\n"), "{}", editor(&o.rt));
    let snapshots = o.stub.asked().iter().filter(|a| a.target.contains("/snapshots/trees/latest")).count();
    assert_eq!(snapshots, 2, "read again once the socket was back");
    assert_eq!(o.stub.frames().iter().filter(|f| f.starts_with(r#"42/fluid,["connect_document""#)).count(), 2, "joined again");
    until(&mut o.rt, "writable again", writable);
}

/// Frames for a moment, the network's tasks given their turns.
fn settle_a_moment(rt: &mut Runtime<Teams>) {
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        rt.frame(1.0 / 60.0);
    }
}

#[test]
fn the_meeting_window_edits_the_same_page() {
    let net = network();
    let stub = Stub::start(&net, fixture_notes_chunk(), &["doc:read", "doc:write"]);
    let (mut s, dialer) = calls::calling(3);
    s.m.write().sidebar.recent.push(meeting_chat());
    let s = testing::online_with(s, client(&Role::Live, stub.port), Role::Live, net.handle().clone());
    let mut main = calls::with_meeting_window(s);
    main.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    let mut meeting = main.meeting_sibling(teams_rune::windows::unattached());
    meeting.join_from_prejoin();
    let call = dialer.calls().pop().unwrap_or_else(|| panic!("joined"));
    call.with(|c| {
        c.status = Some(CallStatus::Connected);
        c.thread = Some(MEETING_THREAD.to_owned());
    });
    meeting.sync_call_home();
    meeting.tick_call();
    let mut rt = testing::meeting_runtime(meeting);
    settle(&mut rt);
    tap(&mut rt, "call-notes");
    until(&mut rt, "writable in the meeting window", writable);
    assert_eq!(editor(&rt), SHOWN);
    caret_after(&mut rt, "Release timing");
    typed(&mut rt, "!");
    until(&mut rt, "the op submitted", |_| !stub.submitted().is_empty());
    assert_eq!(plain(&stub.submitted()[0]), golden("submit-typed.json"));
    // The main window's model has the page as typed.
    assert!(main.m.read().call.ui.notes.as_ref().and_then(|n| n.page_text()).is_some_and(|p| p.contains("• Release timing!\n")));
}

#[test]
fn copying_a_live_notes_error_leaves_the_last_page_visible() {
    let mut s = testing::fixtures();
    calls::call_notes_observer(&mut s);
    {
        let mut model = s.m.write();
        let notes = model.call.ui.notes.as_mut().expect("the fixture's notes");
        notes.refused = false;
        notes.unfollowed = Some("the service answered 503".into());
    }
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    tap(&mut rt, "call-notes-copy-error");
    let copied = clipboard.text().expect("copied reason");
    assert!(copied.contains("503"));
    assert_eq!(Some(copied.as_str()), element(&rt, "call-notes-refused").text.as_deref());
    assert_eq!(editor(&rt), SHOWN);
}

#[test]
fn notes_offline_or_without_a_page_say_why() {
    // Offline: nothing is looked up.
    let (mut s, _) = calls::call_of(3);
    s.m.write().sidebar.recent.push(meeting_chat());
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    tap(&mut rt, "call-notes");
    settle(&mut rt);
    assert_eq!(element(&rt, "call-notes-note").text.as_deref(), Some("Couldn't load the notes: this window is offline"));
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    tap(&mut rt, "call-notes-copy-error");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("Couldn't load the notes: this window is offline"));
    // A meeting the collab service has no notes for.
    let net = network();
    let stub = Stub::start(&net, json!({"segmentTexts": []}), &["doc:read"]);
    let (mut s, _) = calls::call_of(3);
    let mut chat = meeting_chat();
    chat.meeting_ical_uid = Some("fx-no-notes".to_owned());
    s.m.write().sidebar.recent.push(chat);
    let s = testing::online_with(s, client(&Role::Live, stub.port), Role::Live, net.handle().clone());
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    tap(&mut rt, "call-notes");
    until(&mut rt, "the page looked up", |rt| rt.find("call-notes-note").is_some_and(|_| element(rt, "call-notes-note").label.as_deref() == Some("This meeting has no notes.")));
    assert!(rt.find("call-notes-copy-error").is_none());
    assert_eq!(stub.asked().len(), 1, "only the collab service asked");
}

#[test]
fn notes_that_failed_are_looked_up_again_when_opened_again() {
    let (mut s, _) = calls::call_of(3);
    let notes = teams_rune::call::controls::CallSide::Notes;
    let waits = |s: &Teams| s.m.read().call.ui.notes.as_ref().is_some_and(|n| matches!(&n.state, NotesState::Failed(e) if e.contains("calendar id")));
    s.toggle_call_side(notes);
    assert!(waits(&s));
    s.m.write().sidebar.recent.push(meeting_chat());
    s.toggle_call_side(notes);
    s.toggle_call_side(notes);
    assert!(!waits(&s), "the chat sync came, and it still waits for it");
}
