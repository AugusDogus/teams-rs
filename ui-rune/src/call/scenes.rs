//! Calls for scenes and tests, from invented people: a window that joins
//! calls through a [`FakeDialer`] (judging as the live copy, offline), and
//! a call joined through it the way the window joins one (the pre-join
//! screen, then Join now), connected with `n` people in it, a screen
//! shared, its side panels open, a call ringing, and a synthetic video
//! source feeding every tile NV12 (`video::TestPattern`).

use std::sync::Arc;

use teams_core::api::Mode;

use crate::call::link::{BackgroundStatus, CallStatus, Device, Devices, FakeCall, FakeDialer, Participant, Peeked};
use crate::call::video::{Frame, LOCAL_PREVIEW, REMOTE_SHARE, TestPattern};
use crate::call::{CallLink, controls::CallSide};
use crate::state::Teams;

/// The fixtures' meeting link.
pub const MEETING_URL: &str = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_fx-standup%40thread.v2/0";
/// The meeting's chat.
pub const MEETING_THREAD: &str = "19:meeting_fx-standup@thread.v2";

/// The invented people a call has, after us.
const PEOPLE: [(&str, &str); 8] = [
    ("fx-mira", "Sloane Avery"),
    ("fx-lena", "Clara Whitmore"),
    ("fx-tomas", "Oliver Sterling"),
    ("fx-priya", "Camille Durand"),
    ("fx-sam", "Felix Calder"),
    ("fx-jonah", "Rhys Park"),
    ("fx-ruth", "Vivian Alvarez"),
    ("fx-kenji", "Eloise Mori"),
];

/// The fixtures' devices.
pub fn fixture_devices() -> Devices {
    let d = |id: &str, name: &str| Device { id: id.to_owned(), name: name.to_owned() };
    Devices {
        inputs: vec![d("fx-usb-mic", "USB Microphone"), d("fx-headset-mic", "Studio Headset")],
        outputs: vec![d("fx-speakers", "Desktop Speakers"), d("fx-headset", "Studio Headset")],
        cameras: vec![d("0", "HD Camera")],
    }
}

/// Us and `n - 1` of the invented people, all in the call, each others'
/// microphone off when `i` is odd.
pub fn roster(s: &Teams, n: usize) -> Vec<Participant> {
    let me = Participant { id: s.m.read().me.mri(), name: s.m.read().me.name.clone(), active: true, video_slot: None, share_source: None, dominant: false, muted: false };
    let others = PEOPLE.iter().cycle().take(n.saturating_sub(1)).enumerate().map(|(i, (id, name))| Participant {
        id: format!("8:orgid:{id}"),
        name: (*name).to_owned(),
        active: true,
        video_slot: None,
        share_source: None,
        dominant: false,
        muted: i % 2 == 1,
    });
    std::iter::once(me).chain(others).collect()
}

/// The fixtures' window signed in, joining calls through a stand-in that
/// joins into `n` people, judged as the live copy.
pub fn calling(n: usize) -> (Teams, Arc<FakeDialer>) {
    let mut s = crate::scenes::fixtures();
    s.m.write().me = crate::testing::fixture_me();
    s.svc.offline_mode = Mode::Live;
    let dialer = Arc::new(FakeDialer { devices: fixture_devices(), roster: roster(&s, n), ..FakeDialer::default() });
    s.m.write().call.dialer = Some(Box::new(dialer.clone()));
    (s, dialer)
}

/// The meeting's pre-join screen.
pub fn prejoin() -> (Teams, Arc<FakeDialer>) {
    let (mut s, dialer) = calling(4);
    s.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    (s, dialer)
}

/// In a call with `n` people.
pub fn call_of(n: usize) -> (Teams, Arc<FakeCall>) {
    let (s, _, call) = joined(n);
    (s, call)
}

/// In a call with `n` people, and the stand-in it was joined through
/// (which opens the camera's previews).
pub fn joined(n: usize) -> (Teams, Arc<FakeDialer>, Arc<FakeCall>) {
    let (mut s, dialer) = calling(n);
    s.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    s.join_from_prejoin();
    let call = dialer.calls().pop().unwrap_or_default();
    call.with(|c| {
        c.status = Some(CallStatus::Connected);
        c.thread = Some(MEETING_THREAD.to_owned());
    });
    s.tick_call();
    (s, dialer, call)
}

