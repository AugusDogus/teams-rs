//! End-to-end native-call probe. Runs the reverse-engineered flow with the real
//! GStreamer `webrtcbin` media pipeline: authz → Trouter → registrar → epconv →
//! GStreamer offer → join → feed the answer back and watch ICE come up. Prints
//! each step so we can validate against a live meeting without any GUI.
//!
//! Usage: call-probe <meeting-link | thread-id | callee-mri>
//!   e.g. call-probe 'https://teams.microsoft.com/meet/2883...?p=6TBj...'  (meeting)
//!        call-probe 19:meeting_XXXX@thread.v2                            (thread)
//!        call-probe 8:orgid:<guid>                                       (1:1)
//!
//! Have the meeting live on another device first, then run this.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use futures::{SinkExt, StreamExt};
use serde_json::json;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

use teams_client::api::TeamsClient;
use teams_client::auth::{Session, TokenManager};
use teams_client::call::join::{
    GroupChat, JoinRequest, MediaDescription, MeetingContext, MeetingData, MeetingInfo,
    ParticipantFrom,
};
use teams_client::call::{gst::GstCall, sdp, JoinParams};
use teams_client::consts;

/// The `x-microsoft-skype-client` UA Teams' calling plane expects (matches the
/// SkypeSpaces client string from the reference capture).
const SKYPE_CLIENT: &str = "SkypeSpaces/1415/26080200616/os=linux; osVer=undefined; deviceType=computer; browser=edgeChromium; browserVer=151.0.0.0/TsCallingVersion=2026.29.01.9";

