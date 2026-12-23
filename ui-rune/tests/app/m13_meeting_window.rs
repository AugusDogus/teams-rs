//! The meeting's own window, as the GPUI app's `CallWindow`, over a
//! stand-in call (`call::link::FakeDialer`): each window in a runtime of
//! its own over one model, as the app runs them. A call opens there with
//! the setting on and stays in the main window with it off; it is ticked,
//! drawn and controlled there while the main window stays as it was, each
//! window drawing what the other changed (a handler's change, and one
//! from the network); closing the meeting window leaves the call, the
//! chat's unsent text kept with the chat, as hanging up from the main
//! window keeps it; closing the main window during a call keeps the app
//! until the call ends; the call ending hides the meeting window. The
//! meeting window's state is made as the app starts, over the main
//! window's model.

use rune::{Key, Mods, Runtime, Shell};
use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
use teams_rune::call::controls::CallSide;
use teams_rune::call::link::{Asked, CallStatus};
use teams_rune::call::window::Tick;
use teams_rune::host::Win;
use teams_rune::testing::calls::{self, MEETING_URL};
use teams_rune::testing::{self, settle, tap};
use teams_rune::{Pane, Teams, windows};

const CTRL_SHIFT: Mods = Mods { shift: true, ..super::PRIMARY };

fn main_shown(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn meeting_shown(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::meeting_runtime(s);
    settle(&mut rt);
    rt
}

/// Both windows' frames for `secs` of the clock, 60 a second, as the
/// event loop runs them.
fn run_both(main: &mut Runtime<Teams>, meeting: &mut Runtime<Teams>, secs: f64) {
    for _ in 0..(secs * 60.0).round() as usize {
        main.frame(1.0 / 60.0);
        meeting.frame(1.0 / 60.0);
    }
}

fn home(rt: &Runtime<Teams>) -> Win {
    rt.state.m.read().call.home
}

fn meeting_shown_flag(rt: &Runtime<Teams>) -> bool {
    rt.state.m.read().windows.meeting.as_ref().is_some_and(|l| l.shown)
}

#[test]
fn a_call_opens_in_the_meeting_window_and_is_drawn_and_ticked_there_alone() {
    let (main, meeting, dialer) = calls::prejoin_apart();
    assert!(main.m.same_model(&meeting.m), "one model behind both windows");
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    assert_eq!(home(&rt), Win::Meeting);
    assert!(meeting_shown_flag(&rt), "the meeting window was asked to show");
    // The pre-join screen is the meeting window's; the main window's chat
    // is as it was, and takes the pointer.
    assert!(mt.find("prejoin-join").is_some() && rt.find("prejoin-join").is_none());
    assert!(rt.find("call-surface").is_none() && rt.find("chat-main").is_some());
    assert!(!testing::element(&rt, "sidebar-slot").inert, "the main window isn't covered");
    // Join now, in the meeting window: the call is drawn and ticked there.
    tap(&mut mt, "prejoin-join");
    run_both(&mut rt, &mut mt, 0.3);
    assert!(rt.state.m.read().call.call.is_some(), "the call is the model's, for both windows");
    assert!(mt.find("call-surface").is_some() && rt.find("call-surface").is_none());
    assert!(mt.state.ui.call_here.tick != Tick::Idle && mt.state.ui.call_here.taken, "the meeting window ticks it");
    assert!(rt.state.ui.call_here.tick == Tick::Idle && !rt.state.ui.call_here.taken, "the main window doesn't");
    // Its controls change the one call.
    let muted = |rt: &Runtime<Teams>| rt.state.m.read().call.call.as_ref().is_some_and(|c| c.muted);
    let before = muted(&rt);
    tap(&mut mt, "call-mic");
    let call = dialer.calls().pop().unwrap_or_default();
    assert_eq!(call.asked().last(), Some(&Asked::Muted(!before)), "asked: {:?}", call.asked());
    assert_eq!(muted(&rt), !before, "and the main window's model says so");
    // Leave: the call goes, the window hides, and the next call is placed afresh.
    tap(&mut mt, "call-leave");
    run_both(&mut rt, &mut mt, 0.1);
    assert!(rt.state.m.read().call.call.is_none());
    assert!(!meeting_shown_flag(&rt), "the meeting window hid");
    assert_eq!(home(&rt), Win::Main);
    assert!(mt.find("call-surface").is_none());
}

#[test]
fn with_the_setting_off_a_call_opens_in_the_main_window() {
    let (s, _) = calls::calling(3);
    let mut s = calls::with_meeting_window(s);
    s.m.write().prefs.meeting_window = false;
    s.start_call(MEETING_URL, None);
    let rt = main_shown(s);
    assert_eq!(home(&rt), Win::Main);
    assert!(!meeting_shown_flag(&rt));
    assert!(rt.find("prejoin-join").is_some(), "the pre-join screen covers the main window, as before");
    // And an app without a meeting window (a test's, a scene's) keeps
    // every call in the main window.
    let (mut s, _) = calls::calling(3);
    s.start_call(MEETING_URL, None);
    assert_eq!(s.m.read().call.home, Win::Main);
}

#[test]
fn each_window_draws_what_the_other_changed() {
    let (main, meeting, _) = calls::call_apart(4);
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    // The call's chat opened in the meeting window, its panel's state the
    // model's: told, the main window hears it on its next poll.
    tap(&mut mt, "call-chat");
    let told = mt.state.m.changes_by(Win::Meeting);
    assert!(told > 0, "the meeting window announced its change");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.ui.sibling.heard, told, "the main window heard it");
    assert!(rt.state.call_chat_open() && !rt.state.call_chat_shown(), "open, and drawn over there");
    // A poll that only looked tells nothing: nothing goes back and forth.
    let heard = mt.state.ui.sibling.heard;
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    mt.frame(1.0 / 60.0);
    assert_eq!(mt.state.ui.sibling.heard, heard, "the main window's idle polls announced nothing");
}

