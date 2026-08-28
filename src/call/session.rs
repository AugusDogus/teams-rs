//! A live native call, driven end-to-end and exposed as a UI-friendly handle.
//!
//! [`join_call`] spawns the whole reverse-engineered flow (authz → Trouter →
//! registrar → epconv → media offer → join → answer → acknowledge → endpoint
//! state) on the current tokio runtime and returns a [`CallHandle`]. The handle
//! carries `watch` channels for call state and roster, plus mute/leave controls,
//! so a UI can render the call without knowing any of the signaling. The
//! `call-probe` binary is a thin CLI over this module.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

use crate::auth::TokenManager;
use crate::call::media::{CameraSource, MediaOptions, RustMedia, VideoState, CAMERA_SLOT, SHARE_SLOT, VIDEO_SLOTS};
use crate::call::warm::CallingSession;
use crate::call::join::{
    GroupChat, JoinRequest, MediaDescription, MeetingContext, MeetingData, MeetingInfo,
    ParticipantFrom,
};
use crate::call::{sdp, JoinParams};
use crate::consts;

/// The `x-microsoft-skype-client` UA Teams' calling plane expects.
const SKYPE_CLIENT: &str = "SkypeSpaces/1415/26080200616/os=linux; osVer=undefined; deviceType=computer; browser=edgeChromium; browserVer=151.0.0.0/TsCallingVersion=2026.29.01.9";

/// High-level state of a call, surfaced to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallState {
    /// Signaling in progress (joining, negotiating media).
    Connecting,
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
    /// A raw meeting thread id (`19:meeting_…@thread.v2`).
    Thread(String),
    /// A user MRI for a 1:1 call (`8:orgid:<guid>`).
    Mri(String),
}

impl Target {
    /// Parse a meeting link, thread id, or MRI.
    pub fn parse(arg: &str) -> Result<Self> {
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
            Ok(Target::Thread(arg.to_string()))
        } else if arg.starts_with("8:") {
            Ok(Target::Mri(arg.to_string()))
        } else {
            bail!("unrecognized target: {arg} (expected a /meet/ link, 19: thread, or 8: mri)")
        }
    }

    fn thread_id(&self) -> Option<String> {
        match self {
            Target::Thread(t) => Some(t.clone()),
            _ => None,
        }
    }
}

enum CallControl {
    SetMuted(bool),
    /// Turn the camera on (from a source) or off.
    SetCamera(Option<CameraSource>),
    /// Start or stop sharing the screen.
    SetScreenShare(bool),
    Leave,
}

/// A live call. Dropping it leaves the call.
pub struct CallHandle {
    state: watch::Receiver<CallState>,
    roster: watch::Receiver<Vec<CallParticipant>>,
    control: mpsc::UnboundedSender<CallControl>,
    /// Local mic activity, published by the media plane once it's up.
    local: Arc<std::sync::Mutex<Option<LocalMic>>>,
}

/// Snapshot handles for the local mic (shared atomics from the media plane).
struct LocalMic {
    speaking: Arc<std::sync::atomic::AtomicBool>,
    level: Arc<std::sync::atomic::AtomicU32>,
    remote_speaking: Arc<std::sync::atomic::AtomicBool>,
    sharing: Arc<std::sync::atomic::AtomicBool>,
    video: Arc<std::sync::Mutex<VideoState>>,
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

