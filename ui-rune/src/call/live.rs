//! Calls in the live copy, through teams-call (the `calls` feature): the
//! warm calling session (prewarmed once the network starts), the calls
//! placed to us (teams-call's incoming watch attaches to each and reports
//! it ringing, so it is the live copy's alone), joining, the peek at a
//! running meeting's call (teams-call's roster peek, whose attach also
//! gives the context a join into that call needs), the devices and the
//! pre-join previews, and the camera's background (its weights, its
//! model warmed and how it stands). Nothing
//! here is built for an observer or an offline window: `install` puts a
//! dialer in only for the live copy, and `start` asks again.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::AppHandle;
use teams_call::call::media::{self, CameraPreview, CameraSource, MediaOptions, MicPreview, MicSource};
use teams_call::call::record::{self, Recorder};
use teams_call::call::{CallHandle, CallParticipant, CallState, CallingSession, PeekTarget, RosterPeek, Target};
use teams_core::auth::TokenManager;
use teams_model::call::Background;
use tokio::sync::watch;

use crate::call::backgrounds::{Fetch, MattingPlan, PackOffer};
use crate::call::link::{BackgroundStatus, CallLink, CallStatus, Device, Devices, Dialer, JoinChoice, JoinTarget, MicLook, Participant, PeekAt, Peeked, Preview, Recording, Warmed};
use crate::call::video::{Frame, FrameFeed};
use crate::services::Backend;
use crate::state::Teams;

/// The state of each call this process joined, for the wait on quit.
static JOINED: Mutex<Vec<tokio::sync::watch::Receiver<CallState>>> = Mutex::new(Vec::new());

fn over(state: &CallState) -> bool {
    matches!(state, CallState::Ended | CallState::Failed(_))
}

/// Keep `handle`'s state for the wait on quit.
fn note_joined(handle: &CallHandle) {
    if let Ok(mut joined) = JOINED.lock() {
        joined.retain(|s| !over(&s.borrow()));
        joined.push(handle.state_watch());
    }
}

/// The window has closed: a call still up then was left as its handle
/// went with the window's state. Wait (five seconds at most each) for
/// the service to have been told, so the process doesn't end first and
/// leave us in the call as a ghost (the GPUI app's `leave_and_wait` on
/// quit).
pub fn wait_for_leaves(rt: &tokio::runtime::Runtime) {
    let joined = JOINED.lock().map(|mut j| std::mem::take(&mut *j)).unwrap_or_default();
    for mut state in joined {
        if over(&state.borrow()) {
            continue;
        }
        let leave = async move {
            while !over(&state.borrow()) {
                if state.changed().await.is_err() {
                    break;
                }
            }
        };
        // Quit runs on the UI thread, outside Tokio. Create the timer
        // after entering the runtime or closing during a call panics.
        let left = rt.block_on(async { tokio::time::timeout(Duration::from_secs(5), leave).await });
        if left.is_err() {
            log::warn!("quitting: a call wasn't confirmed left within five seconds");
        }
    }
}

#[test]
fn quit_can_wait_for_a_call_from_outside_tokio() -> std::io::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build()?;
    let (sender, state) = tokio::sync::watch::channel(CallState::Connected);
    JOINED.lock().expect("call states").push(state);
    rt.spawn(async move { sender.send_replace(CallState::Ended); });
    wait_for_leaves(&rt);
    assert!(JOINED.lock().expect("call states").is_empty());
    Ok(())
}

/// The live copy's dialer: what joining needs, the warm session, and the
/// peek at the main pane's running meeting (by its call's id).
pub struct LiveDialer {
    app: AppHandle<Teams>,
    rt: tokio::runtime::Handle,
    tokens: Arc<TokenManager>,
    me: (String, String),
    calling: Arc<CallingSession>,
    peek: Mutex<Option<(String, RosterPeek)>>,
}

