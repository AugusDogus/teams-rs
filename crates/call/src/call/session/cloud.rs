//! Teams meeting recording. The recorder joins through the conversation,
//! advertises its command link in the roster and confirms via meetingStates.
//! Keep requests in the call's select loop so leaving drops unfinished work.
use super::{calling_headers, decode_event, Signalling, TokenManager};
use crate::call::record::{Recorder, Status};
use crate::consts;
use reqwest::{Client, Url};
use serde_json::{json, Value};
use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const BOT: &str = "28:bdd75849-e0a6-4cce-8fc1-d7c0d4da43e5";
const RESOURCE: &str = "4580fd1d-e5a3-4f56-9ad1-aab0e3bf8f76/.default";
const WAIT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Failure {
    Restricted,
    Technical,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Waiting,
    Inviting,
    AwaitBot,
    Starting,
    Confirming,
    Recording,
    Local,
    Finished,
}

struct Meeting {
    tenant: String,
    thread: String,
    organizer: String,
    ical: Value,
    exchange: Value,
    add: Url,
    title: String,
}

#[derive(Default)]
struct Policy {
    allowed: bool,
    co_organizers: bool,
    presenters: bool,
    local: bool,
    transcript: bool,
}

impl Policy {
    fn read(v: &Value) -> Self {
        let details = &v["meetingDetails"];
        let cap = &details["meetingCapability"];
        let consent = &details["recordingConsentDetails"];
        let option = cap["recorderOption"].as_str();
        Self {
            allowed: cap["allowCloudRecording"] == true
                && details["capabilities"]["allowCloudRecording"] != false
                && matches!(
                    option,
                    Some("OrganizersAndPresentersOnly" | "OrganizersOnly" | "OrganizersAndCoOrganizersOnly")
                )
                && cap["autoRecordingOnlyEnabled"] != true,
            co_organizers: option != Some("OrganizersOnly"),
            presenters: option == Some("OrganizersAndPresentersOnly"),
            local: cap["allowLocalRecording"] == true
                && details["capabilities"]["allowLocalRecording"] != false
                && consent["explicitRecordingConsentEnabled"] == false
                && consent["consentActivelyRequired"] == false,
            transcript: cap["allowTranscription"] == true
                && details["capabilities"]["allowTranscription"] != false
                && cap["autoTranscriptionOnlyEnabled"] != true,
        }
    }
    // The local writer always transcribes its audio when the call ends.
    fn permits_fallback(&self) -> bool {
        self.local && self.transcript
    }

    fn permits(&self, role: &str) -> bool {
        self.allowed
            && (role == "organizer"
                || (role == "coOrganizer" && self.co_organizers)
                || (role == "presenter" && self.presenters))
    }
}

// Both requests carry a delegated credential. Never forward it to arbitrary
// roster URLs, redirects, or even another service behind the same proxy.
fn trusted(raw: &str, command: bool) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !(host == "api.flightproxy.teams.microsoft.com"
            || host
                .strip_prefix("api-")?
                .strip_suffix(".flightproxy.teams.microsoft.com")?
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-'))
    {
        return None;
    }
    let parts = url.path().split('/').collect::<Vec<_>>();
    let safe = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c));
    match parts.as_slice() {
        ["", "api", "v2", "ep", server, "v2", "oncommand", id]
            if command
                && url.query().is_none()
                && server.split_once(':').is_some_and(|(service, port)| {
                    service
                        .strip_suffix(".callrecorder.teams.cloud.microsoft")
                        .is_some_and(safe)
                        && port.bytes().all(|b| b.is_ascii_digit())
                        && port.parse::<u16>().is_ok_and(|port| port > 0)
                })
                && Uuid::parse_str(id).is_ok() =>
        {
            Some(url)
        }
        ["", "api", "v2", "ep", server, "conv", id, "add"]
            if !command && safe(server.strip_suffix(".conv.skype.com")?) && safe(id) =>
        {
            Some(url)
        }
        _ => None,
    }
}

type Pending = Pin<Box<dyn Future<Output = Result<(), Failure>> + Send>>;