    /// Whether our mic currently hears speech (RNNoise VAD, gated by mute).
    pub fn is_speaking(&self) -> bool {
        self.local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| m.speaking.load(std::sync::atomic::Ordering::Relaxed)))
            .unwrap_or(false)
    }

    /// Whether audio is currently arriving from the meeting (someone else is
    /// talking). One flag for the whole mix: the SFU doesn't tell us who.
    pub fn remote_speaking(&self) -> bool {
        self.local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| m.remote_speaking.load(std::sync::atomic::Ordering::Relaxed)))
            .unwrap_or(false)
    }

    /// Whether a screen share is actually running (false again once the
    /// capture ends, including when the source picker was cancelled).
    pub fn is_sharing(&self) -> bool {
        self.local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| m.sharing.load(std::sync::atomic::Ordering::Relaxed)))
            .unwrap_or(false)
    }

    /// Local mic level 0.0..1.0 for a meter.
    pub fn mic_level(&self) -> f32 {
        self.local
            .lock()
            .ok()
            .and_then(|l| l.as_ref().map(|m| f32::from_bits(m.level.load(std::sync::atomic::Ordering::Relaxed))))
            .unwrap_or(0.0)
    }

    /// Latest video frames by slot: `LOCAL_PREVIEW` (0) for our camera, Teams
    /// video mids 1..=5 for remote streams.
    pub fn video_frames(&self) -> Vec<(usize, crate::call::media::VideoFrame)> {
        self.local
            .lock()
            .ok()
            .and_then(|l| {
                l.as_ref().and_then(|m| {
                    m.video
                        .lock()
                        .ok()
                        .map(|v| v.frames.iter().map(|(k, f)| (*k, f.clone())).collect())
                })
            })
            .unwrap_or_default()
    }

    /// Start sending the camera from `source` or stop it (`None`).
    pub fn set_camera(&self, source: Option<CameraSource>) {
        let _ = self.control.send(CallControl::SetCamera(source));
    }

    /// Start (opens the desktop's source picker) or stop sharing the screen.
    pub fn set_screen_share(&self, on: bool) {
        let _ = self.control.send(CallControl::SetScreenShare(on));
    }

    /// Mute or unmute the local mic (updates our endpoint state).
    pub fn set_muted(&self, muted: bool) {
        let _ = self.control.send(CallControl::SetMuted(muted));
    }

    /// Leave the call (sends a proper `/leave` so we don't linger as a ghost).
    pub fn leave(&self) {
        let _ = self.control.send(CallControl::Leave);
    }

    /// Leave and wait until the `/leave` has actually been sent (state reaches
    /// `Ended`/`Failed`). Use this on app shutdown so the process doesn't exit
    /// before the request goes out, which would leave a ghost participant.
    pub async fn leave_and_wait(&self) {
        let _ = self.control.send(CallControl::Leave);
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
        let _ = self.control.send(CallControl::Leave);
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
    let (ctl_tx, ctl_rx) = mpsc::unbounded_channel();
    let local: Arc<std::sync::Mutex<Option<LocalMic>>> = Arc::new(std::sync::Mutex::new(None));
    let state_for_err = state_tx.clone();
    let local2 = local.clone();
    rt.spawn(async move {
        if let Err(e) = run_call(
            tokens, my_id, my_name, target, media, state_tx, roster_tx, ctl_rx, local2, warm,
        )
        .await
        {
            log::warn!("call failed: {e:#}");
            let _ = state_for_err.send(CallState::Failed(e.to_string()));
        }
    });
    CallHandle {
        state: state_rx,
        roster: roster_rx,
        control: ctl_tx,
        local,
    }
}

