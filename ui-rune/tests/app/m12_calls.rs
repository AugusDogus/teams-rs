//! Calls in the main window, over a stand-in that connects to nothing
//! (`call::link::FakeDialer`, `FakeCall`): the gate (an observer and an
//! offline window join nothing), the pre-join screen, the stage's tiles
//! laid out as the GPUI app's for 1 to 9 people, a shared screen, the
//! controls and their shortcuts, the side panel and its edge, a call
//! ringing and its repeat, a call ended from the other side, and video
//! from a synthetic source on the tiles' surfaces.

use rune::{Key, Mods, Runtime};
use teams_model::call::{Background, TileLayout};
use teams_rune::call::controls::CallSide;
use teams_rune::call::link::{Asked, BackgroundStatus, CallStatus, JoinTarget};
use teams_rune::call::{CallSound, DevicePicker};
use teams_rune::testing::calls::{self, MEETING_URL};
use teams_rune::testing::{self, element, fixtures, keys, settle, tap};
use teams_rune::{Held, Pane, Teams};

const CTRL_SHIFT: Mods = Mods { shift: true, ..super::PRIMARY };

fn shown(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

/// Frames until the clock reads `t`.
fn run_to(rt: &mut Runtime<Teams>, t: f64) {
    while rt.state.ui.clock.now() < t {
        rt.frame(1.0 / 60.0);
    }
}

/// Frames for `secs` seconds of the clock, 60 a second.
fn run_for(rt: &mut Runtime<Teams>, secs: f64) {
    for _ in 0..(secs * 60.0).round() as usize {
        rt.frame(1.0 / 60.0);
    }
}

fn tiles(rt: &Runtime<Teams>) -> Vec<testing_rect::Tile> {
    keys(rt, "call-tile-").into_iter().filter(|k| !k.contains("-video-") && !k.contains("-ring-") && !k.contains("-muted-")).map(|k| testing_rect::Tile { rect: element(rt, &k).rect, key: k }).collect()
}

mod testing_rect {
    pub struct Tile {
        pub key: String,
        pub rect: [f32; 4],
    }
}

#[test]
fn an_offline_window_and_an_observer_show_join_and_join_nothing() {
    // Offline, with no way to join: the notice, no pre-join screen.
    let mut s = fixtures();
    s.start_call(MEETING_URL, None);
    assert!(s.m.read().call.prejoin.is_none());
    assert_eq!(s.notice_text(), Some(Held::Offline.notice("Joining a meeting").as_str()));
    // An observer beside teams-client, a stand-in dialer in place: the
    // gate holds before anything reaches it, so no preview or join starts.
    let (with_dialer, dialer) = calls::calling(3);
    let (mut s, _runtime) = testing::as_observer(with_dialer);
    s.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    s.start_direct_call("fx-mira", None);
    assert!(s.m.read().call.prejoin.is_none() && s.m.read().call.call.is_none());
    assert_eq!(s.notice_text(), Some(Held::Observer.notice("Calling someone").as_str()));
    assert!(dialer.previews().is_empty(), "no microphone or camera was opened");
    assert!(dialer.calls().is_empty(), "nothing was joined");
    // A ring in an observer's window (as a test can put one there) neither
    // rings nor is answered.
    let ring = teams_rune::call::link::FakeCall::new(CallStatus::Ringing, Vec::new(), None);
    s.on_incoming_call("8:orgid:fx-mira".into(), "Sloane Avery".into(), false, ring.clone());
    s.accept_incoming();
    assert!(s.m.read().call.incoming.is_none() && s.m.read().call.call.is_none());
    assert!(ring.asked().is_empty());
}

#[test]
fn joining_during_a_call_says_why_nothing_opens() {
    let (mut s, _call) = calls::call_of(2);
    s.start_call(MEETING_URL, None);
    assert!(s.m.read().call.prejoin.is_none());
    assert!(s.notice_text().is_some_and(|notice| notice.contains("already in a call")), "{:?}", s.notice_text());
}

#[test]
fn the_prejoin_screen_chooses_devices_and_joins_with_them() {
    let (s, dialer) = calls::prejoin();
    let mut rt = shown(s);
    assert_eq!(element(&rt, "prejoin-title").text.as_deref(), Some("Stand-up"));
    assert!(!rt.state.m.read().call.prejoin.as_ref().is_some_and(|p| p.mic_on), "the microphone starts off, as the GPUI app's");
    tap(&mut rt, "prejoin-mic");
    assert!(rt.state.m.read().call.prejoin.as_ref().is_some_and(|p| p.mic_on));
    assert_eq!(dialer.mic_previews.lock().map(|p| p.len()).unwrap_or(0), 1, "the microphone's preview starts for the switch");
    assert!(dialer.camera_previews.lock().map(|p| p.is_empty()).unwrap_or(false), "the camera, off, stays closed");
    // A row's list: open, pick, closed.
    tap(&mut rt, "prejoin-dev-Microphone-trigger");
    settle(&mut rt);
    assert!(rt.find("prejoin-dev-Microphone-listbox").is_some());
    testing::tap_label(&mut rt, "option", "Studio Headset");
    settle(&mut rt);
    assert!(rt.find("prejoin-dev-Microphone-listbox").is_none());
    assert_eq!(rt.state.m.read().call.prejoin.as_ref().and_then(|p| p.mic_device.as_deref()), Some("fx-headset-mic"));
    // The camera on: its preview's picture is pumped into a surface.
    tap(&mut rt, "prejoin-camera");
    assert!(rt.state.m.read().call.prejoin.as_ref().is_some_and(|p| p.camera_on && p.video.is_some()));
    // Escape closes an open list first, the screen next.
    tap(&mut rt, "prejoin-dev-Speaker-trigger");
    settle(&mut rt);
    assert!(rt.find("prejoin-dev-Speaker-listbox").is_some());
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("prejoin-dev-Speaker-listbox").is_none() && rt.find("prejoin-card").is_some(), "the list closed, the screen stays");
    // Enter joins with what was chosen.
    testing::press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    let choices = dialer.choices();
    assert_eq!(choices.len(), 1);
    let (target, choice) = &choices[0];
    assert_eq!(target, &JoinTarget::Link(MEETING_URL.to_owned()));
    assert_eq!((choice.muted, choice.mic.as_deref(), choice.camera.is_some()), (false, Some("fx-headset-mic"), true));
    assert!(rt.find("call-surface").is_some() && rt.find("prejoin-card").is_none());
    assert_eq!(element(&rt, "call-clock").text.as_deref(), Some("Connecting"));
    assert!(rt.find("call-connecting").is_some());
    // Every preview was let go before the join (the camera free for the
    // call to open), its picture's pump with it.
    assert_eq!(dialer.held_at_join.lock().map(|h| h.clone()).unwrap_or_default(), vec![0]);
}