/// A synthetic picture for the camera preview `dialer` opened last, as
/// a camera would give it.
pub fn feed_last_camera_preview(dialer: &FakeDialer) {
    let Some(look) = dialer.camera_previews.lock().ok().and_then(|p| p.last().cloned()) else { return };
    if let Ok(mut frames) = look.frames.lock() {
        frames.push((LOCAL_PREVIEW, Frame { width: 640, height: 360, seq: 1, pixels: TestPattern::draw(0, 1, 640, 360) }));
    }
}

/// A screen shared by the first other person, 1600 by 900.
pub fn share_from(s: &mut Teams, call: &FakeCall) {
    call.with(|c| {
        if let Some(p) = c.roster.get_mut(1) {
            p.share_source = Some(7);
        }
        c.frames.push((REMOTE_SHARE, Frame { width: 1600, height: 900, seq: 1, pixels: TestPattern::draw(3, 1, 1600, 900) }));
    });
    s.tick_call();
}

/// Every tile's video from a synthetic source: ours and each other's
/// camera on its own slot, `w` by `h`, at 30 frames a second.
pub fn synthetic_video(s: &mut Teams, call: &FakeCall, (w, h): (u32, u32)) {
    let mut slots = vec![(LOCAL_PREVIEW, w, h)];
    call.with(|c| {
        for (i, p) in c.roster.iter_mut().enumerate().skip(1) {
            p.video_slot = Some(i);
            slots.push((i, w, h));
        }
        c.source = Some(Arc::new(TestPattern::new(slots.clone())));
    });
    if let Some(active) = s.m.write().call.call.as_mut() {
        active.camera = true;
    }
    s.tick_call();
}

/// A call from Sloane ringing.
pub fn ringing() -> (Teams, Arc<FakeCall>) {
    let (mut s, _) = calling(2);
    let call = FakeCall::new(CallStatus::Ringing, Vec::new(), None);
    let link: Arc<dyn CallLink> = call.clone();
    s.on_incoming_call("fx-call-1".to_owned(), "8:orgid:fx-mira".to_owned(), "Sloane Avery".to_owned(), false, link);
    (s, call)
}

/// The design review chat open, a meeting chat (its link
/// [`MEETING_URL`]) whose call has been running since a message of
/// `started`, in a window that joins calls; the peek, once asked for,
/// sees `n` people in the call and has attached.
pub fn running_meeting(n: usize, started: i64) -> (Teams, Arc<FakeDialer>) {
    let (mut s, dialer) = calling(n);
    let conv = crate::scenes::DESIGN_REVIEW;
    s.open(crate::state::Pane::Main, conv, None);
    for chat in s.m.write().sidebar.rows_of_mut(conv) {
        chat.meeting_join_url = Some(MEETING_URL.to_owned());
    }
    let started = serde_json::json!({
        "id": started.to_string(), "sender": "", "html": "", "time": "", "iso": "2025-10-30T08:00:00.000Z", "from_me": false, "reactions": [], "images": [],
        "call_event": { "call_id": "fx-live-call", "ended": false, "duration_secs": null, "conversation_url": "https://fixture.calls.example/conv/fx-live-call" },
    });
    if let Ok(m) = serde_json::from_value::<teams_model::MessageVm>(started)
        && let Some(c) = s.m.write().panes[crate::state::Pane::Main.ix()].conv.as_mut()
        && let crate::state::History::Known(messages) = &mut c.history
    {
        messages.push(m);
    }
    s.m.write().panes[crate::state::Pane::Main.ix()].rev += 1;
    if let Ok(mut peeked) = dialer.peeked.lock() {
        *peeked = Peeked { roster: roster(&s, n).into_iter().skip(1).collect(), attached: true, ended: false };
    }
    (s, dialer)
}

/// The design review's call running a little over twelve minutes, three
/// people in it as the peek sees them.
pub fn meeting_running(s: &mut Teams) {
    *s = running_meeting(4, chrono::Utc::now().timestamp_millis() - 754_000).0;
    s.sync_live_meeting();
}

/// The scenes, by name (`scenes::SCENES` lists them).
pub fn prejoin_scene(s: &mut Teams) {
    *s = prejoin().0;
    s.m.write().prefs.record_calls = true;
}

