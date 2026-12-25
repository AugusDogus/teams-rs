//! Calls' parity with the GPUI app, over the stand-in dialer that connects
//! to nothing (`call::link::FakeDialer`): a wheel's notch zooms the shared
//! screen (and the lightbox) 1.2 times; the pre-join microphone and
//! camera previews restart apart; the bar's menus hang from the GPUI
//! app's points along their pills; the Calls page lists the devices as it
//! shows; "Choose a picture…" asks the file picker; a notice shows over
//! the call; a ringing card is over the layers; a dialled-in caller has a
//! phone for a face; the background's model stops on the way out. And
//! the camera chosen for the last call is the one an answered call uses
//! (`m12_calls`' devices test).

use std::sync::Arc;

use rune::{Runtime, WheelEvent};
use teams_model::call::Background;
use teams_rune::call::DevicePicker;
use teams_rune::call::link::{Asked, FakeDialer, Participant};
use teams_rune::testing::calls;
use teams_rune::testing::{self, element, keys, settle, tap};
use teams_rune::{Layer, PreferredDevice, SettingsPage, Teams};

fn shown(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// One Linux mouse notch at (x, y).
fn notch(rt: &mut Runtime<Teams>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.wheel_event(WheelEvent::new(0.0, 120.0).at(x, y).notch(true).ticks(Some(1.0)));
    settle(rt);
}

#[test]
fn a_wheels_notch_zooms_the_shared_screen_and_the_lightbox_a_fifth() {
    let (mut s, call) = calls::call_of(3);
    calls::share_from(&mut s, &call);
    let mut rt = shown(s);
    let (x, y) = rt.find("share-stage").expect("the shared screen");
    notch(&mut rt, x, y);
    let zoom = rt.state.m.read().call.ui.share_view.zoom;
    assert!((zoom - 1.2).abs() < 1e-3, "one notch zooms a fifth: {zoom}");

    let mut rt = shown(testing::lightbox());
    let (x, y) = rt.find("lightbox-img").expect("the picture");
    notch(&mut rt, x, y);
    let zoom = rt.state.ui.layers.lightbox.as_ref().map(|l| l.view.zoom).unwrap_or_default();
    assert!((zoom - 1.2).abs() < 1e-3, "{zoom}");
}

fn opened(d: &FakeDialer) -> (usize, usize) {
    (d.mic_previews.lock().map(|p| p.len()).unwrap_or(0), d.camera_previews.lock().map(|p| p.len()).unwrap_or(0))
}

#[test]
fn the_prejoin_microphone_and_camera_previews_restart_apart() {
    let (s, dialer) = calls::prejoin();
    let mut rt = shown(s);
    assert_eq!(opened(&dialer), (0, 0), "both off: nothing opened");
    tap(&mut rt, "prejoin-camera");
    assert_eq!(opened(&dialer), (0, 1));
    let camera = dialer.camera_previews.lock().ok().and_then(|p| p.first().cloned()).expect("the camera's preview");
    tap(&mut rt, "prejoin-mic");
    assert_eq!(opened(&dialer), (1, 1), "the microphone's switch leaves the camera as it is");
    rt.update(|s, _| s.prejoin_pick(DevicePicker::Mic, Some("fx-headset-mic".into())));
    assert_eq!(opened(&dialer), (2, 1), "nor does its device");
    assert!(Arc::strong_count(&camera) > 2, "the first camera preview still runs");
    let mic = dialer.mic_previews.lock().ok().and_then(|p| p.last().and_then(|p| p.device.clone()));
    assert_eq!(mic.as_deref(), Some("fx-headset-mic"));
    rt.update(|s, _| s.prejoin_pick(DevicePicker::Camera, Some("0".into())));
    assert_eq!(opened(&dialer), (2, 2), "the camera's device reopens the camera alone");
    assert!(Arc::strong_count(&camera) <= 2, "the first camera preview was let go before the next opened");
    tap(&mut rt, "prejoin-camera");
    assert!(rt.state.m.read().call.prejoin.as_ref().is_some_and(|p| p.preview.is_none() && p.video.is_none() && p.mic_preview.is_some()), "the camera off, the microphone on");
}

/// The rect of the element keyed `key`.
fn rect(rt: &Runtime<Teams>, key: &str) -> [f32; 4] {
    element(rt, key).rect
}

#[test]
fn the_bars_menus_hang_over_their_pills_where_the_gpui_app_puts_them() {
    let (s, _) = calls::call_of(3);
    let mut rt = shown(s);
    let mic = rect(&rt, "call-mic-pill");
    let share = rect(&rt, "call-share-pill");
    // The camera's menu with its preview shown hangs from over the
    // camera's button, as the GPUI app's did the preview alone.
    for (kind, preview, key, x0, from) in
        [("devices", false, "call-devices", 0.0, mic), ("camera", false, "call-camera-menu", 76.0, mic), ("camera", true, "call-camera-menu", 40.0, mic), ("reactions", false, "call-reactions", -40.0, share)]
    {
        rt.update(move |s, _| {
            s.toggle_call_popover(kind);
            if preview {
                s.toggle_camera_preview();
            }
        });
        settle(&mut rt);
        assert_eq!(rt.find("call-video-panel").is_some(), preview, "{kind}: the preview shown as asked");
        let r = rect(&rt, key);
        assert!((r[0] - (from[0] + x0)).abs() < 1.0, "{kind} (preview {preview}): from {} along its pill, at {} (pill {})", x0, r[0], from[0]);
        assert!((r[1] + r[3] - (from[1] - 8.0)).abs() < 1.0, "{kind} (preview {preview}): 8 points over its pill");
        rt.update(|s, _| s.close_call_popover());
        settle(&mut rt);
    }
}

#[test]
fn the_calls_page_lists_the_devices_as_it_shows_marking_one_away() {
    let (mut s, _) = calls::calling(2);
    s.m.write().prefs.mic_device = Some(PreferredDevice { id: "fx-old-mic".into(), name: "Fixture Old Microphone".into() });
    s.open_settings_at(SettingsPage::Calls);
    let rt = shown(s);
    assert_eq!(rt.state.m.read().call.device_select, None, "no list open");
    let path = element(&rt, "mic-select-trigger").path;
    let shown: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&path)).filter_map(|e| e.text).collect();
    assert!(shown.iter().any(|t| t == "Fixture Old Microphone (not connected)"), "the closed picker says it is away: {shown:?}");
}

