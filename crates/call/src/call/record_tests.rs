use super::*;

fn request(case: &str) -> Request {
    let dir = std::env::temp_dir().join(format!("teams-record-{case}-{}", std::process::id()));
    Request { dir, title: "Stand-up".into(), thread: None, me: "Theo Hartley".into() }
}

fn monitor() -> (Report, mpsc::Receiver<Status>) {
    let (tx, rx) = mpsc::channel();
    let notify = Arc::new(move |status| tx.send(status).unwrap());
    (Report { notify, status: None, connected: None, last_audio: None }, rx)
}

#[test]
fn audio_is_readable_before_hangup() {
    let request = request("checkpoint");
    let dir = request.dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    let (report, events) = monitor();
    let mut writer = Writer::open(request, report);
    assert!(events.try_recv().is_err());
    writer.take(Tap::Audio { side: Side::Me, t_ms: 20, pcm: vec![1; 960] });
    let track = hound::WavReader::open(dir.join("me.wav")).unwrap();
    assert_eq!(track.duration(), 960);
    assert_eq!(events.try_recv(), Ok(Status::Recording));
    writer.take(Tap::Audio { side: Side::Me, t_ms: 1020, pcm: vec![2; 960] });
    assert_eq!(hound::WavReader::open(dir.join("me.wav")).unwrap().duration(), 1020 * 48);
    assert!(writer.finish());
    assert!(events.try_recv().is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_track_warns_once_and_preserves_the_other_side() {
    let request = request("partial");
    let dir = request.dir.clone();
    std::fs::create_dir_all(dir.join("me.wav")).unwrap();
    let (report, events) = monitor();
    let mut writer = Writer::open(request, report);
    assert_eq!(events.try_recv(), Ok(Status::Failed));
    writer.take(Tap::Audio { side: Side::Others, t_ms: 20, pcm: vec![3; 960] });
    assert!(writer.finish());
    assert!(events.try_recv().is_err());
    assert_eq!(hound::WavReader::open(dir.join("others.wav")).unwrap().duration(), 960);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn connected_audio_stalls_warn_once_and_recover_on_write() {
    let request = request("stall");
    let dir = request.dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    let (report, events) = monitor();
    let mut writer = Writer::open(request, report);
    writer.report.check_audio(Instant::now() + Duration::from_secs(20));
    assert!(events.try_recv().is_err(), "a ringing call has no media yet");
    writer.take(Tap::Connected);
    writer.take(Tap::Audio { side: Side::Me, t_ms: 0, pcm: vec![] });
    let connected = writer.report.connected.unwrap();
    for seconds in [10, 11] {
        writer.report.check_audio(connected + Duration::from_secs(seconds));
    }
    assert_eq!(events.try_recv(), Ok(Status::NoAudio));
    writer.take(Tap::Audio { side: Side::Others, t_ms: 20, pcm: vec![3; 960] });
    assert_eq!(events.try_recv(), Ok(Status::Recording));
    writer.report.check_audio(Instant::now() + Duration::from_secs(11));
    assert_eq!(events.try_recv(), Ok(Status::NoAudio));
    assert!(writer.finish());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_connected_call_ending_without_audio_skips_transcription_and_warns() {
    let request = request("empty");
    let dir = request.dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    let (report, events) = monitor();
    let mut writer = Writer::open(request, report);
    writer.take(Tap::Connected);
    assert!(!writer.finish());
    assert_eq!(events.try_recv(), Ok(Status::NoAudio));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn directory_failure_is_reported_before_join() {
    let mut request = request("blocked");
    let file = request.dir.clone();
    std::fs::write(&file, b"occupied").unwrap();
    request.dir.push("call");
    let (tx, events) = mpsc::channel();
    assert!(start(request, move |status| tx.send(status).unwrap()).is_none());
    assert_eq!(events.try_recv(), Ok(Status::Failed));
    std::fs::remove_file(file).unwrap();
}

#[test]
fn a_rejoin_never_overwrites_the_first_recording() {
    let dir = request("rejoin").dir;
    let first = reserve_dir(&dir).unwrap();
    let next = reserve_dir(&dir).unwrap();
    assert_ne!(first, next);
    std::fs::remove_dir(first).unwrap();
    std::fs::remove_dir(next).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_full_disk_is_reported_instead_of_claiming_audio_was_saved() {
    let request = request("disk");
    let dir = request.dir.clone();
    std::fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink("/dev/full", dir.join("others.wav")).unwrap();
    let (report, events) = monitor();
    let mut writer = Writer::open(request, report);
    writer.take(Tap::Connected);
    writer.take(Tap::Audio { side: Side::Others, t_ms: 20, pcm: vec![3; 960] });
    assert_eq!(events.try_recv(), Ok(Status::Failed));
    assert!(!writer.finish());
    assert!(events.try_recv().is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_writer_reports_a_missing_stream_even_after_the_call_handle_drops() {
    let request = request("disconnected");
    let dir = request.dir.clone();
    let (tx, events) = mpsc::channel();
    let recorder = start(request, move |status| tx.send(status).unwrap()).unwrap();
    recorder.connected();
    drop(recorder);
    assert_eq!(events.recv_timeout(Duration::from_secs(5)), Ok(Status::NoAudio));
    assert_eq!(events.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected));
    std::fs::remove_dir_all(dir).unwrap();
}