/// The full call flow. Returns when the call ends (leave, meeting end, or error).
#[allow(clippy::too_many_arguments)]
async fn run_call(
    tokens: Arc<TokenManager>,
    my_id: String,
    my_name: String,
    target: Target,
    media: MediaOptions,
    state_tx: watch::Sender<CallState>,
    roster_tx: watch::Sender<Vec<CallParticipant>>,
    mut control: mpsc::UnboundedReceiver<CallControl>,
    local: Arc<std::sync::Mutex<Option<LocalMic>>>,
    warm: Option<Arc<CallingSession>>,
) -> Result<()> {
    let started = std::time::Instant::now();
    let http = reqwest::Client::new();

    // Build the media offer in parallel with all the signaling setup below — it
    // takes ~0.5s (settle + ICE gather) and depends on nothing else, so it should
    // overlap the auth/trouter/register/epconv round-trips rather than follow them.
    let start_muted = media.muted;
    let offer_task = tokio::task::spawn_blocking(move || {
        let call = RustMedia::new(media)?;
        let offer = call.create_offer()?;
        anyhow::Ok((call, offer))
    });

    // 1+2+3. Skype token, calling Trouter, and registration come from the warm
    // session (kept alive across calls); without one, build them now.
    let warm = match warm {
        Some(w) => w,
        None => CallingSession::new(),
    };
    let warm = warm.get(&tokens).await?;
    let auth = warm.auth.clone();
    let surl = warm.surl.clone();
    let controller_region = warm.controller_region.clone();
    log::debug!("warm session ready {:.1}s", started.elapsed().as_secs_f32());

    // Frames for *this* call: the Trouter broadcast filtered by our callAgent
    // guid (other calls, past or concurrent, use different guids).
    let agent = uuid::Uuid::new_v4().to_string();
    let (frames_tx, mut frames_rx) = mpsc::unbounded_channel::<String>();
    {
        let mut sub = warm.frames.subscribe();
        let agent = agent.clone();
        tokio::spawn(async move {
            loop {
                match sub.recv().await {
                    Ok(f) => {
                        if f.contains(&agent) && frames_tx.send(f).is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
    }
    let (answer_tx, mut answer_rx) = mpsc::unbounded_channel::<String>();

    // 4. Mint identifiers and resolve the conversation (epconv).
    let trouter_base = format!("{}/callAgent/{}/x", surl.trim_end_matches('/'), agent);
    let chain_id = uuid::Uuid::new_v4().to_string();
    let from = ParticipantFrom {
        id: format!("8:orgid:{my_id}"),
        display_name: my_name,
        endpoint_id: uuid::Uuid::new_v4().to_string(),
        participant_id: uuid::Uuid::new_v4().to_string(),
        language_id: "en-us".into(),
    };
    let flightproxy = format!("https://api-{controller_region}.flightproxy.teams.microsoft.com");
    let (controller, meeting) =
        epconv(&http, &auth.skype_token, &flightproxy, &from, &trouter_base, &target, &chain_id)
            .await
            .context("epconv")?;
    log::debug!("epconv {:.1}s", started.elapsed().as_secs_f32());

    // 6. Collect the media offer built in parallel above, shaped for Teams.
    log::debug!("signaling ready in {:.1}s", started.elapsed().as_secs_f32());
    let (call, raw_offer) = offer_task.await.context("media offer task")??;
    if let Ok(mut l) = local.lock() {
        *l = Some(LocalMic {
            speaking: call.speaking_flag(),
            level: call.level_word(),
            remote_speaking: call.remote_speaking_flag(),
            sharing: call.sharing_flag(),
            video: call.video_state(),
        });
    }
    let shaped = sdp::to_teams_offer(&raw_offer);
    log::debug!("raw offer:\n{raw_offer}");
    log::debug!("shaped offer:\n{shaped}");
    log::debug!("offer ready in {:.1}s", started.elapsed().as_secs_f32());

    let group_chat = target
        .thread_id()
        .map(|thread_id| GroupChat { thread_id, message_id: "0".into() });
    let join = JoinRequest::new(JoinParams {
        sdp_offer: shaped,
        media: (1..=VIDEO_SLOTS)
            .map(|i| MediaDescription { mid: i.to_string(), direction: "recvonly".into() })
            .collect(),
        modalities: vec!["Audio".into(), "ScreenViewer".into()],
        from: from.clone(),
        trouter_base: trouter_base.clone(),
        group_chat,
        meeting,
    });

    // Join POST.
    let resp = calling_headers(
        http.post(&controller)
            .header("x-skypetoken", &auth.skype_token)
            .header("Origin", consts::ORIGIN),
        &chain_id,
    )
    .json(&join)
    .send()
    .await
    .context("join POST")?;
    let body = resp.text().await.unwrap_or_default();
    let mut roster: std::collections::BTreeMap<String, CallParticipant> = Default::default();
    if let Some(parts) = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|j| j.pointer("/roster/participants")?.as_object().cloned())
    {
        merge_roster(&mut roster, participants_from(&parts), &roster_tx);
    }

    // Activate event delivery (broker long-poll pushes roster/answer to Trouter).
    if let Some(sub) = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|j| j.pointer("/links/subscribe").and_then(|v| v.as_str()).map(String::from))
    {
        let http2 = http.clone();
        let token = auth.skype_token.clone();
        let answer_tx2 = answer_tx.clone();
        tokio::spawn(async move { broker_subscribe_loop(http2, token, sub, answer_tx2).await });
    }

    // Register our endpoint with the conversation so the roster keeps us active.
    let ep_url = |action: &str| match controller.split_once('?') {
        Some((base, q)) => format!("{base}/{action}?{q}"),
        None => format!("{controller}/{action}"),
    };
    update_endpoint_state(&http, &ep_url("updateEndpointState"), &auth.skype_token, &chain_id, &from, 1, Some(start_muted))
        .await;
    let _ = calling_headers(
        http.put(ep_url("updateEndpointMetadata"))
            .header("x-skypetoken", &auth.skype_token)
            .header("Origin", consts::ORIGIN),
        &chain_id,
    )
    .json(&json!({"participants": {"from": from}, "endpointMetadata": {"holographicCapabilities": 3}}))
    .send()
    .await;

    // 7. Drive the call: feed the answer, acknowledge, track roster, watch ICE,
    //    and honor mute/leave until the call ends.
    let mut answered = false;
    let mut acked = false;
    let mut connected = false;
    // From the acceptance: where to POST updateMediaDescriptions and
    // applyChannelParameters (the video signaling).
    let mut media_links: Option<MediaLinks> = None;
    let mut md_request_id: u32 = 1;
    let mut camera_on = false;
    // We told Teams the share slot is live; retracted when capture ends.
    let mut share_signaled = false;
    let mut state_seq = 1i64;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        let answer = tokio::select! {
            a = answer_rx.recv() => a,
            f = frames_rx.recv() => match f {
                Some(frame) => {
                    log_frame(&frame);
                    if let Some(parts) = roster_from_frame(&frame) {
                        merge_roster(&mut roster, parts, &roster_tx);
                    }
                    if media_links.is_none() {
                        media_links = extract_media_links(&frame);
                    }
                    if !acked {
                        if let Some(url) = extract_ack_url(&frame) {
                            acked = true;
                            let http = http.clone();
                            let token = auth.skype_token.clone();
                            let chain = chain_id.clone();
                            let payload = ack_body(&trouter_base);
                            tokio::spawn(async move {
                                let _ = calling_headers(
                                    http.post(&url).header("x-skypetoken", token).header("Origin", consts::ORIGIN),
                                    &chain,
                                ).json(&payload).send().await;
                            });
                        }
                    }
                    extract_answer_sdp(&frame)
                }
                None => None,
            },
            ctl = control.recv() => {
                match ctl {
                    Some(CallControl::Leave) | None => {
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
                        })).send().await;
                        let _ = state_tx.send(CallState::Ended);
                        return Ok(());
                    }
                    Some(CallControl::SetMuted(muted)) => {
                        // Both halves: stop the audio at the pipeline, and tell
                        // the roster (mute icon) via endpoint state.
                        call.set_muted(muted);
                        state_seq += 1;
                        update_endpoint_state(&http, &ep_url("updateEndpointState"), &auth.skype_token, &chain_id, &from, state_seq, Some(muted)).await;
                        None
                    }
                    Some(CallControl::SetCamera(device)) => {
                        // Media first (so frames flow as soon as the SFU opens
                        // the channel), then the same signaling the web client
                        // does: declare our camera slot sendrecv and cap the
                        // send capabilities.
                        call.set_camera(device.is_some(), device.clone().unwrap_or(CameraSource::Device(0)));
                        camera_on = device.is_some();
                        md_request_id += 1;
                        signal_video_state(&http, &auth.skype_token, &chain_id, &from, media_links.as_ref(), camera_on, call.is_sharing(), md_request_id).await;
                        None
                    }
                    Some(CallControl::SetScreenShare(on)) => {
                        call.set_screen_share(on);
                        share_signaled = on;
                        md_request_id += 1;
                        signal_video_state(&http, &auth.skype_token, &chain_id, &from, media_links.as_ref(), camera_on, on, md_request_id).await;
                        None
                    }
                }
            }
            _ = tick.tick() => {
                if answered && !connected && call.is_connected() {
                    connected = true;
                    log::info!("call connected in {:.1}s", started.elapsed().as_secs_f32());
                    let _ = state_tx.send(CallState::Connected);
                }
                if share_signaled && !call.is_sharing() {
                    // Capture ended on its own (picker cancelled, source
                    // closed): tell Teams the share slot is idle again.
                    share_signaled = false;
                    md_request_id += 1;
                    signal_video_state(&http, &auth.skype_token, &chain_id, &from, media_links.as_ref(), camera_on, false, md_request_id).await;
                }
                None
            }
        };

        if let (false, Some(answer)) = (answered, answer) {
            let webrtc_answer = sdp::from_teams_answer(&raw_offer, &answer);
            log::debug!("teams answer:\n{answer}");
            log::debug!("templated answer:\n{webrtc_answer}");
            match call.set_answer(&webrtc_answer) {
                Ok(()) => answered = true,
                Err(e) => log::warn!("set_answer failed: {e:#}"),
            }
        }
    }
}

