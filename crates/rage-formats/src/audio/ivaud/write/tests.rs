use super::*;

fn tone(n: usize, height: f32) -> Vec<i16> {
    (0..n).map(|i| ((i as f32 * 0.05).sin() * height) as i16).collect()
}

fn mono(samples: Vec<i16>) -> Pcm {
    Pcm { sample_rate: 32_000, channels: 1, samples }
}

fn sound(hash: u32, codec: u32, loop_start: Option<u32>, samples: &[i16]) -> Sound {
    let mut s = Sound {
        hash,
        samples: 0,
        loop_start: None,
        rate: 0,
        headroom: 282,
        codec,
        more: vec![],
        data: vec![],
        entries: 1,
    };
    if codec == IMA {
        s.more = vec![0xAB; 0x18];
    }
    s.set(samples, 24_000).unwrap();
    s.loop_start = loop_start;
    s
}

fn marker(hash: u32, times: &[u32]) -> Marker {
    let mut words = vec![MARKERS, times.len() as u32 * 16];
    words.extend(times.iter().flat_map(|t| [0x08DB_A0F8, 7, 0, *t]));
    Marker { hash, data: words.iter().flat_map(|w| w.to_le_bytes()).collect() }
}

fn bank() -> SoundFile {
    let sounds = vec![
        sound(0xBEEF, PCM16, Some(0), &tone(3000, 9000.0)),
        sound(0x0012, IMA, None, &tone(9002, 9000.0)),
        sound(0xCAFE, IMA, Some(500), &tone(1000, 9000.0)),
    ];
    SoundFile { kind: Kind::Bank, sounds, markers: vec![marker(9, &[1]), marker(3, &[])] }
}

fn stream(channels: usize, samples: usize) -> SoundFile {
    let sounds = (0..channels).map(|c| sound(c as u32 + 1, IMA, None, &tone(samples, 5000.0 + c as f32))).collect();
    SoundFile { kind: Kind::Stream { block_size: 0x7C800 }, sounds, markers: vec![marker(1, &[500, 60_000])] }
}

/// How far decoded samples are from what was encoded, at most.
fn error(a: &[i16], b: &[i16]) -> i32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (i32::from(*x) - i32::from(*y)).abs()).max().unwrap()
}

#[test]
fn a_bank_reads_back_as_written() {
    let file = bank().write().unwrap();
    assert_eq!(file.len() % UNIT, 0);
    // The table is sorted by hash, the sounds keep their order.
    assert_eq!([0x24, 0x34, 0x44].map(|at| u32_at(&file, at).unwrap()), [0x12, 0xBEEF, 0xCAFE]);
    assert_eq!(SoundFile::for_writing(&file).unwrap(), bank());
    let decoded = SoundFile::parse(&file).unwrap().sounds[1].decode().unwrap();
    // Like the game's, sounds start with the smallest step, which takes a moment to grow.
    assert!(error(&decoded[50..], &tone(9002, 9000.0)[50..]) < 700);
}

#[test]
fn streams_read_back_as_written() {
    // Units per block: 247, 123 (a copy behind channel 0), 82, 49.
    for (channels, units) in [(1, 247), (2, 123), (3, 82), (5, 49)] {
        let samples = units * STATE_EVERY + 5002;
        let before = stream(channels, samples);
        let file = before.write().unwrap();
        assert_eq!((u32_at(&file, 0x08).unwrap(), file.len() % UNIT), (2, 0), "{channels} channels");
        assert_eq!(SoundFile::for_writing(&file).unwrap(), before);
        // And the player's reader hears the same.
        let heard = crate::ivaud::decode(&file).unwrap();
        assert_eq!((usize::from(heard.channels), heard.samples.len()), (channels, samples * channels));
        let last: Vec<i16> = heard.samples.iter().skip(channels - 1).step_by(channels).copied().collect();
        assert_eq!(last, before.sounds[channels - 1].decode().unwrap());
    }
}