pub fn call_1(s: &mut Teams) {
    *s = call_of(1).0;
}
pub fn call_2(s: &mut Teams) {
    *s = call_of(2).0;
}
pub fn call_4(s: &mut Teams) {
    recording_scene(s, super::link::Recording::Active);
}
pub fn recording_error(s: &mut Teams) {
    recording_scene(s, super::link::Recording::Failed);
}

fn recording_scene(s: &mut Teams, status: super::link::Recording) {
    let (mut window, call) = call_of(4);
    window.m.write().prefs.record_calls = true;
    call.with(|c| c.recording = status);
    window.tick_call();
    *s = window;
}

pub fn call_6(s: &mut Teams) {
    *s = call_of(6).0;
}
pub fn call_9(s: &mut Teams) {
    *s = call_of(9).0;
}

pub fn call_share(s: &mut Teams) {
    let (mut t, call) = call_of(4);
    share_from(&mut t, &call);
    *s = t;
}

/// Nine under a shared screen: in a narrow window (`--size 800x760`) a
/// strip too long for the stage, which scrolls.
pub fn call_share_9(s: &mut Teams) {
    let (mut t, call) = call_of(9);
    share_from(&mut t, &call);
    *s = t;
}

/// A connected direct call with Add people available.
pub fn direct_call_people() -> Teams {
    let (mut s, dialer) = calling(2);
    let (id, name) = PEOPLE[0];
    s.start_direct_call(id, Some(name.to_owned()));
    s.join_from_prejoin();
    let Some(call) = dialer.calls().pop() else { panic!("the fixture did not join the direct call") };
    call.with(|c| c.status = Some(CallStatus::Connected));
    s.tick_call();
    s.toggle_call_side(CallSide::People);
    s
}

pub fn call_people(s: &mut Teams) {
    let (mut t, _) = call_of(5);
    t.toggle_call_side(CallSide::People);
    *s = t;
}

/// The call's chat open beside the stage: the design review's fixture
/// transcript stands in for the meeting's.
pub fn call_chat(s: &mut Teams) {
    let (mut t, call) = call_of(3);
    call.with(|c| c.thread = Some(crate::scenes::DESIGN_REVIEW.to_owned()));
    t.toggle_call_side(CallSide::Chat);
    *s = t;
}

/// The meeting's notes beside the stage, as read and followed: `who`
/// writing (a connection that may), or none (an observer's, the gate
/// having refused its edits).
fn with_notes(t: &mut Teams, who: Option<teams_core::notes::edit::Attribution>) {
    t.toggle_call_side(CallSide::Notes);
    t.show_call_notes(crate::call::notes::CallNotes::shown(MEETING_THREAD.to_owned(), fixture_notes_doc(), who));
}

/// The fixtures' writer of the notes: us.
pub fn fixture_writer() -> teams_core::notes::edit::Attribution {
    teams_core::notes::edit::Attribution { id: "fx-me@fixture.example".into(), name: "Theo Hartley".into(), email: "alex@fixture.example".into(), oid: "fx-me".into() }
}

/// A meeting's notes page as its snapshot's text chunk has it: headings,
/// bullets at two levels and a plain paragraph.
pub fn fixture_notes_chunk() -> serde_json::Value {
    let p = |props: serde_json::Value| serde_json::json!({"marker": {"refType": 1}, "props": props});
    let heading = |n: u8| p(serde_json::json!({"nodeType": "Paragraph", "style!reference": format!("Heading {n}")}));
    let bullet = |level: u8| p(serde_json::json!({"nodeType": "Paragraph", "list!reference": format!("{level};list!fx-agenda;0")}));
    let plain = p(serde_json::json!({"nodeType": "Paragraph"}));
    serde_json::json!({"segmentTexts": [
        "Agenda", heading(1),
        "Design review of the onboarding flow", bullet(0),
        "Copy for the empty states", bullet(1),
        "Release timing", bullet(0),
        "Sloane shares the updated mocks by Thursday.", plain,
        "Action items", heading(2),
        "Clara drafts the release note", bullet(0),
    ]})
}

/// [`fixture_notes_chunk`] as the page's text.
pub fn fixture_notes_doc() -> teams_core::notes::Doc {
    teams_core::notes::Doc::from_chunk(&fixture_notes_chunk()).unwrap_or_default()
}

pub fn call_notes(s: &mut Teams) {
    let (mut t, _) = call_of(3);
    with_notes(&mut t, Some(fixture_writer()));
    *s = t;
}

