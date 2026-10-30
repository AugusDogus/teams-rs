//! What the window asks of calls and reads from them, apart from how they
//! are made: a call's state and roster ([`CallLink`], teams-call's
//! `CallHandle` in the live copy, `live.rs`), the devices and previews a
//! pre-join screen offers, and joining ([`Dialer`]). [`FakeCall`] and
//! [`FakeDialer`] stand in for them in tests and scenes: they connect to
//! nothing, and say what was asked of them.

use std::sync::{Arc, Mutex};

use teams_model::call::Background;

use crate::call::video::{Frame, FrameFeed};

/// A call's state, as teams-call's `CallState` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallStatus {
    /// Signalling in progress (joining, negotiating media).
    Connecting,
    /// A direct call has reached the other person's clients and rings there.
    Ringing,
    /// Media is up.
    Connected,
    /// The call ended (we left, or the meeting ended).
    Ended,
    /// The call failed, and why.
    Failed(String),
}

impl CallStatus {
    pub fn is_over(&self) -> bool {
        matches!(self, CallStatus::Ended | CallStatus::Failed(_))
    }
}

/// Someone in a call's roster: the fields the stage draws from
/// teams-call's `CallParticipant`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    /// Their participant id (`8:orgid:<object id>`).
    pub id: String,
    pub name: String,
    /// In the call now.
    pub active: bool,
    /// The video slot carrying their camera, once subscribed.
    pub video_slot: Option<usize>,
    /// They are sharing a screen.
    pub share_source: Option<i64>,
    /// The SFU names them the dominant speaker.
    pub dominant: bool,
    /// Their microphone is off.
    pub muted: bool,
}

impl Participant {
    /// Their user object id, when the id names one.
    pub fn user_id(&self) -> Option<&str> {
        self.id.strip_prefix("8:orgid:")
    }
}

/// A call the window shows: its state and roster read on the call's
/// tick, its controls sent as asked.
pub trait CallLink: FrameFeed {
    fn status(&self) -> CallStatus;
    fn roster(&self) -> Vec<Participant>;
    /// The meeting's chat thread, once known.
    fn thread_id(&self) -> Option<String>;
    /// Our microphone hears speech.
    fn speaking(&self) -> bool;
    /// Audio is arriving from the others.
    fn remote_speaking(&self) -> bool;
    /// A screen share of ours is running.
    fn is_sharing(&self) -> bool;
    /// Send the camera (with this background) or stop it.
    fn set_camera(&self, camera: Option<Background>);
    fn set_background(&self, background: Background);
    /// Start sharing the screen (the desktop's picker chooses) or stop.
    fn set_screen_share(&self, on: bool);
    fn set_muted(&self, muted: bool);
    /// The microphone and speaker (`None`: the system's default).
    fn set_devices(&self, mic: Option<String>, speaker: Option<String>);
    fn react(&self, name: &str);
    /// Bring `mri` in, on the group chat `thread` that carries the call.
    fn add_participant(&self, mri: String, thread: String);
    /// Answer or decline a call ringing here.
    fn accept(&self);
    fn reject(&self);
    fn leave(&self);
}

/// A microphone, speaker or camera a picker lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// What the backend takes back.
    pub id: String,
    pub name: String,
}

/// The devices a pre-join screen offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub inputs: Vec<Device>,
    pub outputs: Vec<Device>,
    pub cameras: Vec<Device>,
}

/// A look through the microphone and camera before joining: the level
/// and whether it hears speech, and the camera's frames on
/// [`FrameFeed`] (`video::LOCAL_PREVIEW`).
pub trait Preview: FrameFeed {
    fn level(&self) -> f32;
    fn speaking(&self) -> bool;
    fn set_background(&self, background: Background);
}

/// What a call is joined from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinTarget {
    /// A meeting's link.
    Link(String),
    /// A person, for a direct call (`8:orgid:<id>`).
    Person(String),
}

/// What the pre-join screen chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinChoice {
    pub title: String,
    pub muted: bool,
    pub camera: Option<Background>,
    pub mic: Option<String>,
    pub speaker: Option<String>,
    pub camera_device: Option<String>,
    /// The meeting's thread, for a recording's name.
    pub thread: Option<String>,
}

