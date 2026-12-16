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
        assert_eq!(sound.render(chunk, 2, 48000, 1.0, true), 320);
    }
    for (i, frame) in samples.chunks(2).enumerate() {
        assert!((frame[0] - wave(i)).abs() < 0.001);
        assert_eq!(frame[0], -frame[1]);
    }
    assert_eq!(sound.render(&mut samples, 2, 48000, 1.0, false), 960);
    assert_eq!(sound.samples.len(), (4800 - 1920 - 960) * 2);
    sound.render(&mut samples[..30], 2, 48000, 1.0, true);
    sound.clear();
    sound.samples.extend([0.5, 0.25]);
    assert_eq!(sound.render(&mut samples, 2, 48000, 1.0, true), 1);
    assert_eq!(&samples[..4], &[0.5, 0.25, 0.0, 0.0]);
}