#[test]
fn prejoin_picker_typeahead_selects_without_joining_in_a_narrow_window() {
    let (s, dialer) = calls::prejoin();
    let mut rt = testing::runtime_sized(s, (432.0, 640.0));
    settle(&mut rt);
    let key = "prejoin-dev-Microphone-trigger";
    let [x, _, w, _] = element(&rt, key).rect;
    assert!(x > 0.0 && x + w <= 432.0);
    let [_, y, _, h] = element(&rt, "prejoin-body").rect;
    let [_, top, _, height] = element(&rt, "prejoin-dev-Recording-trigger").rect;
    assert!(top + height <= y + h, "the footer clips the last picker");
    rt.update(move |_, tx| tx.focus(key, true));
    settle(&mut rt);
    testing::press(&mut rt, Key::Down, Mods::default());
    settle(&mut rt);
    assert!(rt.find("prejoin-dev-Microphone-listbox").is_some());
    testing::press(&mut rt, Key::Text("stu".into()), Mods::default());
    testing::press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(dialer.choices().is_empty());
    assert_eq!(rt.state.m.read().call.prejoin.as_ref().and_then(|p| p.mic_device.as_deref()), Some("fx-headset-mic"));
    assert!(rt.find("prejoin-dev-Microphone-listbox").is_none());
    assert!(element(&rt, key).focused, "focus after selection: {:?}", rt.elements().iter().find(|e| e.focused).map(|e| &e.path));
    rt.repeat_key(rune::KeyEvent { key: Key::Enter, mods: Mods::default() });
    settle(&mut rt);
    assert!(dialer.choices().is_empty(), "holding Enter after selection cannot join");
}

#[test]
fn opening_a_long_device_list_reveals_the_current_choice() {
    let (mut s, _) = calls::prejoin();
    {
        let mut m = s.m.write();
        let pre = m.call.prejoin.as_mut().expect("prejoin fixture");
        pre.devices.inputs = (0..24).map(|i| teams_rune::call::link::Device {
            id: format!("fx-input-{i}"),
            name: format!("Microphone {i}"),
        }).collect();
        pre.mic_device = Some("fx-input-23".into());
    }
    let mut rt = testing::runtime_sized(s, (432.0, 640.0));
    settle(&mut rt);
    tap(&mut rt, "prejoin-dev-Microphone-trigger");
    settle(&mut rt);
    let [_, y, _, h] = element(&rt, "prejoin-dev-Microphone-listbox").rect;
    let [_, top, _, height] = element(&rt, "prejoin-dev-Microphone-option-24").rect;
    assert!(y >= 0.0 && y + h <= 640.0 && top >= y && top + height <= y + h, "option {top}+{height} in popup {y}+{h}");
}

#[test]
fn tab_on_the_prejoin_screen_walks_its_switches_and_selects_never_its_buttons() {
    // Enter joins from anywhere on the screen, so a Cancel or Close that
    // took the keyboard would turn Enter on it into a join.
    let (s, dialer) = calls::prejoin();
    let mut rt = shown(s);
    let card = element(&rt, "prejoin-card").path;
    let buttons = |rt: &Runtime<Teams>| rt.elements().into_iter().filter(|e| e.path.starts_with(&card) && matches!(e.key.as_deref(), Some("prejoin-cancel" | "prejoin-join" | "close"))).collect::<Vec<_>>();
    assert_eq!(buttons(&rt).len(), 3, "Cancel, Join now and Close");
    assert!(buttons(&rt).iter().all(|b| !b.focusable), "none in the Tab order");
    let mut reached = Vec::new();
    for _ in 0..12 {
        testing::press(&mut rt, Key::Tab, Mods::default());
        reached.extend(rt.elements().into_iter().filter(|e| e.focused).map(|e| e.path));
    }
    assert!(!reached.is_empty() && reached.iter().all(|p| p.starts_with(&card)), "Tab stays on the screen: {reached:?}");
    let keys: Vec<String> = buttons(&rt).into_iter().map(|b| b.path).collect();
    assert!(reached.iter().all(|p| !keys.iter().any(|k| p.starts_with(k.as_str()))), "never a button: {reached:?}");
    assert!(dialer.calls().is_empty(), "nothing joined");
}

#[test]
fn tiles_are_laid_out_as_the_gpui_apps_for_one_to_nine_people() {
    for n in 1..=9 {
        let (s, _) = calls::call_of(n);
        let rt = shown(s);
        let tiles = tiles(&rt);
        assert_eq!(tiles.len(), n, "{n} people, {n} tiles: {:?}", tiles.iter().map(|t| &t.key).collect::<Vec<_>>());
        let layout = TileLayout::new(n, false, None);
        for t in &tiles {
            assert!((t.rect[2] - layout.w).abs() < 0.5 && (t.rect[3] - layout.h()).abs() < 0.5, "{n}: a tile {:?} is the layout's {}x{}", t.rect, layout.w, layout.h());
        }
        // Rows of the layout's columns, top first, each row centred on the
        // stage.
        let mut ys: Vec<f32> = tiles.iter().map(|t| t.rect[1]).collect();
        ys.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        let per_row: Vec<usize> = ys.iter().map(|y| tiles.iter().filter(|t| (t.rect[1] - y).abs() < 0.5).count()).collect();
        assert_eq!(per_row, layout.rows(n), "{n} people");
        let stage = element(&rt, "call-stage").rect;
        let centre = stage[0] + stage[2] / 2.0;
        let last: Vec<&testing_rect::Tile> = tiles.iter().filter(|t| (t.rect[1] - ys[ys.len() - 1]).abs() < 0.5).collect();
        let (left, right) = (last[0].rect[0], last[last.len() - 1].rect[0] + layout.w);
        assert!(((left + right) / 2.0 - centre).abs() < 1.0, "{n}: the last row is centred");
    }
    // Us first, then the others; muted marks on those muted.
    let (s, _) = calls::call_of(4);
    let rt = shown(s);
    assert_eq!(tiles(&rt)[0].key, "call-tile-8:orgid:fx-me");
    assert!(rt.find("call-tile-muted-8:orgid:fx-lena").is_some() && rt.find("call-tile-muted-8:orgid:fx-mira").is_none());
}

#[test]
fn a_shared_screen_takes_the_stage_letterboxed_and_the_tiles_go_to_a_strip() {
    let (mut s, call) = calls::call_of(4);
    calls::share_from(&mut s, &call);
    let mut rt = shown(s);
    let stage = element(&rt, "share-stage").rect;
    let picture = element(&rt, "share-picture").rect;
    // 16:9 in the stage, as wide or as tall as it, centred.
    assert!((picture[2] / picture[3] - 16.0 / 9.0).abs() < 0.01, "{picture:?}");
    assert!(((picture[2] - stage[2]).abs() < 0.5) || ((picture[3] - stage[3]).abs() < 0.5), "fitted: {picture:?} in {stage:?}");
    assert!((picture[0] + picture[2] / 2.0 - (stage[0] + stage[2] / 2.0)).abs() < 1.0);
    assert_eq!(element(&rt, "share-sharer-text").text.as_deref(), Some("Sloane Avery is sharing"));
    let strip = TileLayout::new(4, true, None);
    for t in tiles(&rt) {
        assert!((t.rect[2] - strip.w).abs() < 0.5, "a strip tile {:?}", t.rect);
    }
    // The wheel over it zooms the share (not the tiles' column under it),
    // and the picture grows about the pointer.
    let (x, y) = (stage[0] + stage[2] / 2.0, stage[1] + stage[3] / 2.0);
    rt.pointer_move(x, y);
    rt.wheel_event(rune::WheelEvent::new(0.0, 100.0).at(x, y));
    settle(&mut rt);
    let view = rt.state.m.read().call.ui.share_view;
    assert!(view.zoomed(), "zoomed");
    let zoomed = element(&rt, "share-picture").rect;
    assert!(zoomed[2] > picture[2] && (zoomed[0] + zoomed[2] / 2.0 - x).abs() < 1.0, "grown about the pointer: {zoomed:?}");
}