#[test]
fn choose_a_picture_asks_the_file_picker_and_takes_the_one_picked() {
    let (s, call) = calls::call_of(2);
    let mut rt = shown(s);
    rt.update(|s, _| s.toggle_call_popover("camera"));
    settle(&mut rt);
    tap(&mut rt, "call-video-bg-pick");
    assert!(rt.file_dialog().is_some(), "the desktop's file picker");
    let picture = std::path::PathBuf::from("/fixture/pictures/beach.png");
    rt.resolve_file_dialog(Some(picture.clone())).unwrap_or_else(|e| panic!("{e:?}"));
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Image(picture.clone()));
    assert!(call.asked().contains(&Asked::Background(Background::Image(picture))), "the call's camera told");
    // The menu stays open, and its list names it by its file.
    assert_eq!(rt.state.call_popover(), Some("camera"), "the menu stays open across the pick");
    let names: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(names.iter().any(|n| n == "beach.png"), "{names:?}");
    // A pick cancelled changes nothing.
    tap(&mut rt, "call-video-bg-pick");
    rt.resolve_file_dialog(None).unwrap_or_else(|e| panic!("{e:?}"));
    settle(&mut rt);
    assert!(matches!(rt.state.m.read().prefs.camera_background, Background::Image(_)));
}

#[test]
fn a_notice_raised_in_a_call_shows_over_its_surface() {
    let (s, _) = calls::call_of(2);
    let mut rt = shown(s);
    rt.update(|s, _| s.notify("Fixture notice in a call"));
    settle(&mut rt);
    let notice = rt.find("notice").expect("the notice");
    let surface = rt.elements().into_iter().position(|e| e.key.as_deref() == Some("call-surface")).unwrap_or(usize::MAX);
    let drawn = rt.elements().into_iter().position(|e| e.key.as_deref() == Some("notice")).unwrap_or(0);
    assert!(drawn > surface, "drawn after the surface, over it");
    assert!(!element(&rt, "notice").inert, "it can be closed");
    assert_eq!(keys(&rt, "notice-text").len(), 1, "one notice");
    let bar = rect(&rt, "call-bar");
    assert!(notice.1 < bar[1], "over the bar");
    tap(&mut rt, "notice-close");
    assert!(rt.state.notice_text().is_none());
}