/// The notes in an observer beside teams-client: read only, and why.
pub fn call_notes_observer(s: &mut Teams) {
    let (mut t, _) = call_of(3);
    with_notes(&mut t, None);
    *s = t;
}

pub fn call_devices(s: &mut Teams) {
    let (mut t, _) = call_of(2);
    t.toggle_call_popover("devices");
    *s = t;
}

/// The camera's menu with its preview shown: the camera off, a private
/// look through the stand-in camera, fed a synthetic picture.
pub fn call_camera(s: &mut Teams) {
    let (mut t, dialer, _) = joined(2);
    crate::settings::scenes::background_pictures(&mut t);
    t.toggle_call_popover("camera");
    t.toggle_camera_preview();
    feed_last_camera_preview(&dialer);
    t.tick_call();
    *s = t;
}

pub fn call_reactions(s: &mut Teams) {
    let (mut t, _) = call_of(2);
    t.toggle_call_popover("reactions");
    *s = t;
}

pub fn call_incoming(s: &mut Teams) {
    *s = ringing().0;
}

/// Six tiles fed a 1280x720 synthetic source each (the windowed
/// measurement's scene).
pub fn call_video(s: &mut Teams) {
    let (mut t, call) = call_of(6);
    synthetic_video(&mut t, &call, (1280, 720));
    *s = t;
}

/// Two tiles, our camera on with the background's model still loading:
/// its word over our tile.
pub fn call_background(s: &mut Teams) {
    let (mut t, dialer) = calling(2);
    t.m.write().prefs.camera_background = teams_model::call::Background::Blur;
    t.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    t.join_from_prejoin();
    let call = dialer.calls().pop().unwrap_or_default();
    call.with(|c| {
        c.status = Some(CallStatus::Connected);
        c.thread = Some(MEETING_THREAD.to_owned());
    });
    if let Ok(mut b) = dialer.background.lock() {
        *b = BackgroundStatus::Loading;
    }
    synthetic_video(&mut t, &call, (640, 360));
    *s = t;
}

/// The meeting window's scenes (`--window meeting --scene NAME`): each a
/// call in the meeting window, drawn in its own state.
pub const MEETING_SCENES: &[crate::testing::Scene] = &[
    ("meeting-prejoin", meeting_prejoin),
    ("meeting-call", meeting_call),
    ("meeting-chat", meeting_chat),
    ("meeting-notes", meeting_notes),
    ("meeting-share", |s| {
        let (_, mut meeting, call) = call_apart(4);
        share_from(&mut meeting, &call);
        *s = meeting;
    }),
    ("meeting-video", |s| {
        let (_, mut meeting, call) = call_apart(2);
        synthetic_video(&mut meeting, &call, (640, 360));
        *s = meeting;
    }),
];

/// `s`, a window of an app with a meeting window, where the calls it
/// joins open.
pub fn with_meeting_window(mut s: Teams) -> Teams {
    s.m.write().windows.meeting = Some(crate::windows::WindowLink::default());
    s
}

/// The meeting's pre-join screen, in the meeting window: the main
/// window's state, and the meeting window's beside it.
pub fn prejoin_apart() -> (Teams, Teams, Arc<FakeDialer>) {
    let (s, dialer) = calling(4);
    let mut s = with_meeting_window(s);
    s.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    let meeting = s.meeting_sibling(crate::windows::unattached());
    (s, meeting, dialer)
}

/// In a call with `n` people, in the meeting window: the main window's
/// state, the meeting window's beside it (the call taken up there).
pub fn call_apart(n: usize) -> (Teams, Teams, Arc<FakeCall>) {
    let (s, dialer) = calling(n);
    let mut s = with_meeting_window(s);
    s.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    let mut meeting = s.meeting_sibling(crate::windows::unattached());
    meeting.join_from_prejoin();
    let call = dialer.calls().pop().unwrap_or_default();
    call.with(|c| {
        c.status = Some(CallStatus::Connected);
        c.thread = Some(MEETING_THREAD.to_owned());
    });
    meeting.sync_call_home();
    meeting.tick_call();
    (s, meeting, call)
}

fn meeting_prejoin(s: &mut Teams) {
    let (_, mut meeting, _) = prejoin_apart();
    meeting.sync_call_home();
    *s = meeting;
}

fn meeting_call(s: &mut Teams) {
    *s = call_apart(4).1;
}