#[test]
fn closing_the_meeting_window_leaves_the_call_and_keeps_its_chats_text() {
    // As the GPUI app's close button on the call's window: the call is
    // left, the chat's unsent text staying with the chat.
    let (main, meeting, call) = calls::call_apart(3);
    call.with(|c| c.thread = Some(testing::DESIGN_REVIEW.to_owned()));
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    mt.update(|s, _| s.toggle_call_side(CallSide::Chat));
    run_both(&mut rt, &mut mt, 0.2);
    assert!(mt.find(&teams_rune::composer::key_path(Pane::Meeting)).is_some(), "the call's chat is the meeting window's");
    mt.update(|s, _| s.composer_mut(Pane::Meeting).set_text("half a thought"));
    // The window's close button.
    mt.update(windows::meeting_closed);
    run_both(&mut rt, &mut mt, 0.2);
    assert_eq!(call.asked().last(), Some(&Asked::Leave), "left: {:?}", call.asked());
    assert!(rt.state.m.read().call.call.is_none());
    assert_eq!(home(&rt), Win::Main);
    assert!(!meeting_shown_flag(&rt));
    assert!(mt.find("call-surface").is_none() && rt.find("call-surface").is_none(), "drawn nowhere");
    assert_eq!(rt.state.m.read().compose.drafts.get(testing::DESIGN_REVIEW), Some("half a thought"), "the unsent text kept with the chat");

    // Its pre-join screen there is cancelled, nothing joined.
    let (main, meeting, dialer) = calls::prejoin_apart();
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    mt.update(windows::meeting_closed);
    run_both(&mut rt, &mut mt, 0.2);
    assert!(rt.state.m.read().call.prejoin.is_none() && dialer.calls().is_empty(), "cancelled");
    assert_eq!(home(&rt), Win::Main);
    assert!(!meeting_shown_flag(&rt));
    assert!(rt.find("prejoin-join").is_none() && mt.find("prejoin-join").is_none());
}