#[test]
fn the_controls_change_the_call_and_say_so_on_the_bar() {
    let (s, call) = calls::call_of(3);
    let mut rt = shown(s);
    // Joined muted (the pre-join screen's microphone starts off): our
    // tile says so until the microphone's button turns it on.
    assert!(rt.find("call-tile-muted-8:orgid:fx-me").is_some(), "our tile says the microphone is off");
    tap(&mut rt, "call-mic");
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| !c.muted));
    settle(&mut rt);
    assert!(rt.find("call-tile-muted-8:orgid:fx-me").is_none());
    tap(&mut rt, "call-video");
    tap(&mut rt, "call-share");
    settle(&mut rt);
    assert_eq!(call.asked(), vec![Asked::Muted(false), Asked::Camera(Some(teams_model::call::Background::Off)), Asked::Share(true)]);
    // A share whose picker was cancelled: the button gives up two
    // seconds after it was asked for.
    let asked = rt.state.m.read().call.call.as_ref().and_then(|c| c.share_asked).unwrap_or_default();
    call.with(|c| c.sharing = false);
    run_to(&mut rt, asked + 1.8);
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.sharing), "still starting");
    run_to(&mut rt, asked + 2.2);
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| !c.sharing), "given up");
    // Desktop picker open: clicking Share leaves `sharing` false until the
    // source is actually confirmed, then flips active on the next call tick.
    call.with(|c| c.defer_share = true);
    tap(&mut rt, "call-share");
    let picked_at = rt.state.ui.clock.now();
    run_to(&mut rt, picked_at + 0.3);
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| !c.sharing), "picker still open");
    assert!(rt.find("call-share-starting").is_none(), "no premature starting banner while picking");
    call.with(|c| c.sharing = true);
    run_to(&mut rt, picked_at + 0.6);
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.sharing), "active once source chosen");
    tap(&mut rt, "call-share");
    settle(&mut rt);
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| !c.sharing), "stopped cleanly");
    call.with(|c| c.defer_share = false);
    // The microphone's menu: a device picked goes to the call.
    tap(&mut rt, "call-mic-more");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("devices"));
    testing::tap_label(&mut rt, "menuitemradio", "USB Microphone");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), None);
    assert_eq!(call.asked().last(), Some(&Asked::Devices(Some("fx-usb-mic".into()), None)));
    // One menu at a time; a press off it closes it.
    tap(&mut rt, "call-video-more");
    tap(&mut rt, "call-react");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("reactions"));
    tap(&mut rt, "call-react-heart");
    settle(&mut rt);
    assert_eq!(call.asked().last(), Some(&Asked::React("heart".into())));
    assert!(rt.find("call-reaction-float").is_some());
    let until = rt.state.m.read().call.call.as_ref().and_then(|c| c.reaction.as_ref().map(|r| r.1)).unwrap_or_default();
    let sent = until - teams_rune::call::REACTION_SHOWN;
    assert!(rt.state.ui.clock.now() - sent < 1.0, "sent when pressed");
    run_to(&mut rt, until - 0.1);
    assert!(rt.find("call-reaction-float").is_some());
    run_to(&mut rt, until + 0.1);
    assert!(rt.find("call-reaction-float").is_none(), "the reaction floats three seconds");
    tap(&mut rt, "call-mic-more");
    tap(&mut rt, "call-stage");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), None, "a press on the stage closes the menu");
    // Leave: the call is left, the meeting's leaving sound, the surface gone.
    tap(&mut rt, "call-leave");
    settle(&mut rt);
    assert_eq!(call.asked().last(), Some(&Asked::Leave));
    assert!(rt.find("call-surface").is_none());
    assert_eq!(rt.state.m.read().call.sounds.played.last(), Some(&CallSound::MeetingLeave));
}

#[test]
fn the_shortcuts_mute_turn_the_camera_and_hang_up_only_in_a_call() {
    let (s, call) = calls::call_of(2);
    let mut rt = shown(s);
    // Joined with the microphone off, as the pre-join screen starts it.
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.muted));
    testing::press(&mut rt, Key::Command('m'), CTRL_SHIFT);
    testing::press(&mut rt, Key::Command('o'), CTRL_SHIFT);
    testing::press(&mut rt, Key::Command('m'), CTRL_SHIFT);
    assert_eq!(call.asked(), vec![Asked::Muted(false), Asked::Camera(Some(teams_model::call::Background::Off)), Asked::Muted(true)]);
    // Without Shift, Ctrl+M is nobody's here.
    testing::press(&mut rt, Key::Command('m'), Mods { shift: false, ..CTRL_SHIFT });
    assert_eq!(call.asked().len(), 3);
    testing::press(&mut rt, Key::Command('h'), CTRL_SHIFT);
    settle(&mut rt);
    assert_eq!(call.asked().last(), Some(&Asked::Leave));
    assert!(rt.state.m.read().call.call.is_none());
    // With no call, they do nothing.
    testing::press(&mut rt, Key::Command('h'), CTRL_SHIFT);
    assert_eq!(call.asked().len(), 4);
}

