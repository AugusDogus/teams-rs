//! The lanes' touches in the meeting window as in the main one, over a
//! stand-in call drawn there: a notice sits above the call's control bar,
//! a text field has its menu on a right-click, and files dropped anywhere
//! on the window stage on the meeting's chat (the GPUI app's CallWindow).
//! All offline.

use std::path::PathBuf;
use std::sync::Arc;

use rune::Runtime;
use teams_rune::call::controls::CallSide;
use teams_rune::call::link::FakeCall;
use teams_rune::testing::{self, calls, element, settle};
use teams_rune::{Pane, Teams};

/// Both windows' frames for `secs` of the clock.
fn run_both(main: &mut Runtime<Teams>, meeting: &mut Runtime<Teams>, secs: f64) {
    for _ in 0..(secs * 60.0).round() as usize {
        main.frame(1.0 / 60.0);
        meeting.frame(1.0 / 60.0);
    }
}

/// A call of three in the meeting window, its chat open beside the stage.
fn in_the_meeting_window() -> (Runtime<Teams>, Runtime<Teams>, Arc<FakeCall>) {
    let (main, meeting, call) = calls::call_apart(3);
    call.with(|c| c.thread = Some(testing::DESIGN_REVIEW.to_owned()));
    let mut rt = testing::runtime(main);
    settle(&mut rt);
    let mut mt = testing::meeting_runtime(meeting);
    settle(&mut mt);
    mt.update(|s, _| s.toggle_call_side(CallSide::Chat));
    run_both(&mut rt, &mut mt, 0.3);
    (rt, mt, call)
}

#[test]
fn a_notice_in_the_meeting_window_sits_above_the_calls_bar() {
    let (_rt, mut mt, _call) = in_the_meeting_window();
    mt.update(|s, _| s.notify("A fixture notice"));
    settle(&mut mt);
    let (notice, bar) = (element(&mt, "notice").rect, element(&mt, "call-bar").rect);
    assert!(notice[1] + notice[3] <= bar[1] + 0.5, "over the bar, not on it: {notice:?} {bar:?}");
}

#[test]
fn the_meeting_chats_box_has_the_text_fields_menu() {
    let (_rt, mut mt, _call) = in_the_meeting_window();
    let (x, y) = mt.find("composer-input").unwrap_or_else(|| panic!("no meeting chat box"));
    mt.pointer_move(x, y);
    mt.secondary_down(x, y);
    mt.secondary_up(x, y);
    settle(&mut mt);
    assert!(mt.find("field-menu").is_some(), "at the pointer");
}

#[test]
fn files_dropped_anywhere_on_the_meeting_window_stage_on_its_chat() {
    let (mut rt, mut mt, _call) = in_the_meeting_window();
    let dir = std::env::temp_dir().join(format!("teams-rune-wiring-{}", std::process::id()));
    let notes: PathBuf = dir.join("notes.txt");
    let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&notes, b"some notes"));
    assert!(made.is_ok(), "{made:?}");
    // Over the stage, off the chat beside it.
    let (x, y) = mt.find("call-stage").unwrap_or_else(|| panic!("no stage"));
    mt.drop_files(vec![notes], Some((x, y)));
    mt.frame(1.0 / 60.0);
    settle(&mut mt);
    let staged = mt.state.composer(Pane::Meeting).staged.files.len();
    let _cleanup = std::fs::remove_dir_all(&dir);
    assert_eq!(staged, 1, "staged on the meeting's chat");
    run_both(&mut rt, &mut mt, 0.1);
    assert!(rt.state.composer(Pane::Main).staged.files.is_empty(), "nothing on the main window's chat");
}