#[test]
fn hanging_up_from_the_main_window_keeps_the_meeting_chats_text_and_files() {
    // The GPUI app's Ctrl+Shift+H hangs up in either window; the chat's
    // box is the meeting window's, which keeps what it held as the chat's
    // draft.
    let (main, meeting, call) = calls::call_apart(3);
    call.with(|c| c.thread = Some(testing::DESIGN_REVIEW.to_owned()));
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    mt.update(|s, _| s.toggle_call_side(CallSide::Chat));
    run_both(&mut rt, &mut mt, 0.2);
    let dir = std::env::temp_dir().join(format!("teams-rune-m13-{}", std::process::id()));
    let notes = dir.join("notes.txt");
    let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&notes, b"some notes"));
    assert!(made.is_ok(), "{made:?}");
    let (x, y) = mt.find("call-stage").unwrap_or_else(|| panic!("no stage"));
    mt.drop_files(vec![notes], Some((x, y)));
    mt.frame(1.0 / 60.0);
    settle(&mut mt);
    mt.update(|s, _| s.composer_mut(Pane::Meeting).set_text("half a thought"));
    run_both(&mut rt, &mut mt, 0.1);
    testing::press(&mut rt, Key::Command('h'), CTRL_SHIFT);
    run_both(&mut rt, &mut mt, 0.2);
    let _cleanup = std::fs::remove_dir_all(&dir);
    assert_eq!(call.asked().last(), Some(&Asked::Leave), "hung up: {:?}", call.asked());
    let m = rt.state.m.read();
    assert_eq!(m.compose.drafts.get(testing::DESIGN_REVIEW), Some("half a thought"), "the text kept with the chat");
    assert_eq!(m.compose.stashed.get(testing::DESIGN_REVIEW).map(|s| s.staged.files.len()), Some(1), "the file too");
    drop(m);
    assert!(mt.state.open_id(Pane::Meeting).is_none() && mt.state.composer(Pane::Meeting).edit.text.is_empty(), "the chat closed in its window");
}

#[test]
fn video_frames_replace_the_pending_tick_but_a_stalled_feed_still_observes_hangup() {
    use std::sync::Arc;
    use teams_rune::call::video::{Frame, Pixels};

    let (_, meeting, call) = calls::call_apart(2);
    let mut mt = meeting_shown(meeting);
    mt.state.ui.wake = Some(Arc::new(|| {}));
    call.with(|c| c.frames.push((1, Frame {
        seq: 1, width: 2, height: 2, pixels: Pixels::Bgra(Arc::new(vec![128; 16])),
    })));
    mt.frame(0.2);
    assert!(matches!(mt.state.ui.call_here.tick, Tick::Video { .. }));
    for _ in 0..5 {
        mt.frame(0.05);
        let wait = mt.next_wake().expect("a fallback if video stops").as_secs_f64();
        assert!((0.05..0.068).contains(&wait), "only the new fallback should remain, got {wait}");
    }
    call.with(|c| c.status = Some(CallStatus::Ended));
    mt.frame(0.068);
    assert!(mt.state.m.read().call.call.is_none());
    assert!(mt.state.ui.call_here.tick == Tick::Idle);
}

