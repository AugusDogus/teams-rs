//! The conversation's overlays that aren't layers close by their own close
//! (kit-plan critique 2), each clearing only its own state: the mention
//! list on Escape, the box keeping the keyboard, while a press off it goes
//! where it lands (it has no backdrop, as the GPUI app's); the New custom
//! emoji dialog on Escape, its Close
//! and a press off it, but not while its emoji is on its way, and never
//! the layer under it; a text field's menu on Escape and on a press off
//! it. All offline; no custom emoji goes anywhere.

use std::path::PathBuf;

use rune::{Key, Mods, Runtime};
use teams_rune::composer::mentions_key;
use teams_rune::testing::{self, DESIGN_REVIEW, find_label, fixture_me, fixtures, press, settle, tap, tap_label};
use teams_rune::{Layer, Pane, PickerFor, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The design review open, judged as the live copy, its box focused, Felix
/// known by name.
fn review_state() -> Teams {
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = fixture_me();
    s.m.write().sidebar.names.insert("fx-sam".to_owned(), "Felix Calder".to_owned());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    s
}

fn review() -> Runtime<Teams> {
    let mut rt = shown(review_state());
    rt.frame(1.0 / 60.0);
    rt
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    for c in text.chars() {
        press(rt, Key::Text(c.to_string()), Mods::default());
    }
}

fn text(rt: &Runtime<Teams>) -> String {
    rt.state.composer(Pane::Main).edit.text.clone()
}

fn box_has_keyboard(rt: &Runtime<Teams>) -> bool {
    rt.elements().iter().any(|e| e.key.as_deref() == Some("composer-input") && e.path.contains("pane-main") && e.focused)
}

fn list_shown(rt: &Runtime<Teams>) -> bool {
    rt.find(&format!("{}-content", mentions_key(Pane::Main))).is_some()
}

/// A press at the window's top-left corner, off everything floating.
fn press_off(rt: &mut Runtime<Teams>) {
    rt.pointer_move(4.0, 4.0);
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    rt.frame(1.0 / 60.0);
    settle(rt);
}

#[test]
fn the_mention_list_closes_on_escape_the_box_typing_on_and_a_press_off_it_lands() {
    let mut rt = review();
    typed(&mut rt, "@fe");
    assert!(rt.state.composer(Pane::Main).picker.is_some() && list_shown(&rt), "the list is up");
    assert!(find_label(&rt, "option", "Felix Calder").is_some(), "Felix, by name");
    assert!(box_has_keyboard(&rt), "the list takes no keyboard");

    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).picker.is_none() && !list_shown(&rt), "Escape closes it");
    assert_eq!(text(&rt), "@fe", "and nothing else");
    assert!(box_has_keyboard(&rt));

    typed(&mut rt, "l");
    assert!(list_shown(&rt), "up again for @fel");
    // A press off it is the window's (no backdrop, as the GPUI app's
    // list): another chat's row opens that chat at once, the list going
    // with the chat it was for.
    let other = rt.elements().into_iter().filter_map(|e| e.key).find(|k| k.starts_with("c-") && *k != format!("c-{DESIGN_REVIEW}")).unwrap_or_else(|| panic!("no other chat's row"));
    tap(&mut rt, &other);
    settle(&mut rt);
    assert_eq!(rt.state.open_id(Pane::Main).map(|id| format!("c-{id}")), Some(other), "the press opened the row's chat");
    assert!(rt.state.composer(Pane::Main).picker.is_none() && !list_shown(&rt), "the list went with its chat");
    rt.update(|s, _| {
        s.open(Pane::Main, DESIGN_REVIEW, None);
        s.focus_composer(Pane::Main);
    });
    settle(&mut rt);

    // A press on a row puts the person in.
    rt.update(|s, _| s.composer_mut(Pane::Main).set_text(""));
    typed(&mut rt, "@fe");
    tap_label(&mut rt, "option", "Felix Calder");
    settle(&mut rt);
    assert!(text(&rt).starts_with("@Felix Calder"), "{}", text(&rt));
    assert!(box_has_keyboard(&rt));
}

/// A scrim under the mention list: never, as the GPUI app's list has no
/// backdrop (rune-kit's PopupList would mount one with its close).
fn scrim_shown(rt: &Runtime<Teams>) -> bool {
    rt.find(&format!("{}-scrim", mentions_key(Pane::Main))).is_some()
}

