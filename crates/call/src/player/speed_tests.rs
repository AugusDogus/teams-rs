use super::speed::Sound;

#[test]
fn double_speed_advances_two_source_frames_per_sample_without_doubling_pitch() {
    let mut sound = Sound::default();
    // 200 Hz stereo, opposite polarity. Cross a callback boundary mid-splice.
    let wave = |i: usize| (std::f32::consts::TAU * (i % 240) as f32 / 240.0).sin();
    for i in 0..4800 {
        let s = wave(i);
        sound.samples.extend([s, -s]);
    }
    let mut samples = [0.0; 1920];
    for chunk in samples.chunks_mut(320) {
        assert_eq!(sound.render(chunk, 2, 48000, 1.0, 8), 320);
    }
    for (i, frame) in samples.chunks(2).enumerate() {
        assert!((frame[0] - wave(i)).abs() < 0.001);
        assert_eq!(frame[0], -frame[1]);
    }
    assert_eq!(sound.render(&mut samples, 2, 48000, 1.0, 4), 960);
    assert_eq!(sound.samples.len(), (4800 - 1920 - 960) * 2);
    sound.render(&mut samples[..30], 2, 48000, 1.0, 8);
    sound.clear();
    sound.samples.extend([0.5, 0.25]);
    assert_eq!(sound.render(&mut samples, 2, 48000, 1.0, 8), 1);
    assert_eq!(&samples[..4], &[0.5, 0.25, 0.0, 0.0]);
}

#[test]
fn selected_rates_keep_pitch_and_track_source_time_across_callbacks() {
    for quarters in 2..=8 {
        let mut sound = Sound::default();
        let wave = |i: usize| (std::f32::consts::TAU * (i % 240) as f32 / 240.0).sin();
        sound.samples.extend((0..100_000).map(wave));
        let mut samples = vec![0.0; 48_000];
        let mut played = 0;
        for chunk in samples.chunks_mut(137) {
            played += sound.render(chunk, 1, 48_000, 1.0, quarters);
        }
        assert!(played.abs_diff(12_000 * u64::from(quarters)) <= 240, "{quarters}/4: {played}");
        assert!(samples.iter().enumerate().all(|(i, &s)| (s - wave(i)).abs() < 0.001));
    }
}