#[test]
fn the_side_panel_opens_one_at_a_time_and_its_edge_drags_within_its_limits() {
    let (s, _) = calls::call_of(4);
    let mut rt = shown(s);
    tap(&mut rt, "call-people-count");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().call.ui.side, Some(CallSide::People));
    assert_eq!(element(&rt, "call-people-count-line").text.as_deref(), Some("In this meeting (4)"));
    assert_eq!(keys(&rt, "call-person-").len(), 4);
    let w0 = element(&rt, "call-side-participants").rect[2];
    assert!((w0 - 380.0).abs() < 0.5, "the GPUI app's width at first: {w0}");
    // Its edge is the call shell's inspector grip. Left widens it; past
    // its limit it stops at 640.
    drag(&mut rt, "inspector-grip", -60.0);
    assert!((element(&rt, "call-side-participants").rect[2] - 440.0).abs() < 0.5);
    assert_eq!(rt.state.m.read().prefs.call_panel_w, 440.0, "kept as a setting when the drag ends");
    drag(&mut rt, "inspector-grip", -900.0);
    assert_eq!(rt.state.m.read().call.ui.panel_w, 640.0);
    // The bar runs the window's width under the stage and the panel, as
    // the GPUI app's, so the widest panel leaves its buttons where they
    // were: under the stage alone they ran out over the panel and the
    // window's edge (2026-12-09).
    let (bar, window) = (element(&rt, "call-bar").rect, element(&rt, "call-surface").rect);
    assert_eq!((bar[0], bar[2]), (window[0], window[2]), "the bar spans the window");
    for key in ["call-mic-pill", "call-leave", "call-switches"] {
        let r = element(&rt, key).rect;
        assert!(r[0] >= bar[0] && r[0] + r[2] <= bar[0] + bar[2], "{key} within the bar beside the widest panel: {r:?}");
    }
    let side = element(&rt, "call-side-participants").rect;
    assert!(side[1] + side[3] <= bar[1] + 0.5, "the panel ends where the bar begins: {side:?} over {bar:?}");
    // Right narrows it, stopping at 300 above half of that.
    drag(&mut rt, "inspector-grip", 400.0);
    assert_eq!(rt.state.m.read().call.ui.panel_w, 300.0);
    assert_eq!(rt.state.m.read().call.ui.side, Some(CallSide::People), "still open");
    // A double click on the edge leaves the width as it is: the GPUI
    // app's strip (`resize.rs` `resize_handle`) has only its press.
    let (x, y) = rt.find("inspector-grip").unwrap_or_else(|| panic!("no edge"));
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    settle(&mut rt);
    assert_eq!((rt.state.m.read().call.ui.panel_w, rt.state.m.read().prefs.call_panel_w), (300.0, 300.0), "no reset on a double click");
    assert!((element(&rt, "call-side-participants").rect[2] - 300.0).abs() < 0.5);
    // Dragged far past the narrowest, it stops there and stays open, as
    // the GPUI app's (rune-kit's panes close past half their narrowest:
    // the edge is a strip of ours over the kit's grip), that width kept
    // for the next time.
    drag(&mut rt, "inspector-grip", 300.0);
    assert_eq!(rt.state.m.read().call.ui.side, Some(CallSide::People), "still open");
    assert_eq!(rt.state.m.read().call.ui.panel_w, 300.0);
    assert!((element(&rt, "call-side-participants").rect[2] - 300.0).abs() < 0.5, "as narrow as it goes");
    tap(&mut rt, "call-people-count");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().call.ui.side, None, "its switch closes it");
    tap(&mut rt, "call-people-count");
    settle(&mut rt);
    assert!((element(&rt, "call-side-participants").rect[2] - 300.0).abs() < 0.5, "it opens as wide as it was");
    // The chat's switch takes the people's place; the chat is the
    // meeting's, in the meeting pane, the main pane as it was.
    let main = rt.state.open_id(Pane::Main);
    tap(&mut rt, "call-chat");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().call.ui.side, Some(CallSide::Chat));
    assert_eq!(rt.state.open_id(Pane::Meeting).as_deref(), Some(calls::MEETING_THREAD));
    assert_eq!(rt.state.open_id(Pane::Main), main);
    assert!(rt.state.composer(Pane::Meeting).edit.focused, "its box takes the keyboard");
    tap(&mut rt, "call-chat-close");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().call.ui.side, None);
    // Messages to it from others while closed are counted on its button.
    rt.update(|s, _| {
        s.note_call_chat_push(calls::MEETING_THREAD, "8:orgid:fx-mira");
        s.note_call_chat_push(calls::MEETING_THREAD, "8:orgid:fx-me");
        s.note_call_chat_push("19:elsewhere@thread.v2", "8:orgid:fx-mira");
    });
    settle(&mut rt);
    let badge = element(&rt, "call-chat-unseen");
    assert_eq!(badge.role, "status");
    assert_eq!(badge.label.as_deref(), Some("1"));
    let count = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", badge.path)) && e.key.as_deref() == Some("label")).expect("the badge label");
    assert_eq!(count.text.as_deref(), Some("1"), "one from someone else to the call's chat");
    // Its figure reads on the danger fill (OpenCode's dark one is light).
    let (fill, ink) = (badge.fill, count.text_color.expect("the count's ink"));
    assert!(testing::contrast(ink, fill) >= 4.5, "the count at {:.2}:1 on its badge", testing::contrast(ink, fill));
}

#[test]
fn a_ringing_call_rings_again_after_its_tone_until_answered_or_given_up() {
    let (s, call) = calls::ringing();
    let mut rt = shown(s);
    assert_eq!(element(&rt, "incoming-caller").text.as_deref(), Some("Sloane Avery"));
    assert_eq!(rt.state.m.read().call.sounds.played, vec![CallSound::Ring]);
    // It rang at 0 on the clock: again after the tone (3 s until its
    // sound has loaded) and the 0.6 s gap.
    run_to(&mut rt, 3.5);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 1);
    run_to(&mut rt, 3.65);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 2, "rang again at 3.6 s");
    run_to(&mut rt, 7.25);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 3);
    // The caller gives up: the card goes, the ring stops.
    call.with(|c| c.status = Some(CallStatus::Ended));
    run_for(&mut rt, 0.2);
    assert!(rt.find("incoming-call").is_none());
    run_for(&mut rt, 4.0);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 3);

    // Answered: the call's surface, its chat the 1:1.
    let (s, call) = calls::ringing();
    let mut rt = shown(s);
    tap(&mut rt, "incoming-accept");
    settle(&mut rt);
    assert_eq!(call.asked(), vec![Asked::Accept]);
    assert!(rt.find("call-surface").is_some() && rt.find("incoming-call").is_none());
    assert_eq!(rt.state.call_chat_conv().as_deref(), Some("19:fx-me_fx-mira@unq.gbl.spaces"));
    // Declined.
    let (s, call) = calls::ringing();
    let mut rt = shown(s);
    tap(&mut rt, "incoming-decline");
    settle(&mut rt);
    assert_eq!(call.asked(), vec![Asked::Reject]);
    assert!(rt.find("incoming-call").is_none());
}

#[test]
fn a_rings_tone_stops_as_the_ring_does() {
    // The tone is seven seconds long, and played on over a call answered
    // three seconds into it (2026-12-09).
    use std::cell::Cell;
    use std::rc::Rc;
    use teams_rune::call::link::FakeCall;
    struct Sounding(Rc<Cell<i32>>);
    impl Drop for Sounding {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }
    let rung = |end: fn(&mut Runtime<Teams>, &FakeCall, &Cell<i32>)| {
        let (mut s, _) = calls::calling(2);
        let sounding = Rc::new(Cell::new(0));
        let count = sounding.clone();
        s.m.write().call.sounds.ringer = Some(Box::new(move || {
            count.set(count.get() + 1);
            Box::new(Sounding(count.clone()))
        }));
        let call = FakeCall::new(CallStatus::Ringing, Vec::new(), None);
        let link: std::sync::Arc<dyn teams_rune::call::CallLink> = call.clone();
        s.on_incoming_call("8:orgid:fx-mira".into(), "Sloane Avery".into(), false, link);
        let mut rt = shown(s);
        assert_eq!(sounding.get(), 1, "the tone sounds while the call rings");
        end(&mut rt, &call, &sounding);
        assert_eq!(sounding.get(), 0, "and not after");
    };
    // Answered.
    rung(|rt, _, _| {
        tap(rt, "incoming-accept");
        settle(rt);
        assert!(rt.find("call-surface").is_some());
    });
    // Declined.
    rung(|rt, _, _| tap(rt, "incoming-decline"));
    // Given up by the caller.
    rung(|rt, call, _| {
        call.with(|c| c.status = Some(CallStatus::Ended));
        run_for(rt, 0.2);
    });
    // Rung again, one tone at a time.
    rung(|rt, _, sounding| {
        run_to(rt, 3.65);
        assert_eq!(rt.state.m.read().call.sounds.played, vec![CallSound::Ring, CallSound::Ring]);
        assert_eq!(sounding.get(), 1);
        tap(rt, "incoming-decline");
    });
}