#[test]
fn a_ringing_call_is_answered_over_a_dialog() {
    let (mut s, call) = calls::ringing();
    s.open_new_event();
    let mut rt = shown(s);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::NewEventForm), "a dialog open");
    let accept = rt.elements().into_iter().position(|e| e.key.as_deref() == Some("incoming-accept"));
    let dialog = rt.elements().into_iter().position(|e| e.key.as_deref() == Some("new-event"));
    assert!(accept > dialog, "the card is over the dialog");
    assert!(!element(&rt, "incoming-accept").inert);
    tap(&mut rt, "incoming-accept");
    settle(&mut rt);
    assert!(call.asked().contains(&Asked::Accept), "answered");
}

#[test]
fn someone_who_dialled_in_has_a_phone_for_a_face() {
    let (mut s, call) = calls::call_of(2);
    call.with(|c| c.roster.push(Participant { id: "4:+18005550100".into(), name: "+1 800 555 0100".into(), active: true, video_slot: None, share_source: None, dominant: false, muted: false }));
    s.tick_call();
    let mut rt = shown(s);
    let tile = element(&rt, "call-tile-4:+18005550100").path;
    let inside: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&tile)).collect();
    assert!(inside.iter().all(|e| e.text.as_deref() != Some("+8") && e.text.as_deref() != Some("+1")), "no initials of a number");
    let face = inside.iter().find(|e| e.role == "image").expect("a face");
    assert_eq!(face.label.as_deref(), Some("+1 800 555 0100"));
    // The people panel draws it so too.
    rt.update(|s, _| s.toggle_call_side(teams_rune::call::controls::CallSide::People));
    settle(&mut rt);
    let row = element(&rt, "call-person-4:+18005550100").path;
    assert!(rt.elements().into_iter().filter(|e| e.path.starts_with(&row)).any(|e| e.role == "image" && e.label.as_deref() == Some("+1 800 555 0100")));
}

#[cfg(feature = "calls")]
#[test]
fn the_backgrounds_model_stops_on_the_way_out_with_none_running() {
    // Nothing was warmed here: it returns at once, twice over.
    teams_rune::call::live::stop_matting();
    teams_rune::call::live::stop_matting();
}

#[test]
fn the_react_pickers_faces_are_wanted_as_it_opens_and_play_once_their_strips_are_in() {
    use teams_rune::call::faces::{self, FLOAT_FACE, PICKER_FACE};
    let (s, _) = calls::call_of(2);
    let mut rt = shown(s);
    // Animations play while the window has the focus.
    rt.update(|s, _| s.ui.focused = true);
    rt.update(|s, _| s.toggle_call_popover("reactions"));
    settle(&mut rt);
    // Each reaction's two strips asked for once (offline nothing goes out).
    for size in [PICKER_FACE, FLOAT_FACE] {
        assert!(!rt.state.m.write().media.anims.want_strip(&faces::pic("applause", size)), "already wanted at {size}");
    }
    let still = element(&rt, "call-react-applause");
    assert!(rt.elements().iter().any(|e| e.path.starts_with(&still.path) && e.role == "image" && e.label.as_deref() == Some("applause")),
        "applause has a still image before its strip arrives");
    // Its 50 pixel strip in: the picker's face plays it.
    rt.update(|s, _| {
        s.m.write().media.strip_fetched(&faces::pic("applause", PICKER_FACE), Ok(testing::art::emoji_strip(50, 8)));
        s.m.read().media.wait_decoding();
        s.take_decoded_pictures();
    });
    settle(&mut rt);
    assert!(rt.state.m.read().media.animation(&faces::pic("applause", PICKER_FACE)).is_some(), "its frames are in");
    let path = element(&rt, "call-react-applause").path;
    let face = rt.elements().into_iter().find(|e| e.path.starts_with(&path) && e.role == "image" && e.label.as_deref() == Some("applause"));
    assert!(face.is_some_and(|f| (f.rect[2] - PICKER_FACE).abs() < 0.5), "drawn from its strip, {PICKER_FACE} points");
    assert_eq!(element(&rt, "call-react-applause").rect, still.rect, "in the same cell");
    let first = rt.state.m.read().media.anims.frame(&faces::pic("applause", PICKER_FACE));
    for _ in 0..12 {
        rt.frame(1.0 / 60.0);
    }
    assert_ne!(rt.state.m.read().media.anims.frame(&faces::pic("applause", PICKER_FACE)), first, "it plays while the picker shows");
    // Sent: the float's face is the 100 pixel strip's, still until it is in.
    tap(&mut rt, "call-react-applause");
    settle(&mut rt);
    assert!(rt.find("call-reaction-float").is_some());
    assert!(rt.state.m.read().media.animation(&faces::pic("applause", FLOAT_FACE)).is_none());
}

