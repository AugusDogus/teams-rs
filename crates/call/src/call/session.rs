//! A live native call, driven end-to-end and exposed as a UI-friendly handle.
//!
//! [`join_call`] spawns the whole reverse-engineered flow (authz → Trouter →
//! registrar → epconv → media offer → join → answer → acknowledge → endpoint
//! state) on the current tokio runtime and returns a [`CallHandle`]. The handle
//! carries `watch` channels for call state and roster, plus mute/leave controls,
//! so a UI can render the call without knowing any of the signaling. The
//! `call-probe` binary is a thin CLI over this module.

mod cloud;

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use futures::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

use crate::auth::TokenManager;
use crate::call::video_caps::VideoCaps;
use crate::call::media::{CameraSource, McpEvent, MediaOptions, Peer, RustMedia, VideoSlots, VideoState, CAMERA_SLOT, REMOTE_SHARE};
use crate::call::warm::CallingSession;
use crate::call::join::{
    GroupChat, JoinParams, JoinRequest, MediaDescription, MeetingContext,
    ParticipantFrom,
};
use crate::call::sdp;
use crate::consts;

/// The `x-microsoft-skype-client` UA Teams' calling plane expects.
const SKYPE_CLIENT: &str = crate::call::join::PLATFORM_NAME;

/// High-level state of a call, surfaced to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallState {
    /// Signaling in progress (joining, negotiating media).
    Connecting,
    /// A direct call has reached the other person's clients and is ringing
    /// there (their `callProgress` came back).
    Ringing,
    /// Media is up (ICE connected); audio is flowing.
    Connected,
    /// The call ended normally (we left, or the meeting ended).
    Ended,
    /// The call failed; the string is a human-readable reason.
    Failed(String),
}

/// A participant in the call roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallParticipant {
    pub id: String,
    pub name: String,
    /// `true` while the participant is actively in the call.
    pub active: bool,
    /// Media-controller source id of this participant's camera stream, when
    /// one of their endpoints (other than ours) is sending video.
    pub video_source: Option<i64>,
    /// Same for their screen share.
    pub share_source: Option<i64>,
    /// Which of our video slots carries their camera (see
    /// [`CallHandle::video_frames`]). Direct peers need no subscription.
    pub video_slot: Option<usize>,
    /// Media-controller source id of their audio stream (dominant-speaker
    /// history names speakers by it).
    pub audio_source: Option<i64>,
    /// The SFU currently reports them as the dominant speaker.
    pub dominant: bool,
    /// Their microphone is off: every endpoint of theirs says so in its
    /// endpoint state (what our own client publishes when we mute), or the
    /// organizer muted their audio from the server side.
    pub muted: bool,
}

/// What we're joining.
#[derive(Debug, Clone)]
pub enum Target {
    /// A `/meet/<code>?p=<passcode>` meeting link.
    Meeting {
        code: String,
        passcode: String,
        url: String,
    },
    /// A meeting thread id (`19:meeting_…@thread.v2`), with the organizer
    /// and their tenant when the link named them (the `context` of a
    /// `meetup-join` link): a meeting of another organization is found by
    /// them, and resolved by the thread id alone in our own tenant it would
    /// be a new meeting.
    Thread { id: String, organizer: Option<MeetingOrganizer> },
    /// A user MRI for a 1:1 call (`8:orgid:<guid>`).
    Mri(String),
    /// A call already running, joined at its own conversation URL (the one
    /// its "call started" event carries) with the meeting context the
    /// roster attach returned. This is how the official client joins from
    /// a meeting chat: no epconv, which would start a second call in the
    /// thread instead.
    Live { conversation_url: String, meeting: MeetingContext },
    /// A call someone placed to us, as its push described it: attached and
    /// rung at once; answered or declined by the handle's `accept`/`reject`.
    Incoming(Box<IncomingCall>),
}

/// The organizer of a meeting and their tenant, as a `meetup-join` link's
/// `context` names them (`{"Tid": …, "Oid": …}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingOrganizer {
    pub tenant_id: String,
    pub organizer_id: String,
}

/// An incoming direct call, from the `evt: 107` push the calling Trouter
/// delivers (captured 2026-09-17): who is calling, the participant id the
/// service gave us, where to attach, the conversation, and the caller's
/// media offer in Teams' dialect.
#[derive(Debug, Clone)]
pub struct IncomingCall {
    pub call_id: String,
    pub caller_mri: String,
    pub caller_name: String,
    pub my_participant_id: String,
    pub attach_url: String,
    pub conversation_url: String,
    pub offer: String,
    pub media_leg_id: String,
    pub is_multi_party: bool,
    /// The group carrying the ring, when the invitation supplies it.
    pub group_thread: Option<String>,
}

/// The incoming call a calling-Trouter frame announces, if it is one: a
/// `3:::` POST to the registration's root whose body is `{"evt": 107|109,
/// "gp": <base64 JSON>}`.
pub fn parse_incoming(frame: &str) -> Option<IncomingCall> {
    let data = frame.strip_prefix("3:::")?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    let body: serde_json::Value = serde_json::from_str(outer.get("body")?.as_str()?).ok()?;
    let evt = body.get("evt").and_then(|e| e.as_i64())?;
    if evt != 107 && evt != 109 {
        return None;
    }
    use base64::Engine as _;
    let gp = base64::engine::general_purpose::STANDARD.decode(body.get("gp")?.as_str()?).ok()?;
    let payload: serde_json::Value = serde_json::from_slice(&gp).ok()?;
    let notification = payload.get("callNotification")?;
    let text = |v: &serde_json::Value, path: &str| v.pointer(path).and_then(|x| x.as_str()).map(str::to_string);
    Some(IncomingCall {
        call_id: text(&payload, "/debugContent/callId").unwrap_or_default(),
        caller_mri: text(notification, "/from/id")?,
        caller_name: text(notification, "/from/displayName").unwrap_or_else(|| "Someone".into()),
        my_participant_id: text(notification, "/to/participantId")?,
        attach_url: text(notification, "/links/attach")?,
        conversation_url: text(&payload, "/conversationInvitation/conversationController")?,
        offer: text(notification, "/mediaContent/blob")?,
        media_leg_id: text(notification, "/mediaContent/mediaLegId").unwrap_or_else(media_leg_id),
        is_multi_party: evt == 109 || payload.pointer("/conversationInvitation/isMultiParty").and_then(|m| m.as_bool()).unwrap_or(false),
        group_thread: text(&payload, "/groupChat/threadId").filter(|id| id.starts_with("19:") && id.ends_with("@thread.v2")),
    })
}

impl Target {
    /// Parse a meeting link (short `/meet/<code>?p=…` or the classic
    /// `/l/meetup-join/<thread id>/…`), a bare thread id, or an MRI.
    pub fn parse(arg: &str) -> Result<Self> {
        if let Some(rest) = arg.split("/l/meetup-join/").nth(1) {
            // The thread id is the first path segment, percent-encoded
            // (`19%3ameeting_…%40thread.v2`); the organizer and their
            // tenant are in the `context` query, JSON percent-encoded.
            let segment = rest.split(['/', '?']).next().unwrap_or("");
            let thread = percent_decode(segment);
            if thread.starts_with("19:") {
                let organizer = rest
                    .split_once('?')
                    .map(|(_, query)| query)
                    .into_iter()
                    .flat_map(|query| query.split('&'))
                    .find_map(|kv| kv.strip_prefix("context="))
                    .and_then(|context| serde_json::from_str::<serde_json::Value>(&percent_decode(context)).ok())
                    .and_then(|context| {
                        let s = |key: &str| context.get(key).and_then(|v| v.as_str()).filter(|v| !v.is_empty()).map(String::from);
                        Some(MeetingOrganizer { tenant_id: s("Tid")?, organizer_id: s("Oid")? })
                    });
                return Ok(Target::Thread { id: thread, organizer });
            }
            bail!("meetup-join link without a thread id: {arg}");
        }
        if let Some(rest) = arg.split("/meet/").nth(1) {
            let (code, query) = rest.split_once('?').unwrap_or((rest, ""));
            let passcode = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("p="))
                .unwrap_or("")
                .to_string();
            return Ok(Target::Meeting {
                code: code.trim_end_matches('/').to_string(),
                passcode,
                url: arg.to_string(),
            });
        }
        if arg.starts_with("19:") {
            Ok(Target::Thread { id: arg.to_string(), organizer: None })
        } else if arg.starts_with("8:") {
            Ok(Target::Mri(arg.to_string()))
        } else {
            bail!("unrecognized target: {arg} (expected a /meet/ link, 19: thread, or 8: mri)")
        }
    }

    pub fn thread_id(&self) -> Option<String> {
        match self {
            Target::Thread { id, .. } => Some(id.clone()),
            Target::Live { meeting, .. } => Some(meeting.group_chat.thread_id.clone()),
            Target::Incoming(invite) => invite.group_thread.clone(),
            _ => None,
        }
    }
}

/// Decode `%XX` escapes (enough for a thread id in a URL path).
use crate::util::{excerpt, percent_decode};

#[cfg(test)]
mod target_tests {
    use super::Target;