#[test]
fn closing_the_main_window_during_a_call_keeps_the_app_until_the_call_ends() {
    // No call: the app quits, as it always has.
    let mut rt = main_shown(testing::fixtures());
    rt.update(windows::main_closed);
    assert_eq!(rt.shell_request, Some(Shell::Quit));

    // A call in the meeting window: the app goes on.
    let (main, meeting, call) = calls::call_apart(3);
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    rt.update(windows::main_closed);
    run_both(&mut rt, &mut mt, 0.2);
    assert_ne!(rt.shell_request, Some(Shell::Quit), "running on");
    assert!(rt.state.m.read().windows.main_closed);
    assert_eq!(home(&rt), Win::Meeting, "the call stays where it is");
    // It ends there: the app quits.
    call.with(|c| c.status = Some(CallStatus::Ended));
    run_both(&mut rt, &mut mt, 0.3);
    assert!(rt.state.m.read().call.call.is_none());
    assert!(rt.shell_request == Some(Shell::Quit) || mt.shell_request == Some(Shell::Quit), "quit once the call ended");

    // A call in the main window (the setting off): it moves to the meeting
    // window, so it has one to be seen in.
    let (s, _) = calls::call_of(3);
    let mut s = calls::with_meeting_window(s);
    s.m.write().prefs.meeting_window = false;
    let mut rt = main_shown(s);
    assert_eq!(home(&rt), Win::Main);
    rt.update(windows::main_closed);
    assert_ne!(rt.shell_request, Some(Shell::Quit));
    settle(&mut rt);
    assert_eq!(home(&rt), Win::Meeting);
    assert!(meeting_shown_flag(&rt));
    assert!(rt.find("call-surface").is_none());
    // Closing the meeting window then leaves the call, and the app quits.
    let meeting = rt.state.meeting_sibling(windows::unattached());
    let mut mt = meeting_shown(meeting);
    mt.update(windows::meeting_closed);
    run_both(&mut rt, &mut mt, 0.2);
    assert!(rt.state.m.read().call.call.is_none(), "left");
    assert!(rt.shell_request == Some(Shell::Quit) || mt.shell_request == Some(Shell::Quit), "quit once the call was left");
}

#[test]
fn a_call_placed_to_us_rings_in_the_main_window_and_opens_in_the_meeting_window() {
    let (s, _ring) = calls::ringing();
    let s = calls::with_meeting_window(s);
    let mut rt = main_shown(s);
    assert!(rt.find("incoming-call").is_some(), "the ring's card is the main window's");
    assert_eq!(home(&rt), Win::Main);
    rt.update(|s, _| s.accept_incoming());
    settle(&mut rt);
    assert_eq!(home(&rt), Win::Meeting);
    assert!(meeting_shown_flag(&rt));
    assert!(rt.find("call-surface").is_none());
    let mut mt = meeting_shown(rt.state.meeting_sibling(windows::unattached()));
    run_both(&mut rt, &mut mt, 0.2);
    assert!(mt.find("call-surface").is_some());
}

/// Pass an invented calling Trouter notification through the real decoder.
/// The call link stands in for attachment and media negotiation.
#[cfg(feature = "calls")]
fn answer_ring(evt: u16, offer: &str, thread: Option<&str>) -> Runtime<Teams> {
    use base64::Engine as _;
    use serde_json::json;
    use teams_rune::call::link::FakeCall;

    let group = evt == 109;
    let payload = json!({
        "callNotification": {
            "from": {"id": "8:orgid:fx-mira", "displayName": "Sloane Avery"},
            "to": {"participantId": "fx-me"},
            "links": {"attach": "https://calls.example/attach"},
            "mediaContent": {"blob": offer, "mediaLegId": "fx-leg"}
        },
        "conversationInvitation": {"conversationController": "https://calls.example/conv", "isMultiParty": group},
        "groupChat": thread.map(|id| json!({"threadId": id})),
        "debugContent": {"callId": "fx-ring"}
    });
    let gp = base64::engine::general_purpose::STANDARD.encode(payload.to_string());
    let body = json!({"evt": evt, "gp": gp}).to_string();
    let frame = format!("3:::{}", json!({"method":"POST", "body":body}));
    let invite = teams_call::call::parse_incoming(&frame).expect("incoming call");
    assert_eq!(invite.is_multi_party, group);
    assert_eq!(invite.offer, offer);

    let count = if group { 3 } else { 2 };
    let (s, _) = calls::calling(count);
    assert_eq!(invite.group_thread.as_deref(), thread);
    let link = FakeCall::new(CallStatus::Ringing, calls::roster(&s, count), invite.group_thread);
    let mut rt = main_shown(calls::with_meeting_window(s));
    rt.update(|s, _| s.on_incoming_call(invite.call_id, invite.caller_mri, invite.caller_name, invite.is_multi_party, link.clone()));
    settle(&mut rt);
    assert_eq!(testing::element(&rt, "incoming-caller").text.as_deref(), Some("Sloane Avery"));
    tap(&mut rt, "incoming-accept");
    assert_eq!(link.asked(), [Asked::Accept]);
    link.with(|c| c.status = Some(CallStatus::Connected));
    let mut mt = meeting_shown(rt.state.meeting_sibling(windows::unattached()));
    run_both(&mut rt, &mut mt, 0.2);
    assert!(rt.find("incoming-call").is_none() && mt.find("call-surface").is_some());
    tap(&mut mt, "call-chat");
    run_both(&mut rt, &mut mt, 0.3);
    mt
}

