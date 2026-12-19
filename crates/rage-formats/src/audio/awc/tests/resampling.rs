use super::*;

fn tone(frames: usize, rate: u32, hz: f64, channels: u16) -> Pcm {
    let mut samples = Vec::new();
    for i in 0..frames {
        let v = (10000.0 * (i as f64 * std::f64::consts::TAU * hz / f64::from(rate)).sin()) as i16;
        samples.extend(std::iter::repeat_n(v, usize::from(channels)));
    }
    Pcm { sample_rate: rate, channels, samples }
}

/// The largest difference to the ideal tone, away from the ends (where the filter lacks neighbours).
fn error(pcm: &Pcm, hz: f64) -> i32 {
    let ch = usize::from(pcm.channels);
    let frames = pcm.samples.len() / ch;
    (200..frames - 200)
        .map(|i| {
            let ideal = 10000.0 * (i as f64 * std::f64::consts::TAU * hz / f64::from(pcm.sample_rate)).sin();
            (ideal - f64::from(pcm.samples[i * ch])).abs() as i32
        })
        .max()
        .unwrap()
}

#[test]
fn a_tone_keeps_its_pitch_when_the_rate_changes() {
    for (from, to) in [(44100, 48000), (22050, 48000), (48000, 44100), (96000, 48000), (48000, 8000)] {
        let out = tone(20000, from, 440.0, 1).resampled(to);
        let expected = (20000.0 * f64::from(to) / f64::from(from)).round() as usize;
        assert_eq!((out.sample_rate, out.samples.len()), (to, expected), "{from} -> {to}");
        assert!(error(&out, 440.0) < 120, "{from} -> {to}: {}", error(&out, 440.0));
    }
}

#[test]
fn what_the_new_rate_cannot_hold_is_filtered_out() {
    // 20 kHz at 48 kHz has no place at 16 kHz (Nyquist 8 kHz): it must not come back as a lower tone.
    let out = tone(20000, 48000, 20000.0, 1).resampled(16000);
    let peak = out.samples[200..out.samples.len() - 200].iter().map(|s| s.abs()).max().unwrap();
    assert!(peak < 300, "{peak}");
}

#[test]
fn channels_stay_apart_and_the_same_rate_is_untouched() {
    let stereo =
        Pcm { sample_rate: 44100, channels: 2, samples: (0..2000).flat_map(|i| [1000, -(i % 50) as i16]).collect() };
    let out = stereo.resampled(48000);
    assert_eq!(out.channels, 2);
    assert!(out.samples.chunks(2).skip(50).take(500).all(|f| f[0] == 1000), "a constant stays constant");
    assert_eq!(stereo.resampled(44100).samples, stereo.samples);
}

#[test]
fn stereo_is_mixed_to_the_average() {
    let stereo = Pcm { sample_rate: 8000, channels: 2, samples: vec![1000, 3000, -5, -6, 32767, 32767] };
    let mono = stereo.mixed_to_mono();
    assert_eq!((mono.channels, mono.sample_rate), (1, 8000));
    assert_eq!(mono.samples, [2000, -6, 32767]);
    assert_eq!(mono.mixed_to_mono().samples, [2000, -6, 32767]);
}