    #[test]
    fn meetup_join_links_resolve_to_the_thread() {
        let url = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_NjU4NWYyZjMtYzNlNy00Y2MyLWExNDQtNGY0MjNmNDcxM2Uz%40thread.v2/0?context=%7b%22Tid%22%3a%229b3f%22%7d";
        match Target::parse(url).unwrap() {
            Target::Thread { id, organizer } => {
                assert_eq!(id, "19:meeting_NjU4NWYyZjMtYzNlNy00Y2MyLWExNDQtNGY0MjNmNDcxM2Uz@thread.v2");
                // A context naming no organizer names no one.
                assert_eq!(organizer, None);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn meetup_join_links_carry_the_organizer_and_tenant() {
        // Another organization's meeting, as its invite links it (captured
        // 2026-09-28): the join must name the organizer's tenant.
        let url = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_MGJkOWU0ODItZTQ1ZC00ZjZhLTgyOTMtMTM4NzRlODcyMmNm%40thread.v2/0?context=%7b%22Tid%22%3a%2200000000-0000-4000-8000-000000000101%22%2c%22Oid%22%3a%2200000000-0000-4000-8000-000000000102%22%7d";
        match Target::parse(url).unwrap() {
            Target::Thread { id, organizer } => {
                assert_eq!(id, "19:meeting_MGJkOWU0ODItZTQ1ZC00ZjZhLTgyOTMtMTM4NzRlODcyMmNm@thread.v2");
                let organizer = organizer.unwrap();
                assert_eq!(organizer.tenant_id, "00000000-0000-4000-8000-000000000101");
                assert_eq!(organizer.organizer_id, "00000000-0000-4000-8000-000000000102");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn short_links_keep_code_and_passcode() {
        match Target::parse("https://teams.microsoft.com/meet/10000000000020?p=FixtureMeeting0002").unwrap() {
            Target::Meeting { code, passcode, .. } => {
                assert_eq!(code, "10000000000020");
                assert_eq!(passcode, "FixtureMeeting0002");
            }
            other => panic!("{other:?}"),
        }
    }
}

enum CallControl {
    /// The user muted or unmuted: [`MicSwitch`] has which.
    MuteChanged,
    /// Turn the camera on (from a source, under a background effect) or off.
    SetCamera(Option<(CameraSource, crate::call::background::Background)>),
    /// Change the running camera's background effect.
    SetBackground(crate::call::background::Background),
    /// Start or stop sharing the screen.
    SetScreenShare(bool),
    /// Switch mic/speaker (`None` = system default).
    SetDevices { mic: Option<String>, speaker: Option<String> },
    Leave,
    /// Take an incoming call (media is made and the acceptance posted).
    Accept,
    /// Decline an incoming call.
    Reject,
    /// Send a reaction to everyone on the call (`like`, `heart`, `laugh`,
    /// `surprised`, `applause`).
    React(String),
    /// Bring someone into the call, on the group chat that carries it.
    AddParticipant { mri: String, thread_id: String },
}

/// A live call. Dropping it leaves the call.
pub struct CallHandle {
    state: watch::Receiver<CallState>,
    roster: watch::Receiver<Vec<CallParticipant>>,
    /// The meeting's chat thread: known from the target for a thread or a
    /// running call, learned from the join for a meeting link.
    thread: watch::Receiver<Option<String>>,
    control: mpsc::UnboundedSender<CallControl>,
    mic: Arc<MicSwitch>,
}

/// The local mic as the handle and the call's loop share it. Muting goes
/// straight to the media plane from here: the loop may be some seconds
/// into a request, and until it came back the mic was still sending.
struct MicSwitch {
    /// What the user last asked for; every media session is given it.
    muted: std::sync::atomic::AtomicBool,
    /// Its activity, published by the media plane once it's up.
    local: std::sync::Mutex<Option<LocalMic>>,
    /// The user has left: a camera or a share asked for before that, and
    /// still in the queue, is not to start.
    left: std::sync::atomic::AtomicBool,
}

impl MicSwitch {
    fn new(muted: bool) -> Self {
        Self { muted: std::sync::atomic::AtomicBool::new(muted), local: std::sync::Mutex::new(None), left: Default::default() }
    }

    fn muted(&self) -> bool {
        self.muted.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn leave(&self) {
        self.left.store(true, std::sync::atomic::Ordering::Relaxed);
        self.set_muted(true);
    }

    fn left(&self) -> bool {
        self.left.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn set_muted(&self, muted: bool) {
        // Under the lock, so a session taking over meanwhile starts with it.
        let local = self.local.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.muted.store(muted, std::sync::atomic::Ordering::Relaxed);
        if let Some(mic) = local.as_ref() {
            mic.muted.store(muted, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// `mic` is the call's from now on, muted if the user has muted.
    fn publish(&self, mic: LocalMic) {
        let mut local = self.local.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        mic.muted.store(self.muted(), std::sync::atomic::Ordering::Relaxed);
        *local = Some(mic);
    }
}

/// Snapshot handles for the local mic (shared atomics from the media plane).
struct LocalMic {
    muted: Arc<std::sync::atomic::AtomicBool>,
    speaking: Arc<std::sync::atomic::AtomicBool>,
    level: Arc<std::sync::atomic::AtomicU32>,
    remote_speaking: Arc<std::sync::atomic::AtomicBool>,
    sharing: Arc<std::sync::atomic::AtomicBool>,
    video: Arc<std::sync::Mutex<VideoState>>,
}

impl LocalMic {
    fn of(call: &RustMedia) -> Self {
        Self {
            muted: call.muted_flag(),
            speaking: call.speaking_flag(),
            level: call.level_word(),
            remote_speaking: call.remote_speaking_flag(),
            sharing: call.sharing_flag(),
            video: call.video_state(),
        }
    }
}

impl CallHandle {
    /// Latest call state (cheap to poll from a UI tick).
    pub fn state(&self) -> CallState {
        self.state.borrow().clone()
    }

    /// A receiver that changes whenever the state changes.
    pub fn state_watch(&self) -> watch::Receiver<CallState> {
        self.state.clone()
    }

    /// Latest roster.
    pub fn roster(&self) -> Vec<CallParticipant> {
        self.roster.borrow().clone()
    }

    /// A receiver that changes whenever the roster changes.
    pub fn roster_watch(&self) -> watch::Receiver<Vec<CallParticipant>> {
        self.roster.clone()
    }

    /// The meeting's chat thread id, once known (`None` for a 1:1 call, or
    /// before a meeting link has resolved).
    pub fn thread_id(&self) -> Option<String> {
        self.thread.borrow().clone()
    }

    /// Whether our mic currently hears speech (RNNoise VAD, gated by mute).
    pub fn is_speaking(&self) -> bool {
        self.mic
            .local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| m.speaking.load(std::sync::atomic::Ordering::Relaxed)))
            .unwrap_or(false)
    }

    /// Whether audio is currently arriving from the meeting (someone else is
    /// talking). One flag for the whole mix: the SFU doesn't tell us who.
    pub fn remote_speaking(&self) -> bool {
        self.mic
            .local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| m.remote_speaking.load(std::sync::atomic::Ordering::Relaxed)))
            .unwrap_or(false)
    }

    /// Whether a screen share is actually running (false again once the
    /// capture ends, including when the source picker was cancelled).
    pub fn is_sharing(&self) -> bool {
        self.mic
            .local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| m.sharing.load(std::sync::atomic::Ordering::Relaxed)))
            .unwrap_or(false)
    }

    /// Local mic level 0.0..1.0 for a meter.
    pub fn mic_level(&self) -> f32 {
        self.mic
            .local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| f32::from_bits(m.level.load(std::sync::atomic::Ordering::Relaxed))))
            .unwrap_or(0.0)
    }

    /// Latest video frames by slot: `LOCAL_PREVIEW` (0) for our camera, Teams
    /// video mids 1..=5 for remote streams.
    pub fn video_frames(&self) -> Vec<(usize, teams_model::call::SlotFrame)> {
        self.read_video_frames(None)
    }

    /// Register the window's pump before copying the latest slots, so a
    /// frame arriving between the copy and parking cannot be missed.
    pub fn read_video_frames(&self, pump: Option<&Arc<std::thread::Thread>>) -> Vec<(usize, teams_model::call::SlotFrame)> {
        self.mic
            .local
            .lock()
            .ok()
            .and_then(|l| {
                l.as_ref().and_then(|m| {
                    m.video
                        .lock()
                        .ok()
                        .map(|mut v| {
                            if let Some(pump) = pump {
                                v.watch(pump);
                            }
                            v.frames.iter().map(|(k, f)| (*k, f.clone())).collect()
                        })
                })
            })
            .unwrap_or_default()
    }

    /// Start sending the camera from `source` or stop it (`None`).
    pub fn set_camera(&self, camera: Option<(CameraSource, crate::call::background::Background)>) {
        let _ = self.control.send(CallControl::SetCamera(camera));
    }

    /// Change the camera's background effect without restarting it.
    pub fn set_background(&self, background: crate::call::background::Background) {
        let _ = self.control.send(CallControl::SetBackground(background));
    }

    /// Start (opens the desktop's source picker) or stop sharing the screen.
    pub fn set_screen_share(&self, on: bool) {
        let _ = self.control.send(CallControl::SetScreenShare(on));
    }

    /// Mute or unmute the local mic: here and now, and the roster's icon
    /// (our endpoint state) when the call's loop comes to it.
    pub fn set_muted(&self, muted: bool) {
        self.mic.set_muted(muted);
        let _ = self.control.send(CallControl::MuteChanged);
    }

    /// Switch the mic and/or speaker mid-call (`None` = system default).
    pub fn set_devices(&self, mic: Option<String>, speaker: Option<String>) {
        let _ = self.control.send(CallControl::SetDevices { mic, speaker });
    }

    /// Leave the call (sends a proper `/leave` so we don't linger as a ghost).
    /// Answer an incoming call.
    pub fn accept(&self) {
        let _ = self.control.send(CallControl::Accept);
    }

    /// Decline an incoming call.
    pub fn reject(&self) {
        let _ = self.control.send(CallControl::Reject);
    }

    /// Bring `mri` into the call; `thread_id` is the group chat carrying
    /// it from now on (made or extended by the caller of this).
    pub fn add_participant(&self, mri: String, thread_id: String) {
        let _ = self.control.send(CallControl::AddParticipant { mri, thread_id });
    }

    pub fn react(&self, name: &str) {
        let _ = self.control.send(CallControl::React(name.to_string()));
    }

    pub fn leave(&self) {
        self.mic.leave();
        let _ = self.control.send(CallControl::Leave);
    }

    /// Leave and wait until the `/leave` has actually been sent (state reaches
    /// `Ended`/`Failed`). Use this on app shutdown so the process doesn't exit
    /// before the request goes out, which would leave a ghost participant.
    pub async fn leave_and_wait(&self) {
        self.leave();
        let mut state = self.state.clone();
        while !matches!(&*state.borrow(), CallState::Ended | CallState::Failed(_)) {
            if state.changed().await.is_err() {
                break;
            }
        }
    }
}

impl Drop for CallHandle {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Join a call. The whole flow runs on `rt`; progress is reported through the
/// returned handle's `watch` channels (poll them, or await `*_watch().changed()`
/// from any executor).
///
/// `media` selects devices and the initial mute state (see [`MediaOptions`]).
pub fn join_call(
    rt: tokio::runtime::Handle,
    tokens: Arc<TokenManager>,
    my_id: String,
    my_name: String,
    target: Target,
    media: MediaOptions,
    warm: Option<Arc<CallingSession>>,
) -> CallHandle {
    let (state_tx, state_rx) = watch::channel(CallState::Connecting);
    let (roster_tx, roster_rx) = watch::channel(Vec::new());
    let (thread_tx, thread_rx) = watch::channel(target.thread_id());
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let mic = Arc::new(MicSwitch::new(media.muted));
    let state_for_err = state_tx.clone();
    let mic2 = mic.clone();
    let offered = Arc::new(std::sync::atomic::AtomicBool::new(false));
    rt.spawn(async move {
        let feeds = CallFeeds { state: state_tx, roster: roster_tx, thread: thread_tx, control: ctl_rx, mic: mic2, offered: offered.clone() };
        if let Err(e) = run_call(tokens, my_id, my_name, target, media, feeds, warm).await {
            log::warn!("call failed: {e:#}");
            // A meeting whose offer went to the server and never connected:
            // the web client's sections (new on 2026-11-30, never yet taken
            // by the server) may be why, so the next join here offers the
            // sections every earlier meeting was joined with.
            let connected = matches!(*state_for_err.borrow(), CallState::Connected);
            let mut reason = e.to_string();
            if offered.load(std::sync::atomic::Ordering::Relaxed) && !connected && !PLAIN_MEETING_OFFER.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::warn!("a meeting's join failed before it connected: joins offer the plain video sections (six cameras, one kind of H264) until the app restarts");
                reason.push_str(" Join again: the next try offers the simpler video sections.");
            }
            let _ = state_for_err.send(CallState::Failed(reason));
        }
    });
    CallHandle {
        state: state_rx,
        roster: roster_rx,
        thread: thread_rx,
        control: ctl_tx,
        mic,
    }
}

/// A stand-in for a call that connects to nothing, so the call surface can
/// be looked at without joining a meeting (`TEAMS_DEBUG_CALL=<chat id>`):
/// connected, nobody else in it, its chat the given conversation. The
/// senders are kept alive for the process so no watcher sees the channel
/// close and takes the call for ended.
pub fn stub_call(thread: Option<String>, roster: Vec<CallParticipant>) -> CallHandle {
    let (state_tx, state) = watch::channel(CallState::Connected);
    let (roster_tx, roster) = watch::channel(roster);
    let (thread_tx, thread) = watch::channel(thread);
    let (control, ctl_rx) = mpsc::unbounded_channel();
    std::mem::forget((state_tx, roster_tx, thread_tx, ctl_rx));
    CallHandle { state, roster, thread, control, mic: Arc::new(MicSwitch::new(false)) }
}

/// Set once a meeting's join with the web client's video sections has
/// failed before connecting: joins offer [`VideoSlots::PLAIN_MEETING`]
/// from then on (see [`join_call`]).
static PLAIN_MEETING_OFFER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The handle's far ends: what the call flow reports and takes orders from.
struct CallFeeds {
    state: watch::Sender<CallState>,
    roster: watch::Sender<Vec<CallParticipant>>,
    thread: watch::Sender<Option<String>>,
    control: mpsc::UnboundedReceiver<CallControl>,
    mic: Arc<MicSwitch>,
    /// Set when a meeting's offer with the web client's video sections has
    /// gone to the server.
    offered: Arc<std::sync::atomic::AtomicBool>,
}

/// A call's signalling identity, bound to one warm session: what the
/// session gave (its token, callback URL), this call's own callAgent
/// guid on that URL, the frames the session relays for it, and who we
/// are in the call.
struct Bound {
    auth: crate::api::models::CallingAuth,
    trouter_base: String,
    flightproxy: String,
    chain_id: String,
    from: ParticipantFrom,
    frames_rx: mpsc::UnboundedReceiver<String>,
}

impl Bound {
    fn signalling<'a>(&'a self, http: &'a reqwest::Client) -> Signalling<'a> {
        Signalling { trouter_base: &self.trouter_base, http, skype_token: &self.auth.skype_token, chain_id: &self.chain_id, from: &self.from }
    }
}

/// The frames of `all` that name `agent`, until `all` ends or the receiver
/// is dropped.
pub(crate) fn frames_for(all: &tokio::sync::broadcast::Sender<String>, agent: &str) -> mpsc::UnboundedReceiver<String> {
    let (tx, rx) = mpsc::unbounded_channel();
    let (mut sub, agent) = (all.subscribe(), agent.to_owned());
    tokio::spawn(async move {
        loop {
            let frame = tokio::select! {
                frame = sub.recv() => frame,
                _ = tx.closed() => break,
            };
            match frame {
                Ok(f) => {
                    if f.contains(&agent) && tx.send(f).is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
    rx
}

/// Bind a call to `warm`: frames for *this* call are the Trouter broadcast
/// filtered by its callAgent guid (other calls, past or concurrent, use
/// different guids).
fn bind_session(warm: crate::call::warm::Warm, incoming: &Option<IncomingCall>, my_id: &str, my_name: &str) -> Bound {
    let agent = uuid::Uuid::new_v4().to_string();
    let frames_rx = frames_for(&warm.frames, &agent);
    let trouter_base = format!("{}/callAgent/{}/x", warm.surl.trim_end_matches('/'), agent);
    let from = ParticipantFrom {
        id: format!("8:orgid:{my_id}"),
        display_name: my_name.to_string(),
        // A call placed to us rang the registered endpoint, and named the
        // participant we are in it.
        endpoint_id: match incoming {
            Some(_) => warm.registration_id.clone(),
            None => uuid::Uuid::new_v4().to_string(),
        },
        participant_id: match incoming {
            Some(invite) => invite.my_participant_id.clone(),
            None => uuid::Uuid::new_v4().to_string(),
        },
        language_id: "en-us".into(),
    };
    Bound {
        flightproxy: format!("https://api-{}.flightproxy.teams.microsoft.com", warm.controller_region),
        auth: warm.auth.clone(),
        trouter_base,
        chain_id: uuid::Uuid::new_v4().to_string(),
        from,
        frames_rx,
    }
}

/// What a media session that takes the running one's place is made with (the
/// mixer's offer is answered by a fresh one): what the user has chosen last,
/// not what the call began with.
struct Carried {
    media: MediaOptions,
    /// The camera that is on, and what is drawn behind the user.
    camera: Option<(CameraSource, crate::call::background::Background)>,
}

impl Carried {
    fn choose_background(&mut self, background: &crate::call::background::Background) {
        if let Some((_, kept)) = &mut self.camera {
            *kept = background.clone();
        }
    }

    fn choose_devices(&mut self, mic: &Option<String>, speaker: &Option<String>) {
        self.media.mic_device = mic.clone();
        self.media.speaker_device = speaker.clone();
    }
}

/// Whether an answer to a join may be a refusal of the offer itself, which
/// a simpler one could mend: not one about who joins, what or how often.
fn may_blame_offer(status: reqwest::StatusCode) -> bool {
    !matches!(status.as_u16(), 401 | 403 | 404 | 408 | 429)
}

/// The answer to a join, unless Teams refused it: no acceptance follows a
/// refusal, so waiting for one would never end. (A gateway's 5xx says
/// nothing of the join, whose acceptance may still come.)
async fn joined(resp: reqwest::Response) -> Result<String> {
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    // At info: the controller's answer to each offered section is the
    // other half of why a video slot came back unnamed.
    log::info!("join response: {body}");
    if status.is_client_error() {
        bail!("Teams refused the join ({status}), so you are not in the meeting.");
    }
    Ok(body)
}

/// The full call flow. Returns when the call ends (leave, meeting end, or error).
async fn run_call(
    tokens: Arc<TokenManager>,
    my_id: String,
    my_name: String,
    target: Target,
    media: MediaOptions,
    feeds: CallFeeds,
    warm: Option<Arc<CallingSession>>,
) -> Result<()> {
    let CallFeeds { state: state_tx, roster: roster_tx, thread: thread_tx, mut control, mic, offered } = feeds;
    let started = std::time::Instant::now();
    // (The call's loop waits for its requests one at a time, a Leave behind
    // them, with the camera and the share going on until it is read.)
    let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().context("building the call's HTTP client")?;

    // Build the media offer in parallel with all the signaling setup below — it
    // takes ~0.5s (settle + ICE gather) and depends on nothing else, so it should
    // overlap the auth/trouter/register/epconv round-trips rather than follow them.
    // A meeting's offer has the official client's camera slots, a direct
    // call's one (an incoming call answers the caller's sections).
    let media = MediaOptions {
        slots: match &target {
            Target::Mri(_) => VideoSlots::DIRECT,
            _ if PLAIN_MEETING_OFFER.load(std::sync::atomic::Ordering::Relaxed) => VideoSlots::PLAIN_MEETING,
            _ => VideoSlots::MEETING,
        },
        // A call placed to someone or taken from them is between two
        // clients; anything else goes to a meeting's media server.
        peer: if matches!(target, Target::Mri(_) | Target::Incoming(_)) { Peer::Person } else { Peer::Server },
        ..media
    };
    let mut carried = Carried { media: media.clone(), camera: None };
    // An incoming call's media answers the caller's offer, once accepted.
    let incoming = match &target {
        Target::Incoming(invite) => Some(invite.as_ref().clone()),
        _ => None,
    };
    let answer_media = incoming.as_ref().map(|_| media.clone());
    let offer_task = incoming.is_none().then(|| {
        tokio::task::spawn_blocking(move || {
            let call = RustMedia::new(media)?;
            let offer = call.create_offer()?;
            anyhow::Ok((call, offer))
        })
    });

    // 1+2+3. Skype token, calling Trouter, and registration come from the warm
    // session (kept alive across calls); without one, build them now.
    let session = warm.unwrap_or_else(CallingSession::new);
    let mut bound = bind_session(session.get(&tokens).await?, &incoming, &my_id, &my_name);
    log::debug!("warm session ready {:.1}s", started.elapsed().as_secs_f32());
    // A direct call carries its media offer in the conversation request
    // itself (the invitation the other person's clients ring with), so
    // that one waits for the offer; a meeting's offer goes in the join.
    let direct = matches!(target, Target::Mri(_));
    let mut offer_task = offer_task;
    let mut early_offer = None;
    if direct {
        if let Some(task) = offer_task.take() {
            let (call, raw) = task.await.context("media offer task")??;
            let shaped = sdp::to_teams_offer(&raw);
            early_offer = Some((call, raw, shaped));
        }
    }
    let mut subscribe: Option<String> = None;
    let mut roster: std::collections::BTreeMap<String, CallParticipant> = Default::default();
    let direct_camera = match &target {
        Target::Mri(id) => Some(id.clone()),
        Target::Incoming(invite) if !invite.is_multi_party => Some(invite.caller_mri.clone()),
        _ => None,
    };
    let subs = Subscriptions { direct_camera, ..Subscriptions::default() };
    // The conversation (epconv) for a target that needs one. A 401 (the
    // service refusing the session's token, "SEAL artifact validation",
    // 2026-09-29) is tried once more with a session rebuilt from scratch.
    let created = if matches!(target, Target::Live { .. } | Target::Incoming(_)) {
        None
    } else {
        let invitation_offer = early_offer.as_ref().map(|(_, _, shaped)| shaped.to_string());
        let mut retried = false;
        loop {
            let sig = bound.signalling(&http);
            match epconv(&sig, &bound.flightproxy, &bound.trouter_base, &target, invitation_offer.as_deref()).await {
                Ok(created) => break Some(created),
                Err(e) if !retried && format!("{e:#}").contains("returned 401") => {
                    log::warn!("epconv refused as unauthorized; rebuilding the calling session and trying once more: {e:#}");
                    retried = true;
                    bound = bind_session(session.rebuild(&tokens).await?, &incoming, &my_id, &my_name);
                }
                Err(e) => return Err(e).context("epconv"),
            }
        }
    };
    let Bound { mut auth, trouter_base, chain_id, from, mut frames_rx, .. } = bound;
    let (answer_tx, mut answer_rx) = mpsc::unbounded_channel::<String>();
    // Where an answered call's video is signalled: told in the answer to
    // our acceptance.
    let mut answered_links: Option<MediaLinks> = None;
    // And where an offer of our own goes, in a call between two people.
    let mut renegotiation: Option<Renegotiation> = None;
    // A camera choice made before an incoming call was accepted.
    let mut early_camera: Option<(CameraSource, crate::call::background::Background)> = None;
    let (controller, meeting, meeting_preferences) = match &target {
        Target::Live { conversation_url, meeting } => (conversation_url.clone(), Some(meeting.clone()), None),
        Target::Incoming(invite) => {
            let sig = Signalling { trouter_base: &trouter_base, http: &http, skype_token: &auth.skype_token, chain_id: &chain_id, from: &from };
            // Attach to the call (joining its conversation in the same
            // request), tell the caller we are ringing, and wait for the
            // person to answer or decline; the caller may give up first.
            let attached = attach_incoming(&sig, invite, &trouter_base).await.context("attaching to the incoming call")?;
            if let Some(parts) = attached.roster.as_ref().and_then(|r| r.as_object()) {
                merge_roster(&mut roster, participants_from(parts, &from.endpoint_id), &roster_tx, &subs);
            }
            subscribe = attached.subscribe.clone();
            let _ = state_tx.send(CallState::Ringing);
            let media = answer_media.clone().context("an incoming call keeps its media options")?;
            match ring_until_answered(&sig, invite, &attached, &mut control, &mut frames_rx, media).await? {
                Some((call, answer, links, pending_camera)) => {
                    renegotiation = links.renegotiation.map(|url| Renegotiation { url, shaped_as: invite.offer.clone(), media_leg_id: invite.media_leg_id.clone() });
                    answered_links = links.media;
                    early_camera = pending_camera;
                    early_offer = Some((call, answer.clone(), answer));
                }
                None => {
                    let _ = state_tx.send(CallState::Ended);
                    return Ok(());
                }
            }
            (invite.conversation_url.clone(), None, None)
        }
        _ => {
            let created = created.context("the conversation was not resolved")?;
            log::debug!("epconv {:.1}s", started.elapsed().as_secs_f32());
            if let Some(m) = &created.meeting {
                let _ = thread_tx.send(Some(m.group_chat.thread_id.clone()));
            }
            let preferences = created.meeting.as_ref().map(|_| json!({"shouldResurrect": "resurrect"}));
            subscribe = created.subscribe;
            (created.controller, created.meeting, preferences)
        }
    };

    // 6. Collect the media offer built in parallel above, shaped for Teams.
    log::debug!("signaling ready in {:.1}s", started.elapsed().as_secs_f32());
    let (mut call, raw_offer) = match (early_offer, offer_task.take()) {
        (Some((call, raw, _)), _) => (call, raw),
        (None, Some(task)) => task.await.context("media offer task")??,
        (None, None) => bail!("the media offer was consumed twice"),
    };
    let mut mcp_rx = call.mcp_events();
    let mut slots = call.slots();
    // Each slot's mid on the wire (an answered offer's are the offerer's).
    let mut mids = call.wire_mids();
    mic.publish(LocalMic::of(&call));
    let shaped = if slots.for_meeting() { sdp::to_meeting_offer(&raw_offer) } else { sdp::to_teams_offer(&raw_offer) };
    // (What a later offer of ours in a call we placed is shaped as.)
    let first_offer = (direct).then(|| shaped.clone());
    log::debug!("raw offer:\n{raw_offer}");
    // The offer and the answer whole, at info: what the SFU made of each
    // video section is the first question when a slot comes back unnamed.
    log::info!("shaped offer:\n{shaped}");
    log::debug!("offer ready in {:.1}s", started.elapsed().as_secs_f32());

    let group_chat = target
        .thread_id()
        .map(|thread_id| GroupChat { thread_id, message_id: "0".into() });
    let join = JoinRequest::new(JoinParams {
        sdp_offer: shaped,
        media: slots
            .described()
            .map(|i| MediaDescription { mid: wire_mid(&mids, i), direction: "recvonly".into() })
            .collect(),
        modalities: vec!["Audio".into(), "ScreenViewer".into()],
        from: from.clone(),
        trouter_base: trouter_base.clone(),
        group_chat,
        meeting,
        meeting_preferences,
    });

    // Join POST: a meeting is joined at its conversation; a direct call was
    // placed by the conversation request itself, and rings until the other
    // person's acceptance comes back over Trouter.
    let mut subs = subs;
    // A call we answered names its video sections' streams in its offer
    // (a call we join, in the answer to ours): without them no camera in
    // it was ever asked for.
    if let Some(invite) = &incoming {
        subs.msids = slots.all().filter_map(|slot| Some((slot, sdp::source_stream_id(&invite.offer, &wire_mid(&mids, slot))?))).collect();
        log::info!("video slots the caller's offer names: {:?} of {} ({} cameras)", subs.msids.keys().collect::<Vec<_>>(), slots.count(), slots.cameras);
    }
    let ep_url = |action: &str| match controller.split_once('?') {
        Some((base, q)) => format!("{base}/{action}?{q}"),
        None => format!("{controller}/{action}"),
    };
    let mut cloud = None;
    if !direct && incoming.is_none() {
        let body = match post_calling_json(&http, &mut auth.skype_token, &tokens, &chain_id, &controller, &join).await {
            Ok(resp) => {
                offered.store(slots.for_meeting() && may_blame_offer(resp.status()), std::sync::atomic::Ordering::Relaxed);
                joined(resp).await?
            }
            // Taken perhaps, and only its answer slow: as after a gateway's
            // 5xx, the acceptance may still come.
            Err(e) if e.is_timeout() => {
                log::warn!("the join was not answered in time: {e:#}");
                String::new()
            }
            Err(e) => return Err(e).context("Teams could not be reached, so you are not in the meeting. Check the connection and join again."),
        };
        if let Some(recorder) = &carried.media.recorder {
            let sig = Signalling { trouter_base: &trouter_base, http: &http, skype_token: &auth.skype_token, chain_id: &chain_id, from: &from };
            cloud = cloud::Cloud::new(recorder, &body, &ep_url("add"), &sig);
        }
        if let Some(parts) = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|j| j.pointer("/roster/participants")?.as_object().cloned())
        {
            merge_roster(&mut roster, participants_from(&parts, &from.endpoint_id), &roster_tx, &subs);
        }
        if let Some(sub) = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|j| j.pointer("/links/subscribe").and_then(|v| v.as_str()).map(String::from))
        {
            subscribe = Some(sub);
        }
    }

    // Activate event delivery (broker long-poll pushes roster/answer to Trouter).
    if let Some(sub) = subscribe {
        // (A long poll, which is answered when there is something to say.)
        let http2 = reqwest::Client::new();
        let token = auth.skype_token.clone();
        let answer_tx2 = answer_tx.clone();
        tokio::spawn(async move { broker_subscribe_loop(http2, token, sub, answer_tx2).await });
    }

    // Register our endpoint with the conversation so the roster keeps us active.
    // Told off the call's own loop, one after another (`endpoint_notes`):
    // a call a person's client placed to us answers the state with a 500
    // after ten seconds, during which the loop stood still, the call was
    // "connecting" with its media up, and nothing asked of it was done
    // (the harness's one to one ring, 2026-12-04).
    // (A call joined by our own join request went in preheated, as the web
    // client's joins do: its state is what takes it out of that.)
    let entered = if !direct && incoming.is_none() { Entered::Preheated } else { Entered::Answering };
    let endpoint = endpoint_notes(http.clone(), auth.skype_token.clone(), chain_id.clone(), from.clone(), ep_url("updateEndpointState"), ep_url("updateEndpointMetadata"), entered);
    let _ = endpoint.send(EndpointNote::State { seq: 1, muted: Some(mic.muted()) });
    let _ = endpoint.send(EndpointNote::Metadata);

    // 7. Drive the call: feed the answer, acknowledge, track roster, watch ICE,
    //    and honor mute/leave until the call ends.
    let mut answered = incoming.is_some();
    let mut acked = incoming.is_some();
    let mut connected = false;
    let mut hearing = true;
    // From the acceptance: where to POST updateMediaDescriptions and
    // applyChannelParameters (the video signaling).
    let mut media_links: Option<MediaLinks> = answered_links;
    let mut md_request_id: u32 = 1;
    let mut camera_on = early_camera.is_some();
    carried.camera = early_camera;
    // We told Teams the share slot is live; retracted when capture ends.
    let mut share_signaled = false;
    // Camera/share toggled before media was up: signal once it is. (Doing it
    // at acceptance stalled the controller for 11s with a 504 and, worse,
    // held up applying the answer.)
    let mut video_signal_pending = camera_on;
    if let Some((source, background)) = carried.camera.clone() {
        call.set_camera(true, source, background);
    }
    let mut state_seq = 1i64;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    // Subscription watchdog: last seen frame seq per receive slot and when it
    // last changed. A subscribed source that stays silent for a while gets
    // re-requested (the SFU answers a fresh request with its cached keyframe).
    let mut watch: std::collections::HashMap<usize, (Option<u64>, std::time::Instant)> = Default::default();
    loop {
        let mut roster_dirty = false;
        let share_notify = call.share_notify();
        let answer = tokio::select! {
            a = answer_rx.recv() => a,
            _ = async {
                match cloud.as_mut() {
                    Some(c) => c.poll().await,
                    None => std::future::pending().await,
                }
            } => {
                // A fallback may have attached after the initial roster.
                record_participants(&roster, carried.media.recorder.as_ref());
                None
            }
            ev = async {
                match mcp_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match ev {
                    Some(McpEvent::Open) => {
                        // Handshake: what we can receive (dominant speaker
                        // history) and send (source requests).
                        call.send_mcp(&[json!({"type": "syn", "client_capabilities": ["dsh", "sr"]})]);
                    }
                    Some(McpEvent::Closed) => subs.mcp = false,
                    Some(McpEvent::Messages(msgs)) => {
                        for m in msgs {
                            match m.get("type").and_then(|t| t.as_str()) {
                                Some("ack") => {
                                    let takes_sr = m
                                        .get("receive_capabilities")
                                        .and_then(|c| c.as_array())
                                        .is_some_and(|c| c.iter().any(|x| x.as_str() == Some("sr")));
                                    log::info!("mcp handshake done; source requests over mcp: {takes_sr}");
                                    if takes_sr && !subs.mcp {
                                        subs.mcp = true;
                                        roster_dirty = true;
                                    }
                                }
                                Some("sr_res") => log::info!(
                                    "source request {} -> {}",
                                    m.get("sequenceNumber").cloned().unwrap_or_default(),
                                    m.get("result").and_then(|r| r.as_str()).unwrap_or("?")
                                ),
                                Some("dsh") => {
                                    // Most recent dominant speaker first, by audio source id.
                                    let top = m.pointer("/history/0").and_then(|v| v.as_i64());
                                    if top != subs.dominant {
                                        subs.dominant = top;
                                        if let (Some(r), Some(source)) = (&carried.media.recorder, top) {
                                            let name = roster.values().find(|p| p.audio_source == Some(source)).map(|p| p.name.as_str()).unwrap_or("");
                                            r.speaker(source, name);
                                        }
                                        publish_roster(&roster, &roster_tx, &subs);
                                    }
                                }
                                other => log::debug!("mcp message {other:?} ignored"),
                            }
                        }
                    }
                    None => mcp_rx = None,
                }
                None
            }
            f = frames_rx.recv(), if hearing => match f {
                Some(frame) => {
                    log_frame(&frame);
                    if let Some(c) = &mut cloud {
                        let sig = Signalling { trouter_base: &trouter_base, http: &http, skype_token: &auth.skype_token, chain_id: &chain_id, from: &from };
                        c.frame(&frame, &sig);
                    }
                    match call_event(&frame) {
                        Some(CallEvent::Ringing) if !connected => {
                            let _ = state_tx.send(CallState::Ringing);
                        }
                        Some(CallEvent::Ended { code, phrase }) => {
                            log::info!("call ended by the service: {code} {phrase}");
                            let _ = state_tx.send(match code {
                                0 => CallState::Ended,
                                _ => CallState::Failed(end_reason(code, &phrase)),
                            });
                            return Ok(());
                        }
                        _ => {}
                    }
                    if let Some((blob, acknowledge)) = media_answer_from_frame(&frame) {
                        // The answer to an offer of ours (`offer_video`): a
                        // person's client's, read as its offers are.
                        match call.set_peer_answer(&sdp::from_teams_offer(&blob), sdp::ssrc_ranges(&blob)) {
                            Ok(()) => log::info!("our offer was answered:\n{blob}"),
                            Err(e) => log::warn!("the answer to our offer was not taken: {e:#}"),
                        }
                        if let Some(url) = acknowledge {
                            let (http, token, chain) = (http.clone(), auth.skype_token.clone(), chain_id.clone());
                            tokio::spawn(async move {
                                let sent = calling_headers(http.post(&url).header("x-skypetoken", token).header("Origin", consts::ORIGIN), &chain)
                                    .header("Content-Type", "application/json")
                                    .send()
                                    .await;
                                log::info!("the answer's acknowledgement: {:?}", sent.map(|r| r.status()));
                            });
                        }
                    }
                    if let Some(negotiation) = negotiation_from_frame(&frame) {
                        // A new offer mid-call: see `renegotiate` for which
                        // session answers it.
                        match renegotiate(&trouter_base, &http, &mut auth.skype_token, &tokens, &chain_id, &from, &negotiation, &call, carried.media.clone()).await {
                            Ok(None) => {
                                // Answering a peer offer in place voids any
                                // colliding re-offer of ours (glare); re-check
                                // our camera/share direction on the next tick.
                                if camera_on || share_signaled || call.is_sharing() {
                                    video_signal_pending = true;
                                }
                            }
                            Ok(Some(fresh)) => {
                                // The old session lets the camera go as it is
                                // dropped, then the new one opens it.
                                call = fresh;
                                if let Some((source, background)) = carried.camera.clone().filter(|_| !mic.left()) {
                                    call.set_camera(true, source, background);
                                }
                                slots = call.slots();
                                mids = call.wire_mids();
                                mcp_rx = call.mcp_events();
                                mic.publish(LocalMic::of(&call));
                                // The slots are re-requested on the new
                                // transport; their stream ids are the
                                // sections', which the mixer's offer keeps.
                                subs = Subscriptions { msids: std::mem::take(&mut subs.msids), ..Subscriptions::default() };
                                publish_roster(&roster, &roster_tx, &subs);
                                roster_dirty = true;
                            }
                            Err(e) => log::warn!("renegotiation failed: {e:#}"),
                        }
                    }
                    if let Some(parts) = roster_from_frame(&frame, &from.endpoint_id) {
                        merge_roster(&mut roster, parts, &roster_tx, &subs);
                        record_participants(&roster, carried.media.recorder.as_ref());
                        roster_dirty = true;
                    }
                    if let Some(controls) = video_controls_from_frame(&frame) {
                        // Our own sources are named by the same ids as the
                        // `x-source-streamid`s of our sections.
                        for VideoControl { control, source_id, caps } in controls {
                            let source = source_id.to_string();
                            let slot = subs.msids.iter().find(|(_, m)| **m == source).map(|(slot, _)| *slot);
                            log::info!("SFU video control {control} for source {source} (slot {slot:?}): {caps:?}");
                            if let (0, Some(slot)) = (control, slot) {
                                // The SFU forwards only what fits its viewers'
                                // requests, which it relays here: encode at that.
                                if let (Some(caps), CAMERA_SLOT) = (caps, slot) {
                                    call.set_camera_caps(caps);
                                }
                                call.request_keyframe(slot);
                            }
                        }
                    }
                    if media_links.is_none() {
                        media_links = extract_media_links(&frame);
                    }
                    // The other person's acceptance of a call we placed says
                    // where an offer of ours goes from then on.
                    if let (None, Some(ours), Some((url, leg))) = (&renegotiation, &first_offer, accepted_renegotiation(&frame)) {
                        renegotiation = Some(Renegotiation { url, shaped_as: ours.clone(), media_leg_id: leg.unwrap_or_else(media_leg_id) });
                    }
                    if !acked {
                        if let Some(url) = extract_ack_url(&frame) {
                            acked = true;
                            let http = http.clone();
                            let token = auth.skype_token.clone();
                            let chain = chain_id.clone();
                            let payload = ack_body(&trouter_base);
                            tokio::spawn(async move {
                                // (Its answer is said: one refused went
                                // unseen, and a call with no media has
                                // this among the first things to rule out.)
                                match calling_headers(
                                    http.post(&url).header("x-skypetoken", token).header("Origin", consts::ORIGIN),
                                    &chain,
                                ).json(&payload).send().await {
                                    Ok(answer) if answer.status().is_success() => log::info!("the acceptance's acknowledgement: {}", answer.status()),
                                    Ok(answer) => {
                                        let status = answer.status();
                                        let text = answer.text().await.unwrap_or_default();
                                        log::warn!("the acceptance's acknowledgement was refused, {status}: {}", excerpt(&text, 300));
                                    }
                                    Err(e) => log::warn!("the acceptance's acknowledgement was not sent: {e:#}"),
                                }
                            });
                        }
                    }
                    extract_answer_sdp(&frame)
                }
                None if !answered => {
                    offered.store(false, std::sync::atomic::Ordering::Relaxed);
                    bail!("The connection to Teams was lost before the call was answered. Try again.")
                }
                None => {
                    // (A closed channel answers at once, every time.)
                    log::warn!("the calling session ended under the call: its media goes on, but nothing the service says of it arrives");
                    hearing = false;
                    None
                }
            },
            ctl = control.recv() => {
                match ctl {
                    // Answered or declined before the call was up; nothing to
                    // do once it is.
                    Some(CallControl::Accept) | Some(CallControl::Reject) => None,
                    Some(CallControl::React(name)) => {
                        // A reaction, as the web client sends one (captured
                        // 2026-09-22): a message on the conversation to
                        // everyone, its id made up per send.
                        let body = json!({
                            "from": from,
                            "messageContent": [{
                                "operationId": uuid::Uuid::new_v4().to_string(),
                                "payload": {"values": [{"id": uuid::Uuid::new_v4().to_string(), "name": name, "count": 1, "attributes": {"skinTone": 0}}]},
                                "scope": "all",
                                "to": [],
                                "type": "Reaction"
                            }]
                        });
                        match calling_headers(
                            http.post(ep_url("sendMessage")).header("x-skypetoken", &auth.skype_token).header("Origin", consts::ORIGIN),
                            &chain_id,
                        ).json(&body).send().await {
                            Ok(resp) if resp.status().is_success() => log::info!("reacted {name} on the call"),
                            Ok(resp) => log::warn!("reaction {name} returned {}", resp.status()),
                            Err(e) => log::warn!("reaction {name}: {e:#}"),
                        }
                        None
                    }
                    Some(CallControl::AddParticipant { mri, thread_id }) => {
                        // As the web client adds someone to a 1:1 call
                        // (captured 2026-09-17): the person and the group chat
                        // the call moves onto. The service then moves the
                        // call to its mixer and renegotiates with everyone.
                        let base = trouter_base.trim_end_matches('/');
                        let body = json!({
                            "disableUnmute": false,
                            "participants": {
                                "from": from,
                                "to": [{"id": mri, "participantId": uuid::Uuid::new_v4().to_string()}]
                            },
                            "participantInvitationData": {},
                            "replacementDetails": null,
                            "groupContext": null,
                            "groupChat": {"threadId": thread_id, "messageId": null},
                            "links": {
                                "addParticipantSuccess": format!("{base}/conversation/addParticipantSuccess/"),
                                "addParticipantFailure": format!("{base}/conversation/addParticipantFailure/")
                            }
                        });
                        match calling_headers(
                            http.post(ep_url("add")).header("x-skypetoken", &auth.skype_token).header("Origin", consts::ORIGIN),
                            &chain_id,
                        ).json(&body).send().await {
                            Ok(resp) if resp.status().is_success() => {
                                log::info!("adding {mri} to the call on {thread_id}");
                                let _ = thread_tx.send(Some(thread_id));
                            }
                            Ok(resp) => log::warn!("add participant returned {}: {}", resp.status(), resp.text().await.unwrap_or_default()),
                            Err(e) => log::warn!("add participant: {e:#}"),
                        }
                        None
                    }
                    Some(CallControl::Leave) | None => {
                        // The camera and the screen are the user's again at
                        // once, whatever the request below takes.
                        let _ = call.set_screen_share(false);
                        call.let_camera_go();
                        // The full leave envelope the web client sends; a bare
                        // `from` is rejected and the participant lingers as a
                        // ghost until the server times the endpoint out (~60s).
                        let _ = calling_headers(
                            http.post(ep_url("leave")).header("x-skypetoken", &auth.skype_token).header("Origin", consts::ORIGIN),
                            &chain_id,
                        ).json(&json!({
                            "participants": {"from": from},
                            "conversationTransactionEnd": {
                                "reason": "noError",
                                "code": 0,
                                "phrase": "ConversationEndNoModalityConnected"
                            },
                            "callTransactionEnd": {
                                "code": 0,
                                "subCode": 0,
                                "phrase": "CallEndReasonLocalUserInitiated",
                                "resultCategories": ["Success"]
                            }
                        }))
                        .timeout(Duration::from_secs(10))
                        .send().await;
                        let _ = state_tx.send(CallState::Ended);
                        return Ok(());
                    }
                    Some(CallControl::MuteChanged) => {
                        // The handle has stopped the audio; the roster (mute
                        // icon) is told via endpoint state.
                        let muted = mic.muted();
                        log::info!("mic {}", if muted { "muted" } else { "unmuted" });
                        state_seq += 1;
                        let _ = endpoint.send(EndpointNote::State { seq: state_seq, muted: Some(muted) });
                        None
                    }
                    Some(CallControl::SetDevices { mic, speaker }) => {
                        carried.choose_devices(&mic, &speaker);
                        call.set_devices(mic, speaker);
                        None
                    }
                    Some(CallControl::SetCamera(Some(_)) | CallControl::SetScreenShare(true)) if mic.left() => None,
                    Some(CallControl::SetBackground(background)) => {
                        carried.choose_background(&background);
                        call.set_background(background);
                        None
                    }
                    Some(CallControl::SetCamera(device)) => {
                        // Media first (so frames flow as soon as the SFU opens
                        // the channel), then the same signaling the web client
                        // does: declare our camera slot sendrecv and cap the
                        // send capabilities.
                        let (source, background) = device.clone().unwrap_or((CameraSource::Device(0), Default::default()));
                        carried.camera = device.clone();
                        call.set_camera(device.is_some(), source, background);
                        // TEAMS_DEBUG_SIGNAL_VIDEO_ONCE: after the first camera-on,
                        // toggle the capture without telling Teams (mimics the web
                        // client, whose stream stays sendrecv with the camera off).
                        let silent = std::env::var("TEAMS_DEBUG_SIGNAL_VIDEO_ONCE").is_ok() && camera_on;
                        if !silent {
                            camera_on = device.is_some();
                        }
                        let told = VideoTold { renegotiation: renegotiation.as_ref(), links: media_links.as_ref(), slots, mids: &mids };
                        if silent {
                            // no signaling
                        } else if connected && told.can() {
                            md_request_id += 1;
                            told.tell(&trouter_base, &http, &mut auth.skype_token, &tokens, &chain_id, &from, &call, camera_on, share_signaled || call.is_sharing(), md_request_id).await;
                        } else {
                            video_signal_pending = true;
                        }
                        None
                    }
                    Some(CallControl::SetScreenShare(on)) => {
                        if let Err(e) = call.set_screen_share(on) {
                            log::warn!("screen sharing unavailable: {e:#}");
                            continue;
                        }
                        // Only signal Teams (and unsubscribe any remote share)
                        // when `call.is_sharing()` actually changes; opening or
                        // cancelling the OS source picker leaves the active
                        // presenter undisturbed.
                        let sharing_now = call.is_sharing();
                        if sharing_now != share_signaled {
                            share_signaled = sharing_now;
                            let told = VideoTold { renegotiation: renegotiation.as_ref(), links: media_links.as_ref(), slots, mids: &mids };
                            if connected && told.can() {
                                md_request_id += 1;
                                told.tell(&trouter_base, &http, &mut auth.skype_token, &tokens, &chain_id, &from, &call, camera_on, sharing_now, md_request_id).await;
                            } else {
                                video_signal_pending = true;
                            }
                            roster_dirty = true;
                        }
                        None
                    }
                }
            }
            _ = share_notify.notified() => {
                let sharing_now = call.is_sharing();
                if sharing_now != share_signaled {
                    share_signaled = sharing_now;
                    let told = VideoTold { renegotiation: renegotiation.as_ref(), links: media_links.as_ref(), slots, mids: &mids };
                    if connected && told.can() {
                        md_request_id += 1;
                        told.tell(&trouter_base, &http, &mut auth.skype_token, &tokens, &chain_id, &from, &call, camera_on, sharing_now, md_request_id).await;
                    } else {
                        video_signal_pending = true;
                    }
                    roster_dirty = true;
                }
                None
            }
            _ = tick.tick() => {
                if answered && !connected && call.is_connected() {
                    connected = true;
                    log::info!("call connected in {:.1}s", started.elapsed().as_secs_f32());
                    if let Some(recorder) = &carried.media.recorder {
                        recorder.connected();
                    }
                    let _ = state_tx.send(CallState::Connected);
                    roster_dirty = true;
                }
                let told = VideoTold { renegotiation: renegotiation.as_ref(), links: media_links.as_ref(), slots, mids: &mids };
                if connected {
                    if let Some(c) = &mut cloud {
                        let sig = Signalling { trouter_base: &trouter_base, http: &http, skype_token: &auth.skype_token, chain_id: &chain_id, from: &from };
                        c.tick(&sig, &tokens);
                    }
                }
                if connected && video_signal_pending && told.can() {
                    video_signal_pending = false;
                    md_request_id += 1;
                    told.tell(&trouter_base, &http, &mut auth.skype_token, &tokens, &chain_id, &from, &call, camera_on, share_signaled || call.is_sharing(), md_request_id).await;
                }
                if connected && subs.mcp {
                    let wanted: Vec<(usize, i64)> = subs
                        .video
                        .iter()
                        .map(|(slot, (_, s))| (*slot, *s))
                        .chain(slots.share.zip(subs.share))
                        .collect();
                    watch.retain(|slot, _| wanted.iter().any(|(s, _)| s == slot));
                    for (slot, source) in wanted {
                        let seq = call.video_state().lock().ok().and_then(|v| v.frames.get(&slots.frame_key(slot)).map(|f| f.seq));
                        let entry = watch.entry(slot).or_insert((seq, std::time::Instant::now()));
                        if entry.0 != seq {
                            *entry = (seq, std::time::Instant::now());
                        } else if entry.1.elapsed() >= Duration::from_secs(6) {
                            entry.1 = std::time::Instant::now();
                            if let Some(msid) = subs.msids.get(&slot) {
                                log::info!("no video on slot {slot} for 6s; re-requesting source {source}");
                                subs.seq += 1;
                                let size = if slots.share == Some(slot) { FULL_SIZE } else { subs.camera_fs };
                                send_source_request(&call, msid, source, size, subs.seq);
                            }
                        }
                    }
                }
                let sharing_now = call.is_sharing();
                if sharing_now != share_signaled {
                    // Capture became active after the picker confirmed, or
                    // ended on its own (source closed): sync Teams and roster.
                    share_signaled = sharing_now;
                    if connected && told.can() {
                        md_request_id += 1;
                        told.tell(&trouter_base, &http, &mut auth.skype_token, &tokens, &chain_id, &from, &call, camera_on, sharing_now, md_request_id).await;
                    } else {
                        video_signal_pending = true;
                    }
                    roster_dirty = true;
                }
                None
            }
        };

        if let (false, Some(answer)) = (answered, answer) {
            let webrtc_answer = sdp::from_teams_answer(&raw_offer, &answer);
            // (A person's client answers each video section as it will
            // use it; a server's sections are told what we send apart.)
            let webrtc_answer = if direct { sdp::with_answered_directions(&webrtc_answer, &answer) } else { webrtc_answer };
            log::info!("teams answer:\n{answer}");
            log::debug!("templated answer:\n{webrtc_answer}");
            match call.set_answer(&webrtc_answer, sdp::ssrc_ranges(&answer)) {
                Ok(()) => {
                    answered = true;
                    subs.msids = slots.all().filter_map(|slot| Some((slot, sdp::source_stream_id(&answer, &slots.mid(slot).to_string())?))).collect();
                    log::info!("video slots the answer names: {:?} of {} offered ({} cameras)", subs.msids.keys().collect::<Vec<_>>(), slots.count(), slots.cameras);
                    roster_dirty = true;
                }
                Err(e) => log::warn!("set_answer failed: {e:#}"),
            }
        }
        // Source requests only count once media is up (the web client
        // postpones them until its transport is connected).
        if roster_dirty && connected && reconcile_subscriptions(&roster, &mut subs, &call, &from.id, slots) {
            publish_roster(&roster, &roster_tx, &subs);
        }
    }
}

/// POST `updateEndpointState`, optionally carrying a mute state.
/// What every request to the calling services carries: the client, the
/// token, the call's chain id and who we are in it.
#[derive(Clone, Copy)]
struct Signalling<'a> {
    /// Our callback base for this call (`…/callAgent/<guid>/x`).
    trouter_base: &'a str,
    http: &'a reqwest::Client,
    skype_token: &'a str,
    chain_id: &'a str,
    from: &'a ParticipantFrom,
}

/// Something the conversation is told about our endpoint.
enum EndpointNote {
    /// Its state, under a sequence number: whether it is muted.
    State { seq: i64, muted: Option<bool> },
    /// What it can do.
    Metadata,
}

/// How our endpoint came to be in the call, which is what its state has
/// to say.
///
/// A join of ours ([`JoinRequest`]: a meeting, a call running in a chat)
/// goes in *preheated* (`preheatProperties: 1`), as the web client's does:
/// the endpoint is in the roster and its transport connects, and the
/// meeting server sends it no media and forwards none of its own until
/// its state says `preheatProperties: 0`, which is the web client's first
/// state after a join (its join of a meeting, 2026-12-11). From
/// 2026-12-04 to 2026-12-11 ours said only what a call between two people
/// takes ([`Entered::Answering`]), so every meeting we joined stayed
/// preheated: connected, the roster and the dominant speaker coming, no
/// audio, no cameras, no share, and nobody hearing us (Augie's scrum of
/// 2026-12-11).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entered {
    /// By our own join request, preheated.
    Preheated,
    /// By answering a call or placing one to a person. That conversation
    /// answers a state naming `preheatProperties` with a 500 after ten
    /// seconds; the web client's state there has
    /// `additionalEndpointProperties` alone (its calls of 2026-12-01).
    Answering,
}

impl Entered {
    /// The `endpointProperties` of our state in such a call.
    fn endpoint_properties(self) -> serde_json::Value {
        match self {
            Entered::Preheated => json!({"preheatProperties": 0}),
            Entered::Answering => json!({"additionalEndpointProperties": {"infoShownInReportMode": "FullInformation"}}),
        }
    }
}

/// Where a call's notes about our endpoint are handed in: they are posted
/// in the order given by a task of their own, which ends with the call
/// (the sender dropped). The call's loop waits for none of them.
fn endpoint_notes(http: reqwest::Client, skype_token: String, chain_id: String, from: ParticipantFrom, state_url: String, metadata_url: String, entered: Entered) -> mpsc::UnboundedSender<EndpointNote> {
    let (tx, mut rx) = mpsc::unbounded_channel::<EndpointNote>();
    tokio::spawn(async move {
        let sig = Signalling { trouter_base: "", http: &http, skype_token: &skype_token, chain_id: &chain_id, from: &from };
        while let Some(note) = rx.recv().await {
            match note {
                EndpointNote::State { seq, muted } => {
                    for wait in [0, 1, 3] {
                        tokio::time::sleep(Duration::from_secs(wait)).await;
                        // (Not again for a call that was left meanwhile.)
                        if wait > 0 && rx.is_closed() {
                            break;
                        }
                        // A meeting joined is silent both ways until one is
                        // taken; the other calls carry sound without.
                        if update_endpoint_state(&sig, &state_url, seq, muted, entered).await || entered == Entered::Answering {
                            break;
                        }
                    }
                }
                EndpointNote::Metadata => {
                    let asked = Instant::now();
                    let answer = calling_headers(http.put(&metadata_url).header("x-skypetoken", &skype_token).header("Origin", consts::ORIGIN), &chain_id)
                        .json(&json!({"participants": {"from": from}, "endpointMetadata": {"holographicCapabilities": 3}}))
                        .send()
                        .await;
                    said_of_endpoint("metadata", 1, &metadata_url, asked, answer.map(|r| r.status()));
                }
            }
        }
    });
    tx
}

/// Whether the state was taken.
async fn update_endpoint_state(sig: &Signalling<'_>, url: &str, seq: i64, muted: Option<bool>, entered: Entered) -> bool {
    let Signalling { http, skype_token, chain_id, from, .. } = *sig;
    let endpoint_state = endpoint_state(seq, muted, entered);
    let asked = Instant::now();
    let answer = calling_headers(
        http.post(url).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
        chain_id,
    )
    .json(&json!({"from": from, "endpointState": endpoint_state}))
    .timeout(Duration::from_secs(15))
    .send()
    .await;
    let taken = answer.as_ref().is_ok_and(|r| r.status().is_success());
    said_of_endpoint("state", seq, url, asked, answer.map(|r| r.status()));
    taken
}

/// Our endpoint's state as the conversation is told it.
fn endpoint_state(seq: i64, muted: Option<bool>, entered: Entered) -> serde_json::Value {
    let mut state = json!({"endpointStateSequenceNumber": seq, "endpointProperties": entered.endpoint_properties()});
    if let Some(m) = muted {
        state["state"] = json!({"isMuted": m});
    }
    state
}

/// The log's line on a request about our endpoint: how it was answered
/// and how long that took, as a warning where it failed or was slow.
fn said_of_endpoint(what: &str, seq: i64, url: &str, asked: Instant, answer: reqwest::Result<reqwest::StatusCode>) {
    let took = asked.elapsed().as_secs_f32();
    // (Where it was asked, without the query.)
    let at = url.split('?').next().unwrap_or(url);
    match answer {
        Ok(status) if status.is_success() && took < 2.0 => log::debug!("endpoint {what} {seq}: {status} in {took:.1}s"),
        Ok(status) => log::warn!("endpoint {what} {seq}: {status} in {took:.1}s at {at}"),
        Err(e) => log::warn!("endpoint {what} {seq}: no answer in {took:.1}s at {at} ({e})"),
    }
}

/// Attach the calling-plane correlation + client headers every request carries.
pub(crate) fn calling_headers(rb: reqwest::RequestBuilder, chain_id: &str) -> reqwest::RequestBuilder {
    rb.header("x-microsoft-skype-chain-id", chain_id)
        .header("x-microsoft-skype-message-id", uuid::Uuid::new_v4().to_string())
        .header("x-microsoft-skype-client", SKYPE_CLIENT)
        .header("ms-teams-region", "amer")
        .header("x-ms-migration", "True")
}

/// Debug-log every relayed call frame (path + decoded body) so speaker/csrc
/// events can be inspected while diagnosing the roster activity indicator.
fn log_frame(frame: &str) {
    if !log::log_enabled!(log::Level::Debug) {
        return;
    }
    let Some(data) = frame.splitn(4, ':').nth(3) else { return };
    let Ok(outer) = serde_json::from_str::<serde_json::Value>(data) else { return };
    let url = outer.get("url").and_then(|u| u.as_str()).unwrap_or("");
    let tail = url.rsplit('/').find(|s| !s.is_empty()).unwrap_or(url);
    let body = outer
        .get("body")
        .and_then(|b| b.as_str())
        .and_then(decode_event)
        .map(|(_, v)| v.to_string())
        .unwrap_or_default();
    log::debug!("[frame] {tail}: {body}");
}

/// Parse a `rosterUpdate` Trouter frame into a participant list.
/// Parse a `participants` map (the join response's full roster, or a
/// `rosterUpdate` delta) into participants.
pub(crate) fn participants_from(parts: &serde_json::Map<String, serde_json::Value>, my_endpoint: &str) -> Vec<CallParticipant> {
    parts
        .iter()
        .map(|(id, p)| CallParticipant {
            id: id.clone(),
            name: if is_hidden(p) { String::new() } else { participant_name(id, p) },
            active: p.get("state").and_then(|s| s.as_str()) == Some("active") && !is_hidden(p),
            video_source: sending_source(p, my_endpoint, "main-video"),
            share_source: sending_source(p, my_endpoint, "applicationsharing-video"),
            video_slot: None,
            audio_source: sending_source(p, "", "main-audio"),
            dominant: false,
            muted: is_muted(p, my_endpoint),
        })
        .collect()
}

/// Whether the service asks clients not to show a participant: Teams'
/// own bots (the recorder, live transcription) join with no name and
/// every endpoint marked `__platform.ui.hidden`, and the official client
/// leaves them out.
fn is_hidden(p: &serde_json::Value) -> bool {
    if p.pointer("/details/hidden").and_then(|h| h.as_bool()) == Some(true) {
        return true;
    }
    let Some(endpoints) = p.get("endpoints").and_then(|e| e.as_object()).filter(|e| !e.is_empty()) else { return false };
    endpoints.values().all(|ep| ep.pointer("/endpointMetadata/__platform/ui/hidden").and_then(|h| h.as_bool()) == Some(true))
}

/// A participant's name: the roster's, or for someone who dialled in
/// (`4:` and their number, with no name given) the number.
fn participant_name(id: &str, p: &serde_json::Value) -> String {
    if let Some(name) = p.pointer("/details/displayName").and_then(|n| n.as_str()).filter(|n| !n.trim().is_empty()) {
        return name.to_string();
    }
    if let Some(number) = id.strip_prefix("4:") {
        return phone_label(number);
    }
    // Not yet seen in a capture: what kind it is, to name it next time.
    log::info!(
        "roster: a participant with no name: {} (participantType {:?}, role {:?})",
        id.split(':').next().unwrap_or(""),
        p.pointer("/details/participantType").and_then(|v| v.as_str()),
        p.get("role").and_then(|v| v.as_str())
    );
    String::new()
}

/// A dialled-in number as people write it: +1 and ten digits grouped
/// the North American way, anything else as it came.
fn phone_label(number: &str) -> String {
    match number.strip_prefix("+1") {
        Some(rest) if rest.len() == 10 && rest.bytes().all(|b| b.is_ascii_digit()) => format!("+1 {}-{}-{}", &rest[..3], &rest[3..6], &rest[6..]),
        _ => number.to_string(),
    }
}

/// Whether a participant's microphone is off, from their endpoints other
/// than ours: each reports `endpointState.state.isMuted`, and the audio
/// stream carries `serverMuted` when an organizer muted them. An endpoint
/// that has said nothing counts as open, as the official client shows it.
fn is_muted(participant: &serde_json::Value, my_endpoint: &str) -> bool {
    let Some(endpoints) = participant.get("endpoints").and_then(|e| e.as_object()) else {
        return false;
    };
    let mut others = endpoints.iter().filter(|(ep_id, _)| ep_id.as_str() != my_endpoint).peekable();
    if others.peek().is_none() {
        return false;
    }
    others.all(|(_, ep)| {
        let self_muted = ep.pointer("/endpointState/state/isMuted").and_then(|m| m.as_bool()).unwrap_or(false);
        let server_muted = ep
            .pointer("/call/mediaStreams")
            .and_then(|s| s.as_array())
            .into_iter()
            .flatten()
            .filter(|s| s.get("label").and_then(|l| l.as_str()) == Some("main-audio"))
            .any(|s| s.get("serverMuted").and_then(|m| m.as_bool()).unwrap_or(false));
        self_muted || server_muted
    })
}

/// The `sourceId` of a stream labelled `label` that one of this participant's
/// endpoints (not ours) is sending: `endpoints.*.call.mediaStreams[]` with a
/// `send*` direction. This is what a source request subscribes to.
fn sending_source(participant: &serde_json::Value, my_endpoint: &str, label: &str) -> Option<i64> {
    participant
        .get("endpoints")?
        .as_object()?
        .iter()
        .filter(|(ep_id, _)| ep_id.as_str() != my_endpoint)
        .find_map(|(_, ep)| {
            ep.pointer("/call/mediaStreams")?.as_array()?.iter().find_map(|s| {
                let is_label = s.get("label").and_then(|l| l.as_str()) == Some(label);
                let sending = s.get("direction").and_then(|d| d.as_str()).is_some_and(|d| d.starts_with("send"));
                if is_label && sending {
                    s.get("sourceId").and_then(|v| v.as_i64())
                } else {
                    None
                }
            })
        })
}

/// Participants mentioned by a `rosterUpdate` frame. Teams sends the full
/// roster once (in the join response) and only *deltas* afterwards, so this
/// One entry of a `controlVideoStreaming` notification: the SFU telling us
/// to (re)start (`control` 0) one of our sources, and what its viewers can
/// take of it (`fmtParams`, `max-fs=240;max-fps=1500;max-br=208;...`, the
/// largest of their requests).
#[derive(Debug, PartialEq)]
struct VideoControl {
    control: i64,
    source_id: i64,
    caps: Option<VideoCaps>,
}

fn video_controls_from_frame(frame: &str) -> Option<Vec<VideoControl>> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("controlVideoStreaming") {
        return None;
    }
    let body = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    Some(
        body.pointer("/controlVideoStreaming/controlInfo")?
            .as_array()?
            .iter()
            .filter_map(|c| {
                let caps = c
                    .get("fmtParams")
                    .and_then(|f| f.as_str())
                    .or_else(|| c.get("fmtParamsList").and_then(|l| l.as_array()).and_then(|l| l.first()).and_then(|f| f.as_str()))
                    .map(VideoCaps::parse);
                Some(VideoControl { control: c.get("control")?.as_i64()?, source_id: c.get("sourceId")?.as_i64()?, caps })
            })
            .collect(),
    )
}

/// must be merged into the known roster, not substituted for it.
pub(crate) fn roster_from_frame(frame: &str, my_endpoint: &str) -> Option<Vec<CallParticipant>> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("rosterUpdate") {
        return None;
    }
    let body = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    Some(participants_from(body.pointer("/participants")?.as_object()?, my_endpoint))
}

/// Apply participants (full or delta) to the roster map and publish it.
fn merge_roster(
    roster: &mut std::collections::BTreeMap<String, CallParticipant>,
    parts: Vec<CallParticipant>,
    roster_tx: &watch::Sender<Vec<CallParticipant>>,
    subs: &Subscriptions,
) {
    for p in parts {
        roster.insert(p.id.clone(), p);
    }
    publish_roster(roster, roster_tx, subs);
}

/// Tell the recording who is in the call, by name.
fn record_participants(roster: &std::collections::BTreeMap<String, CallParticipant>, recorder: Option<&crate::call::record::Recorder>) {
    if let Some(r) = recorder.filter(|r| r.writing()) {
        r.participants(roster.values().filter(|p| p.active && !p.name.is_empty()).map(|p| p.name.clone()).collect());
        r.sources(roster.values().filter(|p| !p.name.is_empty()).filter_map(|p| Some((p.audio_source?, p.name.clone()))).collect());
    }
}

/// Publish the roster, marking which participant's camera we're receiving.
fn publish_roster(
    roster: &std::collections::BTreeMap<String, CallParticipant>,
    roster_tx: &watch::Sender<Vec<CallParticipant>>,
    subs: &Subscriptions,
) {
    let _ = roster_tx.send(
        roster
            .values()
            .map(|p| {
                let mut p = p.clone();
                p.video_slot = if p.active && subs.direct_camera.as_ref() == Some(&p.id) {
                    Some(CAMERA_SLOT)
                } else {
                    subs.video.iter().find(|(_, (id, _))| *id == p.id).map(|(slot, _)| *slot)
                };
                p.dominant = subs.dominant.is_some() && subs.dominant == p.audio_source;
                p
            })
            .collect(),
    );
}

/// `sourceId` that releases a receive slot (the web client's `MSI.unsubscribe`).
const UNSUBSCRIBE: i64 = -1;

/// Which remote sources we've asked the SFU to put on our receive slots.
#[derive(Default)]
struct Subscriptions {
    /// A direct peer sends on the first camera without SFU source requests.
    direct_camera: Option<String>,
    /// (participant id, source id) by camera slot.
    video: std::collections::BTreeMap<usize, (String, i64)>,
    /// Source id on the share slot.
    share: Option<i64>,
    /// Shared counter for `controlVideoStreaming.sequenceNumber`.
    seq: u32,
    /// The media control plane handshake is done and the SFU takes source
    /// requests there (nothing is requested before that).
    mcp: bool,
    /// Teams' `x-source-streamid` for each video section the answer kept,
    /// by slot (our camera sends on [`CAMERA_SLOT`]'s).
    msids: std::collections::BTreeMap<usize, String>,
    /// Audio source id of the current dominant speaker (MCP `dsh`).
    dominant: Option<i64>,
    /// The picture size the cameras on our slots were last asked for
    /// (`max-fs`, in macroblocks): see [`camera_size`].
    camera_fs: i64,
}

/// A whole 720p picture, in macroblocks: what one camera or a share is
/// asked for.
const FULL_SIZE: i64 = 3600;

/// The picture size to ask each camera for when `cameras` are shown, in
/// macroblocks (`max-fs`): 720p for one, 540p up to four, 360p beyond.
/// The web client asks by each tile's height; ours shrink as they multiply,
/// and one thread decodes them all (by its time for one 720p picture, six
/// of them at 30 a second would take all of it; never measured, since the
/// server granted one camera until 2026-11-30).
/// TEAMS_DEBUG_MAX_FS=<macroblocks>: one size whatever the count, to
/// see what the SFU forwards to a viewer asking for less than is sent.
fn camera_size(cameras: usize) -> i64 {
    if let Some(forced) = std::env::var("TEAMS_DEBUG_MAX_FS").ok().and_then(|v| v.parse().ok()) {
        return forced;
    }
    match cameras {
        0 | 1 => FULL_SIZE,
        2..=4 => 2040,
        _ => 920,
    }
}

/// Ask the SFU to route `source_id` onto our `mid`: the web client's
/// "source request", on the media control plane channel. (The same request
/// as HTTP `applyChannelParameters` is accepted with 202 and ignored.)
fn send_source_request(call: &RustMedia, stream_msid: &str, source_id: i64, max_fs: i64, seq: u32) {
    // The receive cap, as the web client writes it: max-fs in macroblocks,
    // max-fps in hundredths, max-mbps = fs * fps / 100; one fmtp object per
    // acceptable codec, so an array. `streamMsid` is a number on the wire (the
    // web client's SDP parser turns numeric attribute values into numbers).
    // The SFU answers `parsing_error` to either of those being off.
    let msid: serde_json::Value = match stream_msid.parse::<i64>() {
        Ok(n) => json!(n),
        Err(_) => json!(stream_msid),
    };
    call.send_mcp(&[json!({"type": "sr", "controlVideoStreaming": {"sequenceNumber": seq, "controlInfo": {
        "sourceId": source_id, "streamMsid": msid,
        "fmtParams": [{"max-fs": max_fs, "max-mbps": max_fs * 30, "max-fps": 3000}]}}})]);
}

/// Line up our receive slots with who's sending: each remote camera onto a
/// camera slot of its own (the newest sources first when there are more
/// cameras than slots, as the web client orders streams; a slot keeps its
/// source while that source stays wanted) and the first remote share onto
/// the share slot (unless we're the one sharing), dropping stale frames
/// when a source goes away. Returns `true` when the roster's slot mapping
/// changed.
fn reconcile_subscriptions(
    roster: &std::collections::BTreeMap<String, CallParticipant>,
    subs: &mut Subscriptions,
    call: &RustMedia,
    me: &str,
    slots: VideoSlots,
) -> bool {
    if !subs.mcp {
        return false;
    }
    let mut changed = false;
    // Other people's cameras; our own other endpoint only when nobody
    // else's is on. TEAMS_DEBUG_ANY_SOURCE=1: every source regardless of
    // whose (headless check against a second endpoint of our own sending a
    // test pattern).
    let any_source = std::env::var("TEAMS_DEBUG_ANY_SOURCE").is_ok();
    let mut wanted: Vec<(String, i64)> = roster
        .values()
        .filter(|p| p.active && (any_source || p.id != me))
        .filter_map(|p| p.video_source.map(|s| (p.id.clone(), s)))
        .collect();
    if wanted.is_empty() {
        wanted.extend(roster.get(me).filter(|p| p.active).and_then(|p| p.video_source.map(|s| (p.id.clone(), s))));
    }
    wanted.sort_by_key(|(_, s)| std::cmp::Reverse(*s));
    wanted.truncate(slots.cameras);
    let size = camera_size(wanted.len());
    // Release the slots whose source is gone or no longer wanted first: the
    // SFU only tells a sender to start on a *new* subscription, so a source
    // that stopped and came back (a camera toggled off/on) never restarts
    // unless we unsubscribe in between, as the web client does (sourceId -1).
    let stale: Vec<usize> = subs.video.iter().filter(|(_, v)| !wanted.contains(v)).map(|(slot, _)| *slot).collect();
    for slot in stale {
        if let Some(msid) = subs.msids.get(&slot) {
            subs.seq += 1;
            send_source_request(call, msid, UNSUBSCRIBE, size, subs.seq);
        }
        drop_frame(call, slots.frame_key(slot));
        subs.video.remove(&slot);
        changed = true;
    }
    // The cameras that stay are asked again when the size for this many has
    // changed, as the web client asks again when a tile is resized.
    if size != subs.camera_fs {
        for (slot, (_, source)) in &subs.video {
            if let Some(msid) = subs.msids.get(slot) {
                subs.seq += 1;
                send_source_request(call, msid, *source, size, subs.seq);
            }
        }
        subs.camera_fs = size;
    }
    // Then the newcomers, each on the lowest free slot the answer kept.
    for source in wanted {
        if subs.video.values().any(|v| *v == source) {
            continue;
        }
        let free = slots.cameras().find(|slot| !subs.video.contains_key(slot) && subs.msids.contains_key(slot));
        let Some(slot) = free else {
            log::warn!(
                "no free camera slot for {}'s source {} (the answer named {:?}); their camera stays unshown",
                source.0, source.1, subs.msids.keys().collect::<Vec<_>>()
            );
            break;
        };
        subs.seq += 1;
        send_source_request(call, &subs.msids[&slot], source.1, size, subs.seq);
        subs.video.insert(slot, source);
        changed = true;
    }
    let want_share = if call.is_sharing() {
        None
    } else {
        roster.values().filter(|p| p.active).find_map(|p| p.share_source)
    };
    if let (Some(msid), true) = (slots.share.and_then(|slot| subs.msids.get(&slot)), want_share != subs.share) {
        if subs.share.is_some() {
            subs.seq += 1;
            send_source_request(call, msid, UNSUBSCRIBE, FULL_SIZE, subs.seq);
            drop_frame(call, REMOTE_SHARE);
        }
        if let Some(source) = want_share {
            subs.seq += 1;
            send_source_request(call, msid, source, FULL_SIZE, subs.seq);
        }
        subs.share = want_share;
    }
    changed
}

fn drop_frame(call: &RustMedia, key: usize) {
    if let Ok(mut v) = call.video_state().lock() {
        v.remove(key);
    }
}

/// Tell the media controller which of our video channels are sending
/// (updateMediaDescriptions) and cap what we send (applyChannelParameters),
/// mirroring the web client.
async fn signal_video_state(sig: &Signalling<'_>, links: Option<&MediaLinks>, slots: VideoSlots, wire_mids: &[String], camera_on: bool, sharing: bool, request_id: u32) {
    let Signalling { http, skype_token, chain_id, from, .. } = *sig;
    let Some(links) = links else {
        log::warn!("video toggled before the call was accepted; no media links yet");
        return;
    };
    let descriptions: Vec<serde_json::Value> = slots
        .described()
        .map(|i| {
            if slots.cameras > 0 && i == CAMERA_SLOT && camera_on {
                json!({"mid": wire_mid(wire_mids, i), "direction": "sendrecv", "label": "main-video"})
            } else if slots.share == Some(i) && sharing {
                // The web client marks the presenter by a *sendonly*
                // applicationsharing-video stream (its roster check is
                // `direction === "sendonly"`); sendrecv wasn't forwarded.
                json!({"mid": wire_mid(wire_mids, i), "direction": "sendonly", "label": "applicationsharing-video"})
            } else {
                json!({"mid": wire_mid(wire_mids, i), "direction": "recvonly"})
            }
        })
        .collect();
    let tag = format!("{};v_1", from.participant_id);
    let body = json!({"UpdateMediaDescriptions": {"mediaDescriptions": {
        "descriptions": descriptions, "negotiationTag": tag, "requestId": request_id }}});
    let r = calling_headers(
        http.post(&links.update_media_descriptions).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
        chain_id,
    ).json(&body).send().await;
    log::info!("updateMediaDescriptions: {:?}", r.map(|r| r.status()));
    let mut mids: Vec<String> = Vec::new();
    if slots.cameras > 0 && camera_on {
        mids.push(wire_mid(wire_mids, CAMERA_SLOT));
    }
    if let (true, Some(slot)) = (sharing, slots.share) {
        mids.push(wire_mid(wire_mids, slot));
    }
    if !mids.is_empty() {
        let (w, h, fps) = if sharing { (1920, 1920, 15) } else { (1280, 1280, 30) };
        let caps = json!({"applyChannelParameters": {"multiChannelParameter": {
            "mids": mids,
            "mediaParameter": format!("{{\"maxVideoSendCapabilities\":{{\"caps\":{{\"max-width\":{w},\"max-height\":{h},\"max-fps\":{fps},\"max-streams\":1,\"max-layers\":1,\"sequence-number\":{request_id}}}}}}}")
        }}});
        let r = calling_headers(
            http.post(&links.apply_channel_parameters).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
            chain_id,
        ).json(&caps).send().await;
        log::info!("applyChannelParameters: {:?}", r.map(|r| r.status()));
    }
}

/// `slot`'s mid among a session's (`RustMedia::wire_mids`).
fn wire_mid(mids: &[String], slot: usize) -> String {
    mids.get(slot.wrapping_sub(1)).cloned().unwrap_or_else(|| slot.to_string())
}

/// Media-controller links handed to us in the acceptance.
struct MediaLinks {
    update_media_descriptions: String,
    apply_channel_parameters: String,
}

fn extract_media_links(frame: &str) -> Option<MediaLinks> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("acceptance") {
        return None;
    }
    let inner = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    let links = inner.pointer("/callAcceptance/links")?;
    Some(MediaLinks {
        update_media_descriptions: links.get("updateMediaDescriptions")?.as_str()?.to_string(),
        apply_channel_parameters: links.get("applyChannelParameters")?.as_str()?.to_string(),
    })
}

/// Pull `callAcceptance.links.acknowledgement` from an acceptance frame.
pub(crate) fn extract_ack_url(frame: &str) -> Option<String> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("acceptance") {
        return None;
    }
    let inner = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    inner
        .pointer("/callAcceptance/links/acknowledgement")
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// The acceptance-acknowledgement body: our Trouter callbacks for post-call ops.
pub(crate) fn ack_body(trouter_base: &str) -> serde_json::Value {
    let base = trouter_base.trim_end_matches('/');
    let link = |name: &str| format!("{base}/call/{name}/");
    json!({
        "callAcceptanceAcknowledgement": {
            "links": {
                "mediaRenegotiation": link("mediaRenegotiation"),
                "transfer": link("transfer"),
                "replacement": link("replacement"),
                "balanceUpdate": link("balanceUpdate"),
                "retargetCompletion": link("retargetCompletion"),
                "controlVideoStreaming": link("controlVideoStreaming"),
                "updateMediaDescriptions": link("updateMediaDescriptions")
            }
        }
    })
}

/// Pull an SDP answer out of a Trouter frame (gzip'd `mediaContent.blob`).
fn extract_answer_sdp(frame: &str) -> Option<String> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    let url = outer.get("url").and_then(|u| u.as_str()).unwrap_or("");
    if !url.contains("conversation") && !url.contains("mediaAnswer") && !url.contains("/call/") {
        return None;
    }
    let inner = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    find_sdp_blob(&inner)
}