pub(super) struct Cloud {
    recorder: Recorder,
    meeting: Option<Meeting>,
    policy: Policy,
    role: Option<String>,
    command: Option<Url>,
    phase: Phase,
    since: Option<Instant>,
    pending: Option<Pending>,
    bot_id: String,
    sequence: Option<u64>,
}

impl Cloud {
    pub fn new(recorder: &Recorder, body: &str, add: &str, sig: &Signalling<'_>) -> Option<Self> {
        let plan = recorder.cloud.as_ref()?;
        let v: Value = serde_json::from_str(body).unwrap_or_default();
        let meeting = (|| {
            let details = &v["meetingDetails"];
            let organizer = if sig.from.id.strip_prefix("8:orgid:") == v["meetingInfo"]["organizerId"].as_str() {
                sig.from.display_name.clone()
            } else {
                details["organizerUpn"].as_str().unwrap_or_default().to_owned()
            };
            Some(Meeting {
                tenant: v["meetingInfo"]["tenantId"].as_str()?.to_owned(),
                thread: v.pointer("/activeModalities/groupChat/threadId")?.as_str()?.to_owned(),
                organizer,
                ical: details["iCalUid"].clone(),
                exchange: details["exchangeId"].clone(),
                title: plan.request.title.clone(),
                add: trusted(add, false)?,
            })
        })();
        let mut cloud = Self {
            recorder: recorder.clone(),
            meeting,
            policy: Policy::default(),
            role: None,
            command: None,
            phase: Phase::Waiting,
            since: None,
            pending: None,
            bot_id: Uuid::new_v4().to_string(),
            sequence: None,
        };
        cloud.conversation(&v);
        cloud.roster(&v["roster"], sig);
        Some(cloud)
    }

    fn phase(&mut self, phase: Phase) {
        self.phase = phase;
        self.since = Some(Instant::now());
        self.pending = None;
    }

    fn fail(&mut self, why: Failure) {
        if matches!(self.phase, Phase::Recording | Phase::Finished) {
            return;
        }
        if why == Failure::Technical
            && matches!(self.phase, Phase::Inviting | Phase::Starting)
            && self.policy.permits_fallback()
            && self.recorder.cloud.as_ref().is_some_and(|p| p.fallback)
            && self.role.as_deref().is_some_and(|r| self.policy.permits(r))
        {
            self.phase(Phase::Local);
            self.recorder.fallback();
        } else {
            self.phase(Phase::Finished);
            self.recorder.report(if why == Failure::Restricted {
                Status::Restricted
            } else {
                Status::Unconfirmed
            });
        }
    }

    fn active(&mut self) {
        if self.phase != Phase::Recording {
            self.phase(Phase::Recording);
            self.recorder.report(Status::Teams);
        }
    }

    fn conversation(&mut self, v: &Value) {
        if let Some(seq) = v["sequenceNumber"].as_u64() {
            if self.sequence.is_some_and(|last| seq < last) {
                return;
            }
            self.sequence = Some(seq);
        }
        if v["meetingDetails"].is_object() {
            let previous = self.policy.transcript;
            self.policy = Policy::read(v);
            // Drop a pending request that includes newly restricted transcription.
            if previous && !self.policy.transcript && matches!(self.phase, Phase::Inviting | Phase::Starting) {
                self.fail(Failure::Restricted);
            }
        }
        match v
            .pointer("/meetingStates/cloudRecording/value/State")
            .and_then(Value::as_str)
        {
            Some("Active") => self.active(),
            Some("Inactive" | "Stopped") if self.phase == Phase::Recording => {
                self.phase(Phase::Finished);
                self.recorder.report(Status::TeamsStopped);
            }
            Some(state) if !matches!(state, "Inactive" | "Stopped") && self.phase != Phase::Recording => {
                self.fail(Failure::Unknown)
            }
            _ => {}
        }
        self.recheck();
    }