/// How this window makes calls: teams-call in the live copy, a stand-in
/// in tests and scenes.
pub trait Dialer {
    /// The microphones, speakers and cameras there are.
    fn devices(&self) -> Devices;
    /// Start looking through the microphone (`mic_on`) and the camera
    /// (`camera`, when on) for the pre-join screen.
    fn preview(&self, mic: Option<String>, mic_on: bool, camera: Option<(Option<String>, Background)>) -> Option<Arc<dyn Preview>>;
    /// Join `target` with `choice`: the call, ringing or connecting.
    fn join(&self, target: &JoinTarget, choice: &JoinChoice) -> Result<Arc<dyn CallLink>, String>;
    /// Whether `url` is a meeting link this window can join, and why not.
    fn joinable(&self, url: &str) -> Result<(), String>;
    /// The live copy's dialer, when this is it.
    #[cfg(feature = "calls")]
    fn live(&self) -> Option<&crate::call::live::LiveDialer> {
        None
    }
}

/// What was asked of a [`FakeCall`], in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Camera(Option<Background>),
    Background(Background),
    Share(bool),
    Muted(bool),
    Devices(Option<String>, Option<String>),
    React(String),
    Add(String, String),
    Accept,
    Reject,
    Leave,
}

/// A call that connects to nothing: what tests and scenes show. Its state,
/// roster and talk are set by hand, and it keeps what was asked of it.
#[derive(Default)]
pub struct FakeCall {
    pub state: Mutex<FakeState>,
}

#[derive(Default)]
pub struct FakeState {
    pub status: Option<CallStatus>,
    pub roster: Vec<Participant>,
    pub thread: Option<String>,
    pub speaking: bool,
    pub remote_speaking: bool,
    pub sharing: bool,
    pub asked: Vec<Asked>,
    /// Its video sources' latest frames, by slot.
    pub frames: Vec<(usize, Frame)>,
    /// Frames made on demand (the synthetic source), after `frames`.
    pub source: Option<Arc<dyn FrameFeed>>,
}

impl FakeCall {
    /// A call in `status` with `roster` in it, its chat `thread`.
    pub fn new(status: CallStatus, roster: Vec<Participant>, thread: Option<String>) -> Arc<FakeCall> {
        Arc::new(FakeCall { state: Mutex::new(FakeState { status: Some(status), roster, thread, ..FakeState::default() }) })
    }

    /// Change it by hand.
    pub fn with(&self, f: impl FnOnce(&mut FakeState)) {
        if let Ok(mut s) = self.state.lock() {
            f(&mut s);
        }
    }

    /// What was asked of it.
    pub fn asked(&self) -> Vec<Asked> {
        self.state.lock().map(|s| s.asked.clone()).unwrap_or_default()
    }

    fn ask(&self, a: Asked) {
        self.with(|s| s.asked.push(a));
    }

    fn read<T>(&self, f: impl FnOnce(&FakeState) -> T) -> Option<T> {
        self.state.lock().ok().map(|s| f(&s))
    }
}

impl FrameFeed for FakeCall {
    fn frames(&self) -> Vec<(usize, Frame)> {
        let (mut frames, source) = self.read(|s| (s.frames.clone(), s.source.clone())).unwrap_or_default();
        if let Some(source) = source {
            frames.extend(source.frames());
        }
        frames
    }
}

impl CallLink for FakeCall {
    fn status(&self) -> CallStatus {
        self.read(|s| s.status.clone()).flatten().unwrap_or(CallStatus::Connecting)
    }
    fn roster(&self) -> Vec<Participant> {
        self.read(|s| s.roster.clone()).unwrap_or_default()
    }
    fn thread_id(&self) -> Option<String> {
        self.read(|s| s.thread.clone()).flatten()
    }
    fn speaking(&self) -> bool {
        self.read(|s| s.speaking).unwrap_or(false)
    }
    fn remote_speaking(&self) -> bool {
        self.read(|s| s.remote_speaking).unwrap_or(false)
    }
    fn is_sharing(&self) -> bool {
        self.read(|s| s.sharing).unwrap_or(false)
    }
    fn set_camera(&self, camera: Option<Background>) {
        self.ask(Asked::Camera(camera));
    }
    fn set_background(&self, background: Background) {
        self.ask(Asked::Background(background));
    }
    fn set_screen_share(&self, on: bool) {
        self.with(|s| {
            s.sharing = on;
            s.asked.push(Asked::Share(on));
        });
    }
    fn set_muted(&self, muted: bool) {
        self.ask(Asked::Muted(muted));
    }
    fn set_devices(&self, mic: Option<String>, speaker: Option<String>) {
        self.ask(Asked::Devices(mic, speaker));
    }
    fn react(&self, name: &str) {
        self.ask(Asked::React(name.to_owned()));
    }
    fn add_participant(&self, mri: String, thread: String) {
        self.ask(Asked::Add(mri, thread));
    }
    fn accept(&self) {
        self.with(|s| {
            s.status = Some(CallStatus::Connecting);
            s.asked.push(Asked::Accept);
        });
    }
    fn reject(&self) {
        self.with(|s| {
            s.status = Some(CallStatus::Ended);
            s.asked.push(Asked::Reject);
        });
    }
    fn leave(&self) {
        self.with(|s| {
            s.status = Some(CallStatus::Ended);
            s.asked.push(Asked::Leave);
        });
    }
}