/// Recursively find a `blob` field that looks like SDP.
fn find_sdp_blob(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(serde_json::Value::String(b)) = m.get("blob") {
                if b.starts_with("v=0") {
                    return Some(b.clone());
                }
            }
            m.values().find_map(find_sdp_blob)
        }
        serde_json::Value::Array(a) => a.iter().find_map(find_sdp_blob),
        _ => None,
    }
}

/// Decode an event body: plain JSON, or base64-gzip of a raw HTTP callback POST.
fn decode_event(body: &str) -> Option<(String, serde_json::Value)> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        return Some((String::new(), v));
    }
    use base64::Engine as _;
    let gz = base64::engine::general_purpose::STANDARD.decode(body).ok()?;
    let mut out = Vec::new();
    use std::io::Read as _;
    flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut out).ok()?;
    let text = String::from_utf8_lossy(&out);
    if text.starts_with("POST ") || text.starts_with("PUT ") || text.starts_with("GET ") {
        let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
        let json = text.split("\r\n\r\n").nth(1).unwrap_or("");
        let v = serde_json::from_str(json).ok()?;
        return Some((path, v));
    }
    serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .map(|v| (String::new(), v))
}

/// Connect the calling Trouter (UA `SkypeSpaces`), authenticate, and return the
/// `surl`. Spawns a keepalive task that relays pushed frames (which carry the
/// answer SDP and roster) to `frames_tx` and answers relayed POSTs with a 200.
pub(crate) async fn connect_calling_trouter(
    tokens: &Arc<TokenManager>,
    frames_tx: tokio::sync::broadcast::Sender<String>,
    alive: Arc<std::sync::atomic::AtomicBool>,
) -> Result<String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let identity = TrouterIdentity { epid: uuid::Uuid::new_v4().to_string(), cor_id: uuid::Uuid::new_v4().to_string(), con_num: format!("{now}_0") };
    let (ws, resume) = open_calling_socket(tokens, &identity, None).await?;
    let surl = resume.surl.clone();

    // Keepalive + relay frames, for as long as the session lives. The
    // service closes a socket now and then (the web client's lasts hours,
    // ours was closed at twelve minutes on 2026-09-29, reason unlogged);
    // the session is resumed on a new socket at the host and connection
    // id it named, which keeps the callback URL, so a call's roster and
    // media links registered at its start keep delivering. Only when a
    // resume comes back under another URL, or keeps failing, is the
    // session given up (the warm state rebuilds it for the next call).
    let tokens = tokens.clone();
    tokio::spawn(async move {
        let mut ws = ws;
        let mut resume = resume;
        let mut failures = 0u32;
        loop {
            let closed = relay_calling_socket(&mut ws, &frames_tx, &alive).await;
            log::info!("calling trouter closed ({closed})");
            if unused(&frames_tx, &alive) {
                break;
            }
            let mut delay = Duration::from_secs(1);
            let reopened = loop {
                if unused(&frames_tx, &alive) {
                    break None;
                }
                match open_calling_socket(&tokens, &identity, Some(&resume)).await {
                    Ok((fresh, info)) if info.surl == resume.surl => {
                        log::info!("calling trouter: session resumed after {failures} failed attempt(s)");
                        break Some((fresh, info));
                    }
                    Ok((_, info)) => {
                        log::warn!("calling trouter: resumed under another callback URL ({} vs {}); the session is stale", info.surl, resume.surl);
                        break None;
                    }
                    Err(e) => {
                        failures += 1;
                        if failures > 8 {
                            log::warn!("calling trouter: giving up resuming after {failures} attempts: {e:#}");
                            break None;
                        }
                        log::warn!("calling trouter: resume failed ({e:#}); retrying in {}s", delay.as_secs());
                        tokio::time::sleep(delay).await;
                        delay = (delay * 2).min(Duration::from_secs(30));
                    }
                }
            };
            match reopened {
                Some((fresh, info)) => {
                    ws = fresh;
                    resume = info;
                    failures = 0;
                }
                None => break,
            }
        }
        alive.store(false, std::sync::atomic::Ordering::Relaxed);
    });
    Ok(surl)
}