/// The fills drawn inside the element keyed `key`.
fn paint(rt: &Runtime<Teams>, key: &str) -> Vec<[f32; 4]> {
    let [x, y, w, h] = element(rt, key).rect;
    let inside = |r: [f32; 4]| r[0] >= x - 0.5 && r[1] >= y - 0.5 && r[0] + r[2] <= x + w + 0.5 && r[1] + r[3] <= y + h + 0.5;
    crate::window_paint(rt).filter(|i| inside(i.rect)).map(|i| i.fill).collect()
}

/// What `key` draws at rest, under the pointer, then held down (let go
/// off it after, so nothing it does is done).
fn touched(rt: &mut Runtime<Teams>, key: &str) -> [Vec<[f32; 4]>; 3] {
    let rest = paint(rt, key);
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    settle(rt);
    let hovered = paint(rt, key);
    rt.pointer_down(x, y);
    settle(rt);
    let pressed = paint(rt, key);
    rt.pointer_move(2.0, 2.0);
    rt.pointer_up(2.0, 2.0);
    settle(rt);
    [rest, hovered, pressed]
}

fn shows_hover(rt: &mut Runtime<Teams>, key: &str) {
    let [rest, hovered, _] = touched(rt, key);
    assert_ne!(hovered, rest, "{key} answers the pointer");
}

fn shows_press(rt: &mut Runtime<Teams>, key: &str) {
    let [_, hovered, pressed] = touched(rt, key);
    assert_ne!(pressed, hovered, "{key} dims while held");
}

#[test]
fn the_calls_filled_buttons_answer_the_pointer_and_the_press() {
    // Ringing: Accept and Decline fade under the pointer, more held.
    let (s, call) = calls::ringing();
    let mut rt = shown(s);
    for key in ["incoming-accept", "incoming-decline"] {
        shows_hover(&mut rt, key);
        shows_press(&mut rt, key);
    }
    assert!(rt.state.m.read().call.incoming.is_some() && call.asked().is_empty(), "let go off them: nothing answered");

    // In a call: Leave, a lit button (React with its menu open), the
    // people switch lit, a reaction's face held (Add people, a direct
    // call's, below).
    let (s, _) = calls::call_of(2);
    let mut rt = shown(s);
    shows_hover(&mut rt, "call-leave");
    rt.update(|s, _| s.toggle_call_side(teams_rune::call::controls::CallSide::People));
    settle(&mut rt);
    shows_hover(&mut rt, "call-people-count");
    rt.update(|s, _| s.toggle_call_popover("reactions"));
    settle(&mut rt);
    shows_hover(&mut rt, "call-react");
    shows_press(&mut rt, "call-react-applause");
    assert!(rt.state.m.read().call.call.is_some(), "still in the call");
    // The camera preview's switch, in the camera's menu.
    rt.update(|s, _| {
        s.toggle_call_popover("camera");
        s.toggle_camera_preview();
    });
    settle(&mut rt);
    shows_hover(&mut rt, "call-video-switch");

    // Pre-join: the switches (rune-kit's, which light under the pointer)
    // and Join now.
    let (s, _) = calls::prejoin();
    let mut rt = shown(s);
    for key in ["prejoin-mic", "prejoin-camera"] {
        shows_hover(&mut rt, key);
    }
    shows_hover(&mut rt, "prejoin-join");
    assert!(rt.state.m.read().call.prejoin.is_some(), "not joined");
}

#[cfg(feature = "calls")]
#[test]
fn a_recordings_buttons_dim_while_held() {
    use teams_rune::rec_scenes::{RECORDING_MSG, notes_with_media};
    let mut rt = shown(notes_with_media());
    for part in ["rec-recap-", "rec-chip-"] {
        shows_press(&mut rt, &format!("{part}{RECORDING_MSG}"));
    }
    assert_eq!(rt.state.ui.layers.top(), None, "let go off them: no recap");
    let mut rt = shown(teams_rune::rec_scenes::recap());
    shows_press(&mut rt, "recap-play");
    let (s, _clock) = teams_rune::rec_scenes::recording_at(std::time::Duration::from_secs(5));
    let mut rt = shown(s);
    for key in ["rec-back", "rec-transcribe"] {
        shows_press(&mut rt, key);
    }
    assert!(rt.state.ui.recordings.open.is_some(), "still open");
}