#[test]
fn a_timer_left_by_a_ring_that_stopped_doesnt_ring_the_next_call() {
    let (s, first) = calls::ringing();
    let mut rt = shown(s);
    // The first call rang at 0 and its repeat is due at 3.6 s; it is
    // declined, and another call rings at 2 s (its repeat due at 5.6 s).
    run_to(&mut rt, 1.0);
    tap(&mut rt, "incoming-decline");
    assert_eq!(first.asked(), vec![Asked::Reject]);
    run_to(&mut rt, 2.0);
    rt.update(|s, _| {
        let link: std::sync::Arc<dyn teams_rune::call::CallLink> = teams_rune::call::link::FakeCall::new(CallStatus::Ringing, Vec::new(), None);
        s.on_incoming_call("8:orgid:fx-lena".into(), "Clara Whitmore".into(), false, link);
    });
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 2);
    run_to(&mut rt, 3.7);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 2, "the first call's timer rings nothing");
    run_to(&mut rt, 5.65);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 3, "the second's own repeat");
    run_to(&mut rt, 9.0);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 3, "and one repeat at a time");
    run_to(&mut rt, 9.25);
    assert_eq!(rt.state.m.read().call.sounds.played.len(), 4);
}

#[test]
fn a_stale_add_to_call_action_cannot_add_members_to_an_incoming_group() {
    use teams_core::api::models::Person;
    use teams_rune::call::link::FakeCall;

    for thread in [Some(testing::DESIGN_REVIEW), None] {
        let (mut s, _) = calls::calling(3);
        let call = FakeCall::new(CallStatus::Ringing, calls::roster(&s, 3), thread.map(str::to_owned));
        s.on_incoming_call("8:orgid:fx-mira".into(), "Sloane Avery".into(), true, call.clone());
        s.accept_incoming();
        s.add_to_call(Person { object_id: "fx-ada".into(), display_name: "Maeve Kerr".into(), email: None });
        assert_eq!(s.notice_text(), None, "the stale action must not reach the write gate");
        let accepted: std::sync::Arc<dyn teams_rune::call::link::CallLink> = call.clone();
        s.added_to_call(&std::sync::Arc::downgrade(&accepted), "8:orgid:fx-ada".into(), "Maeve Kerr", "Adding Maeve Kerr to the call…", Ok("19:fx-other@thread.v2".into()));
        assert_eq!(call.asked(), [Asked::Accept], "a late answer must not invite anyone");
        assert_eq!(s.call_chat_conv().as_deref(), thread);
    }
}

#[test]
fn a_call_placed_to_us_is_answered_on_the_devices_the_last_call_used() {
    let (mut s, dialer) = calls::calling(2);
    s.start_call(MEETING_URL, None);
    s.prejoin_pick(DevicePicker::Mic, Some("fx-headset-mic".into()));
    s.prejoin_pick(DevicePicker::Camera, Some("0".into()));
    s.join_from_prejoin();
    s.pick_call_device(DevicePicker::Speaker, Some("fx-headset".into()));
    s.end_call();
    let ring = teams_rune::call::link::FakeCall::new(CallStatus::Ringing, Vec::new(), None);
    s.on_incoming_call("8:orgid:fx-mira".into(), "Sloane Avery".into(), false, ring);
    s.accept_incoming();
    let call = s.m.read().call.call.as_ref().map(|c| (c.mic.clone(), c.speaker.clone()));
    assert_eq!(call, Some((Some("fx-headset-mic".to_owned()), Some("fx-headset".to_owned()))), "the device menu ticks them");
    // And the camera chosen for the last call, which its preview opens too
    // (the GPUI app's `call_camera_source`).
    assert_eq!(s.m.read().call.call.as_ref().and_then(|c| c.camera_device.clone()).as_deref(), Some("0"));
    s.toggle_call_popover("camera");
    s.toggle_camera_preview();
    let opened = dialer.camera_previews.lock().ok().and_then(|p| p.last().and_then(|p| p.device.clone()));
    assert_eq!(opened.as_deref(), Some("0"), "the private look through the same camera");
}

#[test]
fn a_meeting_can_override_the_recording_destination_without_changing_the_default() {
    use teams_rune::RecordTo;
    let (mut s, dialer) = calls::calling(2);
    s.m.write().prefs.record_calls = true;
    s.open_settings_at(teams_rune::SettingsPage::Calls);
    let mut rt = shown(s);
    rt.update(|_, tx| tx.scroll_into_view("record-to-trigger"));
    settle(&mut rt);
    tap(&mut rt, "record-to-trigger");
    settle(&mut rt);
    testing::tap_label(&mut rt, "option", "Microsoft Teams");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.recording(), Some(RecordTo::Teams));
    assert_eq!(rt.state.m.read().prefs.direct_recording(), None);
    rt.update(|s, _| s.close_settings());
    for choice in [Some("Teams, then local"), Some("Off"), None] {
        rt.update(|s, _| { s.start_call(MEETING_URL, None); });
        settle(&mut rt);
        if let Some(label) = choice {
            tap(&mut rt, "prejoin-dev-Recording-trigger");
            settle(&mut rt);
            testing::tap_label(&mut rt, "option", label);
            settle(&mut rt);
        }
        tap(&mut rt, "prejoin-join");
        settle(&mut rt);
        rt.update(|s, _| s.end_call());
        settle(&mut rt);
    }
    let recorded: Vec<_> = dialer.choices().iter().map(|(_, c)| c.record).collect();
    assert_eq!(recorded, [Some(RecordTo::PreferTeams), None, Some(RecordTo::Teams)]);
    assert_eq!(rt.state.m.read().prefs.recording(), Some(RecordTo::Teams));
}