/// Whether the socket's session was given up (rebuilt, or never finished)
/// and no call listens on it: only its own task holds `alive` then.
fn unused(frames_tx: &tokio::sync::broadcast::Sender<String>, alive: &Arc<std::sync::atomic::AtomicBool>) -> bool {
    Arc::strong_count(alive) == 1 && frames_tx.receiver_count() == 0
}

/// What names one Trouter session across its sockets.
struct TrouterIdentity {
    epid: String,
    cor_id: String,
    con_num: String,
}

/// What the service gave on connecting, to resume the session by: the host
/// to go back to, the connection id, the connect parameters, and the
/// callback URL the resume must come back under.
#[derive(Clone)]
struct CallingResume {
    reconnect_url: String,
    ccid: String,
    connectparams: Option<serde_json::Value>,
    surl: String,
}

type CallingSocket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Open the calling Trouter socket (fresh, or resuming `resume`'s session
/// at its host, as the web client does: same epid, the connection id in
/// `ccid`), authenticate, and wait for `trouter.connected`.
async fn open_calling_socket(tokens: &Arc<TokenManager>, identity: &TrouterIdentity, resume: Option<&CallingResume>) -> Result<(CallingSocket, CallingResume)> {
    let tc = json!({"cv":"2026.29.01.1","ua":"SkypeSpaces","hr":"","v":"1415/26080200616"}).to_string();
    let (base, ccid) = match resume {
        Some(r) => (r.reconnect_url.trim_end_matches('/').to_string(), r.ccid.as_str()),
        None => ("wss://go.trouter.teams.microsoft.com/v4/c".to_string(), ""),
    };
    let url = format!(
        "{base}?tc={}&timeout=40&epid={}&ccid={ccid}&dom=teams.cloud.microsoft&cor_id={}&con_num={}",
        teams_core::util::urlencode(&tc),
        identity.epid,
        identity.cor_id,
        identity.con_num
    );
    let mut req = url.into_client_request().context("trouter ws request")?;
    req.headers_mut().insert("Origin", HeaderValue::from_static(consts::ORIGIN));
    // (Whoever wants the session waits for this, a ring included.)
    let (mut ws, _) = tokio::time::timeout(Duration::from_secs(30), tokio_tungstenite::connect_async(req))
        .await
        .context("calling trouter handshake unanswered for 30 s")?
        .context("calling trouter connect")?;

    let token = tokens.token(consts::RES_CHATSVC).await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while tokio::time::Instant::now() < deadline {
        let Some(msg) = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.ok().flatten() else {
            break;
        };
        let text = match msg.context("trouter read")? {
            Message::Text(t) => t,
            Message::Ping(p) => {
                ws.send(Message::Pong(p)).await.ok();
                continue;
            }
            Message::Close(frame) => {
                bail!("calling trouter closed during the handshake ({})", frame.map(|f| f.reason.to_string()).unwrap_or_default());
            }
            _ => continue,
        };
        let mut parts = text.splitn(4, ':');
        let ptype = parts.next().unwrap_or("");
        let id = parts.next().unwrap_or("");
        let data = parts.nth(1).unwrap_or("");
        match ptype {
            "1" => {
                let mut args = json!({"headers":{"Authorization":format!("Bearer {token}"),"X-Ms-Test-User":"False"}});
                if let Some(params) = resume.and_then(|r| r.connectparams.clone()) {
                    args["connectparams"] = params;
                }
                let auth = json!({"name":"user.authenticate", "args":[args]});
                ws.send(Message::Text(format!("5:::{auth}"))).await?;
            }
            "2" => {
                ws.send(Message::Text("2::".into())).await?;
            }
            "5" => {
                if !id.is_empty() {
                    ws.send(Message::Text(format!("6:::{id}"))).await.ok();
                }
                let Ok(ev) = serde_json::from_str::<serde_json::Value>(data) else { continue };
                if ev.get("name").and_then(|n| n.as_str()) != Some("trouter.connected") {
                    continue;
                }
                let Some(info) = ev.get("args").and_then(|a| a.get(0)) else { continue };
                let field = |k: &str| info.get(k).and_then(|v| v.as_str()).map(String::from);
                let surl = field("surl").context("trouter.connected without a surl")?;
                return Ok((
                    ws,
                    CallingResume {
                        reconnect_url: field("reconnectUrl").unwrap_or_else(|| "wss://go.trouter.teams.microsoft.com/v4/c".into()),
                        ccid: field("ccid").unwrap_or_default(),
                        connectparams: info.get("connectparams").cloned(),
                        surl,
                    },
                ));
            }
            _ => {}
        }
    }
    bail!("trouter did not report a surl")
}

/// Relay the socket's frames until it ends; the answer says how. A relayed
/// HTTP POST (type 3) needs a synchronous 200 response (a type-3 frame
/// echoing the request's correlation headers), or the media controller
/// reports "Invoke Transport Api failed"; type-5 socket.io events take a
/// bare `6:::` ack. Trouter expects a client `ping` within the `timeout`
/// of the connect URL (40 s), and one it leaves unanswered means the
/// socket is dead though open.
async fn relay_calling_socket(ws: &mut CallingSocket, frames_tx: &tokio::sync::broadcast::Sender<String>, alive: &Arc<std::sync::atomic::AtomicBool>) -> String {
    const PONG_WITHIN: Duration = Duration::from_secs(10);
    let mut ping = tokio::time::interval(Duration::from_secs(30));
    ping.tick().await;
    let mut ping_id: u64 = 100;
    let mut awaiting_pong: Option<u64> = None;
    let mut pong_due: Option<tokio::time::Instant> = None;
    loop {
        let msg = tokio::select! {
            m = ws.next() => match m {
                Some(Ok(m)) => m,
                Some(Err(e)) => return format!("read error: {e}"),
                None => return "stream ended".into(),
            },
            _ = ping.tick() => {
                if unused(frames_tx, alive) {
                    return "nothing uses it any more".into();
                }
                ping_id += 1;
                if let Err(e) = ws.send(Message::Text(format!("5:{ping_id}+::{{\"name\":\"ping\"}}"))).await {
                    return format!("ping failed: {e}");
                }
                awaiting_pong = Some(ping_id);
                pong_due = Some(tokio::time::Instant::now() + PONG_WITHIN);
                continue;
            }
            _ = async {
                match pong_due {
                    Some(deadline) => tokio::time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                return format!("ping unanswered for {} s", PONG_WITHIN.as_secs());
            }
        };
        match msg {
            Message::Ping(p) => {
                let _ = ws.send(Message::Pong(p)).await;
            }
            Message::Close(frame) => {
                return format!("server closed the connection ({})", frame.map(|f| format!("{} {}", f.code, f.reason)).unwrap_or_default());
            }
            Message::Text(t) => {
                let mut p = t.splitn(4, ':');
                let ptype = p.next().unwrap_or("");
                let id = p.next().unwrap_or("");
                let _ = p.next();
                let data = p.next().unwrap_or("");
                match ptype {
                    "0" => return format!("server disconnected ({data})"),
                    "2" => {
                        let _ = ws.send(Message::Text("2::".into())).await;
                    }
                    "3" => {
                        if let Ok(req) = serde_json::from_str::<serde_json::Value>(data) {
                            let req_id = req.get("id").cloned().unwrap_or(json!(id));
                            let mut headers = serde_json::Map::new();
                            if let Some(cv) = req.pointer("/headers/MS-CV").and_then(|v| v.as_str()) {
                                headers.insert("MS-CV".into(), json!(cv));
                            }
                            if let Some(tr) = req.pointer("/headers/trouter-request").and_then(|v| v.as_str()) {
                                headers.insert("trouter-request".into(), json!(tr));
                            }
                            headers.insert("trouter-client".into(), json!("{\"cd\":1}"));
                            let resp = json!({"id": req_id, "status": 200, "headers": headers});
                            let _ = ws.send(Message::Text(format!("3:::{resp}"))).await;
                        }
                        let _ = frames_tx.send(t.to_string());
                    }
                    "4" | "5" => {
                        if !id.is_empty() {
                            let _ = ws.send(Message::Text(format!("6:::{id}"))).await;
                        }
                        // The service asking us to move: to itself again,
                        // or to another host (the reconnect follows).
                        if data.contains("\"trouter.reconnect\"") {
                            return "reconnect requested".into();
                        }
                        let _ = frames_tx.send(t.to_string());
                    }
                    "6" => {
                        let acked = data.split('+').next().and_then(|n| n.parse::<u64>().ok());
                        if acked.is_some() && acked == awaiting_pong {
                            awaiting_pong = None;
                            pong_due = None;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Register the endpoint with the registrar so calls route to our Trouter.
pub(crate) async fn register(
    http: &reqwest::Client,
    tokens: &Arc<TokenManager>,
    registration_id: &str,
    surl: &str,
) -> Result<()> {
    let token = tokens.token(consts::RES_CHATSVC).await?;
    // The web app registers its calling Trouter as `SkypeSpacesWeb`; an
    // incoming call's push (captured 2026-09-17) goes to that registration,
    // not to the sync worker's.
    let body = json!({
        "clientDescription": {
            "appId":"SkypeSpacesWeb","aesKey":"","languageId":"en-US","platform":"edgeChromium",
            "templateKey":"SkypeSpacesWeb_2.6","platformUIVersion":"1415/26080200620"
        },
        "registrationId": registration_id,
        "nodeId":"",
        "transports": {"TROUTER":[{"context":"","path":surl,"ttl":3600}]}
    });
    let resp = http
        .post(format!("{}/registrar/prod/V2/registrations", consts::API_BASE))
        .bearer_auth(token)
        .header("Origin", consts::ORIGIN)
        .json(&body)
        .send()
        .await
        .context("registrar POST")?;
    let status = resp.status();
    if !status.is_success() {
        bail!("registrar returned {status}: {}", resp.text().await.unwrap_or_default());
    }
    Ok(())
}

/// `POST /api/v2/epconv` → `(conversationController URL, resolved meeting)`.
/// A new offer from the service mid-call (`mediaNegotiation`, on our
/// `mediaRenegotiation` link): where the answer goes, the offer, its
/// modalities and media leg.
struct Negotiation {
    answer_url: String,
    offer: String,
    modalities: Vec<String>,
    media_leg_id: Option<String>,
}

/// The renegotiation a frame carries, if it is one.
fn negotiation_from_frame(frame: &str) -> Option<Negotiation> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    let url = outer.get("url").and_then(|u| u.as_str()).unwrap_or("");
    if !url.contains("/call/mediaRenegotiation/") {
        return None;
    }
    let inner = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    let n = inner.get("mediaNegotiation")?;
    Some(Negotiation {
        answer_url: n.pointer("/links/mediaAnswer")?.as_str()?.to_string(),
        offer: n.pointer("/mediaContent/blob")?.as_str()?.to_string(),
        modalities: n
            .get("callModalities")
            .and_then(|m| m.as_array())
            .map(|m| m.iter().filter_map(|x| x.as_str().map(String::from)).collect())
            .filter(|m: &Vec<String>| !m.is_empty())
            .unwrap_or_else(|| vec!["Audio".into(), "ScreenViewer".into()]),
        media_leg_id: n.pointer("/mediaContent/mediaLegId").and_then(|v| v.as_str()).map(String::from),
    })
}

/// POST JSON to a calling endpoint, refreshing the calling Skype token once
/// if Teams refuses the warm session's token with 401 (SEAL artifact expiry
/// mid-call).
async fn post_calling_json(
    http: &reqwest::Client,
    skype_token: &mut String,
    tokens: &Arc<TokenManager>,
    chain_id: &str,
    url: &str,
    body: &impl serde::Serialize,
) -> reqwest::Result<reqwest::Response> {
    let resp = calling_headers(
        http.post(url).header("x-skypetoken", skype_token.as_str()).header("Origin", consts::ORIGIN),
        chain_id,
    )
    .json(body)
    .send()
    .await?;
    if resp.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Ok(resp);
    }
    let client = crate::api::TeamsClient::new(tokens.clone());
    let fresh = tokio::time::timeout(Duration::from_secs(30), client.authorize_calling()).await;
    match fresh.unwrap_or_else(|_| Err(anyhow::anyhow!("unanswered for 30 s"))) {
        Ok(fresh) => {
            log::warn!("calling endpoint returned 401; refreshed calling token and retrying");
            *skype_token = fresh.skype_token;
            calling_headers(
                http.post(url).header("x-skypetoken", skype_token.as_str()).header("Origin", consts::ORIGIN),
                chain_id,
            )
            .json(body)
            .send()
            .await
        }
        Err(e) => {
            log::warn!("calling endpoint returned 401 and token refresh failed: {e:#}");
            Ok(resp)
        }
    }
}

/// Answer a mid-call offer and post the answer where the offer said. The
/// peer the call is talking to re-offering (a caller's client settling its
/// description, adding its data channel, restarting ICE: it sends several
/// in the first seconds of a call) is answered by the running session, as
/// a browser would; a session of its own would bring new keys the peer's
/// DTLS association doesn't know, and the call goes silent and ends (the
/// calls Augie answered from Julian, 2026-09-30 to 2026-10-29). A new peer
/// (the conference server, after someone was added) gets a fresh session,
/// returned to take the running one's place: str0m can't change its DTLS
/// peer mid-session.
#[allow(clippy::too_many_arguments)]
async fn renegotiate(
    trouter_base: &str,
    http: &reqwest::Client,
    skype_token: &mut String,
    tokens: &Arc<TokenManager>,
    chain_id: &str,
    from: &ParticipantFrom,
    negotiation: &Negotiation,
    call: &RustMedia,
    media: MediaOptions,
) -> Result<Option<RustMedia>> {
    let standard = sdp::from_teams_offer(&negotiation.offer);
    let ranges = sdp::ssrc_ranges(&negotiation.offer);
    log::info!("renegotiation offer, as received:\n{}\n--- as converted ---\n{standard}", negotiation.offer);
    let mut rejected: Vec<usize> = Vec::new();
    let (fresh, answer) = if call.is_peer_of(&standard) {
        let (answer, revived) = call.answer_in_place(standard, ranges).await?;
        rejected = revived;
        (None, answer)
    } else {
        let options = MediaOptions {
            remote_offer: Some(standard),
            slots: VideoSlots::from_offer(&negotiation.offer),
            remote_ranges: ranges,
            // Until it is the call's (`MicSwitch::publish`), which has what
            // the user asked for by then.
            muted: true,
            ..media
        };
        let (fresh, answer) = tokio::task::spawn_blocking(move || {
            let call = RustMedia::new(options)?;
            let answer = call.create_offer()?;
            anyhow::Ok((call, answer))
        })
        .await
        .context("media answer task")??;
        (Some(fresh), answer)
    };
    // (A section the offer rejects, our answer rejects: the engine keeps
    // it as an inactive one, see `RustMedia::answer_in_place`.)
    let shaped = sdp::reject_sections(&sdp::to_teams_answer(&answer, &negotiation.offer), &negotiation.offer, &rejected);
    // (Answered in place, the sections go back under the peer's names.)
    let shaped = if fresh.is_none() { call.on_the_wire(&shaped) } else { shaped };
    log::info!("renegotiation answer, shaped:\n{shaped}");
    let base = trouter_base.trim_end_matches('/');
    let call_link = |name: &str| format!("{base}/call/{name}/");
    let body = json!({"mediaAnswer": {
        "callModalities": negotiation.modalities,
        "sender": from,
        "links": {"mediaAcknowledgement": call_link("mediaAcknowledgement")},
        "clientContentForMediaController": {
            "controlVideoStreaming": call_link("controlVideoStreaming"),
            "csrcInfo": call_link("csrcInfo")
        },
        "mediaContent": {
            "blob": shaped,
            "contentType": "application/sdp-ngc-1.0",
            "clientLocation": "US",
            "applyChannelParameters": {
                "multiChannelParameter": {
                    "mids": ["*"],
                    "mediaParameter": "{\"sendSideBWSeed\":{\"seedValueBitsPerSec\":1500000}}"
                }
            },
            "mediaLegId": negotiation.media_leg_id.clone().unwrap_or_else(media_leg_id)
        }
    }});
    let resp = post_calling_json(http, skype_token, tokens, chain_id, &negotiation.answer_url, &body)
        .await
        .context("media answer POST")?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        bail!("media answer returned {status}: {}", excerpt(&text, 300));
    }
    match fresh {
        Some(_) => log::info!("renegotiated: a new peer, answered by a new media session"),
        None => log::info!("renegotiated: the same peer, answered by the running session"),
    }
    Ok(fresh)
}

/// What attaching to an incoming call returned: where to say we are
/// ringing, accept and reject, the broker subscription, and the roster.
struct Attached {
    progress_url: String,
    accept_url: String,
    reject_url: String,
    subscribe: Option<String>,
    roster: Option<serde_json::Value>,
}

/// Attach to an incoming call, joining its conversation in the same request
/// (as the web client does the moment the push arrives), and post that we
/// are ringing.
async fn attach_incoming(sig: &Signalling<'_>, invite: &IncomingCall, trouter_base: &str) -> Result<Attached> {
    let Signalling { http, skype_token, chain_id, from, .. } = *sig;
    let base = trouter_base.trim_end_matches('/');
    let clink = |name: &str| format!("{base}/conversation/{name}/");
    let call_link = |name: &str| format!("{base}/call/{name}/");
    let body = json!({
        "attach": {
            "requireMediaContent": false,
            "links": {"end": call_link("end")},
            "locationContent": null,
            "networkContent": null,
            "areaContent": null
        },
        "capabilities": null,
        "endpointCapabilities": 73463,
        "additionalActions": [{
            "input": {
                "capabilities": null,
                "endpointCapabilities": 73463,
                "conversationRequest": {
                    "roster": {"type": "Delta", "rosterUpdate": clink("rosterUpdate")},
                    "links": {
                        "conversationEnd": clink("conversationEnd"),
                        "conversationUpdate": clink("conversationUpdate"),
                        "localParticipantUpdate": clink("localParticipantUpdate"),
                        "addParticipantSuccess": clink("addParticipantSuccess"),
                        "addParticipantFailure": clink("addParticipantFailure"),
                        "receiveMessage": clink("receiveMessage")
                    }
                },
                "endpointMetadata": {},
                "participants": {"from": from}
            },
            "name": "join",
            "url": invite.conversation_url,
            "waitForResponse": true
        }]
    });
    let resp = calling_headers(
        http.post(&invite.attach_url).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
        chain_id,
    )
    .json(&body)
    .send()
    .await
    .context("attach POST")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("attach returned {status}: {}", excerpt(&text, 500));
    }
    let parsed: serde_json::Value = serde_json::from_str(&text).context("parsing the attach response")?;
    let link = |name: &str| parsed.pointer(&format!("/callInvitation/links/{name}")).and_then(|v| v.as_str()).map(String::from);
    let attached = Attached {
        progress_url: link("progress").context("attach response without a progress link")?,
        accept_url: link("acceptance").context("attach response without an acceptance link")?,
        reject_url: link("callLeg").context("attach response without a reject link")?,
        subscribe: link("subscribe"),
        roster: parsed.pointer("/additionalActionResponses/0/output/roster/participants").cloned(),
    };
    let progress = json!({"callProgress": {"sender": from, "status": "ringing", "phrase": "ringing"}});
    let _ = calling_headers(
        http.post(&attached.progress_url).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
        chain_id,
    )
    .json(&progress)
    .send()
    .await;
    Ok(attached)
}

/// Ring until the person answers (media made from the caller's offer and
/// the acceptance posted: `Some((media, our answer, where video is
/// signalled))`), declines, or the caller gives up (`None`, the call over).
async fn ring_until_answered(
    sig: &Signalling<'_>,
    invite: &IncomingCall,
    attached: &Attached,
    control: &mut mpsc::UnboundedReceiver<CallControl>,
    frames_rx: &mut mpsc::UnboundedReceiver<String>,
    media: MediaOptions,
) -> Result<Option<(RustMedia, String, Acknowledged, Option<(CameraSource, crate::call::background::Background)>)>> {
    let Signalling { http, skype_token, chain_id, from, .. } = *sig;
    let mut pending_camera = None;
    loop {
        tokio::select! {
            ctl = control.recv() => match ctl {
                Some(CallControl::Accept) => break,
                Some(CallControl::SetCamera(device)) => pending_camera = device,
                Some(CallControl::Reject) | Some(CallControl::Leave) | None => {
                    let end = json!({"callEnd": {
                        "code": 603, "subCode": 0,
                        "phrase": "CallEndReasonLocalUserInitiated",
                        "resultCategories": ["Success"]
                    }});
                    let _ = calling_headers(
                        http.delete(&attached.reject_url).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
                        chain_id,
                    )
                    .json(&end)
                    .send()
                    .await;
                    return Ok(None);
                }
                Some(_) => {}
            },
            f = frames_rx.recv() => match f {
                Some(frame) => {
                    log_frame(&frame);
                    if let Some(CallEvent::Ended { code, phrase }) = call_event(&frame) {
                        log::info!("incoming call ended before it was answered: {code} {phrase}");
                        return Ok(None);
                    }
                }
                None => return Ok(None),
            },
        }
    }
    // Answer the caller's offer: the media session mirrors it, and its
    // answer goes out in the acceptance.
    let standard = sdp::from_teams_offer(&invite.offer);
    log::info!("caller's offer, as received:\n{}\n--- as converted ---\n{standard}", invite.offer);
    let options = MediaOptions {
        remote_offer: Some(standard.clone()),
        slots: VideoSlots::from_offer(&invite.offer),
        remote_ranges: sdp::ssrc_ranges(&invite.offer),
        muted: true,
        ..media
    };
    let answered = tokio::task::spawn_blocking(move || {
        let call = RustMedia::new(options)?;
        let answer = call.create_offer()?;
        anyhow::Ok((call, answer))
    })
    .await
    .context("media answer task");
    let (call, answer) = match answered.and_then(|r| r) {
        Ok(v) => v,
        Err(e) => {
            // The offer we could not answer, whole, for the next look; and
            // the leg we attached ends, so the caller is not left ringing
            // an endpoint that cannot pick up.
            log::warn!("the caller's offer could not be answered: {e:#}\n--- as received ---\n{}\n--- as converted ---\n{standard}", invite.offer);
            let end = json!({"callEnd": {"code": 500, "subCode": 0, "phrase": "CallEndReasonUnexpectedError", "resultCategories": ["UnexpectedError"]}});
            let _ = calling_headers(
                http.delete(&attached.reject_url).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
                chain_id,
            )
            .json(&end)
            .send()
            .await;
            return Err(e);
        }
    };
    let shaped = sdp::to_teams_answer(&answer, &invite.offer);
    log::info!("our answer, shaped:\n{shaped}");
    // The conference server's ring is accepted with what each section that
    // can send is doing, as the web client's acceptance of one says it
    // (seven sections, all receiving, request 1: its group call of
    // 2026-12-01); a person's client's ring with none.
    let slots = call.slots();
    let described = slots.for_meeting().then(|| {
        let descriptions: Vec<serde_json::Value> = slots.described().map(|slot| json!({"mid": call.wire_mid(slot), "direction": "recvonly"})).collect();
        json!({"descriptions": descriptions, "requestId": 1})
    });
    let base = sig.trouter_base.trim_end_matches('/');
    let call_link = |name: &str| format!("{base}/call/{name}/");
    let acceptance = json!({"callAcceptance": {
        "acceptedBy": from,
        "acceptedCallModalities": ["Audio"],
        "capabilities": null,
        "endpointCapabilities": 73463,
        "clientEndpointCapabilities": 47150826,
        "links": {
            "mediaRenegotiation": call_link("mediaRenegotiation"),
            "transfer": call_link("transfer"),
            "replacement": call_link("replacement"),
            "balanceUpdate": call_link("balanceUpdate"),
            "retargetCompletion": call_link("retargetCompletion"),
            "controlVideoStreaming": call_link("controlVideoStreaming"),
            "updateMediaDescriptions": call_link("updateMediaDescriptions")
        },
        "clientContentForMediaController": {
            "controlVideoStreaming": call_link("controlVideoStreaming"),
            "csrcInfo": call_link("csrcInfo")
        },
        "mediaContent": {
            "blob": shaped,
            "contentType": "application/sdp-ngc-1.0",
            "clientLocation": "US",
            "applyChannelParameters": {
                "multiChannelParameter": {
                    "mids": ["*"],
                    "mediaParameter": "{\"sendSideBWSeed\":{\"seedValueBitsPerSec\":1500000}}"
                }
            },
            "mediaLegId": invite.media_leg_id
        },
        "pstnContent": {"emergencyCallCountry": "", "platformName": SKYPE_CLIENT, "publicApiCall": false},
        "callKeepAliveInterval": null
    }});
    let mut acceptance = acceptance;
    if let Some(described) = described {
        acceptance["callAcceptance"]["mediaContent"]["mediaDescriptions"] = described;
    }
    let resp = calling_headers(
        http.post(&attached.accept_url).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
        chain_id,
    )
    .json(&acceptance)
    .send()
    .await
    .context("accept POST")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("accept returned {status}: {}", excerpt(&text, 500));
    }
    log::debug!("acceptance acknowledged: {}", excerpt(&text, 300));
    let links = Acknowledged { media: acknowledged_media_links(&text), renegotiation: acknowledged_link(&text, "mediaRenegotiation") };
    match (slots.for_meeting(), &links) {
        (true, Acknowledged { media: None, .. }) => log::warn!("the answer to our acceptance names no media links: a camera or a share cannot be told to this call"),
        (false, Acknowledged { renegotiation: None, .. }) => log::warn!("the answer to our acceptance names no renegotiation link: a share cannot be offered in this call"),
        _ => {}
    }
    Ok(Some((call, answer, links, pending_camera)))
}

/// What the answer to our acceptance of a call says of its media.
struct Acknowledged {
    /// Where a server's call is told our camera and share.
    media: Option<MediaLinks>,
    /// Where an offer of our own is posted, in a call between two people.
    renegotiation: Option<String>,
}

/// How a call is told our camera and share: a call between two people by
/// an offer of our own ([`offer_video`]), a server's by a description of
/// its sections ([`signal_video_state`]).
#[derive(Clone, Copy)]
struct VideoTold<'a> {
    renegotiation: Option<&'a Renegotiation>,
    links: Option<&'a MediaLinks>,
    slots: VideoSlots,
    mids: &'a [String],
}

impl VideoTold<'_> {
    /// Whether the call has said where it is told yet (in its acceptance,
    /// or the answer to ours).
    fn can(&self) -> bool {
        match self.slots.for_meeting() {
            true => self.links.is_some(),
            false => self.renegotiation.is_some() || self.links.is_some(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn tell(
        &self,
        trouter_base: &str,
        http: &reqwest::Client,
        skype_token: &mut String,
        tokens: &Arc<TokenManager>,
        chain_id: &str,
        from: &ParticipantFrom,
        call: &RustMedia,
        camera_on: bool,
        sharing: bool,
        request: u32,
    ) {
        match (self.renegotiation, self.slots.for_meeting()) {
            (Some(to), false) => {
                if let Err(e) = offer_video(trouter_base, http, skype_token, tokens, chain_id, from, to, call, camera_on, sharing, request).await {
                    log::warn!("our video was not offered to the call (camera {camera_on}, share {sharing}): {e:#}");
                }
            }
            _ => {
                let sig = Signalling { trouter_base, http, skype_token: skype_token.as_str(), chain_id, from };
                signal_video_state(&sig, self.links, self.slots, self.mids, camera_on, sharing, request).await;
            }
        }
    }
}

/// Where an offer of our own goes in a call between two people, and how
/// it is written.
struct Renegotiation {
    url: String,
    /// The description, in the dialect, whose sections and labels ours
    /// keeps: the caller's offer where we answered, our own first offer
    /// where we placed the call.
    shaped_as: String,
    media_leg_id: String,
}

/// From the other person's acceptance of a call we placed: the link an
/// offer of ours is posted to, and the media leg it names.
fn accepted_renegotiation(frame: &str) -> Option<(String, Option<String>)> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("acceptance") {
        return None;
    }
    let inner = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    let accepted = inner.get("callAcceptance")?;
    Some((
        accepted.pointer("/links/mediaRenegotiation")?.as_str()?.to_string(),
        accepted.pointer("/mediaContent/mediaLegId").and_then(|v| v.as_str()).map(String::from),
    ))
}

/// One link of the answer to our acceptance, by its name.
fn acknowledged_link(answer: &str, name: &str) -> Option<String> {
    let parsed: serde_json::Value = serde_json::from_str(answer).ok()?;
    Some(parsed.pointer("/callAcceptanceAcknowledgement/links")?.get(name)?.as_str()?.to_string())
}

/// The answer to an offer of ours, from the frame that brings it (a POST
/// to our `mediaAnswer` link): the SDP in the dialect, and where its
/// arrival is acknowledged.
fn media_answer_from_frame(frame: &str) -> Option<(String, Option<String>)> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("/call/mediaAnswer/") {
        return None;
    }
    let inner = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    let answer = inner.get("mediaAnswer")?;
    Some((
        answer.pointer("/mediaContent/blob")?.as_str()?.to_string(),
        answer.pointer("/links/mediaAcknowledgement").and_then(|v| v.as_str()).map(String::from),
    ))
}

/// Offer our video in a call between two people that we answered, as the
/// web client does when it turns its camera on or shares there (its one to
/// one call of 2026-12-09, as the one who answered): a `mediaNegotiation`
/// posted to the call's renegotiation link with the whole description (the
/// share's section sending, `ScreenSharer` among the modalities), the
/// answer asked for on our `mediaAnswer` link. A server's call has every
/// section from the start and is told by `updateMediaDescriptions`; here
/// the share's section is inactive until one side offers it. Nothing is
/// posted where the sections are already as wanted.
///
/// The same in a call we placed, whose link comes in the other person's
/// acceptance ([`accepted_renegotiation`]).
#[allow(clippy::too_many_arguments)]
async fn offer_video(
    trouter_base: &str,
    http: &reqwest::Client,
    skype_token: &mut String,
    tokens: &Arc<TokenManager>,
    chain_id: &str,
    from: &ParticipantFrom,
    to: &Renegotiation,
    call: &RustMedia,
    camera_on: bool,
    sharing: bool,
    request: u32,
) -> Result<()> {
    let Renegotiation { url, shaped_as, media_leg_id } = to;
    let Some(offer) = call.offer_video(camera_on, sharing).await? else { return Ok(()) };
    let shaped = call.on_the_wire(&sdp::to_teams_answer(&offer, shaped_as));
    log::info!("our offer, shaped:\n{shaped}");
    let base = trouter_base.trim_end_matches('/');
    let mut modalities = vec!["Audio"];
    if camera_on {
        modalities.push("Video");
    }
    if sharing {
        modalities.push("ScreenSharer");
    }
    let body = json!({"mediaNegotiation": {
        "callModalities": modalities,
        "sender": from,
        "links": {"mediaAnswer": format!("{base}/call/mediaAnswer/"), "rejection": format!("{base}/call/rejection/")},
        "mediaContent": {
            "blob": shaped,
            "contentType": "application/sdp-ngc-1.0",
            "requiredFeatures": "nonByPass",
            "clientLocation": "US",
            "negotiationTag": format!("{};v_{request}", from.participant_id),
            "applyChannelParameters": {"multiChannelParameter": {"mids": ["*"], "mediaParameter": "{\"sendSideBWSeed\":{\"seedValueBitsPerSec\":1500000}}"}},
            "mediaLegId": media_leg_id
        }
    }});
    let answer = post_calling_json(http, skype_token, tokens, chain_id, url, &body).await.context("the renegotiation POST")?;
    let status = answer.status();
    if !status.is_success() {
        let text = answer.text().await.unwrap_or_default();
        bail!("our offer was refused, {status}: {}", excerpt(&text, 300));
    }
    log::info!("our offer was posted ({status}); its answer comes on the mediaAnswer link");
    Ok(())
}

/// The media links in the answer to our acceptance of a call
/// (`callAcceptanceAcknowledgement.links`, as the web client's accept is
/// answered: its group call of 2026-12-01). A call we place or join is
/// told them in the other side's acceptance ([`extract_media_links`]); one
/// we answered had none, so a camera or a share turned on in it was never
/// told to the call, and nobody saw it (the harness's group ring,
/// 2026-12-04).
fn acknowledged_media_links(answer: &str) -> Option<MediaLinks> {
    let parsed: serde_json::Value = serde_json::from_str(answer).ok()?;
    let links = parsed.pointer("/callAcceptanceAcknowledgement/links")?;
    Some(MediaLinks {
        update_media_descriptions: links.get("updateMediaDescriptions")?.as_str()?.to_string(),
        apply_channel_parameters: links.get("applyChannelParameters")?.as_str()?.to_string(),
    })
}

/// What creating a conversation returned: its controller, the meeting
/// context (a meeting) and the broker subscription to keep alive.
struct Created {
    controller: String,
    meeting: Option<MeetingContext>,
    subscribe: Option<String>,
}

/// A call-level Trouter frame the loop acts on.
enum CallEvent {
    /// The other person's clients are ringing (`callProgress`).
    Ringing,
    /// The service ended the call (`callEnd`): declined, unanswered,
    /// hung up, or failed.
    Ended { code: i64, phrase: String },
}

/// The call event a frame carries, if any: the callback path names it.
fn call_event(frame: &str) -> Option<CallEvent> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    let url = outer.get("url").and_then(|u| u.as_str()).unwrap_or("");
    if url.contains("/call/progress/") {
        return Some(CallEvent::Ringing);
    }
    if !url.contains("/call/end/") {
        return None;
    }
    let inner = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    let end = inner.get("callEnd").unwrap_or(&inner);
    Some(CallEvent::Ended {
        code: end.get("code").and_then(|c| c.as_i64()).unwrap_or(0),
        phrase: end.get("phrase").and_then(|p| p.as_str()).unwrap_or("").to_string(),
    })
}

/// A call end as the surface says it (the service's codes, per the web
/// client's table).
fn end_reason(code: i64, phrase: &str) -> String {
    match code {
        10 => "Declined".into(),
        6 => "No answer".into(),
        28 => "Sent to voicemail".into(),
        2 => "They have no client that can take calls".into(),
        _ if phrase.is_empty() => format!("Ended (code {code})"),
        _ => phrase.trim_start_matches("CallEndReason").to_string(),
    }
}

/// A 32-hex-digit media leg id, as the web client mints.
fn media_leg_id() -> String {
    uuid::Uuid::new_v4().simple().to_string().to_uppercase()
}

async fn epconv(sig: &Signalling<'_>, flightproxy: &str, trouter_base: &str, target: &Target, invitation_offer: Option<&str>) -> Result<Created> {
    let Signalling { http, skype_token, chain_id, from, .. } = *sig;
    let base = trouter_base.trim_end_matches('/');
    let clink = |name: &str| format!("{base}/conversation/{name}/");
    let call_link = |name: &str| format!("{base}/call/{name}/");
    let mut body = json!({
        "conversationRequest": {
            "subject": null,
            "roster": {"type":"Delta","rosterUpdate": clink("rosterUpdate")},
            "properties": {
                "allowConversationWithoutHost": true,
                "enableGroupCallEventMessages": true,
                "enableGroupCallUpgradeMessage": false,
                "enableGroupCallMeetupGeneration": false
            },
            "links": {
                "conversationEnd": clink("conversationEnd"),
                "conversationUpdate": clink("conversationUpdate"),
                "localParticipantUpdate": clink("localParticipantUpdate"),
                "addParticipantSuccess": clink("addParticipantSuccess"),
                "addParticipantFailure": clink("addParticipantFailure"),
                "addModalitySuccess": clink("addModalitySuccess"),
                "addModalityFailure": clink("addModalityFailure"),
                "confirmUnmute": clink("confirmUnmute"),
                "receiveMessage": clink("receiveMessage")
            }
        },
        "participants": {"from": from, "to": []},
        "meetingPreferences": {"shouldResurrect": "resurrect"},
        "endpointCapabilities": 73463,
        "clientEndpointCapabilities": 63928042,
        "endpointMetadata": {"holographicCapabilities": 3},
        "endpointState": {
            "endpointStateSequenceNumber": 0,
            "endpointProperties": {
                "additionalEndpointProperties": {"infoShownInReportMode": "FullInformation"}
            }
        }
    });
    match target {
        Target::Meeting { code, passcode, url } => {
            body["meetingData"] = json!({"meetingCode": code, "passcode": passcode, "meetingUrl": url});
        }
        Target::Thread { id, organizer } => {
            // As the web client resolves a `meetup-join` link (captured
            // 2026-09-16): the thread, and the organizer and tenant its
            // context named. Without them a thread of another tenant is
            // looked up in ours, and the service makes a new meeting of it.
            body["groupChat"] = json!({"threadId": id, "messageId":"0"});
            if let Some(organizer) = organizer {
                body["meetingInfo"] = json!({"tenantId": organizer.tenant_id, "organizerId": organizer.organizer_id});
            }
        }
        Target::Mri(mri) => {
            // A direct call, as the web client places one (captured
            // 2026-09-17): the person to ring, and the invitation their
            // clients ring with, our media offer inside it. The acceptance
            // and the media answer come back on the call links.
            let offer = invitation_offer.context("a direct call needs its media offer before the conversation request")?;
            body["participants"]["to"] = json!([{"id": mri, "participantId": uuid::Uuid::new_v4().to_string()}]);
            body["clientEndpointCapabilities"] = json!(47150826);
            body["endpointState"]["endpointStateSequenceNumber"] = json!(1);
            body["groupContext"] = serde_json::Value::Null;
            body["groupChat"] = serde_json::Value::Null;
            body["meetingInfo"] = serde_json::Value::Null;
            body["meetingData"] = serde_json::Value::Null;
            body["callInvitation"] = json!({
                "callModalities": ["Audio"],
                "replaces": null,
                "transferor": null,
                "clientTransferContext": null,
                "customContext": null,
                "links": {
                    "progress": call_link("progress"),
                    "mediaAnswer": call_link("mediaAnswer"),
                    "acceptance": call_link("acceptance"),
                    "redirection": call_link("redirection"),
                    "end": call_link("end")
                },
                "clientContentForMediaController": {
                    "controlVideoStreaming": call_link("controlVideoStreaming"),
                    "csrcInfo": call_link("csrcInfo")
                },
                "pstnContent": {"emergencyCallCountry": "", "platformName": SKYPE_CLIENT, "publicApiCall": false},
                "emergencyContent": null,
                "mediaContent": {
                    "blob": offer,
                    "contentType": "application/sdp-ngc-1.0",
                    "requiredFeatures": "nonByPass",
                    "clientLocation": "US",
                    "applyChannelParameters": {
                        "multiChannelParameter": {
                            "mids": ["*"],
                            "mediaParameter": "{\"sendSideBWSeed\":{\"seedValueBitsPerSec\":600000}}"
                        }
                    },
                    "mediaLegId": media_leg_id()
                },
                "voicemailSettings": {},
                "locationContent": null,
                "networkContent": null,
                "areaContent": null
            });
            body["participantPropertyBag"] = json!({
                "aiVoiceConsent": {"value": {"aiVoiceConsentValue": "0"}, "sequenceNumber": 0}
            });
            if let Some(obj) = body.as_object_mut() {
                obj.remove("meetingPreferences");
            }
        }
        Target::Live { .. } => bail!("a running call is joined at its conversation URL, not through epconv"),
        Target::Incoming(_) => bail!("a call placed to us has its conversation already; it is attached to, not created"),
    }

    let resp = calling_headers(
        http.post(format!("{flightproxy}/api/v2/epconv"))
            .header("x-skypetoken", skype_token)
            .header("Origin", consts::ORIGIN),
        chain_id,
    )
    .json(&body)
    .send()
    .await
    .context("epconv POST")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("epconv returned {status}: {}", excerpt(&text, 500));
    }
    let parsed: serde_json::Value =
        serde_json::from_str(&text).context("parsing epconv response")?;
    let controller = parsed
        .get("conversationController")
        .and_then(|c| c.as_str())
        .map(|s| s.to_string())
        .context("epconv response had no conversationController")?;
    let meeting = MeetingContext::from_response(&parsed, None);
    let subscribe = parsed.pointer("/links/subscribe").and_then(|v| v.as_str()).map(String::from);
    Ok(Created { controller, meeting, subscribe })
}

/// Keep the broker subscription alive so events push to our Trouter.
async fn broker_subscribe_loop(
    http: reqwest::Client,
    skype_token: String,
    mut url: String,
    answer_tx: mpsc::UnboundedSender<String>,
) {
    for _ in 0..600 {
        let resp = match http
            .get(&url)
            .header("x-skypetoken", &skype_token)
            .header("Origin", consts::ORIGIN)
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) => return,
        };
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let outer: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        if let Some(msg) = outer.get("message").and_then(|m| m.as_str()) {
            if !msg.is_empty() {
                if let Some((_, inner)) = decode_event(msg) {
                    if let Some(blob) = find_sdp_blob(&inner) {
                        let _ = answer_tx.send(blob);
                    }
                }
            }
        }
        if let Some(next) = outer.get("nextSubscribeUrl").and_then(|v| v.as_str()) {
            url = next.to_string();
        }
        if !status.is_success() && status.as_u16() != 204 {
            return;
        }
    }
}

