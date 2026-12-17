use super::*;
use crate::call::{join::ParticipantFrom, record};
use std::sync::mpsc;

const ADD: &str = "https://api.flightproxy.teams.microsoft.com/api/v2/ep/conv-uswe-02-prod-aks.conv.skype.com/conv/example/add?i=1&e=2";
const COMMAND: &str = "https://api-uswe.flightproxy.teams.microsoft.com/api/v2/ep/rec01.callrecorder.teams.cloud.microsoft:8192/v2/oncommand/38937763-4be5-4f1b-bc31-30133fe616a3";

fn meeting() -> Value {
    json!({
        "meetingInfo":{"tenantId":"fx","organizerId":"theo"},
        "activeModalities":{"groupChat":{"threadId":"standup"}},
        "meetingDetails":{
            "meetingCapability":{"allowCloudRecording":true,"allowTranscription":true,
                "allowLocalRecording":true,"recorderOption":"OrganizersAndPresentersOnly"},
            "recordingConsentDetails":{"explicitRecordingConsentEnabled":false,"consentActivelyRequired":false}
        },
        "roster":{"participants":{"self":{"details":{"id":"8:orgid:theo"},"state":"active",
            "endpoints":{"ep":{}},"advancedMeetingRole":"organizer"}}}
    })
}

