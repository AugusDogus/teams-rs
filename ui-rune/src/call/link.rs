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

/// The recorder's own status, independent of the preference for future calls.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recording {
    #[default]
    Off,
    Starting,
    Teams,
    TeamsStopped,
    Restricted,
    Unconfirmed,
    Active,
    NoAudio,
    Failed,
}

/// A call the window shows: its state and roster read on the call's
/// tick, its controls sent as asked.
pub trait CallLink: FrameFeed {
    fn status(&self) -> CallStatus;
    fn recording(&self) -> Recording;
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

/// A look through the microphone before joining: the level, and whether
/// it hears speech.
pub trait MicLook {
    fn level(&self) -> f32;
    fn speaking(&self) -> bool;
}

/// A look through the camera (before joining, or a private one during a
/// call): its frames on [`FrameFeed`] (`video::LOCAL_PREVIEW`), under a
/// background. Each is started apart, as the GPUI app's `restart_preview`
/// and `restart_camera_preview` are, so the microphone's switch never
/// reopens the camera.
pub trait Preview: FrameFeed {
    fn set_background(&self, background: Background);
}

/// Where the camera background's model stands (teams-call's
/// `MattingStatus`), for the camera's picture to say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackgroundStatus {
    /// No model running: no background, or none set up yet.
    #[default]
    Off,
    /// Loading (seconds): the room alone goes out until it is ready.
    Loading,
    Ready,
    /// It stopped; the room alone goes out.
    Failed,
}

/// The background's model kept loaded while it is held (teams-call's
/// `MattingLease`): the pre-join screen holds one so the model is ready
/// when the camera comes on.
pub type Warmed = Box<dyn std::any::Any>;

/// What a call is joined from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JoinTarget {
    /// A meeting's link.
    Link(String),
    /// A person, for a direct call (`8:orgid:<id>`).
    Person(String),
    /// A meeting chat's running call `call_id`, joined at its own
    /// conversation with the context its peek's attach returned (the GPUI
    /// app's `Target::Live`); `url` is the meeting's link.
    Running { url: String, call_id: String, conversation_url: String },
}

/// A running meeting's call to attach to without joining it, to see who
/// is in it (teams-call's `PeekTarget`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeekAt {
    pub call_id: String,
    /// The call's conversation (its "call started" event's).
    pub conversation_url: String,
    /// The meeting chat's thread.
    pub thread_id: String,
    pub organizer_id: Option<String>,
}

/// What the peek at a running meeting's call has seen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peeked {
    /// Who is in the call, as its roster says.
    pub roster: Vec<Participant>,
    /// The attach has answered, so the call can be joined where it is.
    pub attached: bool,
    /// The peek is over (the call ended, or the attach failed).
    pub ended: bool,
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
    /// Recording for this join after applying any pre-join override.
    pub record: Option<crate::RecordTo>,
}