#[cfg(test)]
mod roster_tests {
    use super::{merge_roster, participants_from, publish_roster, watch, Subscriptions, CAMERA_SLOT};

    #[test]
    fn a_direct_camera_belongs_to_the_peer_without_a_source_subscription() {
        let parts = json!({
            "theo": { "state": "active" },
            "clara": { "state": "active" }
        });
        let mut roster = Default::default();
        let (tx, rx) = watch::channel(Vec::new());
        let direct = Subscriptions { direct_camera: Some("clara".into()), ..Default::default() };
        merge_roster(&mut roster, participants_from(parts.as_object().expect("participants"), "mine"), &tx, &direct);
        let slot = |id: &str| rx.borrow().iter().find(|p| p.id == id).expect("participant").video_slot;
        assert_eq!(slot("clara"), Some(CAMERA_SLOT));
        assert_eq!(slot("theo"), None);

        // Moving to a conference replaces the direct mapping with subscriptions.
        let mut conference = Subscriptions::default();
        publish_roster(&roster, &tx, &conference);
        assert_eq!(slot("clara"), None);
        conference.video.insert(3, ("clara".into(), 42));
        publish_roster(&roster, &tx, &conference);
        assert_eq!(slot("clara"), Some(3));
    }

    #[test]
    fn a_dialled_in_caller_is_named_by_number_and_teams_bots_are_not_shown() {
        let parts = serde_json::json!({
            "4:+18005550123": { "state": "active", "details": { "id": "4:+18005550123", "displayName": null, "participantType": "none" } },
            "4:+442071234567": { "state": "active", "details": { "displayName": null } },
            "28:bot": { "state": "active", "details": { "displayName": "Recorder", "hidden": true } },
            "28:recorder": { "state": "active", "details": { "displayName": null, "hidden": false },
                "endpoints": { "e1": { "endpointMetadata": { "__platform": { "ui": { "hidden": true } } } } } },
        });
        let parts = participants_from(parts.as_object().unwrap(), "mine");
        let by_id = |id: &str| parts.iter().find(|p| p.id == id).unwrap();
        assert_eq!(by_id("4:+18005550123").name, "+1 800-555-0123");
        assert_eq!(by_id("4:+442071234567").name, "+442071234567");
        assert!(by_id("4:+18005550123").active);
        assert!(!by_id("28:bot").active);
        assert!(!by_id("28:recorder").active);
    }
    use serde_json::json;