/// Attach the calling-plane correlation + client headers every `conv`/`epconv`
/// request carries. `chain_id` is the per-call correlation (constant across a
/// call's requests); the message id is fresh per request.
fn calling_headers(rb: reqwest::RequestBuilder, chain_id: &str) -> reqwest::RequestBuilder {
    rb.header("x-microsoft-skype-chain-id", chain_id)
        .header("x-microsoft-skype-message-id", uuid::Uuid::new_v4().to_string())
        .header("x-microsoft-skype-client", SKYPE_CLIENT)
        .header("ms-teams-region", "amer")
        .header("x-ms-migration", "True")
}

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();
    // Two rustls providers are in the graph; pick ring (see main.rs).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let target = Target::parse(
        &std::env::args()
            .nth(1)
            .context("usage: call-probe <meeting-link | thread-id | callee-mri>")?,
    )?;

    let session = Session::load()?.context("no saved session; sign in with the app first")?;
    let my_id = session.user_id.clone();
    let my_name = session.display_name.clone().unwrap_or_default();
    let tokens = Arc::new(TokenManager::new(session));
    let client = TeamsClient::new(tokens.clone());
    let http = reqwest::Client::new();

    // 1. Skype token + calling endpoints.
    println!("[1] authz (skype token)…");
    let auth = client.authorize_calling().await.context("authz")?;
    let controller_region = auth
        .call_controller_url
        .as_deref()
        .and_then(|u| u.strip_prefix("https://"))
        .and_then(|u| u.split('.').next())
        .unwrap_or("noam")
        .to_string();
    println!("    skype token acquired; calling region = {controller_region}");

    // 2. Calling Trouter: connect, get surl, keep it alive for the answer.
    println!("[2] connecting calling Trouter…");
    let (frames_tx, mut frames_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let (answer_tx, mut answer_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let surl = connect_calling_trouter(&tokens, frames_tx).await?;
    println!("    surl = {surl}");

    // 3. Register the endpoint for calls.
    println!("[3] registrar…");
    let registration_id = uuid::Uuid::new_v4().to_string();
    register(&http, &tokens, &registration_id, &surl).await?;
    println!("    registered (registrationId {registration_id})");

    // 4. Mint the callAgent callback base the join links hang off.
    let agent = uuid::Uuid::new_v4().to_string();
    let trouter_base = format!("{}/callAgent/{}/x", surl.trim_end_matches('/'), agent);
    println!("    minted callAgent guid = {agent}");

    // One fresh chain id per call, sent on every calling request (epconv, join,
    // media control). Teams uses this as the call correlation id; without it the
    // server derives a *deterministic* correlation from the request identity, so
    // every join maps to the same (previously-wedged) call conversation and fails
    // "resolve ownership". A fresh chain id gives each attempt its own call.
    let chain_id = uuid::Uuid::new_v4().to_string();
    println!("    call chain-id = {chain_id}");

    let from = ParticipantFrom {
        id: format!("8:orgid:{my_id}"),
        display_name: my_name,
        endpoint_id: uuid::Uuid::new_v4().to_string(),
        participant_id: uuid::Uuid::new_v4().to_string(),
        language_id: "en-us".into(),
    };

    // 5. epconv → the conversationController URL (+ resolved thread for meetings).
    println!("[4] epconv…");
    let flightproxy = format!("https://api-{controller_region}.flightproxy.teams.microsoft.com");
    let (controller, meeting) =
        epconv(&http, &auth.skype_token, &flightproxy, &from, &trouter_base, &target, &chain_id)
            .await
            .context("epconv")?;
    println!("    conversationController = {controller}");
    if let Some(m) = &meeting {
        println!("    resolved thread = {}", m.group_chat.thread_id);
    }

    // 6. Real media offer via GStreamer webrtcbin → shape → join POST.
    println!("[5] building GStreamer media pipeline + offer…");
    // Real mic by default (`autoaudiosrc` picks the PipeWire/Pulse default input);
    // set PROBE_MIC=silence to send a silent tone instead (headless testing
    // without blasting audio into a live meeting).
    let mic = match std::env::var("PROBE_MIC").as_deref() {
        Ok("silence") => "audiotestsrc is-live=true wave=silence".to_string(),
        Ok(other) if !other.is_empty() => other.to_string(),
        _ => "autoaudiosrc".to_string(),
    };
    println!("    mic source: {mic}");
    let call = tokio::task::spawn_blocking(move || {
        let call = GstCall::new(Some(&mic))?;
        let offer = call.create_offer()?;
        anyhow::Ok((call, offer))
    })
    .await
    .context("gst offer task")??;
    let (call, raw_offer) = call;
    if std::env::var("DUMP_RAW_OFFER").is_ok() {
        std::fs::write("/tmp/raw_offer.sdp", &raw_offer).ok();
    }
    let shaped = sdp::to_teams_offer(&raw_offer);
    // Surface our local ICE identity so it can be matched against a pcap.
    let find = |sdp: &str, key: &str| {
        sdp.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let host_port = shaped.lines().find_map(|l| {
        let f: Vec<&str> = l.strip_prefix("a=candidate:")?.split_whitespace().collect();
        (f.len() >= 6 && f.get(7) == Some(&"host")).then(|| f[5].to_string())
    });
    println!(
        "    LOCAL ICE ufrag={} host-port={:?}",
        find(&shaped, "a=ice-ufrag:"),
        host_port
    );
    println!("    offer: {} bytes, {} m-lines", shaped.len(), shaped.matches("\nm=").count() + 1);

    // Audio-only by default: Teams accepts the offer and returns an answer whose
    // single audio m-line webrtcbin applies cleanly. Adding recvonly video
    // channels still gets accepted, but Teams' answer marks them rejected
    // (port 0) *without* mids, so webrtcbin can't correlate them and refuses the
    // answer — video needs `from_teams_answer` to backfill the rejected mids.
    let n_video: usize = std::env::var("PROBE_VIDEO_CHANNELS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let media: Vec<MediaDescription> = (1..=n_video).map(|i| MediaDescription { mid: i.to_string(), direction: "recvonly".into() }).collect();
    // Meetings carry the full context epconv resolved; a bare thread id arg is a
    // plain group chat.
    let group_chat = target
        .thread_id()
        .map(|thread_id| GroupChat { thread_id, message_id: "0".into() });
    let join = JoinRequest::new(JoinParams {
        sdp_offer: shaped,
        media,
        modalities: vec!["Audio".into(), "ScreenViewer".into()],
        from: from.clone(),
        trouter_base: trouter_base.clone(),
        group_chat,
        meeting,
    });

    println!("[6] POST join → controller…");
    if std::env::var("DUMP_JOIN").is_ok() {
        std::fs::write("/tmp/our_join.json", serde_json::to_vec_pretty(&join)?).ok();
        println!("    wrote /tmp/our_join.json");
    }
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
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    println!("    join status: {status}");
    if std::env::var("DUMP_JOIN").is_ok() {
        std::fs::write("/tmp/join_response.json", &body).ok();
        println!("    wrote /tmp/join_response.json");
    }
    if let Ok(j) = serde_json::from_str::<serde_json::Value>(&body) {
        let mods: Vec<&str> = j
            .pointer("/activeModalities")
            .and_then(|m| m.as_object())
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        println!(
            "    activeModalities={mods:?} isMeetingActivated={:?}",
            j.pointer("/state/isMeetingActivated").and_then(|v| v.as_bool())
        );
    }

    // The join response's `links.subscribe` activates event delivery: hitting it
    // tells the broker to push conversation updates (the answer SDP, roster) to
    // our Trouter connection. Without it, nothing arrives. Keep the long-poll
    // chain alive in the background.
    if let Some(sub) = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|j| j.pointer("/links/subscribe").and_then(|v| v.as_str()).map(String::from))
    {
        println!("    subscribing for events (broker long-poll)…");
        let http2 = http.clone();
        let token = auth.skype_token.clone();
        let answer_tx2 = answer_tx.clone();
        tokio::spawn(async move { broker_subscribe_loop(http2, token, sub, answer_tx2).await });
    } else if body.contains("lobbyParticipant") {
        println!(
            "    ** placed in the meeting LOBBY — admit this endpoint from another\n\
             \x20      device, or set the meeting to bypass the lobby, then media negotiates."
        );
    } else if let Ok(j) = serde_json::from_str::<serde_json::Value>(&body) {
        // Joined, but diagnose whether the audio call modality activated.
        let mods: Vec<&str> = j
            .pointer("/activeModalities")
            .and_then(|m| m.as_object())
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let activated = j.pointer("/state/isMeetingActivated").and_then(|v| v.as_bool());
        println!("    joined; activeModalities={mods:?} isMeetingActivated={activated:?}");
        if !mods.contains(&"call") {
            println!("    ** audio 'call' modality did not activate — no media will negotiate");
        }
    }

    // Register our endpoint with the conversation right after joining. The real
    // client POSTs these immediately; without them the roster admits us as
    // `active` then drops us back to `inactive` seconds later.
    {
        let ep_url = |action: &str| match controller.split_once('?') {
            Some((base, q)) => format!("{base}/{action}?{q}"),
            None => format!("{controller}/{action}"),
        };
        let state = calling_headers(
            http.post(ep_url("updateEndpointState"))
                .header("x-skypetoken", &auth.skype_token)
                .header("Origin", consts::ORIGIN),
            &chain_id,
        )
        .json(&json!({
            "from": from,
            "endpointState": {
                "endpointStateSequenceNumber": 1,
                "endpointProperties": {"preheatProperties": 0}
            }
        }))
        .send()
        .await;
        println!("    updateEndpointState: {:?}", state.map(|r| r.status()));
        let meta = calling_headers(
            http.put(ep_url("updateEndpointMetadata"))
                .header("x-skypetoken", &auth.skype_token)
                .header("Origin", consts::ORIGIN),
            &chain_id,
        )
        .json(&json!({
            "participants": {"from": from},
            "endpointMetadata": {"holographicCapabilities": 3}
        }))
        .send()
        .await;
        println!("    updateEndpointMetadata: {:?}", meta.map(|r| r.status()));
    }

    // 7. The answer SDP arrives over Trouter; feed it to the pipeline, watch ICE
    //    come up, then hold the call open so audio can flow both ways. Needs the
    //    meeting live on another device.
    let hold_secs: u64 = std::env::var("PROBE_HOLD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    println!("[7] waiting for the answer over Trouter, then holding {hold_secs}s…");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25 + hold_secs);
    let mut answered = false;
    let mut announced = false;
    let mut acked = false;
    while tokio::time::Instant::now() < deadline {
        if answered && !announced && call.is_connected() {
            announced = true;
            println!("\n    🎤 In the call — media connected. Talk now; you should hear the meeting.\n");
        }
        let answer = tokio::select! {
            a = answer_rx.recv() => a,
            f = frames_rx.recv() => f.and_then(|frame| {
                log_frame_url(&frame);
                // Acknowledge the call acceptance (else the controller ends the
                // call with 10056 "timed out waiting for acknowledgement").
                if !acked {
                    if let Some(url) = extract_ack_url(&frame) {
                        acked = true;
                        let http = http.clone();
                        let token = auth.skype_token.clone();
                        let chain = chain_id.clone();
                        let payload = ack_body(&trouter_base);
                        tokio::spawn(async move {
                            match calling_headers(
                                http.post(&url).header("x-skypetoken", token).header("Origin", consts::ORIGIN),
                                &chain,
                            ).json(&payload).send().await {
                                Ok(r) => println!("    acceptance acknowledged: {}", r.status()),
                                Err(e) => println!("    acceptance ack failed: {e}"),
                            }
                        });
                    }
                }
                extract_answer_sdp(&frame)
            }),
            _ = tokio::time::sleep(Duration::from_secs(2)) => {
                if answered { println!("    ICE state: {:?}", call.ice_connection_state()); }
                None
            }
        };
        if let (false, Some(answer)) = (answered, answer) {
            println!("    answer SDP received ({} bytes) — setting on pipeline", answer.len());
            println!(
                "    REMOTE ICE ufrag={} relay-candidates=[{}]",
                answer.lines().find_map(|l| l.strip_prefix("a=ice-ufrag:")).unwrap_or("").trim(),
                answer.lines().filter(|l| l.contains("typ relay"))
                    .filter_map(|l| l.strip_prefix("a=candidate:"))
                    .filter_map(|c| { let f: Vec<&str> = c.split_whitespace().collect(); (f.len()>=6).then(|| format!("{}:{}", f[4], f[5])) })
                    .collect::<Vec<_>>().join(", ")
            );
            let webrtc_answer = sdp::from_teams_answer(&raw_offer, &answer);
            if std::env::var("DUMP_ANSWER").is_ok() {
                std::fs::write("/tmp/teams_answer.sdp", &answer).ok();
                std::fs::write("/tmp/webrtc_answer.sdp", &webrtc_answer).ok();
                println!("    wrote /tmp/teams_answer.sdp + /tmp/webrtc_answer.sdp");
            }
            match call.set_answer(&webrtc_answer) {
                Ok(()) => answered = true,
                Err(e) => println!("    set_answer failed: {e:#}"),
            }
        }
    }
    if answered {
        println!("    final ICE state: {:?}", call.ice_connection_state());
    } else {
        println!("    no answer SDP arrived (is the meeting live on another device?)");
    }
    Ok(())
}

/// Keep the broker subscription alive so events push to our Trouter. Each GET
/// returns a `nextSubscribeUrl` to poll again (202) or times out empty (204).
async fn broker_subscribe_loop(
    http: reqwest::Client,
    skype_token: String,
    mut url: String,
    answer_tx: tokio::sync::mpsc::UnboundedSender<String>,
) {
    for _ in 0..60 {
        let resp = match http
            .get(&url)
            .header("x-skypetoken", &skype_token)
            .header("Origin", consts::ORIGIN)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) => {
                println!("    [subscribe] error: {e}");
                return;
            }
        };
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let outer: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        // The event payload rides in `message` (base64 gzip). Decode and mine
        // it for the answer SDP blob.
        if let Some(msg) = outer.get("message").and_then(|m| m.as_str()) {
            if !msg.is_empty() {
                if let Some((path, inner)) = decode_event(msg) {
                    let event = path.rsplit('/').filter(|s| !s.is_empty()).next().unwrap_or("?");
                    let blob = find_sdp_blob(&inner);
                    // Surface a call-end reason if present, to see why a leg drops.
                    let reason = ["callEndReason", "reason", "resultCode", "subCode", "phrase"]
                        .iter()
                        .filter_map(|k| find_str_field(&inner, k).map(|v| format!("{k}={v}")))
                        .collect::<Vec<_>>()
                        .join(" ");
                    println!("    [event] {event} sdp_blob={} {reason}", blob.is_some());
                    if let Some(blob) = blob {
                        let _ = answer_tx.send(blob);
                    }
                }
            }
        }
        if let Some(next) = outer.get("nextSubscribeUrl").and_then(|v| v.as_str()) {
            url = next.to_string();
        }
        if !status.is_success() && status.as_u16() != 204 {
            println!("    [subscribe] status {status}; stopping");
            return;
        }
    }
}

/// Recursively find the first string/number value for `key`.
fn find_str_field(v: &serde_json::Value, key: &str) -> Option<String> {
    match v {
        serde_json::Value::Object(m) => {
            if let Some(val) = m.get(key) {
                if val.is_string() || val.is_number() {
                    return Some(val.to_string());
                }
            }
            m.values().find_map(|v| find_str_field(v, key))
        }
        serde_json::Value::Array(a) => a.iter().find_map(|v| find_str_field(v, key)),
        _ => None,
    }
}

/// Recursively find a `blob` field that looks like an SDP.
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

/// Pull `callAcceptance.links.acknowledgement` from an acceptance frame. The
/// call controller POSTs the acceptance, then waits for us to acknowledge it;
/// without the ack it ends the call with `10056 "timed out waiting for
/// acknowledgement"`.
fn extract_ack_url(frame: &str) -> Option<String> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    if !outer.get("url").and_then(|u| u.as_str())?.contains("acceptance") {
        return None;
    }
    let body = outer.get("body")?.as_str()?;
    let inner = decode_event(body).map(|(_, v)| v)?;
    inner
        .pointer("/callAcceptance/links/acknowledgement")
        .and_then(|v| v.as_str())
        .map(String::from)
}