/// In a direct call with Sloane, connected.
#[test]
fn add_people_opens_the_call_picker_only_in_a_direct_call() {
    let mut rt = shown(calls::direct_call_people());
    tap(&mut rt, "call-add-people");
    settle(&mut rt);
    assert_eq!(rt.state.ui.palette.mode, teams_rune::SearchMode::AddToCall);

    let (mut meeting, _) = calls::call_of(2);
    meeting.toggle_call_side(teams_rune::call::controls::CallSide::People);
    assert!(shown(meeting).find("call-add-people").is_none());
}

/// The call shown, as whoever is adding someone to it holds it.
fn this_call(s: &Teams) -> std::sync::Weak<dyn teams_rune::call::link::CallLink> {
    Arc::downgrade(&s.m.read().call.call.as_ref().expect("a call").link)
}

#[test]
fn adding_someone_says_so_then_clears_or_says_why_not() {
    let mut rt = shown(calls::direct_call_people());
    shows_press(&mut rt, "call-add-people");
    let adding = "Adding Maeve Kerr to the call…";
    rt.update(|s, _| {
        s.notify(adding);
        let call = this_call(s);
        s.added_to_call(&call, "8:orgid:fx-ada".into(), "Maeve Kerr", adding, Ok("19:fx-group@thread.v2".into()));
    });
    assert_eq!(rt.state.notice_text(), None, "added: the notice goes");
    assert_eq!(rt.state.m.read().call.call.as_ref().and_then(|c| c.chat_direct.clone()).as_deref(), Some("19:fx-group@thread.v2"));
    rt.update(|s, _| {
        s.notify(adding);
        let call = this_call(s);
        s.added_to_call(&call, "8:orgid:fx-ada".into(), "Maeve Kerr", adding, Err(anyhow::anyhow!("the service said 403")));
    });
    assert_eq!(rt.state.notice_text(), Some("Couldn't add Maeve Kerr: the service said 403"));
    // A refusal keeps the gate's words.
    rt.update(|s, _| {
        s.notify("held");
        let call = this_call(s);
        s.added_to_call(&call, "8:orgid:fx-ada".into(), "Maeve Kerr", adding, Err(anyhow::Error::new(teams_core::api::Refused { what: "adding someone", conv: None, canary: false })));
    });
    assert_eq!(rt.state.notice_text(), Some("held"));
}

#[test]
fn the_whole_share_stage_takes_the_double_click_the_drag_and_the_grab_cursor() {
    let (mut s, call) = calls::call_of(4);
    calls::share_from(&mut s, &call);
    let mut rt = shown(s);
    let stage = element(&rt, "share-stage").rect;
    let picture = element(&rt, "share-picture").rect;
    // A point on a letterbox bar: beside the picture, or over it.
    let (x, y) = if picture[0] - stage[0] > 4.0 {
        (stage[0] + (picture[0] - stage[0]) / 2.0, stage[1] + stage[3] / 2.0)
    } else {
        assert!(picture[1] - stage[1] > 4.0, "letterboxed: {picture:?} in {stage:?}");
        (stage[0] + stage[2] / 2.0, stage[1] + (picture[1] - stage[1]) / 2.0)
    };
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    let view = rt.state.m.read().call.ui.share_view;
    assert!(view.zoomed(), "a double click on the bar zooms");
    assert!((view.zoom - 2.0).abs() < 1e-3, "{}", view.zoom);
    assert_eq!(rt.cursor(), rune::Cursor::Grab, "the grab cursor over the stage");
    // A drag from where the bar was pans it.
    let before = view.pan;
    rt.pointer_down(x, y);
    for step in 1..=5 {
        rt.pointer_move(x + 8.0 * step as f32, y);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + 40.0, y);
    settle(&mut rt);
    let after = rt.state.m.read().call.ui.share_view.pan;
    assert!(after.0 > before.0, "panned right: {before:?} to {after:?}");
    // A double click again: back to the fit.
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert!(!rt.state.m.read().call.ui.share_view.zoomed(), "fitted again");
}

#[test]
fn the_calls_open_chat_follows_it_onto_the_group() {
    let mut s = calls::direct_call_people();
    s.toggle_call_side(teams_rune::call::controls::CallSide::Chat);
    assert!(s.open_id(teams_rune::Pane::Meeting).is_some());
    let call = this_call(&s);
    s.added_to_call(&call, "8:orgid:fx-ada".into(), "Maeve Kerr", "", Ok("19:fx-group@thread.v2".into()));
    assert_eq!(s.open_id(teams_rune::Pane::Meeting).as_deref(), Some("19:fx-group@thread.v2"));
}