#[test]
fn teams_then_local_records_direct_calls_locally_and_still_allows_turning_off() {
    use teams_rune::RecordTo;
    let (mut s, dialer) = calls::calling(2);
    {
        let mut m = s.m.write();
        m.prefs.record_calls = true;
        m.prefs.record_to = RecordTo::PreferTeams;
    }
    assert_eq!(s.m.read().prefs.direct_recording(), Some(RecordTo::Local));
    let mut rt = shown(s);
    // Outgoing direct call pre-join falls back to local recording by default.
    rt.update(|s, _| s.start_direct_call("fx-mira", None));
    settle(&mut rt);
    assert_eq!(
        testing::element(&rt, "prejoin-subtitle").text.as_deref(),
        Some("This call will record locally. Let everyone know."),
    );
    tap(&mut rt, "prejoin-join");
    settle(&mut rt);
    rt.update(|s, _| s.end_call());
    settle(&mut rt);
    // Direct call pre-join can still override recording to Off for one call.
    rt.update(|s, _| s.start_direct_call("fx-mira", None));
    settle(&mut rt);
    tap(&mut rt, "prejoin-dev-Recording-trigger");
    settle(&mut rt);
    testing::tap_label(&mut rt, "option", "Off");
    settle(&mut rt);
    assert_eq!(
        testing::element(&rt, "prejoin-subtitle").text.as_deref(),
        Some("Automatic recording is off for this call."),
    );
    tap(&mut rt, "prejoin-join");
    settle(&mut rt);
    rt.update(|s, _| s.end_call());
    settle(&mut rt);
    let recorded: Vec<_> = dialer.choices().iter().map(|(_, c)| c.record).collect();
    assert_eq!(recorded, [Some(RecordTo::Local), None]);
    assert_eq!(rt.state.m.read().prefs.recording(), Some(RecordTo::PreferTeams));
    // Teams-only still leaves direct calls off.
    rt.update(|s, _| s.m.write().prefs.record_to = RecordTo::Teams);
    assert_eq!(rt.state.m.read().prefs.direct_recording(), None);
    rt.update(|s, _| s.start_direct_call("fx-mira", None));
    settle(&mut rt);
    assert_eq!(
        testing::element(&rt, "prejoin-subtitle").text.as_deref(),
        Some("Automatic recording is off for this call."),
    );
}

#[test]
fn each_join_reads_record_calls_as_settings_have_it_then() {
    let (mut s, dialer) = calls::calling(2);
    s.start_call(MEETING_URL, None);
    s.join_from_prejoin();
    s.end_call();
    // Turned on in Settings while the window is open: the next call is
    // recorded, with nothing restarted.
    s.open_settings_at(teams_rune::SettingsPage::Calls);
    let mut rt = shown(s);
    let toggle = teams_rune::settings::Toggle::RecordCalls.key();
    rt.update(|_, tx| tx.scroll_into_view(toggle));
    settle(&mut rt);
    tap(&mut rt, toggle);
    assert!(rt.state.m.read().prefs.record_calls);
    rt.update(|s, _| {
        s.start_call(MEETING_URL, None);
        s.join_from_prejoin();
    });
    let recorded: Vec<_> = dialer.choices().iter().map(|(_, c)| c.record).collect();
    assert_eq!(recorded, [None, Some(teams_rune::RecordTo::Local)]);
}

#[test]
fn a_meeting_link_is_named_for_the_chat_or_channel_its_thread_is() {
    // A channel meeting's link pressed in a message: the channel's name,
    // found by the thread in the link, as the GPUI app's call_name does.
    let (mut s, _) = calls::calling(2);
    s.start_call("https://teams.microsoft.com/l/meetup-join/19%3afx-eng-incidents%40thread.tacv2/1761700000000?context=%7b%7d", None);
    assert_eq!(s.m.read().call.prejoin.as_ref().map(|p| p.title.as_str()), Some("Incidents"));
    // Unknown here: the generic title.
    let (mut s, _) = calls::calling(2);
    s.start_call("https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx-unknown%40thread.v2/0", None);
    assert_eq!(s.m.read().call.prejoin.as_ref().map(|p| p.title.as_str()), Some("Meeting"));
}

#[test]
fn the_backgrounds_model_warms_with_the_prejoin_screen_and_its_state_shows_over_our_camera() {
    let (mut s, dialer) = calls::calling(2);
    let warmed = |d: &teams_rune::call::link::FakeDialer| d.warmed.lock().map(|n| *n).unwrap_or(usize::MAX);
    s.start_call(MEETING_URL, None);
    s.cancel_prejoin();
    assert_eq!(warmed(&dialer), 0, "no background, nothing to warm");
    s.m.write().prefs.camera_background = Background::Blur;
    s.start_call(MEETING_URL, None);
    assert_eq!(warmed(&dialer), 1, "warmed as the screen opens, not when the camera comes on");
    assert!(s.m.read().call.prejoin.as_ref().is_some_and(|p| p.warmed.is_some()), "and held while it is up");
    s.join_from_prejoin();
    let call = dialer.calls().pop().unwrap_or_default();
    call.with(|c| c.status = Some(CallStatus::Connected));
    calls::synthetic_video(&mut s, &call, (320, 180));
    if let Ok(mut b) = dialer.background.lock() {
        *b = BackgroundStatus::Loading;
    }
    let mut rt = shown(s);
    run_for(&mut rt, 0.1);
    settle(&mut rt);
    assert_eq!(element(&rt, "background-status").role, "status");
    assert_eq!(element(&rt, "background-status").label.as_deref(), Some("Setting up the background…"));
    if let Ok(mut b) = dialer.background.lock() {
        *b = BackgroundStatus::Failed;
    }
    run_for(&mut rt, 0.1);
    settle(&mut rt);
    assert_eq!(element(&rt, "background-status").label.as_deref(), Some("Background unavailable"));
    if let Ok(mut b) = dialer.background.lock() {
        *b = BackgroundStatus::Ready;
    }
    run_for(&mut rt, 0.1);
    settle(&mut rt);
    assert!(rt.find("background-status").is_none(), "ready: nothing to say");
}

#[test]
fn a_call_ended_or_failed_there_takes_the_surface_down_and_says_so() {
    let (s, call) = calls::call_of(3);
    let mut rt = shown(s);
    run_for(&mut rt, 1.1);
    assert_eq!(element(&rt, "call-clock").text.as_deref(), Some("0:01"));
    assert_eq!(rt.state.m.read().call.sounds.played, vec![CallSound::MeetingJoin]);
    call.with(|c| c.status = Some(CallStatus::Failed("the media never connected".into())));
    run_for(&mut rt, 0.1);
    settle(&mut rt);
    assert!(rt.find("call-surface").is_none());
    assert_eq!(rt.state.notice_text(), Some("Call failed: the media never connected"));
    assert_eq!(rt.state.m.read().call.sounds.played.last(), Some(&CallSound::CallEnded));
}

#[test]
fn a_synthetic_source_feeds_every_tile_its_own_surface() {
    let (mut s, call) = calls::call_of(6);
    calls::synthetic_video(&mut s, &call, (640, 360));
    let mut rt = shown(s);
    assert_eq!(keys(&rt, "call-tile-video-").len(), 6, "six tiles draw video");
    assert_eq!(rt.surfaces.len(), 6, "one surface each");
    let model = rt.state.m.read();
    let board = &model.call.ui.video;
    assert_eq!(board.slots.len(), 6);
    assert!(board.slots.values().all(|v| v.size == (640, 360) && v.surface.last_error().is_none()));
    drop(model);
    // A source going takes its tile back to the face.
    call.with(|c| c.source = None);
    run_for(&mut rt, 0.1);
    settle(&mut rt);
    assert!(keys(&rt, "call-tile-video-").is_empty());
}

