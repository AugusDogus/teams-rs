//! Who is in a meeting's call right now, without joining it.
//!
//! When a meeting chat with a running call is opened, the official client
//! attaches to the call's signaling: it POSTs the join envelope minus any
//! media (no `callInvitation`, so no modality) to the call's conversation
//! URL, which answers with the roster and then pushes roster updates over
//! the calling Trouter; a `/leave` with "no modality connected" ends it.
//! The attaching party is not listed in the roster, so the people in the
//! call see nothing. This does the same, from the `conversationUrl` the
//! chat's "call started" event carries.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use serde_json::json;
use tokio::sync::{mpsc, watch};

use crate::auth::TokenManager;
use crate::call::join::{CallLinks, ConversationProperties, MeetingContext, ParticipantFrom, Roster};
use crate::call::session::{
    ack_body, calling_headers, extract_ack_url, participants_from, roster_from_frame, CallParticipant,
};
use crate::call::warm::CallingSession;
use crate::consts;

/// What the attach needs to know.
pub struct PeekTarget {
    /// The call's `conversationUrl` (from its "call started" event).
    pub conversation_url: String,
    /// The meeting chat's thread id.
    pub thread_id: String,
    /// The meeting organizer's object id, when known.
    pub organizer_id: Option<String>,
}

/// A live view of a call's roster. Dropping it leaves the call's signaling.
pub struct RosterPeek {
    roster: watch::Receiver<Vec<CallParticipant>>,
    ended: watch::Receiver<bool>,
    meeting: watch::Receiver<Option<MeetingContext>>,
    _stop: mpsc::UnboundedSender<()>,
}

impl RosterPeek {
    pub fn roster_watch(&self) -> watch::Receiver<Vec<CallParticipant>> {
        self.roster.clone()
    }

    /// The meeting the attach response described (organizer, tenant, code
    /// and passcode): what a join into this same call must echo. `None`
    /// until the attach has answered.
    pub fn meeting(&self) -> Option<MeetingContext> {
        self.meeting.borrow().clone()
    }

    pub fn ended_watch(&self) -> watch::Receiver<bool> {
        self.ended.clone()
    }
}

/// Attach to the call and keep its roster current until the returned handle
/// is dropped (or the call ends).
pub fn start_roster_peek(
    rt: &tokio::runtime::Handle,
    tokens: Arc<TokenManager>,
    warm: Arc<CallingSession>,
    my_id: String,
    my_name: String,
    target: PeekTarget,
) -> RosterPeek {
    let (roster_tx, roster_rx) = watch::channel(Vec::new());
    let (ended_tx, ended_rx) = watch::channel(false);
    let (meeting_tx, meeting_rx) = watch::channel(None);
    let (stop_tx, stop_rx) = mpsc::unbounded_channel();
    rt.spawn(async move {
        if let Err(e) =
            run_peek(tokens, warm, my_id, my_name, target, PeekFeeds { roster: roster_tx, ended: ended_tx.clone(), meeting: meeting_tx }, stop_rx).await
        {
            log::warn!("meeting roster peek: {e:#}");
            let _ = ended_tx.send(true);
        }
    });
    RosterPeek { roster: roster_rx, ended: ended_rx, meeting: meeting_rx, _stop: stop_tx }
}

/// The peek's far ends: what the attach reports to its holder.
struct PeekFeeds {
    roster: watch::Sender<Vec<CallParticipant>>,
    ended: watch::Sender<bool>,
    meeting: watch::Sender<Option<MeetingContext>>,
}