/// Put the live dialer in, when `s` is the live copy (never an observer's
/// or an offline window's).
pub fn install(s: &mut Teams) {
    let Backend::Online(online) = &s.svc.backend else { return };
    if !s.svc.live() {
        return;
    }
    let dialer = LiveDialer {
        app: online.app.clone(),
        rt: online.rt.clone(),
        tokens: online.client.tokens().clone(),
        me: (s.m.read().me.id.clone(), s.m.read().me.name.clone()),
        calling: CallingSession::new(),
        peek: Mutex::new(None),
    };
    s.m.write().call.dialer = Some(Box::new(dialer));
}

/// The network started: the live copy warms its calling session, so the
/// first join is fast, and takes the calls placed to us through it.
pub fn start(app: &AppHandle<Teams>) {
    let handle = app.clone();
    app.update(move |s, _| {
        if !s.svc.live() {
            return;
        }
        let Some((rt, tokens, calling)) = s.m.read().call.dialer.as_ref().and_then(|d| d.live()).map(|d| (d.rt.clone(), d.tokens.clone(), d.calling.clone())) else { return };
        calling.prewarm(&rt, tokens.clone());
        let mut incoming = calling.watch_incoming(&rt, tokens);
        rt.spawn(async move {
            while let Some(invite) = incoming.recv().await {
                handle.update(move |s, _| s.on_live_incoming(invite));
            }
        });
    });
}

impl Teams {
    /// A call placed to us: attached (and reported ringing) at once, as
    /// the GPUI app's `on_incoming_call` does, then rung here.
    fn on_live_incoming(&mut self, invite: teams_call::call::IncomingCall) {
        if !self.svc.live() || self.m.read().call.call.is_some() || self.m.read().call.incoming.is_some() {
            log::info!("incoming call while busy; not ringing here");
            return;
        }
        let (handle, recording) = {
            let m = self.m.read();
            let Some(dialer) = m.call.dialer.as_ref().and_then(|d| d.live()) else { return };
            // Settings as they are now, and the devices the last call used.
            let (recorder, recording) = dialer.recorder(m.prefs.direct_recording(), &invite.caller_name, None);
            let media = MediaOptions {
                mic: MicSource::Default,
                mic_device: m.call.mic_device.clone(),
                speaker_device: m.call.speaker_device.clone(),
                muted: false,
                recorder,
                ..MediaOptions::default()
            };
            let (id, name) = dialer.me.clone();
            let handle = teams_call::call::join_call(dialer.rt.clone(), dialer.tokens.clone(), id, name, Target::Incoming(Box::new(invite.clone())), media, Some(dialer.calling.clone()));
            (handle, recording)
        };
        note_joined(&handle);
        // Its camera, once turned on, is the one the last call used.
        let link: Arc<dyn CallLink> = Arc::new(LiveCall { handle, recording, camera: self.m.read().call.camera_device.clone() });
        self.on_incoming_call(invite.call_id, invite.caller_mri, invite.caller_name, invite.is_multi_party, link);
    }
}

/// Stop the camera background's model, whatever holds it, and wait for
/// it: for the way out of the process (teams-call's `Matting::shutdown`,
/// which the GPUI app's main calls after its loop).
pub fn stop_matting() {
    teams_call::call::background::Matting::shutdown();
}

/// A matting fetch's thread is running: one at a time in the process (a
/// cancelled one may still be finishing its current read).
static FETCHING: std::sync::LazyLock<Arc<std::sync::atomic::AtomicBool>> = std::sync::LazyLock::new(Arc::default);

