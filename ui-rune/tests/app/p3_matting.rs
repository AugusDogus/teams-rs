//! The camera background's setup dialog, as the GPUI app's: a blur or a
//! picture picked while the matting's packs are missing offers them, one
//! row a pack (its title, its licence and the link to it, its size); a
//! press beside the dialog leaves it open, Not now closes it with the
//! background as it was; accepted, it downloads them with its progress
//! and a Cancel, and the background asked for goes on once they are in;
//! a failure says why with Close and Try again, and a second download
//! isn't started over one still stopping. The fetch here is the test's
//! own, on the fetch's thread; nothing is downloaded.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use rune::Runtime;
use teams_model::call::Background;
use teams_rune::call::DevicePicker;
use teams_rune::call::backgrounds::{self, Fetch, SetupPhase};
use teams_rune::call::link::FakeDialer;
use teams_rune::testing::{self, calls, element, settle, tap};
use teams_rune::{Layer, Teams};

/// What the test tells the fetch: bytes done so far, or how it ends.
enum Step {
    Progress(u64),
    Done(Result<(), String>),
}

/// The packs missing in `dialer`, fetched as the test says through the
/// sender; the flag says whether a fetch's thread runs.
fn missing(dialer: &FakeDialer) -> (mpsc::Sender<Step>, Arc<AtomicBool>) {
    let (tx, rx) = mpsc::channel::<Step>();
    let rx = Mutex::new(rx);
    let total: u64 = backgrounds::fixture_packs().iter().map(|p| p.bytes).sum();
    let fetch: Fetch = Arc::new(move |progress: &mut dyn FnMut(u64, u64) -> bool| {
        let rx = rx.lock().map_err(|_| "the test's channel broke".to_owned())?;
        loop {
            match rx.recv() {
                Ok(Step::Progress(done)) if !progress(done, total) => return Err("cancelled".to_owned()),
                Ok(Step::Progress(_)) => {}
                Ok(Step::Done(result)) => return result,
                Err(_) => return Err("the test is over".to_owned()),
            }
        }
    });
    let plan = backgrounds::plan_of(backgrounds::fixture_packs(), fetch);
    let fetching = plan.fetching.clone();
    if let Ok(mut m) = dialer.matting.lock() {
        *m = Some(plan);
    }
    (tx, fetching)
}

/// The packs are in: the dialer has nothing more to fetch.
fn all_in(dialer: &FakeDialer) {
    if let Ok(mut m) = dialer.matting.lock() {
        *m = None;
    }
}

/// Frames until `done` holds (the fetch's thread given its moments).
fn until(rt: &mut Runtime<Teams>, what: &str, done: impl Fn(&Runtime<Teams>) -> bool) {
    for _ in 0..400 {
        if done(rt) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        rt.frame(1.0 / 60.0);
    }
    panic!("never: {what}");
}

fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect()
}

fn phase(rt: &Runtime<Teams>) -> Option<SetupPhase> {
    rt.state.ui.layers.matting_setup.as_ref().map(|m| m.phase.clone())
}

fn pick_blur(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| s.prejoin_pick(DevicePicker::Background, Some("blur".to_owned())));
    settle(rt);
}

fn background(rt: &Runtime<Teams>) -> (Background, Option<Background>) {
    (rt.state.m.read().prefs.camera_background.clone(), rt.state.m.read().call.prejoin.as_ref().map(|p| p.background.clone()))
}

