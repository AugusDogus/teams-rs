use super::{link::Recording, scenes};
use crate::testing::{element, keys, runtime, settle};

#[test]
fn prejoin_shows_when_recording_is_off_and_which_calls_it_covers() {
    let mut rt = runtime(scenes::prejoin().0);
    settle(&mut rt);
    assert!(element(&rt, "prejoin-subtitle").text.unwrap().starts_with("Automatic recording is off"));
    rt.update(|s, _| s.m.write().prefs.record_calls = true);
    settle(&mut rt);
    assert_eq!(element(&rt, "prejoin-subtitle").text.as_deref(), Some("This call will record locally. Let everyone know."));
}

#[test]
fn the_badge_tracks_the_writer_even_when_preferences_change() {
    let (s, call) = scenes::call_of(2);
    let mut rt = runtime(s);
    settle(&mut rt);
    assert_eq!(element(&rt, "call-recording").label.as_deref(), Some("Recording off"));
    rt.update(|s, _| s.m.write().prefs.record_calls = true);
    settle(&mut rt);
    assert_eq!(element(&rt, "call-recording").label.as_deref(), Some("Recording off"), "a setting alone cannot confirm a recording");
    for (state, label) in [
        (Recording::Starting, "Starting recording…"),
        (Recording::Active, "Recording locally"),
        (Recording::NoAudio, "No audio to record"),
        (Recording::Active, "Recording locally"),
        (Recording::Teams, "Recording in Teams"),
        (Recording::TeamsStopped, "Recording stopped"),
        (Recording::Restricted, "Recording restricted"),
        (Recording::Unconfirmed, "Recording unconfirmed"),
        (Recording::Failed, "Recording error"),
    ] {
        call.with(|c| c.recording = state);
        assert!(rt.state.tick_call());
        rt.update(|s, _| s.m.write().prefs.record_calls = false);
        settle(&mut rt);
        let status = element(&rt, "call-recording");
        assert_eq!(status.role, "status");
        assert_eq!(status.label.as_deref(), Some(label));
        if state == Recording::Starting {
            assert!(!rt.elements().iter().any(|e| e.text.as_deref() == Some(label)));
        }
    }
    rt.update(|s, _| s.end_call());
    settle(&mut rt);
    assert!(keys(&rt, "call-recording").is_empty());
}

#[cfg(feature = "calls")]
#[test]
fn recorded_roster_keeps_silent_and_departed_people_for_only_this_occurrence() {
    for leave_here in [true, false] {
        let (mut s, call) = scenes::call_of(3);
        call.with(|c| c.recording = Recording::Teams);
        s.tick_call();
        let at = chrono::Utc::now().timestamp_millis();
        call.with(|c| {
            c.roster[1].active = false;
            c.recording = Recording::TeamsStopped;
        });
        s.tick_call();
        if leave_here {
            s.end_call();
        } else {
            call.with(|c| c.status = Some(super::link::CallStatus::Ended));
            s.tick_call();
        }
        let m = s.m.read();
        let history = m.call.history.as_ref().unwrap();
        let thread = scenes::MEETING_THREAD;
        let roster = history.matching(&m.me.id, thread, at).unwrap();
        assert_eq!(roster.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Sloane Avery", "Clara Whitmore"]);
        assert!(history.matching("another", thread, at).is_none());
        assert!(history.matching(&m.me.id, "another", at).is_none());
        assert!(history.matching(&m.me.id, thread, at - 86_400_000).is_none());
        drop(m);
        s.m.write().call.history = None;
        s.load_attendance();
        let m = s.m.read();
        assert_eq!(m.call.history.as_ref().unwrap().matching(&m.me.id, thread, at).unwrap().len(), 2);
    }
}

#[cfg(feature = "calls")]
#[test]
fn unconfirmed_recordings_leave_no_roster_in_history() {
    let (mut s, call) = scenes::call_of(3);
    call.with(|c| c.recording = Recording::Unconfirmed);
    s.tick_call();
    s.end_call();
    assert!(s.m.read().call.history.is_none());
}