/// POST `updateEndpointState`, optionally carrying a mute state.
async fn update_endpoint_state(
    http: &reqwest::Client,
    url: &str,
    skype_token: &str,
    chain_id: &str,
    from: &ParticipantFrom,
    seq: i64,
    muted: Option<bool>,
) {
    let mut endpoint_state = json!({
        "endpointStateSequenceNumber": seq,
        "endpointProperties": {"preheatProperties": 0}
    });
    if let Some(m) = muted {
        endpoint_state["state"] = json!({"isMuted": m});
    }
    let _ = calling_headers(
        http.post(url).header("x-skypetoken", skype_token).header("Origin", consts::ORIGIN),
        chain_id,
    )
    .json(&json!({"from": from, "endpointState": endpoint_state}))
    .send()
    .await;
}

/// Attach the calling-plane correlation + client headers every request carries.
fn calling_headers(rb: reqwest::RequestBuilder, chain_id: &str) -> reqwest::RequestBuilder {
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
    let tail = url.rsplit('/').filter(|s| !s.is_empty()).next().unwrap_or(url);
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
fn participants_from(parts: &serde_json::Map<String, serde_json::Value>) -> Vec<CallParticipant> {
    parts
        .iter()
        .map(|(id, p)| CallParticipant {
            id: id.clone(),
            name: p
                .pointer("/details/displayName")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string(),
            active: p.get("state").and_then(|s| s.as_str()) == Some("active"),
        })
        .collect()
}

/// Participants mentioned by a `rosterUpdate` frame. Teams sends the full
/// roster once (in the join response) and only *deltas* afterwards, so this
/// must be merged into the known roster, not substituted for it.
fn roster_from_frame(frame: &str) -> Option<Vec<CallParticipant>> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("rosterUpdate") {
        return None;
    }
    let body = decode_event(outer.get("body")?.as_str()?).map(|(_, v)| v)?;
    Some(participants_from(body.pointer("/participants")?.as_object()?))
}