#[test]
fn a_sound_of_a_bank_gets_new_audio() {
    let mut file = bank();
    file.replace(0xCAFE, &mono(tone(400, 20_000.0))).unwrap();
    file.replace(0xBEEF, &mono(vec![1, -2, 3])).unwrap();
    let back = SoundFile::parse(&file.write().unwrap()).unwrap();
    assert_eq!(back, file);
    assert_eq!(back.sounds[0].decode().unwrap(), [1, -2, 3]);
    assert_eq!((back.sounds[0].rate, back.sounds[0].codec_name()), (32_000, "PCM".into()));
    assert_eq!((back.sounds[2].loop_start, back.sounds[2].samples), (Some(0), 400), "the loop was behind the end");
    assert!(error(&back.sounds[2].decode().unwrap()[50..], &tone(400, 20_000.0)[50..]) < 1500);
    assert_eq!(back.sounds[1], bank().sounds[1]);
}

#[test]
fn a_stream_gets_new_audio() {
    let mut file = stream(2, 10_000);
    let left = tone(700_000, 3000.0);
    let both = left.iter().flat_map(|s| [*s, 0]).collect();
    assert!(file.replace_stream(&Pcm { sample_rate: 32_000, channels: 2, samples: both }).unwrap());
    let heard = crate::ivaud::decode(&file.write().unwrap()).unwrap();
    assert_eq!((heard.sample_rate, heard.samples.len()), (32_000, 1_400_000));
    assert!(heard.samples.iter().skip(1).step_by(2).all(|s| s.abs() < 8));
    // 21.875 seconds: the marker at a minute moved to the end.
    assert_eq!(file.markers, [marker(1, &[500, 21_875])]);
    assert!(!file.replace_stream(&mono(left)).unwrap());
    assert_eq!(file.sounds[0].data, file.sounds[1].data, "one channel goes to both");
}

#[test]
fn audio_that_does_not_fit_is_refused() {
    let refused = |r: Result<(), IvaudError>| r.unwrap_err().to_string();
    let mut file = bank();
    assert!(refused(file.replace(1, &mono(vec![0]))).contains("no sound 00000001"));
    assert!(refused(file.replace(0x12, &mono(vec![]))).contains("empty"));
    let fast = Pcm { sample_rate: 96_000, channels: 1, samples: vec![0] };
    assert!(refused(file.replace(0x12, &fast)).contains("96000"));
    let stereo = Pcm { sample_rate: 32_000, channels: 2, samples: vec![0, 0] };
    assert!(refused(file.replace(0x12, &stereo)).contains("mono"));
    assert!(refused(file.replace_stream(&stereo).map(|_| ())).contains("channels"));
    assert!(refused(stream(3, 10).replace_stream(&stereo).map(|_| ())).contains("this stream has 3"));
    assert_eq!(file, bank());
}

#[test]
fn files_with_another_layout_are_refused() {
    let mut file = bank().write().unwrap();
    let last = file.len() - 1;
    file[last] = 1;
    assert!(SoundFile::parse(&file).is_ok());
    assert!(SoundFile::for_writing(&file).unwrap_err().to_string().contains("layout"));
    assert!(SoundFile::parse(&file[..0x30]).is_err());
    assert!(SoundFile::parse(&[0; 0x40]).is_err());
    let cut = stream(2, 600_000).write().unwrap();
    assert!(SoundFile::parse(&cut[..0x1000]).is_err());
}

#[test]
fn a_sound_of_another_codec_becomes_adpcm() {
    let mut s = sound(1, PCM16, None, &[5, 6]);
    s.codec = 0x200;
    assert!(s.decode().is_err());
    s.set(&tone(5000, 100.0), 44_100).unwrap();
    assert_eq!((s.codec_name(), s.more.len()), ("IMA ADPCM".into(), 0x18 + 3));
    assert_eq!(s.decode().unwrap().len(), 5000);
}

#[test]
fn an_odd_number_of_samples_becomes_even() {
    let s = sound(1, IMA, None, &[5, 6, 7]);
    assert_eq!((s.samples, s.data.len(), s.decode().unwrap().len()), (4, 2, 4));
    // The game's own files leave the last sample out.
    let mut file = stream(2, 5002);
    for s in &mut file.sounds {
        s.samples -= 1;
        s.more[0x08..0x0C].copy_from_slice(&5001u32.to_le_bytes());
        s.data.pop();
    }
    assert_eq!(SoundFile::for_writing(&file.write().unwrap()).unwrap(), file);
}

#[test]
fn a_sound_listed_several_times_stays_so() {
    let mut file = bank();
    file.sounds[1].entries = 3;
    let written = file.write().unwrap();
    assert_eq!(u32_at(&written, 0x10).unwrap(), 5);
    assert_eq!(SoundFile::for_writing(&written).unwrap(), file);
}