#[cfg(feature = "calls")]
#[test]
fn offline_group_ring_opens_the_groups_chat_in_the_meeting_window() {
    let offer = include_str!("../../../tests/fixtures/server-ring-offer.sdp");
    let mut mt = answer_ring(109, offer, Some(testing::DESIGN_REVIEW));
    assert_eq!(mt.state.open_id(Pane::Meeting).as_deref(), Some(testing::DESIGN_REVIEW));
    assert_eq!(testing::element(&mt, "call-title").text.as_deref(), Some("Design review"));
    tap(&mut mt, "call-people-count");
    settle(&mut mt);
    assert!(mt.find("call-people-count-line").is_some());
    assert!(mt.find("call-add-people").is_none());
    assert!(mt.find("call-notes").is_none(), "a group call is not a scheduled meeting");
}

#[cfg(feature = "calls")]
#[test]
fn an_unlisted_group_ring_names_the_group_on_the_attachment_target() {
    let mut mt = answer_ring(109, include_str!("../../../tests/fixtures/server-ring-offer.sdp"), Some("19:fx-unlisted@thread.v2"));
    assert_eq!(mt.state.open_id(Pane::Meeting).as_deref(), Some("19:fx-unlisted@thread.v2"));
    assert_eq!(testing::element(&mt, "call-title").text.as_deref(), Some("Group chat"));
    mt.update(|s, _| s.light_drop_zone(Pane::Meeting, true));
    settle(&mut mt);
    let zone = testing::element(&mt, "drop-zone-card").path;
    let words: Vec<_> = mt.elements().into_iter().filter(|e| e.path.starts_with(&zone)).filter_map(|e| e.text).collect();
    assert!(words.iter().any(|s| s == "Staged on the message to Group chat"), "{words:?}");
    assert!(!words.iter().any(|s| s.contains("Sloane")), "{words:?}");
}

#[cfg(feature = "calls")]
#[test]
fn offline_group_ring_without_a_thread_never_opens_a_private_chat() {
    let mut mt = answer_ring(109, include_str!("../../../tests/fixtures/server-ring-offer.sdp"), None);
    assert!(testing::element(&mt, "call-chat").disabled);
    assert!(!mt.state.call_chat_open());
    assert_eq!(mt.state.open_id(Pane::Meeting), None);
    tap(&mut mt, "call-people-count");
    settle(&mut mt);
    assert!(mt.find("call-people-count-line").is_some());
    assert!(mt.find("call-add-people").is_none());
}

#[cfg(feature = "calls")]
#[test]
fn offline_desktop_ring_opens_the_callers_chat_in_the_meeting_window() {
    // A desktop offer has per-section candidates and relay IDs, with no setup role.
    let offer = "v=0\r\na=group:BUNDLE 0 1\r\nm=audio 1 RTP/SAVP 111\r\na=mid:0\r\n\
                 a=candidate:4 1 UDP 1258289663 198.51.100.84 3480 typ relay raddr 203.0.113.1 rport 50002 MTURNID 42\r\n\
                 m=video 1 RTP/SAVP 100\r\na=mid:1\r\na=candidate:2 1 UDP 2130705919 192.0.2.1 50030 typ host\r\n";
    let mut mt = answer_ring(107, offer, None);
    assert_eq!(mt.state.open_id(Pane::Meeting).as_deref(), Some("19:fx-me_fx-mira@unq.gbl.spaces"));
    assert_eq!(testing::element(&mt, "call-title").text.as_deref(), Some("Sloane Avery"));
    tap(&mut mt, "call-people-count");
    settle(&mut mt);
    assert!(mt.find("call-add-people").is_some());
}