/// The acceptance-acknowledgement body: our Trouter callbacks for post-call
/// operations (mirrors the web client's `callAcceptanceAcknowledgement`).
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

/// Pull an SDP answer out of a Trouter frame that carries a conversationUpdate.
/// The frame is `3:::{…,"url":"…","body":"<base64 gzip json>"}`; the body is
/// gzip-compressed, so a raw text scan never sees the SDP.
fn extract_answer_sdp(frame: &str) -> Option<String> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    let url = outer.get("url").and_then(|u| u.as_str()).unwrap_or("");
    // The answer arrives at `.../call/mediaAnswer/`; roster/updates at
    // `.../conversation/…`. Accept both.
    if !url.contains("conversation") && !url.contains("mediaAnswer") && !url.contains("/call/") {
        return None;
    }
    if url.contains("mediaAnswer") {
        println!("    [frame] mediaAnswer received via Trouter");
    }
    let body = outer.get("body")?.as_str()?;
    let inner = decode_event(body).map(|(_, v)| v)?;
    // Search the payload for a mediaContent.blob that looks like SDP.
    fn find_blob(v: &serde_json::Value) -> Option<String> {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(serde_json::Value::String(b)) = m.get("blob") {
                    if b.starts_with("v=0") {
                        return Some(b.clone());
                    }
                }
                m.values().find_map(find_blob)
            }
            serde_json::Value::Array(a) => a.iter().find_map(find_blob),
            _ => None,
        }
    }
    find_blob(&inner)
}