fn with_signal<T>(f: impl FnOnce(&Signalling<'_>) -> T) -> T {
    let from = ParticipantFrom {
        id: "8:orgid:theo".into(),
        display_name: "Theo Hartley".into(),
        endpoint_id: "ep".into(),
        participant_id: "leg".into(),
        language_id: "en-us".into(),
    };
    f(&Signalling {
        http: &Client::new(),
        skype_token: "",
        chain_id: "chain",
        trouter_base: "https://larkspur.example",
        from: &from,
    })
}

fn setup(v: Value, fallback: bool) -> (Cloud, mpsc::Receiver<Status>) {
    let (tx, rx) = mpsc::channel();
    let request = record::Request {
        dir: std::env::temp_dir().join(Uuid::new_v4().to_string()),
        title: "Stand-up".into(),
        thread: None,
        me: "Theo Hartley".into(),
    };
    let recorder = record::teams(request, fallback, move |s| {
        let _ = tx.send(s);
    });
    let cloud = with_signal(|sig| Cloud::new(&recorder, &v.to_string(), ADD, sig)).unwrap();
    (cloud, rx)
}

fn updated(state: &str, seq: u64) -> Value {
    json!({"sequenceNumber":seq,"meetingStates":{"cloudRecording":{"value":{"State":state}}}})
}

#[test]
fn an_existing_recording_is_never_restarted() {
    let mut v = meeting();
    v["meetingStates"] = updated("Active", 1)["meetingStates"].take();
    let (mut c, rx) = setup(v, true);
    assert_eq!(c.phase, Phase::Recording);
    assert_eq!(rx.try_recv(), Ok(Status::Teams));
    c.conversation(&updated("Active", 2));
    c.conversation(&updated("Stopped", 3));
    c.conversation(&updated("Active", 2));
    assert_eq!(rx.try_recv(), Ok(Status::TeamsStopped));
    assert_eq!(c.phase, Phase::Finished);
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_command_is_only_for_the_invited_recorder_and_allowed_modes() {
    let (mut c, _) = setup(meeting(), false);
    let mut roster = json!({"participants":{"bot":{"details":{"id":BOT},"state":"active",
        "endpoints":{"rec":{"participantId":"another","endpointMetadata":{"commandUrl":COMMAND}}}}}});
    with_signal(|sig| {
        c.roster(&roster, sig);
        assert!(c.command.is_none());
        assert_eq!(c.phase, Phase::Confirming);
        roster["participants"]["bot"]["endpoints"]["rec"]["participantId"] = json!(c.bot_id);
        c.roster(&roster, sig);
        assert_eq!(c.command.as_ref().map(Url::as_str), Some(COMMAND));
        let m = c.meeting.as_ref().unwrap();
        assert_eq!(
            m.start(sig, true)["processingModes"],
            json!(["recording", "realTimeTranscript"])
        );
        assert_eq!(m.start(sig, false)["processingModes"], json!(["recording"]));
        assert_eq!(
            m.invite(sig, &c.bot_id, false)["participantInvitationData"]["botData"]["mode"],
            "RecordingOnly"
        );
    });
}

#[test]
fn restricted_or_ambiguous_results_never_create_local_files() {
    for (failure, fallback, local, consent) in [
        (Failure::Restricted, true, true, json!(false)),
        (Failure::Unknown, true, true, json!(false)),
        (Failure::Technical, false, true, json!(false)),
        (Failure::Technical, true, false, json!(false)),
        (Failure::Technical, true, true, json!(true)),
        (Failure::Technical, true, true, Value::Null),
    ] {
        let mut v = meeting();
        v["meetingDetails"]["meetingCapability"]["allowLocalRecording"] = json!(local);
        v["meetingDetails"]["recordingConsentDetails"]["explicitRecordingConsentEnabled"] = consent;
        let (mut c, rx) = setup(v, fallback);
        assert_eq!(c.phase, Phase::Waiting);
        c.phase(Phase::Inviting);
        c.fail(failure);
        assert!(matches!(rx.try_recv(), Ok(Status::Restricted | Status::Unconfirmed)));
        assert_eq!(c.phase, Phase::Finished);
        assert!(!c.recorder.cloud.as_ref().unwrap().request.dir.exists());
    }
}

#[test]
fn recording_only_never_falls_back_to_the_automatic_local_transcriber() {
    let mut v = meeting();
    v["meetingDetails"]["meetingCapability"]["allowTranscription"] = json!(false);
    let (mut c, rx) = setup(v, true);
    assert_eq!(c.phase, Phase::Waiting);
    assert!(!c.policy.transcript);
    c.phase(Phase::Starting);
    c.fail(Failure::Technical);
    assert_eq!(rx.try_recv(), Ok(Status::Unconfirmed));
    assert!(!c.recorder.writing());
}

#[test]
fn organizer_and_presenter_limits_apply_even_during_start() {
    for (role, option) in [
        ("attendee", "OrganizersAndPresentersOnly"),
        ("coOrganizer", "OrganizersOnly"),
        ("presenter", "OrganizersAndCoOrganizersOnly"),
    ] {
        let (mut c, rx) = setup(meeting(), true);
        c.phase(Phase::Starting);
        c.role = Some(role.into());
        let mut v = meeting();
        v["meetingDetails"]["meetingCapability"]["recorderOption"] = json!(option);
        c.conversation(&v);
        assert_eq!(rx.try_recv(), Ok(Status::Restricted));
        assert_eq!(c.phase, Phase::Finished);
    }
}

#[test]
fn fallback_starts_only_after_failure_and_stops_on_late_confirmation() {
    let (mut c, rx) = setup(meeting(), true);
    let dir = c.recorder.cloud.as_ref().unwrap().request.dir.clone();
    c.recorder.connected();
    c.recorder.audio(record::Side::Me, &[0; 960]);
    assert!(!dir.exists());
    c.phase(Phase::Inviting);
    c.fail(Failure::Technical);
    assert_eq!(rx.try_recv(), Ok(Status::Fallback));
    assert!(dir.exists());
    assert!(c.recorder.writing());
    c.conversation(&updated("Active", 2));
    assert_eq!(rx.try_recv(), Ok(Status::Teams));
    assert_eq!(c.phase, Phase::Recording);
    assert!(!c.recorder.writing());
    // The detached writer closes without any samples or a transcription.
    let start = Instant::now();
    loop {
        if std::fs::read(dir.join("meta.json")).is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains("\"ended\""))
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn delegated_tokens_stay_on_the_expected_microsoft_routes() {
    assert!(trusted(ADD, false).is_some());
    assert!(trusted(COMMAND, true).is_some());
    assert!(trusted(&COMMAND.replace(":8192", ":10001"), true).is_some());
    for other in [
        COMMAND.replace("https:", "http:"),
        COMMAND.replace("api-uswe.", "evil."),
        COMMAND.replace("cloud.microsoft", "cloud.microsoft.example"),
        COMMAND.replace("8192", "0"),
        COMMAND.replace("oncommand", "elsewhere"),
        format!("{COMMAND}?url=other"),
    ] {
        assert!(trusted(&other, true).is_none());
    }
    assert!(trusted(ADD, true).is_none());
    assert!(trusted(COMMAND, false).is_none());
}
