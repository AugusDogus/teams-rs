//! The composer keeps the keyboard (kit-plan critique 1): Send, the box's
//! tools, the reply bar's cancel, the toast's buttons, a message's hover
//! bar and the button back to the newest message are the kit's buttons
//! built out of the Tab order, and a press on one never takes the
//! keyboard: what it does is done and the box goes on typing (or a picker
//! it opened has the keyboard, as the GPUI app's does). A plain kit button
//! would take it, and Space after the press would press it again. Each
//! button has the label it says what it does by. All offline.

use rune::{Key, Mods, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, element, fixture_me, fixtures, notes, press, settle, showcase, tap};
use teams_rune::{Pane, Teams};

/// The notes chat's plain message (ours: its bar has Edit).
const PLAIN: &str = "1761750900000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// `state` with the main pane's box focused, settled.
fn typing_in(mut state: Teams) -> Runtime<Teams> {
    state.focus_composer(Pane::Main);
    let mut rt = shown(state);
    rt.frame(1.0 / 60.0);
    assert!(box_has_keyboard(&rt), "the box has the keyboard to start with");
    rt
}

/// The design review open, judged as the live copy (so a send goes, fed
/// nothing back), its box focused.
fn review() -> Runtime<Teams> {
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    typing_in(s)
}

fn box_has_keyboard(rt: &Runtime<Teams>) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some("composer-input") && e.path.contains("pane-main") && e.focused)
}

/// No button holds the keyboard.
fn no_button_focused(rt: &Runtime<Teams>) -> bool {
    !rt.elements().iter().any(|e| e.role == "button" && e.focused)
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    press(rt, Key::Text(text.to_owned()), Mods::default());
}

fn text(rt: &Runtime<Teams>) -> String {
    rt.state.composer(Pane::Main).edit.text.clone()
}

/// The button keyed `key` is labelled `label`, out of the Tab order.
fn kit_button(rt: &Runtime<Teams>, key: &str, label: &str) {
    let b = element(rt, key);
    assert_eq!((b.role, b.label.as_deref()), ("button", Some(label)), "{key}: its role and label");
    assert!(!b.focusable, "{key}: out of the Tab order");
}

/// A press on `key` leaves the box typing: no button took the keyboard,
/// the box has it, and a letter typed lands in it.
fn press_keeps_box(rt: &mut Runtime<Teams>, key: &str) {
    tap(rt, key);
    settle(rt);
    assert!(no_button_focused(rt), "{key}: no button took the keyboard");
    assert!(box_has_keyboard(rt), "{key}: the box keeps it");
    let before = text(rt);
    typed(rt, "z");
    assert_eq!(text(rt), format!("{before}z"), "{key}: typing goes on in the box");
}

/// The pointer onto the first text of message `id`'s body, for its bar.
fn hover(rt: &mut Runtime<Teams>, id: &str) {
    let row = element(rt, &format!("m-{id}")).path;
    let body = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("b0.0")).map(|e| e.rect);
    let Some(r) = body else { panic!("no body text in m-{id}") };
    rt.pointer_move(r[0] + 4.0, r[1] + r[3] / 2.0);
    rt.frame(1.0 / 60.0);
    settle(rt);
}

#[test]
fn the_boxs_buttons_leave_it_typing() {
    let mut rt = review();
    assert!(element(&rt, "composer-send").disabled);
    tap(&mut rt, "composer-send");
    assert!(rt.state.composer(Pane::Main).sending.is_none());
    assert!(box_has_keyboard(&rt), "disabled Send leaves the box typing");
    typed(&mut rt, "hello");
    assert!(!element(&rt, "composer-send").disabled);
    for (key, label) in [("composer-send", "Send"), ("composer-gif", "GIF"), ("composer-emoji", "Emoji"), ("composer-attach", "Attach files")] {
        kit_button(&rt, key, label);
    }
    // Attach asks for files and the box goes on typing.
    press_keeps_box(&mut rt, "composer-attach");
    assert!(rt.file_dialog().is_some(), "files asked for");
    rt.resolve_file_dialog(None).expect("dismiss the attachment dialog");
    settle(&mut rt);
    // Send sends what is typed; nothing holds the keyboard but the box.
    tap(&mut rt, "composer-send");
    settle(&mut rt);
    assert!(no_button_focused(&rt), "Send took no keyboard");
    assert!(rt.state.composer(Pane::Main).sending.is_some(), "it went");
    assert!(element(&rt, "composer-send").disabled);
    // The GIF and emoji pickers take the keyboard into their search, as
    // the GPUI app's do; their buttons never hold it.
    for key in ["composer-gif", "composer-emoji"] {
        let mut rt = review();
        assert_eq!(element(&rt, key).expanded, Some(false));
        tap(&mut rt, key);
        settle(&mut rt);
        assert_eq!(element(&rt, key).expanded, Some(true));
        assert!(no_button_focused(&rt), "{key}: no button took the keyboard");
        assert!(!box_has_keyboard(&rt), "{key}: its picker's search has it");
        press(&mut rt, Key::Escape, Mods::default());
        settle(&mut rt);
        assert_eq!(element(&rt, key).expanded, Some(false));
    }
}