/// Decode an event body: plain JSON, or base64-gzip. After gunzip the payload
/// is often a raw HTTP request (`POST …/conversationUpdate/ HTTP/1.1\r\n…\r\n\r\n<json>`)
/// — the callback POST delivered via the broker long-poll instead of Trouter —
/// so unwrap the HTTP body. Returns `(event_path, body_json)`.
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

/// Log the method+url of each pushed Trouter frame, so we can see call events.
fn log_frame_url(frame: &str) {
    if let Some(data) = frame.splitn(4, ':').nth(3) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
            let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
            let url = v.get("url").and_then(|u| u.as_str()).unwrap_or("");
            if !url.is_empty() {
                // Show the callAgent guid segment so we can tell fresh events
                // (this run's agent) from replayed backlog (an old agent).
                let agent_seg = url
                    .split("callAgent/")
                    .nth(1)
                    .and_then(|s| s.split('/').next())
                    .unwrap_or("?");
                let tail = url.rsplit('/').filter(|s| !s.is_empty()).next().unwrap_or(url);
                println!("    [frame] {method} agent={} …/{tail}", &agent_seg[..agent_seg.len().min(8)]);
                // For end frames, decode the body and surface the reason so we
                // can see how far the media handshake got.
                if url.contains("End") || url.ends_with("/end") || url.ends_with("/end/") {
                    if let Some((_, body)) = v
                        .get("body")
                        .and_then(|b| b.as_str())
                        .and_then(decode_event)
                    {
                        println!("        {body}");
                    }
                }
                if url.contains("rosterUpdate") {
                    if let Some((_, body)) = v
                        .get("body")
                        .and_then(|b| b.as_str())
                        .and_then(decode_event)
                    {
                        if let Some(parts) = body.pointer("/participants").and_then(|p| p.as_object()) {
                            for (id, p) in parts {
                                let name = p.pointer("/details/displayName").and_then(|n| n.as_str()).unwrap_or("");
                                let state = p.get("state").and_then(|s| s.as_str()).unwrap_or("");
                                let joined = p.pointer("/endpoints").and_then(|e| e.as_object())
                                    .and_then(|e| e.values().next())
                                    .and_then(|e| e.get("modalityJoined")).and_then(|m| m.as_str()).unwrap_or("");
                                println!("        roster: {name} [{state}] joined={joined} {}", &id[..id.len().min(30)]);
                            }
                        }
                    }
                }
                if std::env::var("DUMP_ACCEPT").is_ok() && url.contains("acceptance") {
                    if let Some((_, body)) = v
                        .get("body")
                        .and_then(|b| b.as_str())
                        .and_then(decode_event)
                    {
                        std::fs::write("/tmp/accept_frame.json", body.to_string()).ok();
                        println!("        wrote /tmp/accept_frame.json");
                    }
                }
            }
        }
    }
}