    fn recheck(&mut self) {
        if !matches!(self.phase, Phase::Recording | Phase::Finished)
            && (!self.policy.allowed
                || (self.role.is_none()
                    && matches!(
                        self.phase,
                        Phase::Inviting | Phase::AwaitBot | Phase::Starting | Phase::Local
                    ))
                || self.role.as_deref().is_some_and(|r| !self.policy.permits(r))
                || (self.phase == Phase::Local && !self.policy.permits_fallback()))
        {
            self.fail(Failure::Restricted);
        }
    }

    fn roster(&mut self, v: &Value, sig: &Signalling<'_>) {
        let Some(parts) = v["participants"].as_object() else {
            return;
        };
        for part in parts.values() {
            let id = &part["details"]["id"];
            if id == &sig.from.id && part["endpoints"].get(&sig.from.endpoint_id).is_some() {
                self.role = part["advancedMeetingRole"]
                    .as_str()
                    .filter(|_| part["state"] == "active")
                    .map(String::from);
            }
            if id != BOT || part["state"] != "active" {
                continue;
            }
            for ep in part["endpoints"].as_object().into_iter().flat_map(|m| m.values()) {
                let meta = &ep["endpointMetadata"];
                if meta.pointer("/processingModes/recording/state").and_then(Value::as_str) == Some("Active") {
                    self.active();
                } else if ep["participantId"] == self.bot_id {
                    self.command = meta["commandUrl"].as_str().and_then(|u| trusted(u, true));
                } else if matches!(
                    self.phase,
                    Phase::Waiting | Phase::Inviting | Phase::AwaitBot | Phase::Starting
                ) {
                    // Another client owns this bot. Never start a second one.
                    self.phase(Phase::Confirming);
                }
            }
        }
        self.recheck();
    }

    pub fn frame(&mut self, frame: &str, sig: &Signalling<'_>) {
        if !["rosterUpdate", "conversationUpdate", "addParticipantFailure"]
            .iter()
            .any(|s| frame.contains(s))
        {
            return;
        }
        let Some(outer) = frame
            .splitn(4, ':')
            .nth(3)
            .and_then(|v| serde_json::from_str::<Value>(v).ok())
        else {
            return;
        };
        let Some((_, v)) = outer["body"].as_str().and_then(decode_event) else {
            return;
        };
        match outer["url"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
        {
            Some("conversationUpdate") => self.conversation(&v),
            Some("rosterUpdate") => self.roster(&v, sig),
            Some("addParticipantFailure")
                if matches!(self.phase, Phase::Inviting | Phase::AwaitBot) && v.to_string().contains(&self.bot_id) =>
            {
                self.fail(Failure::Restricted)
            }
            _ => {}
        }
    }

    pub fn tick(&mut self, sig: &Signalling<'_>, tokens: &Arc<TokenManager>) {
        if matches!(self.phase, Phase::Finished | Phase::Local | Phase::Recording) {
            return;
        }
        if self.since.get_or_insert_with(Instant::now).elapsed() > WAIT {
            self.fail(Failure::Unknown);
            return;
        }
        let start = match self.phase {
            Phase::Waiting if self.role.is_some() => false,
            Phase::AwaitBot if self.command.is_some() => true,
            _ => return,
        };
        let Some(meeting) = &self.meeting else {
            self.fail(Failure::Unknown);
            return;
        };
        let (url, body) = if let Some(url) = self.command.as_ref().filter(|_| start) {
            (url.clone(), meeting.start(sig, self.policy.transcript))
        } else {
            (
                meeting.add.clone(),
                meeting.invite(sig, &self.bot_id, self.policy.transcript),
            )
        };
        let tenant = meeting.tenant.clone();
        let chain = sig.chain_id.to_owned();
        let tokens = tokens.clone();
        self.phase(if start { Phase::Starting } else { Phase::Inviting });
        self.pending = Some(Box::pin(async move {
            send(&tokens, &tenant, &chain, url, body, start).await
        }));
    }

    pub async fn poll(&mut self) {
        let result = match &mut self.pending {
            Some(f) => f.await,
            None => std::future::pending().await,
        };
        match result {
            Ok(()) if self.phase == Phase::Inviting => self.phase(Phase::AwaitBot),
            Ok(()) => self.phase(Phase::Confirming),
            Err(error) => self.fail(error),
        }
    }
}

fn features() -> Value {
    json!({"enablePPTSharing":true,"intermediateLiveCaptions":false,"actionItemsEnabled":false,
        "enableEmailAndMeetingLanguageModel":true,"ceoSummit":false,"useUnmixedAudio":true,"enableTranscriptMeetingChaptering":false})
}

impl Meeting {
    fn invite(&self, sig: &Signalling<'_>, bot_id: &str, transcript: bool) -> Value {
        let base = sig.trouter_base.trim_end_matches('/');
        json!({
            "disableUnmute":false,"participants":{"from":sig.from,"to":[{"id":BOT,"participantId":bot_id}]},
            "participantInvitationData":{"botData":{
                "meetingTitle":"","clientInfo":"Teams-R3.6","callId":sig.chain_id,"threadId":self.thread,
                "recorderFeatures":features(),"mode":if transcript {"RecordingAndTranscription"} else {"RecordingOnly"},
                "iCalUid":self.ical,"consumerType":"Teams","spokenLanguage":"","exchangeId":self.exchange,"meetingOrganizer":self.organizer
            }},
            "replacementDetails":null,"groupContext":null,"groupChat":{"threadId":self.thread,"messageId":null},
            "links":{"addParticipantSuccess":format!("{base}/conversation/addParticipantSuccess/"),
                "addParticipantFailure":format!("{base}/conversation/addParticipantFailure/")}
        })
    }