#[test]
fn the_meeting_windows_scenes_draw_the_call_there() {
    for (name, scene) in testing::meeting_scenes() {
        let mut s = testing::fixtures();
        scene(&mut s);
        assert_eq!(s.m.win(), Win::Meeting, "{name} is the meeting window's state");
        let rt = meeting_shown(s);
        let drawn = rt.find("call-surface").is_some() || rt.find("prejoin-join").is_some();
        assert!(drawn, "{name} draws the call");
    }
    // The main window's, with the call over there: its own view.
    let (_, scene) = testing::scenes().iter().find(|(n, _)| *n == "call-elsewhere").unwrap_or_else(|| panic!("no call-elsewhere scene"));
    let mut s = testing::fixtures();
    scene(&mut s);
    let rt = main_shown(s);
    assert!(rt.find("call-surface").is_none() && rt.find("chat-main").is_some());
}

#[test]
fn the_meeting_window_makes_the_sidebar_as_the_main_window_lists_it() {
    // A name learned over there (the call's chat's messages) rebuilds the
    // shared sidebar's rows: as the main window has them filtered, not as
    // the meeting window's own (unused) filter would.
    let (main, meeting, _) = calls::call_apart(2);
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    let all = rt.state.m.read().sidebar.rows.len();
    rt.update(|s, _| {
        s.ui.shell.filter = rune::TextEdit::new("Design");
        s.refresh_sidebar();
    });
    let filtered = rt.state.m.read().sidebar.rows.len();
    assert!(filtered < all, "the filter leaves rows out ({filtered} of {all})");
    mt.update(|s, _| s.refresh_sidebar());
    assert_eq!(mt.state.m.read().sidebar.rows.len(), filtered);
}

#[test]
fn the_meeting_windows_state_made_as_the_app_starts_is_over_the_main_windows_model() {
    // rune makes every window's state as its event loop starts, the
    // meeting window's straight after the main window's setup, long
    // before a call opens it: it takes what that setup handed over.
    let (mut s, _dialer) = calls::calling(3);
    windows::made(windows::unattached(), windows::unattached());
    s.take_windows();
    let meeting = windows::first_meeting_state();
    assert!(meeting.m.same_model(&s.m) && meeting.m.win() == Win::Meeting, "the main window's model, as the meeting window's");
    // A call opened later is drawn there.
    let mut rt = main_shown(s);
    let mut mt = meeting_shown(meeting);
    rt.update(|s, _| s.start_call(MEETING_URL, None));
    run_both(&mut rt, &mut mt, 0.2);
    assert_eq!(home(&rt), Win::Meeting);
    assert!(mt.find("prejoin-join").is_some() && rt.find("prejoin-join").is_none(), "drawn in the meeting window");
}

#[test]
fn a_message_the_main_window_is_pushed_for_the_meetings_chat_is_drawn_in_the_meeting_window() {
    // The push channel is the main window's; what it brings goes into the
    // model through an update there, and the meeting window is told.
    let (main, meeting, call) = calls::call_apart(3);
    call.with(|c| c.thread = Some(testing::DESIGN_REVIEW.to_owned()));
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    mt.update(|s, _| s.toggle_call_side(CallSide::Chat));
    run_both(&mut rt, &mut mt, 0.3);
    let id = "1793300000000";
    let sent = PushMessage {
        id: id.into(),
        sender_name: "Sloane Avery".into(),
        sender_mri: "8:orgid:fx-mira".into(),
        content: "<p>one more thing</p>".into(),
        message_type: "RichText/Html".into(),
        mentions: Vec::new(),
        reply_to: None,
    };
    rt.update_if(|s, _| s.on_pushes(vec![TrouterEvent { conversation_id: testing::DESIGN_REVIEW.to_owned(), kind: PushKind::Message(sent) }]));
    run_both(&mut rt, &mut mt, 0.2);
    assert!(mt.find(&format!("m-{id}")).is_some(), "drawn in the meeting window's chat");
}

