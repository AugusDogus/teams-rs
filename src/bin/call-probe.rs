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
    let surl = connect_calling_trouter(&tokens, frames_tx).await?;
    println!("    surl = {surl}");

    // 3. Register the endpoint for calls.
    println!("[3] registrar…");
    let registration_id = uuid::Uuid::new_v4().to_string();
    register(&http, &tokens, &registration_id, &surl).await?;
    println!("    registered (registrationId {registration_id})");

    // 4. Mint the callAgent callback base the join links hang off.
    let agent = uuid::Uuid::new_v4().to_string();
    let trouter_base = format!("{}callAgent/{}/x", surl.trim_end_matches('/'), agent);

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
        epconv(&http, &auth.skype_token, &flightproxy, &from, &trouter_base, &target)
            .await
            .context("epconv")?;
    println!("    conversationController = {controller}");
    if let Some(m) = &meeting {
        println!("    resolved thread = {}", m.group_chat.thread_id);
    }

    // 6. Real media offer via GStreamer webrtcbin → shape → join POST.
    println!("[5] building GStreamer media pipeline + offer…");
    let call = tokio::task::spawn_blocking(|| {
        // Silent tone: exercises the send path without a mic or blasting audio
        // into a live meeting. The app will use a real `pipewiresrc`.
        let call = GstCall::new(Some("audiotestsrc is-live=true wave=silence"))?;
        let offer = call.create_offer()?;
        anyhow::Ok((call, offer))
    })
    .await
    .context("gst offer task")??;
    let (call, raw_offer) = call;
    let shaped = sdp::to_teams_offer(&raw_offer);
    println!("    offer: {} bytes, {} m-lines", shaped.len(), shaped.matches("\nm=").count() + 1);

    let media = audio_media_descriptions(&shaped);
    // Meetings carry the full context epconv resolved; a bare thread id arg is a
    // plain group chat.
    let group_chat = target
        .thread_id()
        .map(|thread_id| GroupChat { thread_id, message_id: "0".into() });
    let join = JoinRequest::new(JoinParams {
        sdp_offer: shaped,
        media,
        modalities: vec!["Audio".into()],
        from,
        trouter_base,
        group_chat,
        meeting,
    });

    println!("[6] POST join → controller…");
    let resp = http
        .post(&controller)
        .header("x-skypetoken", &auth.skype_token)
        .header("Origin", consts::ORIGIN)
        .json(&join)
        .send()
        .await
        .context("join POST")?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    println!("    join status: {status}");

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
        tokio::spawn(async move { broker_subscribe_loop(http2, token, sub).await });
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

    // 7. The answer SDP arrives over Trouter; feed it to the pipeline and watch
    //    ICE come up. Needs the meeting to be live on another device.
    println!("[7] waiting for the answer over Trouter (25s)…");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    let mut answered = false;
    while tokio::time::Instant::now() < deadline {
        let Ok(Some(frame)) =
            tokio::time::timeout(Duration::from_secs(2), frames_rx.recv()).await
        else {
            if answered {
                println!("    ICE state: {:?}", call.ice_connection_state());
            }
            continue;
        };
        log_frame_url(&frame);
        if !answered {
            if let Some(answer) = extract_answer_sdp(&frame) {
                println!("    answer SDP received ({} bytes) — setting on pipeline", answer.len());
                let webrtc_answer = sdp::from_teams_answer(&answer);
                if let Err(e) = call.set_answer(&webrtc_answer) {
                    println!("    set_answer failed: {e:#}");
                } else {
                    answered = true;
                }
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
async fn broker_subscribe_loop(http: reqwest::Client, skype_token: String, mut url: String) {
    for _ in 0..40 {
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
        if let Some(next) = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|j| j.get("nextSubscribeUrl").and_then(|v| v.as_str()).map(String::from))
        {
            url = next;
        }
        if !status.is_success() && status.as_u16() != 204 {
            println!("    [subscribe] status {status}; stopping");
            return;
        }
    }
}

/// Pull an SDP answer out of a Trouter frame that carries a conversationUpdate.
/// The frame is `3:::{…,"url":"…","body":"<base64 gzip json>"}`; the body is
/// gzip-compressed, so a raw text scan never sees the SDP.
fn extract_answer_sdp(frame: &str) -> Option<String> {
    let data = frame.splitn(4, ':').nth(3)?;
    let outer: serde_json::Value = serde_json::from_str(data).ok()?;
    let url = outer.get("url").and_then(|u| u.as_str()).unwrap_or("");
    if !url.contains("conversation") {
        return None;
    }
    let body = outer.get("body")?.as_str()?;
    let inner: serde_json::Value = decode_frame_body(body)?;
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

/// A Trouter frame body is either plain JSON or base64-encoded gzip JSON.
fn decode_frame_body(body: &str) -> Option<serde_json::Value> {
    if let Ok(v) = serde_json::from_str(body) {
        return Some(v);
    }
    use base64::Engine as _;
    let gz = base64::engine::general_purpose::STANDARD.decode(body).ok()?;
    let mut out = String::new();
    use std::io::Read as _;
    flate2::read::GzDecoder::new(&gz[..])
        .read_to_string(&mut out)
        .ok()?;
    serde_json::from_str(&out).ok()
}

/// Log the method+url of each pushed Trouter frame, so we can see call events.
fn log_frame_url(frame: &str) {
    if let Some(data) = frame.splitn(4, ':').nth(3) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(data) {
            let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
            let url = v.get("url").and_then(|u| u.as_str()).unwrap_or("");
            if !url.is_empty() {
                let tail = url.rsplit('/').filter(|s| !s.is_empty()).next().unwrap_or(url);
                println!("    [frame] {method} …/{tail}");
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

    // Keepalive + print pushed frames (the answer arrives here). Ack every
    // message frame (socket.io `6:::<id>`) so Teams keeps delivering.
    tokio::spawn(async move {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(t) = msg {
                let mut p = t.splitn(4, ':');
                let ptype = p.next().unwrap_or("");
                let id = p.next().unwrap_or("");
                match ptype {
                    "2" => {
                        let _ = ws.send(Message::Text("2::".into())).await;
                    }
                    "3" | "4" | "5" => {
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
) -> Result<(String, Option<MeetingContext>)> {
    let base = trouter_base.trim_end_matches('/');
    let mut body = json!({
        "conversationRequest": {
            "subject": null,
            "roster": {"type":"Delta","rosterUpdate": format!("{base}/conversation/rosterUpdate/")},
            "properties": {
                "allowConversationWithoutHost": true,
                "enableGroupCallEventMessages": true
            },
            "links": {
                "conversationEnd": format!("{base}/conversation/conversationEnd/"),
                "conversationUpdate": format!("{base}/conversation/conversationUpdate/"),
                "localParticipantUpdate": format!("{base}/conversation/localParticipantUpdate/")
            }
        },
        "participants": {"from": from, "to": []},
        "meetingPreferences": {"shouldResurrect": "resurrect"},
        "endpointMetadata": {"holographicCapabilities": 0}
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

    let resp = http
        .post(format!("{flightproxy}/api/v2/epconv"))
        .header("x-skypetoken", skype_token)
        .header("Origin", consts::ORIGIN)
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