    fn start(&self, sig: &Signalling<'_>, transcript: bool) -> Value {
        let now = chrono::Utc::now();
        let file = format!(
            "{}-{}-Meeting Recording",
            self.title.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_"),
            now.format("%Y%m%d_%H%M%S")
        );
        let mut modes = vec!["recording"];
        if transcript {
            modes.push("realTimeTranscript");
        }
        json!({"timestamp":now.to_rfc3339_opts(chrono::SecondsFormat::Millis,true),"participantMri":sig.from.id,
            "participantLegId":sig.from.participant_id,"action":"start","processingModes":modes,
            "actionParameters":{"recordingFeatures":features(),"recordingStorageSettings":[{
                "StorageType":"OnedriveForBusiness","StorageLocation":"Recordings","FileName":file}],
                "iCalUid":self.ical,"correlationId":Uuid::new_v4().to_string(),"meetingTitle":self.title,
                "exchangeId":self.exchange,"meetingOrganizer":self.organizer,"recordingMode":"Normal",
                "spokenLanguage":"en-us","type":"start"},"participantSkypeToken":""})
    }
}

async fn send(
    tokens: &TokenManager,
    tenant: &str,
    chain: &str,
    url: Url,
    mut body: Value,
    start: bool,
) -> Result<(), Failure> {
    if tenant.is_empty() || !tenant.eq_ignore_ascii_case(&tokens.tenant_id().await) {
        return Err(Failure::Restricted);
    }
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| Failure::Unknown)?;
    let token = tokens.token(RESOURCE).await.map_err(|_| Failure::Restricted)?;
    let request = calling_headers(client.post(url).header("Origin", consts::ORIGIN), chain);
    let request = if start {
        request
            .bearer_auth(token)
            .header("requestid", Uuid::new_v4().to_string())
    } else {
        body["participantInvitationData"]["botData"]["initiatorUserToken"] = Value::String(token);
        request.bearer_auth(
            tokens
                .token(consts::RES_CHATSVC)
                .await
                .map_err(|_| Failure::Restricted)?,
        )
    };
    let status = request
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() {
                Failure::Technical
            } else {
                Failure::Unknown
            }
        })?
        .status();
    log::info!(
        "Teams recording {} returned {status}",
        if start { "command" } else { "invitation" }
    );
    match status.as_u16() {
        200..=299 => Ok(()),
        429 | 503 => Err(Failure::Technical),
        401 | 403 => Err(Failure::Restricted),
        _ => Err(Failure::Unknown),
    }
}

#[cfg(test)]
#[path = "cloud_tests.rs"]
mod tests;