#[test]
fn the_meeting_windows_own_surface_wakes_the_main_window_for_nothing() {
    // Dragging the side panel's edge over there is drawn over there alone:
    // the main window is told only of the width kept as a setting.
    let (main, meeting, _call) = calls::call_apart(3);
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    mt.update(|s, _| s.toggle_call_side(CallSide::People));
    // Open on the call shell's disclosure spring, its edge where it rests.
    run_both(&mut rt, &mut mt, 0.6);
    let (x, y) = mt.find("inspector-grip").unwrap_or_else(|| panic!("no side panel edge"));
    mt.pointer_move(x, y);
    run_both(&mut rt, &mut mt, 0.1);
    let told = mt.state.m.changes_by(Win::Meeting);
    mt.pointer_down(x, y);
    for step in 1..=10 {
        mt.pointer_move(x - 4.0 * step as f32, y);
        run_both(&mut rt, &mut mt, 1.0 / 60.0);
    }
    assert_eq!(mt.state.m.changes_by(Win::Meeting), told, "nothing told while it drags");
    assert!(mt.state.m.read().call.ui.panel_w > 380.0, "it widened");
    mt.pointer_up(x - 40.0, y);
    run_both(&mut rt, &mut mt, 0.1);
    assert!(mt.state.m.changes_by(Win::Meeting) > told, "the width kept as a setting is told");
    // Nor do the call's ticks, idle, tell it anything.
    let told = mt.state.m.changes_by(Win::Meeting);
    run_both(&mut rt, &mut mt, 1.0);
    assert_eq!(mt.state.m.changes_by(Win::Meeting), told);
}

#[test]
fn the_pre_join_screen_sits_on_the_canvas_in_the_meeting_window_and_under_a_scrim_in_the_main_one() {
    // The GPUI app's: the app's canvas as a window of its own, a dim
    // scrim over the main window.
    let (_main, meeting, _dialer) = calls::prejoin_apart();
    let mt = meeting_shown(meeting);
    let (ground, canvas) = (testing::element(&mt, "prejoin-backdrop").fill, testing::element(&mt, "meeting-root").fill);
    assert_eq!((ground.r, ground.g, ground.b, ground.a), (canvas.r, canvas.g, canvas.b, canvas.a), "the window's canvas");
    let (s, _dialer) = calls::prejoin();
    let rt = main_shown(s);
    let scrim = testing::element(&rt, "prejoin-backdrop").fill;
    assert_eq!(scrim, teams_rune::look::Look::current().scrim, "the Kit's dim scrim");
}

#[test]
fn each_window_holds_the_side_panel_in_a_pane_of_its_own_kept_with_the_call() {
    // The call's shell in each window reads its own `PaneState` (critique
    // 7): opened, closed and sized from the model, and the width dragged
    // there given back to it.
    let (main, meeting, _call) = calls::call_apart(3);
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    tap(&mut mt, "call-people-count");
    run_both(&mut rt, &mut mt, 0.5);
    assert!(mt.state.ui.call_here.pane.is_open(), "open in the meeting window's shell");
    let w = testing::element(&mt, "call-side-participants").rect[2];
    assert!((w - 380.0).abs() < 0.5, "{w}");
    // The main window's poll keeps its own pane with the model, though it
    // draws no call.
    assert!(rt.state.ui.call_here.pane.is_open());
    assert!(rt.find("call-surface").is_none());
    // Its edge dragged in the meeting window: the model's width, told
    // once the drag ends, and the main window's pane follows.
    let (x, y) = mt.find("inspector-grip").unwrap_or_else(|| panic!("no edge"));
    mt.pointer_move(x, y);
    mt.pointer_down(x, y);
    for step in 1..=10 {
        mt.pointer_move(x - 6.0 * step as f32, y);
        run_both(&mut rt, &mut mt, 1.0 / 60.0);
    }
    mt.pointer_up(x - 60.0, y);
    run_both(&mut rt, &mut mt, 0.5);
    assert_eq!(mt.state.m.read().call.ui.panel_w, 440.0);
    assert_eq!(rt.state.ui.call_here.pane.width(), 440.0, "the main window's pane took the width");
    // Closed by its switch over there, closed in both.
    tap(&mut mt, "call-people-count");
    run_both(&mut rt, &mut mt, 0.5);
    assert!(!mt.state.ui.call_here.pane.is_open() && !rt.state.ui.call_here.pane.is_open());
    assert!(mt.find("call-side-participants").is_none());
}

