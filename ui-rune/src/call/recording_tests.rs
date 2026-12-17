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