async fn run_peek(
    tokens: Arc<TokenManager>,
    warm: Arc<CallingSession>,
    my_id: String,
    my_name: String,
    target: PeekTarget,
    feeds: PeekFeeds,
    mut stop_rx: mpsc::UnboundedReceiver<()>,
) -> Result<()> {
    let PeekFeeds { roster: roster_tx, ended: ended_tx, meeting: meeting_tx } = feeds;
    let http = reqwest::Client::new();
    let warm = warm.get(&tokens).await.context("calling session")?;
    let auth = warm.auth.clone();

    // Frames for this attach: the Trouter broadcast filtered by our callAgent guid.
    let agent = uuid::Uuid::new_v4().to_string();
    let trouter_base = format!("{}/callAgent/{}/x", warm.surl.trim_end_matches('/'), agent);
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

    let chain_id = uuid::Uuid::new_v4().to_string();
    let from = ParticipantFrom {
        id: format!("8:orgid:{my_id}"),
        display_name: my_name,
        endpoint_id: uuid::Uuid::new_v4().to_string(),
        participant_id: uuid::Uuid::new_v4().to_string(),
        language_id: "en-us".into(),
    };
    let roster = Roster {
        kind: "Delta".into(),
        roster_update: format!("{}/conversation/rosterUpdate/", trouter_base.trim_end_matches('/')),
    };
    // The join envelope without a callInvitation: signaling only, as captured.
    let mut body = json!({
        "conversationRequest": {
            "subject": null,
            "roster": roster,
            "properties": ConversationProperties::default(),
            "links": CallLinks::from_base(&trouter_base),
        },
        "groupContext": null,
        "groupChat": {"threadId": target.thread_id, "messageId": "0"},
        "participants": {"from": from},
        "capabilities": null,
        "endpointCapabilities": 73463,
        "clientEndpointCapabilities": 63911658,
        "endpointMetadata": {"holographicCapabilities": 3},
        "endpointState": {
            "endpointStateSequenceNumber": 0,
            "endpointProperties": {
                "additionalEndpointProperties": {"infoShownInReportMode": "FullInformation"}
            }
        },
    });
    if let Some(organizer_id) = &target.organizer_id {
        body["meetingInfo"] = json!({
            "tenantId": tokens.tenant_id().await,
            "organizerId": organizer_id,
            "meetingType": -1,
            "isBroadcast": false,
        });
    }
    let resp = calling_headers(
        http.post(&target.conversation_url)
            .header("x-skypetoken", &auth.skype_token)
            .header("Origin", consts::ORIGIN),
        &chain_id,
    )
    .json(&body)
    .send()
    .await
    .context("roster attach POST")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if status.as_u16() == 404 {
        // "This conversation could not be resolved": the call is over.
        let _ = ended_tx.send(true);
        return Ok(());
    }
    if !status.is_success() {
        bail!("roster attach returned {status}: {}", crate::util::excerpt(&text, 300));
    }
    let parsed: serde_json::Value = serde_json::from_str(&text).context("parsing roster attach response")?;
    let _ = meeting_tx.send(MeetingContext::from_response(&parsed, Some(&target.thread_id)));
    let mut people: BTreeMap<String, CallParticipant> = BTreeMap::new();
    if let Some(parts) = parsed.pointer("/roster/participants").and_then(|p| p.as_object()) {
        for p in participants_from(parts, &from.endpoint_id) {
            people.insert(p.id.clone(), p);
        }
    }
    let _ = roster_tx.send(people.values().cloned().collect());
    log::info!("meeting roster peek attached: {} in the call", people.len());

    // Follow the roster until told to stop or the call ends.
    let mut acked = false;
    loop {
        tokio::select! {
            _ = stop_rx.recv() => break,
            frame = frames_rx.recv() => {
                let Some(frame) = frame else { break };
                if !acked {
                    if let Some(url) = extract_ack_url(&frame) {
                        acked = true;
                        let _ = calling_headers(
                            http.post(&url).header("x-skypetoken", &auth.skype_token).header("Origin", consts::ORIGIN),
                            &chain_id,
                        )
                        .json(&ack_body(&trouter_base))
                        .send()
                        .await;
                    }
                }
                if let Some(parts) = roster_from_frame(&frame, &from.endpoint_id) {
                    for p in parts {
                        people.insert(p.id.clone(), p);
                    }
                    let _ = roster_tx.send(people.values().cloned().collect());
                }
                if frame.contains("conversationEnd") {
                    let _ = ended_tx.send(true);
                    break;
                }
            }
        }
    }

    // Leave the signaling; the full envelope, else the endpoint lingers.
    let leave_url = match target.conversation_url.split_once('?') {
        Some((base, q)) => format!("{base}/leave?{q}"),
        None => format!("{}/leave", target.conversation_url),
    };
    let _ = calling_headers(
        http.post(&leave_url).header("x-skypetoken", &auth.skype_token).header("Origin", consts::ORIGIN),
        &chain_id,
    )
    .json(&json!({
        "participants": {"from": from},
        "conversationTransactionEnd": {"reason": "noError", "code": 0, "phrase": "ConversationEndNoModalityConnected"},
        "callTransactionEnd": {"code": 0, "subCode": 0, "phrase": "CallEndReasonLocalUserInitiated", "resultCategories": ["Success"]}
    }))
    .send()
    .await;
    log::info!("meeting roster peek left");
    Ok(())
}