#[test]
fn a_blur_with_the_packs_missing_offers_them_and_puts_it_on_once_they_are_in() {
    let (s, dialer) = calls::prejoin();
    let (step, _) = missing(&dialer);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    pick_blur(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::MattingSetup), "at the top, over the pre-join screen");
    testing::tap_label(&mut rt, "link", "Read the licence");
    assert_eq!(rt.take_url_requests(), [backgrounds::fixture_packs()[0].licence_url]);
    assert_eq!(phase(&rt), Some(SetupPhase::Offer));
    let words = texts_in(&rt, "matting-setup-dialog");
    for want in ["Camera backgrounds", "SAM2Matting weights, half precision", "CC BY-NC-SA 4.0, for non-commercial use", "Read the licence", "110 MB", "Not now", "Accept and download 110 MB"] {
        assert!(words.iter().any(|w| w == want), "{want} in {words:?}");
    }
    assert_eq!(background(&rt), (Background::Off, Some(Background::Off)), "nothing on yet");
    // A press beside it leaves it open; Not now closes it as it was.
    rt.pointer_move(4.0, 4.0);
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::MattingSetup), "stays open on a press beside it");
    tap(&mut rt, "matting-cancel");
    settle(&mut rt);
    assert!(rt.state.ui.layers.matting_setup.is_none());
    assert!(rt.state.m.read().call.prejoin.is_some(), "the pre-join screen still there");
    assert_eq!(background(&rt), (Background::Off, Some(Background::Off)));

    // Offered again and accepted: the progress, then the blur on.
    pick_blur(&mut rt);
    tap(&mut rt, "matting-accept");
    settle(&mut rt);
    assert_eq!(phase(&rt), Some(SetupPhase::Downloading));
    assert!(texts_in(&rt, "matting-setup-dialog").contains(&"Cancel".to_owned()));
    step.send(Step::Progress(52_428_800)).ok();
    until(&mut rt, "50 MB in", |rt| rt.find("matting-progress-text").is_some() && element(rt, "matting-progress-text").text.as_deref() == Some("50 MB of 110 MB"));
    settle(&mut rt);
    // The kit Progress's track and its fill.
    let part = |name: &str| {
        let path = element(&rt, "matting-progress").path;
        rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{path}/")) && e.key.as_deref() == Some(name)).map(|e| e.rect).unwrap_or_else(|| panic!("no {name}"))
    };
    let (bar, done) = (part("track"), part("fill"));
    assert!((done[2] / bar[2] - 52_428_800.0 / 114_860_937.0).abs() < 0.02, "the bar's share: {done:?} of {bar:?}");
    all_in(&dialer);
    step.send(Step::Done(Ok(()))).ok();
    until(&mut rt, "the dialog closed", |rt| rt.state.ui.layers.matting_setup.is_none());
    assert_eq!(background(&rt), (Background::Blur, Some(Background::Blur)), "the blur on, kept");
}

#[test]
fn a_failure_says_why_and_a_second_download_waits_for_the_first_to_stop() {
    let (s, dialer) = calls::prejoin();
    let (step, fetching) = missing(&dialer);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    pick_blur(&mut rt);
    tap(&mut rt, "matting-accept");
    let failure = format!("downloading encoder.onnx: the server answered 404. {}", "No file found. ".repeat(80));
    step.send(Step::Done(Err(failure.clone()))).ok();
    until(&mut rt, "failed", |rt| matches!(phase(rt), Some(SetupPhase::Failed(_))));
    rt.set_viewport((720.0, 480.0), 1.0);
    settle(&mut rt);
    assert_eq!(element(&rt, "matting-error").text, Some(failure));
    let [_, top, _, height] = element(&rt, "matting-setup-dialog").rect;
    assert!(top >= 0.0 && top + height <= 480.0, "dialog at {top} with height {height}");
    let words = texts_in(&rt, "matting-setup-dialog");
    assert!(words.contains(&"Close".to_owned()) && words.contains(&"Try again".to_owned()), "{words:?}");
    until(&mut rt, "its thread done", |_| !fetching.load(Ordering::Acquire));

    // Tried again, then cancelled while its thread waits on a read.
    tap(&mut rt, "matting-retry");
    settle(&mut rt);
    assert_eq!(phase(&rt), Some(SetupPhase::Downloading));
    tap(&mut rt, "matting-cancel");
    settle(&mut rt);
    assert!(rt.state.ui.layers.matting_setup.is_none());
    assert!(fetching.load(Ordering::Acquire), "its thread still in its read");
    // Accepted again over it: it says to wait.
    pick_blur(&mut rt);
    tap(&mut rt, "matting-accept");
    settle(&mut rt);
    assert_eq!(phase(&rt), Some(SetupPhase::Failed("The previous download is still stopping. Try again in a moment.".to_owned())));
    // The read comes back, sees the cancel and stops; then it goes.
    step.send(Step::Progress(1)).ok();
    until(&mut rt, "the cancelled thread done", |_| !fetching.load(Ordering::Acquire));
    tap(&mut rt, "matting-retry");
    settle(&mut rt);
    assert_eq!(phase(&rt), Some(SetupPhase::Downloading));
    all_in(&dialer);
    step.send(Step::Done(Ok(()))).ok();
    until(&mut rt, "the dialog closed", |rt| rt.state.ui.layers.matting_setup.is_none());
    assert_eq!(background(&rt).0, Background::Blur);
}