#[test]
fn the_mention_list_goes_with_the_chat_and_never_takes_a_press_meant_for_a_ringing_call() {
    const CTRL: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: true, logo: false };
    // Another view over the chat: the list and its scrim go with it.
    let mut rt = review();
    typed(&mut rt, "@fe");
    assert!(list_shown(&rt) && !scrim_shown(&rt), "the list is up, with nothing under it");
    press(&mut rt, Key::Command('4'), CTRL);
    settle(&mut rt);
    assert!(rt.state.ui.shell.view == teams_model::AppView::Calendar);
    assert!(!list_shown(&rt) && !scrim_shown(&rt), "nothing of it over the calendar");
    assert!(rt.state.composer(Pane::Main).picker.is_none(), "closed, as the box let the keyboard go");
    // The settings page and the palette over it close it too.
    for open in [Teams::open_settings as fn(&mut Teams), Teams::open_search] {
        let mut rt = review();
        typed(&mut rt, "@fe");
        assert!(list_shown(&rt));
        rt.update(move |s, _| open(s));
        settle(&mut rt);
        assert!(!list_shown(&rt) && !scrim_shown(&rt));
    }

    // A call rings while the list is up: one press on Accept answers it.
    let (mut s, _dialer) = testing::calls::calling(2);
    s.m.write().sidebar.names.insert("fx-sam".to_owned(), "Felix Calder".to_owned());
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let mut rt = shown(s);
    typed(&mut rt, "@fe");
    assert!(list_shown(&rt) && !scrim_shown(&rt), "the list is up, with nothing under it");
    let ring = teams_rune::call::link::FakeCall::new(teams_rune::call::link::CallStatus::Ringing, Vec::new(), None);
    let link: std::sync::Arc<dyn teams_rune::call::link::CallLink> = ring.clone();
    rt.update(move |s, _| s.on_incoming_call("fx-call-1".to_owned(), "8:orgid:fx-mira".to_owned(), "Sloane Avery".to_owned(), link.clone()));
    settle(&mut rt);
    tap(&mut rt, "incoming-accept");
    settle(&mut rt);
    assert_eq!(ring.asked(), vec![teams_rune::call::link::Asked::Accept], "answered by the one press");
}

/// A picture of the test's own for the dialog.
fn picture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("teams-rune-kit-b-{}", std::process::id()));
    let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), testing::art::landscape("fx-kitb", 8, 8)));
    assert!(made.is_ok(), "{made:?}");
    dir.join(name)
}

fn dialog_open(rt: &Runtime<Teams>) -> bool {
    rt.find("new-emoji-dialog").is_some()
}

#[test]
fn the_new_custom_emoji_dialog_closes_by_its_own_close_never_a_layers() {
    let mut rt = review();
    let open = |rt: &mut Runtime<Teams>| {
        let path = picture("cat.png");
        rt.update(move |s, _| {
            // The composer's emoji picker, a layer, open under it.
            s.open_reaction_picker(Pane::Main, PickerFor::Composer, "composer-emoji".to_owned());
            s.on_emoji_picture_picked(Ok(Some(path.clone())));
        });
        settle(rt);
        assert!(dialog_open(rt), "the dialog");
        assert!(find_label(rt, "dialog", "New custom emoji").is_some(), "by its role and title");
    };

    open(&mut rt);
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(!dialog_open(&rt) && rt.state.ui.reacts.new_emoji.is_none(), "Escape");
    assert!(rt.state.ui.layers.is_open(Layer::ReactionPicker), "the layer under it stays");

    open(&mut rt);
    tap_label(&mut rt, "button", "Close");
    settle(&mut rt);
    assert!(!dialog_open(&rt), "its Close");
    assert!(rt.state.ui.layers.is_open(Layer::ReactionPicker));

    open(&mut rt);
    press_off(&mut rt);
    assert!(!dialog_open(&rt), "a press off it");

    open(&mut rt);
    tap(&mut rt, "new-emoji-cancel");
    settle(&mut rt);
    assert!(!dialog_open(&rt), "Cancel");

    // On its way: none of them closes it.
    open(&mut rt);
    rt.update(|s, _| {
        if let Some(n) = s.ui.reacts.new_emoji.as_mut() {
            n.busy = true;
        }
    });
    settle(&mut rt);
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    tap_label(&mut rt, "button", "Close");
    settle(&mut rt);
    press_off(&mut rt);
    assert!(dialog_open(&rt) && rt.state.ui.reacts.new_emoji.as_ref().is_some_and(|n| n.busy), "kept while it goes");
}

/// A secondary press on the element keyed `key`, and the frames after it.
fn right_click(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

#[test]
fn a_text_fields_menu_closes_on_escape_and_a_press_off_it() {
    let mut rt = testing::runtime_with_field_menu(review_state());
    settle(&mut rt);
    typed(&mut rt, "hello");
    right_click(&mut rt, "composer-input");
    assert!(rt.find("field-menu").is_some(), "the menu");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("field-menu").is_none() && rt.state.ui.menus.field_menu.is_none(), "Escape");
    right_click(&mut rt, "composer-input");
    assert!(rt.find("field-menu").is_some());
    press_off(&mut rt);
    assert!(rt.find("field-menu").is_none() && rt.state.ui.menus.field_menu.is_none(), "a press off it");
    assert_eq!(text(&rt), "hello", "nothing else");
}