/// How this window makes calls: teams-call in the live copy, a stand-in
/// in tests and scenes.
pub trait Dialer {
    /// The microphones, speakers and cameras there are.
    fn devices(&self) -> Devices;
    /// Start listening to microphone `mic` (`None`: the default) for the
    /// pre-join screen's meter.
    fn mic_preview(&self, mic: Option<String>) -> Option<Arc<dyn MicLook>>;
    /// Start looking through camera `camera` (`None`: the first) under
    /// `background`.
    fn camera_preview(&self, camera: Option<String>, background: Background) -> Option<Arc<dyn Preview>>;
    /// Join `target` with `choice`: the call, ringing or connecting.
    fn join(&self, target: &JoinTarget, choice: &JoinChoice) -> Result<Arc<dyn CallLink>, String>;
    /// Whether `url` is a meeting link this window can join, and why not.
    fn joinable(&self, url: &str) -> Result<(), String>;
    /// Start the camera background's model now, ahead of the camera (it
    /// takes seconds to load), kept while the lease is held; none where
    /// there is no model to start.
    fn warm_background(&self) -> Option<Warmed> {
        None
    }
    /// Where the background's model stands.
    fn background_status(&self) -> BackgroundStatus {
        BackgroundStatus::Off
    }
    /// What the background's model still needs fetched (its weights, and
    /// on an NVIDIA card its runtime), and how; none when it is all here.
    fn matting_plan(&self) -> Option<crate::call::backgrounds::MattingPlan> {
        None
    }
    /// Attach to the running meeting's call `at` without joining it, in
    /// place of any attached before (none: let it go, which leaves the
    /// call's signaling), as the GPUI app's `sync_meeting_peek`.
    fn peek(&self, at: Option<PeekAt>) {
        let _ = at;
    }
    /// What the peek has seen so far.
    fn peeked(&self) -> Peeked {
        Peeked::default()
    }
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
    pub recording: Recording,
    pub roster: Vec<Participant>,
    pub thread: Option<String>,
    pub speaking: bool,
    pub remote_speaking: bool,
    pub sharing: bool,
    /// When true, `set_screen_share(true)` keeps `sharing == false` until a
    /// test flips it manually (modeling the desktop OS source picker).
    pub defer_share: bool,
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
    fn recording(&self) -> Recording {
        self.read(|s| s.recording).unwrap_or_default()
    }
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
            if !on || !s.defer_share {
                s.sharing = on;
            }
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

/// A pre-join preview that hears and sees nothing unless told: the
/// device it opened, its level and frames as a test sets them, and the
/// backgrounds put on it since.
#[derive(Default)]
pub struct FakePreview {
    pub device: Option<String>,
    pub level: Mutex<(f32, bool)>,
    pub frames: Mutex<Vec<(usize, Frame)>>,
    pub backgrounds: Mutex<Vec<Background>>,
}

impl FrameFeed for FakePreview {
    fn frames(&self) -> Vec<(usize, Frame)> {
        self.frames.lock().map(|f| f.clone()).unwrap_or_default()
    }
}

impl MicLook for FakePreview {
    fn level(&self) -> f32 {
        self.level.lock().map(|l| l.0).unwrap_or(0.0)
    }
    fn speaking(&self) -> bool {
        self.level.lock().map(|l| l.1).unwrap_or(false)
    }
}

impl Preview for FakePreview {
    fn set_background(&self, background: Background) {
        if let Ok(mut b) = self.backgrounds.lock() {
            b.push(background);
        }
    }
}

/// Joins that connect to a [`FakeCall`]: the devices it lists, the calls
/// it made and the previews it started.
#[derive(Default)]
pub struct FakeDialer {
    pub devices: Devices,
    /// The calls joined, with what they were joined from and as.
    pub joined: Mutex<Vec<(JoinTarget, JoinChoice, Arc<FakeCall>)>>,
    /// The microphone's and the camera's previews started, in order.
    pub mic_previews: Mutex<Vec<Arc<FakePreview>>>,
    pub camera_previews: Mutex<Vec<Arc<FakePreview>>>,
    /// The roster each call joins into.
    pub roster: Vec<Participant>,
    /// At each join, how many of its previews something else still held
    /// (a device the call couldn't then open).
    pub held_at_join: Mutex<Vec<usize>>,
    /// How many times the background's model was warmed, and where it
    /// stands, as a test sets it.
    pub warmed: Mutex<usize>,
    pub background: Mutex<BackgroundStatus>,
    /// The peeks asked for, in order, and what the peek sees, as a test
    /// sets it.
    pub peeks: Mutex<Vec<Option<PeekAt>>>,
    pub peeked: Mutex<Peeked>,
    /// The background's packs still missing, and their fetch, as a test
    /// sets them (none: all here).
    pub matting: Mutex<Option<crate::call::backgrounds::MattingPlan>>,
}

impl FakeDialer {
    /// The calls joined so far.
    pub fn calls(&self) -> Vec<Arc<FakeCall>> {
        self.joined.lock().map(|j| j.iter().map(|(_, _, c)| c.clone()).collect()).unwrap_or_default()
    }

    pub fn choices(&self) -> Vec<(JoinTarget, JoinChoice)> {
        self.joined.lock().map(|j| j.iter().map(|(t, c, _)| (t.clone(), c.clone())).collect()).unwrap_or_default()
    }