/// What the camera's background still needs on this machine (the GPUI
/// app's `Plan::for_this_machine`, its packs not yet fetched), fetched in
/// turn into teams-call's packs' root, its progress over them all. A copy
/// that keeps nothing (`TEAMS_NO_PERSIST`) fetches nothing.
fn matting_plan() -> Option<MattingPlan> {
    use teams_call::call::background::{Plan, packs_root};
    let missing = Plan::for_this_machine().missing();
    if missing.is_empty() {
        return None;
    }
    let packs = missing.iter().map(|p| PackOffer { title: p.title, licence: p.licence, licence_url: p.licence_url, bytes: p.bytes() }).collect();
    let fetch: Fetch = Arc::new(move |progress: &mut dyn FnMut(u64, u64) -> bool| {
        if !teams_core::store::persists() {
            return Err("This copy keeps nothing on disk (TEAMS_NO_PERSIST), so the weights aren't fetched.".to_owned());
        }
        let (root, total) = (packs_root(), missing.iter().map(|p| p.bytes()).sum::<u64>());
        let mut before = 0u64;
        for pack in &missing {
            pack.fetch(&root, &mut |done, _| progress(before + done, total)).map_err(|e| format!("{e:#}"))?;
            before += pack.bytes();
        }
        Ok(())
    });
    Some(MattingPlan { packs, fetch, fetching: FETCHING.clone() })
}

impl LiveDialer {
    /// Apply the choice for this join only in the live copy.
    fn recorder(&self, record: Option<crate::RecordTo>, title: &str, thread: Option<String>) -> (Option<Recorder>, watch::Receiver<Recording>) {
        let Some(destination) = record else {
            log::info!("recording: off for this call");
            return (None, watch::channel(Recording::Off).1);
        };
        if !teams_core::store::persists() {
            log::warn!("recording: disabled in a non-persistent copy");
            return (None, watch::channel(Recording::Off).1);
        }
        log::info!("recording: requested {destination:?}");
        let request = record::Request { dir: record::dir_for(title), title: title.to_owned(), thread, me: self.me.1.clone() };
        let (tx, rx) = watch::channel(Recording::Starting);
        // The writer can fail while finalizing, after the call window closed.
        // Keep the main window's handle, never a recorder, for that notice.
        let app = self.app.clone();
        let notify = move |status| {
            let (state, notice) = match status {
                record::Status::Teams => (Recording::Teams, None),
                record::Status::TeamsStopped => (Recording::TeamsStopped, None),
                record::Status::Restricted => (Recording::Restricted, Some("Teams recording is restricted or permission could not be verified. Local recording is off.")),
                record::Status::Unconfirmed => (Recording::Unconfirmed, Some("Teams did not confirm recording. Check the meeting in Teams. Local recording is off.")),
                record::Status::Fallback => (Recording::Starting, Some("Teams recording is unavailable. Starting a local recording. Let everyone know.")),
                record::Status::Recording => (Recording::Active, None),
                record::Status::NoAudio => (Recording::NoAudio, Some("No audio is reaching the local recording. Check the call connection and audio devices.")),
                record::Status::Failed => (Recording::Failed, Some("The local recording may be missing or incomplete. Check free space and folder permissions.")),
            };
            tx.send_replace(state);
            if let Some(message) = notice {
                app.update(move |s, _| s.notify(message));
            }
        };
        let recorder = match destination {
            crate::RecordTo::Local => record::start(request, notify),
            crate::RecordTo::Teams | crate::RecordTo::PreferTeams => Some(record::teams(request, destination == crate::RecordTo::PreferTeams, notify)),
        };
        (recorder, rx)
    }
}

/// A camera by its index in the picker's list (`None`: the first), or the
/// test pattern `TEAMS_DEBUG_CAMERA=test` asks for.
fn camera_source(device: Option<&str>) -> CameraSource {
    if std::env::var("TEAMS_DEBUG_CAMERA").as_deref() == Ok("test") {
        return CameraSource::TestPattern;
    }
    CameraSource::Device(device.and_then(|d| d.parse().ok()).unwrap_or(0))
}

pub(super) fn list_devices() -> Devices {
    let (inputs, outputs) = media::list_devices();
    let device = |d: media::AudioDevice| Device { id: d.id, name: d.name };
    Devices {
        inputs: inputs.into_iter().map(device).collect(),
        outputs: outputs.into_iter().map(device).collect(),
        cameras: media::list_cameras().into_iter().map(|c| Device { id: c.index.to_string(), name: c.name }).collect(),
    }
}