#[test]
fn the_reply_bars_cancel_and_the_toasts_buttons_leave_the_box_typing() {
    let mut rt = review();
    rt.update(|s, _| s.start_reply(Pane::Main, "1793184720027"));
    settle(&mut rt);
    kit_button(&rt, "compose-ctx-cancel", "Cancel the reply");
    press_keeps_box(&mut rt, "compose-ctx-cancel");
    assert!(rt.find("compose-context").is_none(), "the reply let go");
    // A file that can't be staged says so on the toast; its close goes.
    rt.update(|s, _| s.stage_files(Pane::Main, &[std::path::PathBuf::from("/nonexistent/teams-rune-kit-b/minutes.txt")]));
    settle(&mut rt);
    kit_button(&rt, "toast-close", "Dismiss");
    press_keeps_box(&mut rt, "toast-close");
    assert!(rt.state.composer(Pane::Main).toast.is_none(), "the toast went");
}

#[test]
fn the_hover_bars_buttons_leave_the_box_typing() {
    let mut rt = typing_in(notes());
    hover(&mut rt, PLAIN);
    for (key, label) in [(format!("bar-react-{PLAIN}"), "React"), ("bar-reply".to_owned(), "Reply"), ("bar-forward".to_owned(), "Forward"), ("bar-edit".to_owned(), "Edit"), (format!("bar-more-{PLAIN}"), "More options")] {
        kit_button(&rt, &key, label);
    }
    // An offered reaction toggles and the box goes on typing.
    assert!(!element(&rt, "bar-rx0").focusable, "a reaction's cell is out of the Tab order");
    press_keeps_box(&mut rt, "bar-rx0");
    // Reply puts the box on the message, typing.
    hover(&mut rt, PLAIN);
    press_keeps_box(&mut rt, "bar-reply");
    assert!(rt.find("compose-context").is_some(), "replying");
    // React and More open the picker and the menu, which have the
    // keyboard; no button holds it.
    for key in [format!("bar-react-{PLAIN}"), format!("bar-more-{PLAIN}")] {
        let mut rt = typing_in(notes());
        hover(&mut rt, PLAIN);
        tap(&mut rt, &key);
        settle(&mut rt);
        assert!(no_button_focused(&rt), "{key}: no button took the keyboard");
    }
}

#[test]
fn the_button_back_to_the_newest_leaves_the_box_typing() {
    let mut rt = typing_in(showcase());
    let (x, y) = rt.find("transcript").unwrap_or_default();
    for _ in 0..12 {
        rt.wheel(x, y, 200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    kit_button(&rt, "jump-to-latest", "Jump to the newest message");
    press_keeps_box(&mut rt, "jump-to-latest");
    assert!(rt.state.ui.at_bottom[0], "back at the newest");
}

#[test]
fn the_message_toolbar_tracks_glass_and_its_opacity() {
    for glass in [true, false] {
        let mut s = notes();
        s.m.write().prefs.glass = Some(glass);
        s.m.write().prefs.glass_opacity = 75;
        let mut rt = typing_in(s);
        hover(&mut rt, PLAIN);
        let bar = element(&rt, &format!("bar-{PLAIN}"));
        assert_eq!(bar.backdrop_blur, if glass { 3.0 } else { 0.0 });
        assert_eq!(bar.fill.a, if glass { 0.75 } else { 1.0 });
    }
}
