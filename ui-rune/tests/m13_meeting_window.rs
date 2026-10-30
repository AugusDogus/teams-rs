//! The meeting's own window, as the GPUI app's `CallWindow`, over a
//! stand-in call (`call::link::FakeDialer`): each window in a runtime of
//! its own over one model, as the app runs them. A call opens there with
//! the setting on and stays in the main window with it off; it is ticked,
//! drawn and controlled there while the main window stays as it was, each
//! window drawing what the other changed; closing the meeting window
//! takes the call back to the main window, the chat's unsent text with
//! it; closing the main window during a call keeps the app until the call
//! ends; the call ending hides the meeting window.

use rune::{Runtime, Shell};
use teams_rune::call::controls::CallSide;
use teams_rune::call::link::{Asked, CallStatus};
use teams_rune::host::Win;
use teams_rune::testing::calls::{self, MEETING_URL};
use teams_rune::testing::{self, settle, tap};
use teams_rune::{Pane, Teams, windows};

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
    assert!(mt.state.ui.call_here.ticking && mt.state.ui.call_here.taken, "the meeting window ticks it");
    assert!(!rt.state.ui.call_here.ticking && !rt.state.ui.call_here.taken, "the main window doesn't");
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
fn closing_the_meeting_window_takes_the_call_and_its_chat_back_to_the_main_window() {
    let (main, meeting, call) = calls::call_apart(3);
    call.with(|c| c.thread = Some(testing::DESIGN_REVIEW.to_owned()));
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    mt.update(|s, _| s.toggle_call_side(CallSide::Chat));
    run_both(&mut rt, &mut mt, 0.2);
    assert!(mt.find(&teams_rune::composer::key_path(Pane::Meeting)).is_some(), "the call's chat is the meeting window's");
    mt.update(|s, _| s.composer_mut(Pane::Meeting).set_text("half a thought"));
    // The window's close button.
    mt.update(|s, tx| windows::meeting_closed(s, tx));
    run_both(&mut rt, &mut mt, 0.2);
    assert_eq!(home(&rt), Win::Main);
    assert!(!meeting_shown_flag(&rt));
    assert!(mt.find("call-surface").is_none(), "the meeting window draws nothing now");
    assert!(rt.find("call-surface").is_some(), "the call covers the main window, as with the setting off");
    assert!(rt.find(&teams_rune::composer::key_path(Pane::Meeting)).is_some(), "its chat panel too");
    assert_eq!(rt.state.composer(Pane::Meeting).edit.text, "half a thought", "the unsent text came with it");
    assert!(rt.state.ui.call_here.ticking && !mt.state.ui.call_here.taken, "the main window ticks it now");
    assert!(mt.state.m.read().call.call.is_some(), "the call goes on");
}

#[test]
fn closing_the_main_window_during_a_call_keeps_the_app_until_the_call_ends() {
    // No call: the app quits, as it always has.
    let mut rt = main_shown(testing::fixtures());
    rt.update(|s, tx| windows::main_closed(s, tx));
    assert_eq!(rt.shell_request, Some(Shell::Quit));

    // A call in the meeting window: the app goes on.
    let (main, meeting, call) = calls::call_apart(3);
    let mut rt = main_shown(main);
    let mut mt = meeting_shown(meeting);
    rt.update(|s, tx| windows::main_closed(s, tx));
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
    rt.update(|s, tx| windows::main_closed(s, tx));
    assert_ne!(rt.shell_request, Some(Shell::Quit));
    settle(&mut rt);
    assert_eq!(home(&rt), Win::Meeting);
    assert!(meeting_shown_flag(&rt));
    assert!(rt.find("call-surface").is_none());
    // Closing the meeting window then brings the main window back with it.
    let meeting = rt.state.meeting_sibling(windows::unattached());
    let mut mt = meeting_shown(meeting);
    mt.update(|s, tx| windows::meeting_closed(s, tx));
    run_both(&mut rt, &mut mt, 0.2);
    assert_eq!(home(&rt), Win::Main);
    assert!(!rt.state.m.read().windows.main_closed, "the main window is back");
    assert!(rt.find("call-surface").is_some());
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