impl Dialer for LiveDialer {
    fn devices(&self) -> Devices {
        list_devices()
    }

    fn mic_preview(&self, mic: Option<String>) -> Option<Arc<dyn MicLook>> {
        Some(Arc::new(LiveMic(MicPreview::start(mic))))
    }

    fn camera_preview(&self, camera: Option<String>, background: Background) -> Option<Arc<dyn Preview>> {
        Some(Arc::new(LiveCamera(CameraPreview::start(camera_source(camera.as_deref()), background))))
    }

    fn join(&self, target: &JoinTarget, choice: &JoinChoice) -> Result<Arc<dyn CallLink>, String> {
        let target = match target {
            JoinTarget::Link(url) => Target::parse(url).map_err(|e| format!("this meeting link isn't in a form the app understands yet ({e})"))?,
            JoinTarget::Person(mri) => Target::Mri(mri.clone()),
            // At its own conversation, with what the peek's attach said of
            // the meeting.
            JoinTarget::Running { call_id, conversation_url, .. } => {
                let meeting = self.peek.lock().ok().and_then(|p| p.as_ref().filter(|(id, _)| id == call_id).and_then(|(_, peek)| peek.meeting()));
                let meeting = meeting.ok_or("the running meeting's call was let go before it could be joined; press Join again")?;
                Target::Live { conversation_url: conversation_url.clone(), meeting }
            }
        };
        let (recorder, recording) = self.recorder(choice.record, &choice.title, target.thread_id());
        let media = MediaOptions {
            mic: MicSource::Default,
            mic_device: choice.mic.clone(),
            speaker_device: choice.speaker.clone(),
            muted: choice.muted,
            recorder,
            ..MediaOptions::default()
        };
        let (id, name) = self.me.clone();
        let handle = teams_call::call::join_call(self.rt.clone(), self.tokens.clone(), id, name, target, media, Some(self.calling.clone()));
        note_joined(&handle);
        if let Some(background) = &choice.camera {
            handle.set_camera(Some((camera_source(choice.camera_device.as_deref()), background.clone())));
        }
        Ok(Arc::new(LiveCall { handle, recording, camera: choice.camera_device.clone() }))
    }

    fn joinable(&self, url: &str) -> Result<(), String> {
        Target::parse(url).map(|_| ()).map_err(|e| e.to_string())
    }

    fn warm_background(&self) -> Option<Warmed> {
        teams_call::call::background::Matting::warm().map(|lease| Box::new(lease) as Warmed)
    }

    fn matting_plan(&self) -> Option<MattingPlan> {
        matting_plan()
    }

    fn peek(&self, at: Option<PeekAt>) {
        let Ok(mut peek) = self.peek.lock() else { return };
        // The one before goes first: dropped, it leaves its call.
        *peek = None;
        *peek = at.map(|at| {
            let (id, name) = self.me.clone();
            let target = PeekTarget { conversation_url: at.conversation_url, thread_id: at.thread_id, organizer_id: at.organizer_id };
            (at.call_id, teams_call::call::start_roster_peek(&self.rt, self.tokens.clone(), self.calling.clone(), id, name, target))
        });
    }

    fn peeked(&self) -> Peeked {
        let Ok(peek) = self.peek.lock() else { return Peeked::default() };
        let Some((_, peek)) = peek.as_ref() else { return Peeked::default() };
        let (roster, ended) = (peek.roster_watch(), peek.ended_watch());
        let roster: Vec<Participant> = roster.borrow().iter().map(participant).collect();
        let ended = *ended.borrow();
        Peeked { roster, attached: peek.meeting().is_some(), ended }
    }