    fn roster(endpoints: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        json!({ "8:orgid:a": { "state": "active", "details": { "displayName": "A" }, "endpoints": endpoints } })
            .as_object()
            .unwrap()
            .clone()
    }

    #[test]
    fn muted_when_the_endpoint_state_says_so() {
        let parts = roster(json!({ "ep1": { "endpointState": { "state": { "isMuted": true } } } }));
        assert!(participants_from(&parts, "mine")[0].muted);
    }

    #[test]
    fn muted_when_the_server_muted_their_audio() {
        let parts = roster(json!({ "ep1": { "call": { "mediaStreams": [{ "label": "main-audio", "serverMuted": true }] } } }));
        assert!(participants_from(&parts, "mine")[0].muted);
    }

    #[test]
    fn open_when_nothing_says_otherwise_or_one_endpoint_is_open() {
        let parts = roster(json!({ "ep1": {} }));
        assert!(!participants_from(&parts, "mine")[0].muted);
        let parts = roster(json!({
            "ep1": { "endpointState": { "state": { "isMuted": true } } },
            "ep2": { "endpointState": { "state": { "isMuted": false } } }
        }));
        assert!(!participants_from(&parts, "mine")[0].muted);
    }

    #[test]
    fn our_own_endpoint_does_not_count() {
        let parts = roster(json!({ "mine": { "endpointState": { "state": { "isMuted": true } } } }));
        assert!(!participants_from(&parts, "mine")[0].muted);
    }
}