#[test]
fn speaker_rings_follow_the_microphone_in_the_separate_window() {
    let (_, prejoin, _) = calls::prejoin_apart();
    let preview = meeting_shown(prejoin);
    assert_eq!(testing::element(&preview, "prejoin-ring").opacity, 0.0);

    let (_, meeting, call) = calls::call_apart(2);
    let mut rt = meeting_shown(meeting);
    let ring = |rt: &Runtime<Teams>, who: &str| testing::element(rt, &format!("call-tile-ring-8:orgid:fx-{who}")).opacity;
    assert_eq!(ring(&rt, "me"), 0.0);
    assert_eq!(ring(&rt, "mira"), 0.0);
    for speaking in [true, false] {
        call.with(|c| c.remote_speaking = speaking);
        rt.update_if(|s, _| s.tick_call());
        settle(&mut rt);
        assert_eq!(ring(&rt, "mira"), if speaking { 1.0 } else { 0.0 });
        assert_eq!(ring(&rt, "me"), 0.0);
    }
}

#[test]
fn meeting_window_prejoin_uses_a_flat_toolbar_with_reachable_window_controls_and_escape() {
    let (_main, meeting, _dialer) = calls::prejoin_apart();
    let mut mt = meeting_shown(meeting);
    // Dedicated meeting window uses the shared toolbar with no duplicate inner Close button.
    assert!(mt.find("prejoin-shell").is_some(), "shared meeting toolbar shell");
    assert!(mt.find("prejoin-title").is_some() && mt.find("prejoin-recording").is_some());
    assert!(mt.find("close").is_none(), "no duplicate inner card close button in the meeting window");
    #[cfg(target_os = "linux")]
    {
        let close = testing::element(&mt, "wc-close");
        assert!(close.rect[2] > 0.0 && close.rect[3] > 0.0, "window close button is laid out");
        // Not blocked by a modal trap: clicking wc-close hits it without cancelling via modal backdrop.
        assert!(testing::element(&mt, "prejoin-card").role != "dialog", "flat canvas layout, not a nested modal dialog");
    }
    // Opening a picker and pressing Escape closes the picker first, then a second Escape cancels pre-join.
    tap(&mut mt, "prejoin-dev-Speaker-trigger");
    settle(&mut mt);
    assert!(mt.find("prejoin-dev-Speaker-listbox").is_some());
    testing::press(&mut mt, Key::Escape, Mods::default());
    settle(&mut mt);
    assert!(mt.find("prejoin-dev-Speaker-listbox").is_none() && mt.state.m.read().call.prejoin.is_some());
    testing::press(&mut mt, Key::Escape, Mods::default());
    settle(&mut mt);
    assert!(mt.state.m.read().call.prejoin.is_none());

    // In the main window (meeting_window = false), pre-join keeps its modal card and inner Close,
    // while window caption controls stay outside interaction-scope so they remain reachable.
    let (s, _dialer) = calls::prejoin();
    let rt = main_shown(s);
    assert!(rt.find("close").is_some(), "main-window overlay keeps its card close button");
    #[cfg(target_os = "linux")]
    {
        let close = testing::element(&rt, "wc-close");
        assert!(!close.path.contains("/interaction-scope/"), "caption controls sit outside the modal scope: {}", close.path);
    }
}