#[test]
fn a_closed_chats_call_mark_follows_its_events_without_attaching_to_the_call() {
    use teams_core::api::models::Message;
    use teams_core::realtime::{PushKind, PushMessage, TrouterEvent};
    use testing::DESIGN_REVIEW;

    let (mut s, dialer) = calls::calling(2);
    s.open(Pane::Main, testing::NOTES, None);
    let mut rt = shown(s);
    let row = element(&rt, &format!("c-{DESIGN_REVIEW}")).path;
    let start = Message {
        id: "100".into(),
        messagetype: Some("Event/Call".into()),
        content: Some("<callId>first</callId><started/>".into()),
        ..Default::default()
    };
    // No ordinary message to fill a preview. The mark alone needs a redraw.
    rt.update_if(|s, _| s.on_backfill(DESIGN_REVIEW, Ok(vec![start.clone()])));
    settle(&mut rt);
    assert!(element(&rt, "row-live").path.starts_with(&format!("{row}/")));
    assert!(rt.find("meeting-clock").is_none());
    assert!(dialer.peeks.lock().expect("peeks").is_empty());

    let event = |id: &str, content: &str| TrouterEvent {
        conversation_id: DESIGN_REVIEW.into(),
        kind: PushKind::Message(PushMessage {
            id: id.into(), message_type: "Event/Call".into(), content: content.into(),
            sender_name: String::new(), sender_mri: String::new(), mentions: Vec::new(), reply_to: None,
        }),
    };
    rt.update_if(|s, _| s.on_pushes(vec![event("101", "<callId>second</callId><started/>"), event("102", "<callId>first</callId><ended/>")]));
    settle(&mut rt);
    assert!(rt.find("row-live").is_some(), "the second call is still running");
    rt.update_if(|s, _| s.on_pushes(vec![event("103", "<callId>second</callId><ended/>")]));
    settle(&mut rt);
    assert!(rt.find("row-live").is_none());
    rt.update_if(|s, _| s.on_prefetched(DESIGN_REVIEW, "earlier".into(), Ok(vec![start])));
    settle(&mut rt);
    assert!(rt.find("row-live").is_none(), "a late answer cannot revive an ended call");
}

#[test]
fn a_closed_chats_call_mark_can_arrive_by_poll_and_end_in_a_prefetch() {
    use teams_core::api::models::Message;
    use testing::DESIGN_REVIEW;

    let mut s = fixtures();
    s.open(Pane::Main, testing::NOTES, None);
    let mut rt = shown(s);
    let updates = serde_json::from_value(serde_json::json!({
        "chats": [{"id": DESIGN_REVIEW, "lastMessage": {
            "id": "100", "composeTime": "2026-10-29T10:00:00.000Z",
            "messageType": "Event/Call", "content": "<callId>first</callId><started/>"
        }}]
    })).expect("sidebar update");
    rt.update_if(|s, _| s.on_updates(false, Ok(updates)));
    settle(&mut rt);
    assert!(rt.find("row-live").is_some());
    let end = Message {
        id: "101".into(),
        messagetype: Some("Event/Call".into()),
        content: Some("<callId>first</callId><ended/>".into()),
        ..Default::default()
    };
    rt.update_if(|s, _| s.on_prefetched(DESIGN_REVIEW, "later".into(), Ok(vec![end])));
    settle(&mut rt);
    assert!(rt.find("row-live").is_none());
}

#[test]
fn a_running_meetings_chat_shows_its_clock_and_join_held_offline() {
    let mut s = fixtures();
    s.m.write().me = testing::fixture_me();
    let mut rt = shown(s);
    rt.update(|s, _| s.start_live_call(MEETING_URL));
    assert_eq!(rt.state.notice_text(), Some(Held::Offline.notice("Joining a meeting").as_str()));
}

#[test]
fn an_observers_running_meeting_shows_its_clock_but_peeks_at_nothing_and_its_join_says_why() {
    // A peek is an attach to the call service: an observer beside the GPUI
    // app makes none, so the header has no faces, and Join holds with the
    // read-only notice.
    let (s, dialer) = calls::running_meeting(4, 1_761_800_000_000);
    let (s, _runtime) = testing::as_observer(s);
    let mut rt = shown(s);
    run_for(&mut rt, 1.1);
    assert!(rt.find("meeting-clock").is_some() && rt.find("join-meeting").is_some(), "the header shows the call running");
    assert!(dialer.peeks.lock().map(|p| p.is_empty()).unwrap_or(false), "nothing attached to the call");
    assert!(rt.find("meeting-faces").is_none() && rt.find("meeting-count").is_none(), "no one shown in it");
    assert!(rt.state.m.read().call.peeking.is_none());
    tap(&mut rt, "join-meeting");
    assert!(rt.state.m.read().call.prejoin.is_none() && dialer.calls().is_empty(), "nothing joined");
    assert_eq!(rt.state.notice_text(), Some(Held::Observer.notice("Joining a meeting").as_str()));
}

#[test]
fn a_running_meetings_chat_peeks_at_its_call_and_join_joins_it_where_it_is() {
    let (s, dialer) = calls::running_meeting(4, 1_761_800_000_000);
    if let Ok(mut p) = dialer.peeked.lock() {
        p.attached = false;
    }
    let mut rt = shown(s);
    run_for(&mut rt, 1.1);
    // The peek attached to the call, who is in it beside the title.
    let asked = dialer.peeks.lock().map(|p| p.clone()).unwrap_or_default();
    let at = asked.first().cloned().flatten();
    assert_eq!(asked.len(), 1);
    assert_eq!(at.as_ref().map(|a| (a.call_id.as_str(), a.thread_id.as_str(), a.conversation_url.as_str())), Some(("fx-live-call", testing::DESIGN_REVIEW, "https://fixture.calls.example/conv/fx-live-call")));
    assert_eq!(element(&rt, "meeting-count").text.as_deref(), Some("3 in call"));
    assert_eq!(keys(&rt, "meeting-faces").len(), 1);
    // Its context not come yet: Join asks to be pressed again, and joins
    // nothing by the link.
    tap(&mut rt, "join-meeting");
    assert!(rt.state.m.read().call.prejoin.is_none());
    assert_eq!(rt.state.notice_text(), Some("Still connecting to the running meeting. Try Join again in a moment."));
    // Come: the pre-join screen, then that call joined at its conversation.
    if let Ok(mut p) = dialer.peeked.lock() {
        p.attached = true;
    }
    tap(&mut rt, "join-meeting");
    settle(&mut rt);
    tap(&mut rt, "prejoin-join");
    let joined = dialer.choices().pop().map(|(target, _)| target);
    let running = JoinTarget::Running { url: MEETING_URL.into(), call_id: "fx-live-call".into(), conversation_url: "https://fixture.calls.example/conv/fx-live-call".into() };
    assert_eq!(joined, Some(running));
    assert!(dialer.choices().iter().all(|(t, _)| !matches!(t, JoinTarget::Link(_))), "never by the link");

    // Another chat opened: the peek is let go, its people with it.
    let (s, dialer) = calls::running_meeting(4, 1_761_800_000_000);
    let mut rt = shown(s);
    run_for(&mut rt, 1.1);
    rt.update(|s, _| s.open(Pane::Main, testing::NOTES, None));
    run_for(&mut rt, 0.1);
    assert_eq!(dialer.peeks.lock().map(|p| p.last().cloned()).unwrap_or_default(), Some(None));
    assert!(rt.state.m.read().call.meeting_roster.is_empty() && rt.state.m.read().call.peeking.is_none());
    assert!(rt.find("row-live").is_some(), "the call keeps running in its own chat");
}