#[cfg(test)]
mod mute_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn session(muted: &Arc<AtomicBool>) -> LocalMic {
        LocalMic {
            muted: muted.clone(),
            speaking: Default::default(),
            level: Default::default(),
            remote_speaking: Default::default(),
            sharing: Default::default(),
            video: Default::default(),
        }
    }

    /// Nobody reads `_orders`, as the call's loop does not while it waits
    /// on a request (one was seen to take eleven seconds).
    #[test]
    fn the_mic_is_muted_while_the_calls_loop_is_busy() {
        let (_state, state) = watch::channel(CallState::Connected);
        let (_roster, roster) = watch::channel(Vec::new());
        let (_thread, thread) = watch::channel(None);
        let (control, _orders) = mpsc::unbounded_channel();
        let mic = Arc::new(MicSwitch::new(false));
        let handle = CallHandle { state, roster, thread, control, mic: mic.clone() };
        let first = Arc::new(AtomicBool::new(false));
        mic.publish(session(&first));

        handle.set_muted(true);
        assert!(first.load(Ordering::Relaxed), "the encode threads are told at once");

        // The call moves to another session, made before the mute.
        let second = Arc::new(AtomicBool::new(false));
        mic.publish(session(&second));
        assert!(second.load(Ordering::Relaxed), "a session taking over starts muted");

        handle.set_muted(false);
        assert!(!second.load(Ordering::Relaxed));
        handle.leave();
        assert!(second.load(Ordering::Relaxed), "nothing is sent once the user has left");
        assert!(mic.left(), "nor is a camera still in the queue turned on");
    }
}