#[test]
fn a_picture_chosen_in_a_call_waits_for_the_packs_too() {
    let (s, dialer) = calls::calling(2);
    let mut rt = testing::runtime(s);
    rt.update(|s, _| {
        s.start_call(calls::MEETING_URL, Some("Stand-up".to_owned()));
        s.join_from_prejoin();
    });
    settle(&mut rt);
    let call = dialer.calls().pop().expect("joined");
    let (step, _) = missing(&dialer);
    let picture = std::path::PathBuf::from("/tmp/fixture-room.png");
    rt.update(|s, _| s.on_background_picked(Ok(Some(picture.clone()))));
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::MattingSetup));
    tap(&mut rt, "matting-accept");
    all_in(&dialer);
    step.send(Step::Done(Ok(()))).ok();
    until(&mut rt, "the dialog closed", |rt| rt.state.ui.layers.matting_setup.is_none());
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Image(picture.clone()));
    assert!(call.asked().contains(&teams_rune::call::link::Asked::Background(Background::Image(picture))), "the call took it: {:?}", call.asked());
    // Escape closes it too.
    let (_step, _) = missing(&dialer);
    rt.update(|s, _| s.set_camera_background(Background::Blur));
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Escape, rune::Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.layers.matting_setup.is_none());
}

#[test]
fn a_blur_picked_in_the_call_camera_menu_leaves_the_menu_open_over_the_dialog() {
    let (s, dialer, _call) = calls::joined(2);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let (step, _) = missing(&dialer);
    tap(&mut rt, "call-video-more");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"));
    tap(&mut rt, "call-video-bg-blur");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::MattingSetup), "the dialog offers the packs");
    // The GPUI app's `offer_matting_setup` leaves the menu alone: it is
    // still open, drawn over the dialog (its menu is `deferred` at
    // priority 10, over the modal), and still takes a press there.
    assert_eq!(rt.state.call_popover(), Some("camera"), "the menu stays open over the dialog");
    let (menu, dialog) = (element(&rt, "call-camera-menu"), element(&rt, "matting-setup-dialog"));
    let order = |path: &str| rt.elements().iter().position(|e| e.path == path);
    assert!(order(&menu.path) > order(&dialog.path), "the menu drawn after (over) the dialog: {} then {}", dialog.path, menu.path);
    tap(&mut rt, "call-video-preview");
    settle(&mut rt);
    assert!(rt.find("call-video-panel").is_some(), "the menu's Preview camera took the press over the dialog");
    tap(&mut rt, "call-video-preview");
    settle(&mut rt);
    assert!(rt.find("call-video-panel").is_none(), "and Hide preview");
    // Not now: the dialog goes, the menu is still there, the background
    // as it was.
    tap(&mut rt, "matting-cancel");
    settle(&mut rt);
    assert!(rt.state.ui.layers.matting_setup.is_none());
    assert_eq!(rt.state.call_popover(), Some("camera"), "the menu is still open once the dialog goes");
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Off);
    // Offered again and accepted: once the packs are in the blur goes on
    // with the menu still open, so it can be watched.
    tap(&mut rt, "call-video-bg-blur");
    settle(&mut rt);
    tap(&mut rt, "matting-accept");
    all_in(&dialer);
    step.send(Step::Done(Ok(()))).ok();
    until(&mut rt, "the dialog closed", |rt| rt.state.ui.layers.matting_setup.is_none());
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Blur);
    assert_eq!(rt.state.call_popover(), Some("camera"), "the menu open as the blur goes on");
    assert!(rt.find("call-camera-menu").is_some());
}