#[test]
fn duplicate_microphones_in_a_call_keep_their_own_ids_out_of_element_keys() {
    let (s, call) = calls::call_of(2);
    let mut rt = shown(s);
    tap(&mut rt, "call-mic-more");
    rt.update(|s, _| {
        let inputs = &mut s.m.write().call.listed.inputs;
        inputs[0].name = inputs[1].name.clone();
    });
    settle(&mut rt);
    assert!(rt.elements().iter().all(|e| !e.path.contains("fx-headset-mic")));
    testing::tap_label(&mut rt, "menuitemradio", "Studio Headset (2)");
    settle(&mut rt);
    assert_eq!(call.asked().last(), Some(&Asked::Devices(Some("fx-headset-mic".into()), None)));
}

#[test]
fn same_named_microphones_keep_distinct_ids_in_settings() {
    let (mut s, _) = calls::calling(2);
    s.open_settings_at(teams_rune::SettingsPage::Calls);
    let mut rt = shown(s);
    tap(&mut rt, "mic-select-trigger");
    rt.update(|s, _| {
        let inputs = &mut s.m.write().call.listed.inputs;
        inputs[0].name = inputs[1].name.clone();
    });
    settle(&mut rt);
    testing::tap_label(&mut rt, "option", "Studio Headset (2)");
    settle(&mut rt);
    let m = rt.state.m.read();
    let selected = m.prefs.mic_device.as_ref().expect("the second microphone");
    assert_eq!(selected.id, "fx-headset-mic");
    assert_eq!(selected.name, "Studio Headset", "the display suffix stays out of preferences");
}

#[test]
fn the_calls_page_chooses_devices_only_where_calls_are_joined() {
    // Offline, the choice teams-client saved shows, unchangeable, and why.
    let mut s = fixtures();
    s.open_settings_at(teams_rune::SettingsPage::Calls);
    let mut rt = shown(s);
    assert!(rt.find("devices-note").is_some());
    tap(&mut rt, "mic-select-trigger");
    assert_eq!(rt.state.m.read().call.device_select, None, "nothing opens");
    // Where calls are joined: what is plugged in, listed as the list
    // opens, the pick kept as the preferred microphone.
    let (mut s, _) = calls::calling(2);
    s.m.write().prefs.speaker_device = Some(teams_rune::PreferredDevice { id: "fx-old-speaker".into(), name: "Fixture Old Speaker".into() });
    s.open_settings_at(teams_rune::SettingsPage::Calls);
    let mut rt = shown(s);
    assert!(rt.find("devices-note").is_none());
    tap(&mut rt, "mic-select-trigger");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().call.device_select, Some(true));
    let names: Vec<String> = rt.state.device_choices(true).into_iter().map(|d| d.name).collect();
    assert_eq!(names, ["USB Microphone", "Studio Headset"]);
    testing::tap_label(&mut rt, "option", "Studio Headset");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.mic_device.as_ref().map(|d| d.id.as_str()), Some("fx-headset-mic"));
    assert_eq!(rt.state.m.read().call.device_select, None, "the list closed");
    // A preferred speaker that is away stays listed, marked, and kept.
    rt.update(|s, _| s.toggle_device_select(false));
    let names: Vec<String> = rt.state.device_choices(false).into_iter().map(|d| d.name).collect();
    assert_eq!(names.last().map(String::as_str), Some("Fixture Old Speaker (not connected)"));
    settle(&mut rt);
    testing::tap_label(&mut rt, "option", "Fixture Old Speaker (not connected)");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.speaker_device.as_ref().map(|d| (d.id.as_str(), d.name.as_str())), Some(("fx-old-speaker", "Fixture Old Speaker")));
    tap(&mut rt, "mic-select-trigger");
    settle(&mut rt);
    testing::tap_label(&mut rt, "option", "System default");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.mic_device, None, "the system's default");
}

/// A drag of the edge keyed `key` by `dx`, in ten steps.
fn drag(rt: &mut Runtime<Teams>, key: &str, dx: f32) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    for step in 1..=10 {
        rt.pointer_move(x + dx * step as f32 / 10.0, y);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x + dx, y);
    settle(rt);
    // The width is kept on the poll after the drag ends (the call's tick
    // brings one).
    testing::at_rest(rt, 0.1);
}

#[test]
fn answering_a_call_puts_the_prejoin_screen_away() {
    let (mut s, dialer) = calls::prejoin();
    let ring = teams_rune::call::link::FakeCall::new(CallStatus::Ringing, Vec::new(), None);
    s.on_incoming_call("8:orgid:fx-mira".into(), "Sloane Avery".into(), false, ring.clone());
    let mut rt = shown(s);
    tap(&mut rt, "incoming-accept");
    settle(&mut rt);
    testing::press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(dialer.calls().is_empty(), "Enter joined the meeting over the answered call");
    assert!(rt.state.m.read().call.prejoin.is_none());
}

#[test]
fn a_late_add_does_not_reach_the_next_direct_call() {
    let (mut s, dialer) = calls::calling(2);
    let call = |s: &mut Teams, id: &str| {
        s.start_direct_call(id, None);
        s.join_from_prejoin();
        dialer.calls().pop().expect("joined")
    };
    call(&mut s, "fx-sam");
    let first = std::sync::Arc::downgrade(&s.m.read().call.call.as_ref().expect("call").link);
    s.end_call();
    let second = call(&mut s, "fx-lena");
    s.added_to_call(&first, "8:orgid:fx-ada".into(), "Maeve Kerr", "", Ok("19:fx-group@thread.v2".into()));
    assert!(!second.asked().iter().any(|a| matches!(a, Asked::Add(..))));
    assert_ne!(s.call_chat_conv().as_deref(), Some("19:fx-group@thread.v2"));
}

#[test]
fn join_attaches_again_after_a_peek_that_failed() {
    let (s, dialer) = calls::running_meeting(4, 1_761_800_000_000);
    let mut rt = shown(s);
    run_for(&mut rt, 1.1);
    dialer.peeked.lock().expect("peek").ended = true;
    run_for(&mut rt, 1.1);
    dialer.peeked.lock().expect("peek").ended = false;
    tap(&mut rt, "join-meeting");
    run_for(&mut rt, 1.1);
    tap(&mut rt, "join-meeting");
    assert!(rt.state.m.read().call.prejoin.is_some());
}