/// A pre-join preview that hears and sees nothing unless told.
#[derive(Default)]
pub struct FakePreview {
    pub level: Mutex<(f32, bool)>,
    pub frames: Mutex<Vec<(usize, Frame)>>,
}

impl FrameFeed for FakePreview {
    fn frames(&self) -> Vec<(usize, Frame)> {
        self.frames.lock().map(|f| f.clone()).unwrap_or_default()
    }
}

impl Preview for FakePreview {
    fn level(&self) -> f32 {
        self.level.lock().map(|l| l.0).unwrap_or(0.0)
    }
    fn speaking(&self) -> bool {
        self.level.lock().map(|l| l.1).unwrap_or(false)
    }
    fn set_background(&self, _: Background) {}
}

/// Joins that connect to a [`FakeCall`]: the devices it lists, the calls
/// it made and the previews it started.
#[derive(Default)]
pub struct FakeDialer {
    pub devices: Devices,
    /// The calls joined, with what they were joined from and as.
    pub joined: Mutex<Vec<(JoinTarget, JoinChoice, Arc<FakeCall>)>>,
    pub previews: Mutex<Vec<Arc<FakePreview>>>,
    /// The roster each call joins into.
    pub roster: Vec<Participant>,
    /// At each join, how many of its previews something else still held
    /// (a device the call couldn't then open).
    pub held_at_join: Mutex<Vec<usize>>,
}

impl FakeDialer {
    /// The calls joined so far.
    pub fn calls(&self) -> Vec<Arc<FakeCall>> {
        self.joined.lock().map(|j| j.iter().map(|(_, _, c)| c.clone()).collect()).unwrap_or_default()
    }

    pub fn choices(&self) -> Vec<(JoinTarget, JoinChoice)> {
        self.joined.lock().map(|j| j.iter().map(|(t, c, _)| (t.clone(), c.clone())).collect()).unwrap_or_default()
    }
}

/// A stand-in shared with the test that put it in, which reads what it
/// joined.
impl Dialer for Arc<FakeDialer> {
    fn devices(&self) -> Devices {
        (**self).devices()
    }
    fn preview(&self, mic: Option<String>, mic_on: bool, camera: Option<(Option<String>, Background)>) -> Option<Arc<dyn Preview>> {
        (**self).preview(mic, mic_on, camera)
    }
    fn join(&self, target: &JoinTarget, choice: &JoinChoice) -> Result<Arc<dyn CallLink>, String> {
        (**self).join(target, choice)
    }
    fn joinable(&self, url: &str) -> Result<(), String> {
        (**self).joinable(url)
    }
}

impl Dialer for FakeDialer {
    fn devices(&self) -> Devices {
        self.devices.clone()
    }
    fn preview(&self, _: Option<String>, _: bool, _: Option<(Option<String>, Background)>) -> Option<Arc<dyn Preview>> {
        let preview = Arc::new(FakePreview::default());
        if let Ok(mut p) = self.previews.lock() {
            p.push(preview.clone());
        }
        Some(preview)
    }
    fn join(&self, target: &JoinTarget, choice: &JoinChoice) -> Result<Arc<dyn CallLink>, String> {
        let held = self.previews.lock().map(|p| p.iter().filter(|p| Arc::strong_count(p) > 1).count()).unwrap_or(0);
        if let Ok(mut h) = self.held_at_join.lock() {
            h.push(held);
        }
        let call = FakeCall::new(CallStatus::Connecting, self.roster.clone(), choice.thread.clone());
        if let Ok(mut j) = self.joined.lock() {
            j.push((target.clone(), choice.clone(), call.clone()));
        }
        Ok(call)
    }
    fn joinable(&self, url: &str) -> Result<(), String> {
        if teams_model::vm::is_meeting_link(url) { Ok(()) } else { Err("this meeting link isn't in a form the app understands yet".to_owned()) }
    }
}