/// What we're joining, parsed from the CLI argument.
enum Target {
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
    fn parse(arg: &str) -> Result<Self> {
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

/// One `(mid, direction)` per m-line in the shaped offer, direction read from
/// the SDP so the join's mediaDescriptions match it (a mismatch stops Teams
/// from activating the call modality).
#[allow(dead_code)]
fn audio_media_descriptions(sdp: &str) -> Vec<MediaDescription> {
    let mut out = Vec::new();
    let mut mid = 0u32;
    let mut dir = "sendrecv";
    for line in sdp.lines() {
        if line.starts_with("m=") {
            out.push(MediaDescription { mid: mid.to_string(), direction: dir.to_string() });
            mid += 1;
        } else if let Some(d) = ["sendrecv","recvonly","sendonly","inactive"]
            .into_iter().find(|d| line == format!("a={d}")) {
            if let Some(last) = out.last_mut() { last.direction = d.to_string(); }
            dir = d;
        }
    }
    out
}

/// Connect the calling Trouter (UA `SkypeSpaces`), authenticate, and return the
/// `surl`. Spawns a task that keeps the socket alive and prints pushed frames
/// (which carry the answer SDP).
async fn connect_calling_trouter(
    tokens: &Arc<TokenManager>,
    frames_tx: tokio::sync::mpsc::UnboundedSender<String>,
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

    // Read frames until we have the surl, then hand the socket to a keepalive task.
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

    // Keepalive + relay pushed frames (the answer arrives here).
    //
    // Trouter delivers a server-side HTTP POST as a type-3 frame
    // (`3:::{"id":N,"method":"POST","url":...,"headers":{...},"body":...}`).
    // The media controller treats that POST as a *synchronous request*: it needs
    // an HTTP-style 200 response, sent back as a type-3 frame with the same id
    // (`3:::{"id":N,"status":200,"headers":{...}}`) echoing the request's
    // `trouter-request`/`MS-CV` headers so Trouter can correlate the reply. A
    // bare socket.io ack (`6:::N`) is *not* a response and the controller reports
    // "Invoke Transport Api failed". Type-5 events (socket.io) still take `6:::`.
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
                        // HTTP request relayed over Trouter: reply with a 200.
                        if let Ok(req) = serde_json::from_str::<serde_json::Value>(data) {
                            let req_id = req.get("id").cloned().unwrap_or(json!(id));
                            let mut headers = serde_json::Map::new();
                            if let Some(cv) = req
                                .get("headers")
                                .and_then(|h| h.get("MS-CV"))
                                .and_then(|v| v.as_str())
                            {
                                headers.insert("MS-CV".into(), json!(cv));
                            }
                            if let Some(tr) = req
                                .get("headers")
                                .and_then(|h| h.get("trouter-request"))
                                .and_then(|v| v.as_str())
                            {
                                headers.insert("trouter-request".into(), json!(tr));
                            }
                            headers.insert("trouter-client".into(), json!("{\"cd\":1}"));
                            let resp = json!({
                                "id": req_id,
                                "status": 200,
                                "headers": serde_json::Value::Object(headers),
                            });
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
    });
    Ok(surl)
}

/// Register the endpoint with the registrar so calls route to our Trouter.
async fn register(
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

/// `POST /api/v2/epconv` → `(conversationController URL, resolved thread id)`.
/// For a meeting link, epconv resolves the meeting and returns the thread.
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
            // The full conversation callback set the real client registers; a
            // partial set leaves the endpoint under-registered and the call
            // modality can't resolve ownership.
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
        "meetingPreferences": {"shouldResurrect": std::env::var("PROBE_RESURRECT").unwrap_or_else(|_| "resurrect".into())},
        // Match the real client's endpoint registration so the endpoint is fully
        // capable when the meeting resolves the call's owner.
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
            body["meetingData"] = json!({
                "meetingCode": code, "passcode": passcode, "meetingUrl": url
            });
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
    if std::env::var("DUMP_JOIN").is_ok() {
        std::fs::write("/tmp/epconv_response.json", &text).ok();
    }
    let parsed: serde_json::Value =
        serde_json::from_str(&text).context("parsing epconv response")?;
    let controller = parsed
        .get("conversationController")
        .and_then(|c| c.as_str())
        .map(|s| s.to_string())
        .context("epconv response had no conversationController")?;
    // Meetings resolve full context here; a 1:1 call has none.
    let s = |ptr: &str| parsed.pointer(ptr).and_then(|v| v.as_str()).map(String::from);
    let meeting = match (
        s("/activeModalities/groupChat/threadId"),
        s("/meetingInfo/organizerId"),
        s("/meetingData/meetingCode"),
    ) {
        (Some(thread_id), Some(organizer_id), Some(meeting_code)) => Some(MeetingContext {
            group_chat: GroupChat {
                thread_id,
                message_id: s("/activeModalities/groupChat/messageId")
                    .unwrap_or_else(|| "0".into()),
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