/// The call's chat open beside the stage in the meeting window: the
/// design review's fixture transcript stands in for the meeting's.
fn meeting_chat(s: &mut Teams) {
    let (_, mut meeting, call) = call_apart(3);
    call.with(|c| c.thread = Some(crate::scenes::DESIGN_REVIEW.to_owned()));
    meeting.toggle_call_side(CallSide::Chat);
    *s = meeting;
}

/// The meeting's notes beside the stage in the meeting window.
fn meeting_notes(s: &mut Teams) {
    let (_, mut meeting, _) = call_apart(3);
    with_notes(&mut meeting, Some(fixture_writer()));
    *s = meeting;
}

/// Two windows and one incoming camera, for profiling the renderer
/// separately from the network, decoder and audio devices.
pub fn incoming_video(s: &mut Teams) {
    let (mut main, mut meeting, call) = call_apart(2);
    call.with(|c| c.roster[1].video_slot = Some(1));
    meeting.tick_call();
    // A real camera's first frame arrives after the window takes the call.
    call.with(|c| c.source = Some(Arc::new(TestPattern::incoming(1))));
    main.open(crate::state::Pane::Main, crate::scenes::DESIGN_REVIEW, None);
    *s = main;
}

/// The main window while its call is in the meeting window: the design
/// review open in its chat view, six people's synthetic video and the
/// call's chat panel open over there. A windowed run of this scene opens
/// the meeting window with it (`Teams::take_windows`).
pub fn call_elsewhere(s: &mut Teams) {
    let (mut t, dialer) = calling(6);
    t = with_meeting_window(t);
    t.start_call(MEETING_URL, Some("Stand-up".to_owned()));
    t.join_from_prejoin();
    let call = dialer.calls().pop().unwrap_or_default();
    call.with(|c| {
        c.status = Some(CallStatus::Connected);
        c.thread = Some(crate::scenes::DESIGN_REVIEW.to_owned());
    });
    t.tick_call();
    synthetic_video(&mut t, &call, (640, 360));
    t.toggle_call_side(CallSide::Chat);
    t.open(crate::state::Pane::Main, crate::scenes::DESIGN_REVIEW, None);
    *s = t;
}

/// The pre-join screen with a blur picked and the background's weights
/// missing: the setup dialog offers them, in `phase` (its download, a
/// fetch that never runs, `done` bytes in).
fn matting_setup(s: &mut Teams, phase: crate::call::backgrounds::SetupPhase, done: u64) {
    use crate::call::backgrounds as bg;
    let (mut t, dialer) = prejoin();
    let fetch: bg::Fetch = Arc::new(|_: &mut dyn FnMut(u64, u64) -> bool| Err("not in a scene".to_owned()));
    if let Ok(mut m) = dialer.matting.lock() {
        *m = Some(bg::plan_of(bg::fixture_packs(), fetch));
    }
    t.prejoin_pick(crate::call::DevicePicker::Background, Some("blur".to_owned()));
    if let Some(setup) = t.ui.layers.matting_setup.as_mut() {
        setup.show_for_scene(phase, done);
    }
    *s = t;
}

pub fn matting_offer(s: &mut Teams) {
    matting_setup(s, crate::call::backgrounds::SetupPhase::Offer, 0);
}

pub fn matting_downloading(s: &mut Teams) {
    matting_setup(s, crate::call::backgrounds::SetupPhase::Downloading, 47 << 20);
}

/// A blur picked in the call's camera menu with the weights missing: the
/// setup dialog over the menu, which stays open under it.
pub fn matting_call_menu(s: &mut Teams) {
    use crate::call::backgrounds as bg;
    let (mut t, dialer, _) = joined(2);
    let fetch: bg::Fetch = Arc::new(|_: &mut dyn FnMut(u64, u64) -> bool| Err("not in a scene".to_owned()));
    if let Ok(mut m) = dialer.matting.lock() {
        *m = Some(bg::plan_of(bg::fixture_packs(), fetch));
    }
    t.toggle_call_popover("camera");
    t.set_camera_background(teams_model::call::Background::Blur);
    *s = t;
}

pub fn matting_failed(s: &mut Teams) {
    matting_setup(s, crate::call::backgrounds::SetupPhase::Failed("downloading encoder.onnx: the server answered 404 Not Found".to_owned()), 0);
}