/// Apply participants (full or delta) to the roster map and publish it.
fn merge_roster(
    roster: &mut std::collections::BTreeMap<String, CallParticipant>,
    parts: Vec<CallParticipant>,
    roster_tx: &watch::Sender<Vec<CallParticipant>>,
) {
    for p in parts {
        roster.insert(p.id.clone(), p);
    }
    let _ = roster_tx.send(roster.values().cloned().collect());
}

/// Tell the media controller which of our video channels are sending
/// (updateMediaDescriptions) and cap what we send (applyChannelParameters),
/// mirroring the web client.
#[allow(clippy::too_many_arguments)]
async fn signal_video_state(
    http: &reqwest::Client,
    skype_token: &str,
    chain_id: &str,
    from: &ParticipantFrom,
    links: Option<&MediaLinks>,
    camera_on: bool,
    sharing: bool,
    request_id: u32,
) {
    let Some(links) = links else {
        log::warn!("video toggled before the call was accepted; no media links yet");
        return;
    };
    let descriptions: Vec<serde_json::Value> = (1..=VIDEO_SLOTS)
        .map(|i| {
            if i == CAMERA_SLOT && camera_on {
                json!({"mid": i.to_string(), "direction": "sendrecv", "label": "main-video"})
            } else if i == SHARE_SLOT && sharing {
                json!({"mid": i.to_string(), "direction": "sendrecv", "label": "applicationsharing-video"})
            } else {
                json!({"mid": i.to_string(), "direction": "recvonly"})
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
    if camera_on {
        mids.push(CAMERA_SLOT.to_string());
    }
    if sharing {
        mids.push(SHARE_SLOT.to_string());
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
fn extract_ack_url(frame: &str) -> Option<String> {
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
fn ack_body(trouter_base: &str) -> serde_json::Value {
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
    let tc = json!({"cv":"2026.29.01.1","ua":"SkypeSpaces","hr":"","v":"1415/26080200616"})
        .to_string();
    let epid = uuid::Uuid::new_v4().to_string();
    let url = format!(
        "wss://go.trouter.teams.microsoft.com/v4/c/?tc={}&timeout=40&epid={}&cor_id={}&con_num={}_0",
        urlencoding(&tc),
        epid,
        uuid::Uuid::new_v4(),
        now
    );
    let mut req = url.into_client_request().context("trouter ws request")?;
    req.headers_mut()
        .insert("Origin", HeaderValue::from_static(consts::ORIGIN));
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .context("calling trouter connect")?;

    let token = tokens.token(consts::RES_CHATSVC).await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut surl = None;
    while tokio::time::Instant::now() < deadline {
        let Some(msg) = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .ok()
            .flatten()
        else {
            break;
        };
        let text = match msg.context("trouter read")? {
            Message::Text(t) => t,
            Message::Ping(p) => {
                ws.send(Message::Pong(p)).await.ok();
                continue;
            }
            _ => continue,
        };
        let mut parts = text.splitn(4, ':');
        let ptype = parts.next().unwrap_or("");
        let id = parts.next().unwrap_or("");
        let data = parts.nth(1).unwrap_or("");
        match ptype {
            "1" => {
                let auth = json!({
                    "name":"user.authenticate",
                    "args":[{"headers":{"Authorization":format!("Bearer {token}"),"X-Ms-Test-User":"False"}}]
                });
                ws.send(Message::Text(format!("5:::{auth}"))).await?;
            }
            "2" => {
                ws.send(Message::Text("2::".into())).await?;
            }
            "5" => {
                if !id.is_empty() {
                    ws.send(Message::Text(format!("6:::{id}"))).await.ok();
                }
                if let Ok(ev) = serde_json::from_str::<serde_json::Value>(data) {
                    if ev.get("name").and_then(|n| n.as_str()) == Some("trouter.connected") {
                        if let Some(s) = ev
                            .get("args")
                            .and_then(|a| a.get(0))
                            .and_then(|i| i.get("surl"))
                            .and_then(|s| s.as_str())
                        {
                            surl = Some(s.to_string());
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let surl = surl.context("trouter did not report a surl")?;

    // Keepalive + relay frames. A relayed HTTP POST (type 3) needs a synchronous
    // 200 response (a type-3 frame echoing the request's correlation headers), or
    // the media controller reports "Invoke Transport Api failed". Type-5 socket.io
    // events take a bare `6:::` ack.
    tokio::spawn(async move {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(t) = msg {
                let mut p = t.splitn(4, ':');
                let ptype = p.next().unwrap_or("");
                let id = p.next().unwrap_or("");
                let _ = p.next();
                let data = p.next().unwrap_or("");
                match ptype {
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
                            if let Some(tr) =
                                req.pointer("/headers/trouter-request").and_then(|v| v.as_str())
                            {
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
                        let _ = frames_tx.send(t.to_string());
                    }
                    _ => {}
                }
            }
        }
        log::info!("calling trouter closed");
        alive.store(false, std::sync::atomic::Ordering::Relaxed);
    });
    Ok(surl)
}

/// Register the endpoint with the registrar so calls route to our Trouter.
pub(crate) async fn register(
    http: &reqwest::Client,
    tokens: &Arc<TokenManager>,
    registration_id: &str,
    surl: &str,
) -> Result<()> {
    let token = tokens.token(consts::RES_CHATSVC).await?;
    let body = json!({
        "clientDescription": {
            "appId":"TeamsCDLWebWorker","aesKey":"","languageId":"en-US","platform":"edge",
            "templateKey":"TeamsCDLWebWorker_2.6","platformUIVersion":"1415/26080200616"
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
#[allow(clippy::too_many_arguments)]
async fn epconv(
    http: &reqwest::Client,
    skype_token: &str,
    flightproxy: &str,
    from: &ParticipantFrom,
    trouter_base: &str,
    target: &Target,
    chain_id: &str,
) -> Result<(String, Option<MeetingContext>)> {
    let base = trouter_base.trim_end_matches('/');
    let clink = |name: &str| format!("{base}/conversation/{name}/");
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
        Target::Thread(t) => {
            body["groupChat"] = json!({"threadId": t, "messageId":"0"});
        }
        Target::Mri(mri) => {
            body["participants"]["to"] = json!([{"id": mri}]);
        }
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
        bail!("epconv returned {status}: {}", &text[..text.len().min(500)]);
    }
    let parsed: serde_json::Value =
        serde_json::from_str(&text).context("parsing epconv response")?;
    let controller = parsed
        .get("conversationController")
        .and_then(|c| c.as_str())
        .map(|s| s.to_string())
        .context("epconv response had no conversationController")?;
    let s = |ptr: &str| parsed.pointer(ptr).and_then(|v| v.as_str()).map(String::from);
    let meeting = match (
        s("/activeModalities/groupChat/threadId"),
        s("/meetingInfo/organizerId"),
        s("/meetingData/meetingCode"),
    ) {
        (Some(thread_id), Some(organizer_id), Some(meeting_code)) => Some(MeetingContext {
            group_chat: GroupChat {
                thread_id,
                message_id: s("/activeModalities/groupChat/messageId").unwrap_or_else(|| "0".into()),
            },
            info: MeetingInfo {
                organizer_id,
                tenant_id: s("/meetingInfo/tenantId").unwrap_or_default(),
            },
            data: MeetingData {
                meeting_code,
                passcode: s("/meetingData/passcode").unwrap_or_default(),
            },
        }),
        _ => None,
    };
    Ok((controller, meeting))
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

/// Minimal percent-encoding for the Trouter `tc` query parameter.
fn urlencoding(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