    fn background_status(&self) -> BackgroundStatus {
        use teams_call::call::background::{MattingStatus, matting_status};
        match matting_status() {
            MattingStatus::Off => BackgroundStatus::Off,
            MattingStatus::Loading => BackgroundStatus::Loading,
            MattingStatus::Ready => BackgroundStatus::Ready,
            MattingStatus::Failed => BackgroundStatus::Failed,
        }
    }

    fn live(&self) -> Option<&LiveDialer> {
        Some(self)
    }
}

/// teams-call's handle as the window reads it, and the camera the
/// pre-join screen chose (the first one's otherwise).
struct LiveCall {
    recording: watch::Receiver<Recording>,
    handle: CallHandle,
    camera: Option<String>,
}

/// Someone in a teams-call roster, as the window reads them.
fn participant(p: &CallParticipant) -> Participant {
    Participant {
        id: p.id.clone(),
        name: p.name.clone(),
        active: p.active,
        video_slot: p.video_slot,
        share_source: p.share_source,
        dominant: p.dominant,
        muted: p.muted,
    }
}

impl FrameFeed for LiveCall {
    fn frames(&self) -> Vec<(usize, Frame)> {
        self.handle.video_frames()
    }

    fn watch_frames(&self, pump: &Arc<std::thread::Thread>) -> Option<Vec<(usize, Frame)>> {
        Some(self.handle.read_video_frames(Some(pump)))
    }
}

impl CallLink for LiveCall {
    fn recording(&self) -> Recording {
        *self.recording.borrow()
    }

    fn status(&self) -> CallStatus {
        match self.handle.state() {
            CallState::Connecting => CallStatus::Connecting,
            CallState::Ringing => CallStatus::Ringing,
            CallState::Connected => CallStatus::Connected,
            CallState::Ended => CallStatus::Ended,
            CallState::Failed(e) => CallStatus::Failed(e),
        }
    }
    fn roster(&self) -> Vec<Participant> {
        self.handle.roster().iter().map(participant).collect()
    }
    fn thread_id(&self) -> Option<String> {
        self.handle.thread_id()
    }
    fn speaking(&self) -> bool {
        self.handle.is_speaking()
    }
    fn remote_speaking(&self) -> bool {
        self.handle.remote_speaking()
    }
    fn is_sharing(&self) -> bool {
        self.handle.is_sharing()
    }
    fn set_camera(&self, camera: Option<Background>) {
        self.handle.set_camera(camera.map(|b| (camera_source(self.camera.as_deref()), b)));
    }
    fn set_background(&self, background: Background) {
        self.handle.set_background(background);
    }
    fn set_screen_share(&self, on: bool) {
        self.handle.set_screen_share(on);
    }
    fn set_muted(&self, muted: bool) {
        self.handle.set_muted(muted);
    }
    fn set_devices(&self, mic: Option<String>, speaker: Option<String>) {
        self.handle.set_devices(mic, speaker);
    }
    fn react(&self, name: &str) {
        self.handle.react(name);
    }
    fn add_participant(&self, mri: String, thread: String) {
        self.handle.add_participant(mri, thread);
    }
    fn accept(&self) {
        self.handle.accept();
    }
    fn reject(&self) {
        self.handle.reject();
    }
    fn leave(&self) {
        self.handle.leave();
    }
}

/// The pre-join screen's microphone preview (dropped, it stops).
struct LiveMic(MicPreview);

impl MicLook for LiveMic {
    fn level(&self) -> f32 {
        self.0.level()
    }
    fn speaking(&self) -> bool {
        self.0.is_speaking()
    }
}

/// A camera preview, the pre-join screen's or the call's private one
/// (dropped, it gives the camera up once its capture thread stops).
struct LiveCamera(CameraPreview);

impl FrameFeed for LiveCamera {
    fn frames(&self) -> Vec<(usize, Frame)> {
        self.0.frame().map(|f| vec![(crate::call::video::LOCAL_PREVIEW, f.into())]).unwrap_or_default()
    }
}

impl Preview for LiveCamera {
    fn set_background(&self, background: Background) {
        self.0.set_background(background);
    }
}