    /// The previews started so far, the microphone's then the camera's.
    pub fn previews(&self) -> Vec<Arc<FakePreview>> {
        let mics = self.mic_previews.lock().map(|p| p.clone()).unwrap_or_default();
        let cameras = self.camera_previews.lock().map(|p| p.clone()).unwrap_or_default();
        mics.into_iter().chain(cameras).collect()
    }
}

/// A stand-in shared with the test that put it in, which reads what it
/// joined.
impl Dialer for Arc<FakeDialer> {
    fn devices(&self) -> Devices {
        (**self).devices()
    }
    fn mic_preview(&self, mic: Option<String>) -> Option<Arc<dyn MicLook>> {
        (**self).mic_preview(mic)
    }
    fn camera_preview(&self, camera: Option<String>, background: Background) -> Option<Arc<dyn Preview>> {
        (**self).camera_preview(camera, background)
    }
    fn join(&self, target: &JoinTarget, choice: &JoinChoice) -> Result<Arc<dyn CallLink>, String> {
        (**self).join(target, choice)
    }
    fn joinable(&self, url: &str) -> Result<(), String> {
        (**self).joinable(url)
    }
    fn warm_background(&self) -> Option<Warmed> {
        (**self).warm_background()
    }
    fn background_status(&self) -> BackgroundStatus {
        (**self).background_status()
    }
    fn matting_plan(&self) -> Option<crate::call::backgrounds::MattingPlan> {
        (**self).matting_plan()
    }
    fn peek(&self, at: Option<PeekAt>) {
        (**self).peek(at)
    }
    fn peeked(&self) -> Peeked {
        (**self).peeked()
    }
}

impl Dialer for FakeDialer {
    fn devices(&self) -> Devices {
        self.devices.clone()
    }
    fn mic_preview(&self, mic: Option<String>) -> Option<Arc<dyn MicLook>> {
        let preview = Arc::new(FakePreview { device: mic, ..FakePreview::default() });
        if let Ok(mut p) = self.mic_previews.lock() {
            p.push(preview.clone());
        }
        Some(preview)
    }
    fn camera_preview(&self, camera: Option<String>, _: Background) -> Option<Arc<dyn Preview>> {
        let preview = Arc::new(FakePreview { device: camera, ..FakePreview::default() });
        if let Ok(mut p) = self.camera_previews.lock() {
            p.push(preview.clone());
        }
        Some(preview)
    }
    fn join(&self, target: &JoinTarget, choice: &JoinChoice) -> Result<Arc<dyn CallLink>, String> {
        let held = self.previews().iter().filter(|p| Arc::strong_count(p) > 2).count();
        if let Ok(mut h) = self.held_at_join.lock() {
            h.push(held);
        }
        let call = FakeCall::new(CallStatus::Connecting, self.roster.clone(), choice.thread.clone());
        #[cfg(target_arch = "wasm32")]
        call.with(|state| {
            state.status = Some(CallStatus::Connected);
            if let JoinTarget::Link(url) | JoinTarget::Running { url, .. } = target {
                state.thread = teams_model::vm::thread_from_meetup_link(url);
            }
        });
        if let Ok(mut j) = self.joined.lock() {
            j.push((target.clone(), choice.clone(), call.clone()));
        }
        Ok(call)
    }
    fn joinable(&self, url: &str) -> Result<(), String> {
        if teams_model::vm::is_meeting_link(url) { Ok(()) } else { Err("this meeting link isn't in a form the app understands yet".to_owned()) }
    }
    fn warm_background(&self) -> Option<Warmed> {
        if let Ok(mut n) = self.warmed.lock() {
            *n += 1;
        }
        Some(Box::new(()))
    }
    fn background_status(&self) -> BackgroundStatus {
        self.background.lock().map(|b| *b).unwrap_or_default()
    }
    fn matting_plan(&self) -> Option<crate::call::backgrounds::MattingPlan> {
        self.matting.lock().ok().and_then(|m| m.clone())
    }
    fn peek(&self, at: Option<PeekAt>) {
        if let Ok(mut p) = self.peeks.lock() {
            p.push(at);
        }
    }
    fn peeked(&self) -> Peeked {
        self.peeked.lock().map(|p| p.clone()).unwrap_or_default()
    }
}