#[cfg(test)]
mod video_control_tests {
    use super::{endpoint_state, negotiation_from_frame, parse_incoming, video_controls_from_frame, Entered, VideoControl};
    use crate::call::video_caps::VideoCaps;

    /// The answer to our acceptance of a group call's ring says where its
    /// video is signalled (the web client's accept, 2026-12-01); a one to
    /// one call's says nothing of it.
    #[test]
    fn an_acceptances_answer_gives_the_media_links() {
        let answer = r#"{"callAcceptanceAcknowledgement":{"links":{"applyChannelParameters":"https://x/cc/v1/mcProxy/a/959/","updateMediaDescriptions":"https://x/cc/v1/active/a/959/a"}}}"#;
        let links = super::acknowledged_media_links(answer).expect("the links");
        assert_eq!(links.apply_channel_parameters, "https://x/cc/v1/mcProxy/a/959/");
        assert_eq!(links.update_media_descriptions, "https://x/cc/v1/active/a/959/a");
        for none in ["", "{}", r#"{"callAcceptanceAcknowledgement":{"links":{"updateMediaDescriptions":"https://x/a"}}}"#] {
            assert!(super::acknowledged_media_links(none).is_none(), "{none}");
        }
        assert_eq!(super::acknowledged_link(answer, "updateMediaDescriptions").as_deref(), Some("https://x/cc/v1/active/a/959/a"));
        assert_eq!(super::acknowledged_link(answer, "mediaRenegotiation"), None);
        // The answer to an offer of ours, on our mediaAnswer link.
        let body = serde_json::json!({"mediaAnswer": {"mediaContent": {"blob": "v=0\r\n"}, "links": {"mediaAcknowledgement": "https://x/ack"}}}).to_string();
        let frame = format!("3:::{}", serde_json::json!({"url": "/v4/f/a/callAgent/b/x/call/mediaAnswer/", "body": body}));
        assert_eq!(super::media_answer_from_frame(&frame), Some(("v=0\r\n".to_string(), Some("https://x/ack".to_string()))));
        let other = format!("3:::{}", serde_json::json!({"url": "/v4/f/a/callAgent/b/x/call/mediaRenegotiation/", "body": body}));
        assert_eq!(super::media_answer_from_frame(&other), None);
        // The other person's acceptance of a call we placed.
        let body = serde_json::json!({"callAcceptance": {"links": {"mediaRenegotiation": "https://x/renegotiate"}, "mediaContent": {"mediaLegId": "AF27"}}}).to_string();
        let frame = format!("3:::{}", serde_json::json!({"url": "/v4/f/a/callAgent/b/x/call/acceptance/", "body": body}));
        assert_eq!(super::accepted_renegotiation(&frame), Some(("https://x/renegotiate".to_string(), Some("AF27".to_string()))));
        assert_eq!(super::accepted_renegotiation(&other), None);
        // A slot's mid among a session's, and the slot's own number past them.
        let mids: Vec<String> = ["2", "5", "6", "3"].iter().map(|m| m.to_string()).collect();
        assert_eq!((super::wire_mid(&mids, 1), super::wire_mid(&mids, 4), super::wire_mid(&mids, 7)), ("2".to_string(), "3".to_string(), "7".to_string()));
    }

    #[test]
    fn the_sfus_video_control_carries_what_the_viewers_can_take() {
        let body = serde_json::json!({"controlVideoStreaming": {"sequenceNumber": 1, "controlInfo": [
            {"control": 0, "sourceId": 202, "fmtParams": "KeyFrame=1;max-br=208;max-fps=1500.000000;max-fs=240;max-mbps=3600"},
            {"control": 1, "sourceId": 203, "fmtParamsList": ["max-fs=920;max-fps=3000;max-br=700"]},
            {"control": 0, "sourceId": 204}
        ]}});
        let outer = serde_json::json!({"url": "https://x/call/controlVideoStreaming/", "body": body.to_string()});
        let frame = format!("3:::{outer}");
        let controls = video_controls_from_frame(&frame).expect("a control notification");
        assert_eq!(controls.len(), 3);
        assert_eq!(controls[0], VideoControl { control: 0, source_id: 202, caps: Some(VideoCaps { max_fs: 240, max_fps: 1500, max_br_kbps: 208 }) });
        assert_eq!(controls[1], VideoControl { control: 1, source_id: 203, caps: Some(VideoCaps { max_fs: 920, max_fps: 3000, max_br_kbps: 700 }) });
        assert_eq!(controls[2], VideoControl { control: 0, source_id: 204, caps: None });
        let other = format!("3:::{}", serde_json::json!({"url": "https://x/call/rosterUpdate/", "body": "{}"}));
        assert!(video_controls_from_frame(&other).is_none());
    }

    #[test]
    fn an_incoming_call_push_is_parsed() {
        use base64::Engine as _;
        let payload = serde_json::json!({
            "callNotification": {
                "from": {"id": "8:orgid:e9250b8c", "displayName": "Ask", "endpointId": "6a7f", "participantId": "2c52"},
                "to": {"id": "8:orgid:2d40", "displayName": "Augie Luebbers", "participantId": "fdcd"},
                "links": {"attach": "https://x/cc/v1/forked/68a3/27/i1/1351/attach?i=1", "progress": "https://x/progress", "reject": "https://x/reject"},
                "mediaContent": {"contentType": "application/sdp-ngc-1.0", "blob": "v=0\r\nm=audio 1 RTP/SAVP 111\r\n", "mediaLegId": "38DB"}
            },
            "conversationInvitation": {"conversationController": "https://x/conv/4yL1?i=1", "isMultiParty": false},
            "debugContent": {"callId": "a0ec", "participantId": "fdcd"}
        });
        let gp = base64::engine::general_purpose::STANDARD.encode(payload.to_string());
        let body = serde_json::json!({"evt": 107, "gp": gp}).to_string();
        let frame = format!("3:::{}", serde_json::json!({"url": "/v4/f/MpHk/", "method": "POST", "body": body}));
        let call = parse_incoming(&frame).expect("an evt 107 push is an incoming call");
        assert_eq!(call.caller_mri, "8:orgid:e9250b8c");
        assert_eq!(call.caller_name, "Ask");
        assert_eq!(call.my_participant_id, "fdcd");
        assert_eq!(call.attach_url, "https://x/cc/v1/forked/68a3/27/i1/1351/attach?i=1");
        assert_eq!(call.conversation_url, "https://x/conv/4yL1?i=1");
        assert!(call.offer.starts_with("v=0"));
        assert_eq!(call.media_leg_id, "38DB");
        assert_eq!(call.call_id, "a0ec");
        assert!(!call.is_multi_party && call.group_thread.is_none());
        let mut group = payload;
        group["groupChat"] = serde_json::json!({"threadId": "19:group@thread.v2"});
        let gp = base64::engine::general_purpose::STANDARD.encode(group.to_string());
        let body = serde_json::json!({"evt": 109, "gp": gp}).to_string();
        let frame = format!("3:::{}", serde_json::json!({"body": body}));
        let call = parse_incoming(&frame).expect("a group ring");
        assert!(call.is_multi_party);
        assert_eq!(super::Target::Incoming(Box::new(call)).thread_id().as_deref(), Some("19:group@thread.v2"));
        let other = format!("3:::{}", serde_json::json!({"url": "/v4/f/MpHk/callAgent/x/y/call/end/", "body": "{\"callEnd\":{}}"}));
        assert!(parse_incoming(&other).is_none());
    }

    #[test]
    fn a_joined_calls_state_takes_it_out_of_preheat_and_an_answered_calls_never_names_it() {
        // A join goes in preheated; its state is the web client's first
        // after a join, without which the meeting sends and takes no media.
        let joined = endpoint_state(1, Some(true), Entered::Preheated);
        assert_eq!(joined, serde_json::json!({"endpointStateSequenceNumber": 1, "endpointProperties": {"preheatProperties": 0}, "state": {"isMuted": true}}));
        // A call between two people refuses a state that names it.
        let answered = endpoint_state(2, None, Entered::Answering);
        assert!(answered["endpointProperties"].get("preheatProperties").is_none());
        assert_eq!(answered["endpointProperties"]["additionalEndpointProperties"]["infoShownInReportMode"], "FullInformation");
        assert!(answered.get("state").is_none());
    }

    #[test]
    fn a_mid_call_offer_is_recognised_on_the_renegotiation_link() {
        let body = serde_json::json!({"mediaNegotiation": {
            "links": {"mediaAnswer": "https://x/cc/v1/negotiations/13ec/13/t/2548/answer?i=1", "rejection": "https://x/reject"},
            "callModalities": ["Audio", "ScreenViewer"],
            "mediaContent": {"blob": "v=0\r\nm=audio 1 RTP/SAVP 102\r\n", "contentType": "application/sdp-ngc-1.0", "mediaLegId": "AB12"}
        }}).to_string();
        let frame = format!("3:::{}", serde_json::json!({"url": "/v4/f/MpHk/callAgent/9513/2aab/call/mediaRenegotiation/", "body": body}));
        let n = negotiation_from_frame(&frame).expect("a mediaNegotiation on our link");
        assert_eq!(n.answer_url, "https://x/cc/v1/negotiations/13ec/13/t/2548/answer?i=1");
        assert!(n.offer.starts_with("v=0"));
        assert_eq!(n.modalities, vec!["Audio".to_string(), "ScreenViewer".to_string()]);
        assert_eq!(n.media_leg_id.as_deref(), Some("AB12"));
        let other = format!("3:::{}", serde_json::json!({"url": "/v4/f/MpHk/callAgent/9513/9e83/conversation/rosterUpdate/", "body": "{}"}));
        assert!(negotiation_from_frame(&other).is_none());
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn a_refused_join_is_a_failure() {
        let answer = |status: u16| reqwest::Response::from(tokio_tungstenite::tungstenite::http::Response::builder().status(status).body("{}").expect("an answer"));
        assert!(joined(answer(201)).await.is_ok());
        assert!(joined(answer(202)).await.is_ok(), "a lobby's wait");
        assert!(joined(answer(504)).await.is_ok(), "its acceptance may still come");
        let refused = joined(answer(403)).await.expect_err("refused");
        assert_eq!(refused.to_string(), "Teams refused the join (403 Forbidden), so you are not in the meeting.");
        let blames = |status: u16| may_blame_offer(reqwest::StatusCode::from_u16(status).expect("a status"));
        assert!(blames(400) && blames(410), "the next join offers less");
        assert!(!blames(401) && !blames(403) && !blames(404));
    }

    #[test]
    fn a_session_that_takes_over_has_what_was_chosen_during_the_call() {
        use crate::call::background::Background;
        let mut carried = Carried { media: MediaOptions::default(), camera: Some((CameraSource::Device(0), Background::Off)) };
        carried.choose_background(&Background::Blur);
        carried.choose_devices(&Some("headset".into()), &None);
        assert!(matches!(carried.camera, Some((CameraSource::Device(0), Background::Blur))), "the room stays hidden");
        assert_eq!(carried.media.mic_device.as_deref(), Some("headset"));
        carried.camera = None;
        carried.choose_background(&Background::Blur);
        assert!(carried.camera.is_none(), "a camera that is off stays off");
    }

    #[tokio::test]
    async fn a_joined_meetings_state_is_sent_until_it_is_taken() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let url = format!("http://{}/state", listener.local_addr().expect("its address"));
        let from = ParticipantFrom { id: "8:orgid:fx-me".into(), display_name: "Theo Hartley".into(), endpoint_id: "e".into(), participant_id: "p".into(), language_id: "en-us".into() };
        let notes = endpoint_notes(reqwest::Client::new(), "fx".into(), "c".into(), from, url.clone(), url, Entered::Preheated);
        notes.send(EndpointNote::State { seq: 1, muted: Some(false) }).expect("queued");
        for answer in ["503 Service Unavailable", "200 OK"] {
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.expect("sent").expect("a connection");
            let mut request = Vec::new();
            while !String::from_utf8_lossy(&request).contains("preheatProperties\":0") {
                assert!(stream.read_buf(&mut request).await.expect("read") > 0, "the state takes us out of preheat");
            }
            stream.write_all(format!("HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.expect("answered");
        }
        assert!(tokio::time::timeout(Duration::from_secs(4), listener.accept()).await.is_err(), "taken once is enough");

        // Refused as the user leaves: a call that is over says no more.
        notes.send(EndpointNote::State { seq: 2, muted: Some(false) }).expect("queued");
        let (stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.expect("sent").expect("a connection");
        drop((notes, stream));
        assert!(tokio::time::timeout(Duration::from_secs(4), listener.accept()).await.is_err(), "sent after leaving");
    }

    #[tokio::test]
    async fn a_call_that_is_over_stops_listening() {
        let (all, _) = broadcast::channel(8);
        let mut frames = frames_for(&all, "ours");
        all.send("to theirs".into()).expect("heard");
        all.send("to ours".into()).expect("heard");
        assert_eq!(frames.recv().await.as_deref(), Some("to ours"));
        drop(frames);
        for _ in 0..100 {
            tokio::task::yield_now().await;
        }
        assert_eq!(all.receiver_count(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_calling_handshake_nobody_answers_is_given_up() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let session = crate::auth::Session { refresh_token: "rt".into(), tenant_id: "fx-tenant".into(), user_id: "fx-me".into(), display_name: None, email: None, org_name: None };
        let tokens = Arc::new(TokenManager::fixed(session, "fx-token"));
        let identity = TrouterIdentity { epid: "e".into(), cor_id: "c".into(), con_num: "1_0".into() };
        let resume = CallingResume { reconnect_url: format!("ws://{}", listener.local_addr().expect("its address")), ccid: "c".into(), connectparams: None, surl: "s".into() };
        let opened = tokio::time::timeout(Duration::from_secs(600), open_calling_socket(&tokens, &identity, Some(&resume))).await;
        let err = opened.expect("an answer within ten minutes").err().expect("timeout error");
        assert!(format!("{err:#}").contains("unanswered"), "{err:#}");
    }

    #[tokio::test]
    async fn a_calling_socket_nobody_uses_is_closed() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let url = format!("ws://{}", listener.local_addr().expect("its address"));
        let (ours, theirs) = tokio::join!(tokio_tungstenite::connect_async(url), async {
            tokio_tungstenite::accept_async(listener.accept().await.expect("a connection").0).await
        });
        let ((mut ws, _), _theirs) = (ours.expect("connected"), theirs.expect("accepted"));
        let (frames, _) = broadcast::channel(8);
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        tokio::time::pause();
        // In use, it is pinged (and nobody answers here).
        let session = alive.clone();
        assert!(relay_calling_socket(&mut ws, &frames, &alive).await.starts_with("ping unanswered"));
        drop(session);
        let call = frames.subscribe();
        assert!(relay_calling_socket(&mut ws, &frames, &alive).await.starts_with("ping unanswered"), "a call still listens");
        drop(call);
        assert_eq!(relay_calling_socket(&mut ws, &frames, &alive).await, "nothing uses it any more");
    }
}
