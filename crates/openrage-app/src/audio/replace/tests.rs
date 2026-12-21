use super::*;
use rage_formats::awc::{CHUNK_DATA, CHUNK_FORMAT};

/// A GTA V container of PCM sounds (id, samples, rate).
fn container(sounds: &[(u32, &[i16], u16)]) -> Awc {
    let head = 16 + sounds.len() * 4 + sounds.len() * 2 * 8;
    let mut table = Vec::new();
    let mut body = Vec::new();
    let mut words = Vec::new();
    for (id, samples, rate) in sounds {
        words.extend_from_slice(&(id | 2 << 29).to_le_bytes());
        let mut format = vec![0u8; 20];
        format[0..4].copy_from_slice(&(samples.len() as u32).to_le_bytes());
        format[8..10].copy_from_slice(&rate.to_le_bytes());
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        for (kind, bytes) in [(CHUNK_FORMAT, format), (CHUNK_DATA, data)] {
            let at = head + body.len();
            table.extend_from_slice(&(((kind as u64) << 56) | ((bytes.len() as u64) << 28) | at as u64).to_le_bytes());
            body.extend_from_slice(&bytes);
        }
    }
    let mut out = b"ADAT".to_vec();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0xFF00u16.to_le_bytes());
    out.extend_from_slice(&(sounds.len() as u32).to_le_bytes());
    out.extend_from_slice(&(head as u32).to_le_bytes());
    out.extend(words);
    out.extend(table);
    out.extend(body);
    Awc::parse(out, None).unwrap()
}

fn wav(name: &str, channels: u16, rate: u32, samples: &[i16]) -> (String, Vec<u8>) {
    (name.to_owned(), Pcm { sample_rate: rate, channels, samples: samples.to_vec() }.to_wav())
}

fn siren() -> u32 {
    rage_core::hash::joaat("siren_loop") & 0x1FFF_FFFF
}

#[test]
fn a_single_sound_takes_any_wav_and_reads_back() {
    let awc = container(&[(0x1234, &[1, 2, 3], 22050)]);
    let out =
        replace_with_wavs(&awc, "x.awc", &[wav("my new sound.wav", 1, 44100, &[7, 8, 9, 10])], WavsTo::Named(None))
            .unwrap();
    let back = Awc::parse(out.data, None).unwrap();
    assert_eq!(back.decode_sound(0).unwrap().samples, [7, 8, 9, 10]);
    assert_eq!(back.sounds[0].sample_rate, 44100);
    assert_eq!(out.changes[0].describe(), "00001234 ← my new sound.wav: 0.0 s → 0.0 s, 22050 Hz → 44100 Hz, PCM");
}

#[test]
fn wavs_go_to_the_sounds_they_are_named_after() {
    let awc = container(&[(0x0abc_def0, &[1], 8000), (siren(), &[2], 8000), (0x77, &[3], 8000)]);
    let wavs = [
        wav("SIREN_LOOP.wav", 1, 8000, &[20]),
        wav("vehicles_0abcdef0.wav", 1, 8000, &[10]),
        wav("0x00000077.wav", 1, 8000, &[30]),
    ];
    let out = replace_with_wavs(&awc, "x.awc", &wavs, WavsTo::Named(None)).unwrap();
    let back = Awc::parse(out.data, None).unwrap();
    let decoded: Vec<i16> = (0..3).map(|i| back.decode_sound(i).unwrap().samples[0]).collect();
    assert_eq!(decoded, [10, 20, 30]);
    assert_eq!(out.changes.iter().map(|c| c.id).collect::<Vec<_>>(), [siren(), 0x0abc_def0, 0x77]);
}

#[test]
fn an_unnamed_wav_goes_to_the_selected_sound() {
    let awc = container(&[(0x10, &[1], 8000), (0x20, &[2], 8000)]);
    let out = replace_with_wavs(&awc, "x.awc", &[wav("new.wav", 1, 8000, &[5])], WavsTo::Named(Some(0x20))).unwrap();
    assert_eq!(out.changes[0].id, 0x20);
    let err = replace_with_wavs(&awc, "x.awc", &[wav("new.wav", 1, 8000, &[5])], WavsTo::Named(None)).unwrap_err();
    assert!(err.to_string().contains("new.wav is not named after a sound of x.awc"), "{err}");
}

#[test]
fn a_chosen_sound_takes_the_wav_even_when_it_is_named_after_another() {
    let awc = container(&[(0x10, &[1], 8000), (0x20, &[2], 8000)]);
    let named = [wav("00000010.wav", 1, 8000, &[5])];
    let out = replace_with_wavs(&awc, "x.awc", &named, WavsTo::Sound(0x20)).unwrap();
    assert_eq!(out.changes[0].id, 0x20);
    // A sound that is gone by now is not added again without a word.
    let gone = replace_with_wavs(&awc, "x.awc", &named, WavsTo::Sound(0x30)).unwrap_err();
    assert_eq!(gone.to_string(), "x.awc has no sound 00000030");
}

#[test]
fn imported_wavs_that_name_no_sound_are_added_in_the_container_order() {
    let wavs = [wav("00000010.wav", 1, 8000, &[5]), wav("siren_loop.wav", 1, 8000, &[6])];
    let sorted = container(&[(0x10, &[1], 8000), (0x1FFF_FFFE, &[2], 8000)]);
    let out = replace_with_wavs(&sorted, "x.awc", &wavs, WavsTo::NamedOrNew).unwrap();
    let back = Awc::parse(out.data, None).unwrap();
    assert_eq!(back.sounds.iter().map(|s| s.id).collect::<Vec<_>>(), [0x10, siren(), 0x1FFF_FFFE]);
    assert_eq!(back.decode_sound(1).unwrap().samples, [6]);
    assert!(out.changes[0].old.is_some() && out.changes[1].old.is_none());
    assert_eq!(out.notes, ["1 sound is new: the game only plays sounds its audio data (.rel) names"]);
    // Not sorted: the new one comes last.
    let unsorted = container(&[(0x20, &[1], 8000), (0x10, &[2], 8000)]);
    let out = replace_with_wavs(&unsorted, "x.awc", &wavs[1..], WavsTo::NamedOrNew).unwrap();
    let back = Awc::parse(out.data, None).unwrap();
    assert_eq!(back.sounds.iter().map(|s| s.id).collect::<Vec<_>>(), [0x20, 0x10, siren()]);
}

#[test]
fn deleting_sounds_leaves_at_least_one() {
    let awc = container(&[(0x10, &[1], 8000), (0x20, &[2], 8000)]);
    let back = Awc::parse(without_sounds(&awc, "x.awc", &[0x10]).unwrap(), None).unwrap();
    assert_eq!(back.sounds.iter().map(|s| s.id).collect::<Vec<_>>(), [0x20]);
    let err = without_sounds(&awc, "x.awc", &[0x10, 0x20]).unwrap_err();
    assert_eq!(format!("{err:#}"), "cannot write x.awc: a container needs at least one sound");
}

#[test]
fn stereo_wavs_are_refused() {
    let awc = container(&[(0x10, &[1], 8000)]);
    let err = replace_with_wavs(&awc, "x.awc", &[wav("a.wav", 2, 8000, &[1, 2])], WavsTo::Named(None)).unwrap_err();
    assert_eq!(err.to_string(), "a.wav has 2 channels; GTA V's sounds are mono: save it as mono (1 channel)");
}

#[test]
fn two_wavs_for_one_sound_are_refused() {
    let awc = container(&[(0x10, &[1], 8000), (0x20, &[2], 8000)]);
    let wavs = [wav("00000010.wav", 1, 8000, &[1]), wav("x_00000010.wav", 1, 8000, &[2])];
    let err = replace_with_wavs(&awc, "x.awc", &wavs, WavsTo::Named(None)).unwrap_err();
    assert_eq!(err.to_string(), "00000010.wav and x_00000010.wav would both replace sound 00000010");
}

#[test]
fn a_file_that_is_no_wav_is_named_in_the_error() {
    let awc = container(&[(0x10, &[1], 8000)]);
    let err = replace_with_wavs(&awc, "x.awc", &[("a.wav".into(), b"nope".to_vec())], WavsTo::Named(None)).unwrap_err();
    assert_eq!(format!("{err:#}"), "cannot read a.wav: not a WAV file");
}

/// A folder with an `.oac` (`text`) and the files (relative path, content) next to it; removed when dropped.
struct OacDir(std::path::PathBuf);

impl OacDir {
    fn new(name: &str, text: &str, files: &[(&str, Vec<u8>)]) -> Self {
        // Under the build folder, like the other tests' scratch folders.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/openrage-app-tests")
            .join(format!("oac-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (rel, data) in files {
            let path = dir.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        }
        std::fs::write(dir.join("bank.oac"), text).unwrap();
        Self(dir)
    }

    fn oac(&self) -> std::path::PathBuf {
        self.0.join("bank.oac")
    }
}

impl Drop for OacDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An `.oac` in OpenIV's layout with the given tracks (name, compression, headroom, wave, clip).
fn oac_text(in_order: bool, tracks: &[(&str, &str, i16, &str, &str)]) -> String {
    let mut t = format!(
        "Version 1 11\r\n{{\r\n\tIsStream False\r\n\tDescriptorsInOrder {}\r\n\tEntries\r\n\t{{\r\n",
        if in_order { "True" } else { "False" }
    );
    for (name, codec, headroom, wave, clip) in tracks {
        t += &format!(
            "\t\tWaveTrack {name}\r\n\t\t{{\r\n\t\t\tCompression {codec}\r\n\t\t\tHeadroom {headroom}\r\n\t\t\tLoopPoint -1\r\n\
             \t\t\tLoopBegin 0\r\n\t\t\tLoopEnd 0\r\n\t\t\tPlayBegin 0\r\n\t\t\tPlayEnd 0\r\n\t\t\tWave {wave}\r\n\
             \t\t\tAnimClip {clip}\r\n\t\t\tEvents null\r\n\t\t}}\r\n"
        );
    }
    t + "\t}\r\n}\r\n"
}

fn wav_bytes(rate: u32, samples: &[i16]) -> Vec<u8> {
    Pcm { sample_rate: rate, channels: 1, samples: samples.to_vec() }.to_wav()
}

#[test]
fn an_oac_replaces_its_tracks_with_their_fields_and_adds_new_ones() {
    let awc = container(&[(0x10, &[1], 8000), (siren(), &[2], 8000), (0x77, &[3], 8000)]);
    let text = oac_text(
        false,
        &[
            ("0x00000010", "PCM", 69, "bank\\0x00000010.wav", "null"),
            ("SIREN_LOOP", "ADPCM", -101, "bank\\SIREN_LOOP.wav", "bank\\SIREN_LOOP.yclip"),
            ("0x00000005", "PCM", 0, "bank\\new.wav", "null"),
        ],
    );
    let dir = OacDir::new(
        "replace",
        &text,
        &[
            ("bank/0x00000010.wav", wav_bytes(48000, &[10, 11, 12])),
            ("bank/SIREN_LOOP.wav", wav_bytes(24000, &[500; 300])),
            ("bank/SIREN_LOOP.yclip", b"RSC7 clip".to_vec()),
            ("bank/new.wav", wav_bytes(22050, &[9])),
        ],
    );
    let out = replace_with_oac(&awc, "x.awc", &dir.oac()).unwrap();
    let back = Awc::parse(out.data, None).unwrap();
    // DescriptorsInOrder False: by id.
    let ids: Vec<u32> = back.streams.iter().map(|(id, _)| *id).collect();
    let mut sorted = vec![0x05, 0x10, 0x77, siren()];
    sorted.sort();
    assert_eq!(ids, sorted);
    let at = |id: u32| back.sounds.iter().position(|s| s.id == id).unwrap();
    assert_eq!(back.decode_sound(at(0x10)).unwrap().samples, [10, 11, 12]);
    assert_eq!(back.decode_sound(at(0x77)).unwrap().samples, [3], "not in the .oac: stays");
    assert_eq!(back.sounds[at(siren())].codec, Codec::Adpcm);
    let stream = back.streams.iter().position(|(id, _)| *id == siren()).unwrap();
    let format = back.chunk(stream, rage_formats::awc::CHUNK_FORMAT).unwrap();
    assert_eq!(&back.data[format.offset + 10..format.offset + 12], &(-101i16).to_le_bytes());
    let clip = back.chunk(stream, rage_formats::awc::CHUNK_ANIMATION).unwrap();
    assert_eq!(&back.data[clip.offset..clip.offset + clip.size], b"RSC7 clip");
    assert_eq!(out.changes.len(), 3);
    assert_eq!(out.changes[2].describe(), "00000005 ← bank/new.wav: new, 0.0 s, 22050 Hz, PCM");
    assert_eq!(out.notes, ["1 sounds of x.awc are not in bank.oac and stay as they are"]);
}

#[test]
fn descriptors_in_order_keep_the_oac_order() {
    let awc = container(&[(0x10, &[1], 8000), (0x20, &[2], 8000)]);
    let text = oac_text(true, &[("0x20", "PCM", 0, "b.wav", "null"), ("0x10", "PCM", 0, "a.wav", "null")]);
    let dir = OacDir::new("order", &text, &[("a.wav", wav_bytes(8000, &[1])), ("b.wav", wav_bytes(8000, &[2]))]);
    let back = Awc::parse(replace_with_oac(&awc, "x.awc", &dir.oac()).unwrap().data, None).unwrap();
    assert_eq!(back.streams.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [0x20, 0x10]);
}

#[test]
fn a_missing_wav_a_stereo_wav_and_a_path_outside_are_refused() {
    let awc = container(&[(0x10, &[1], 8000)]);
    let missing = OacDir::new("missing", &oac_text(false, &[("0x10", "PCM", 0, "bank\\gone.wav", "null")]), &[]);
    let err = replace_with_oac(&awc, "x.awc", &missing.oac()).unwrap_err();
    assert_eq!(err.to_string(), "the WAV bank/gone.wav of track 0x10 (line 7) is missing");
    let stereo = OacDir::new(
        "stereo",
        &oac_text(false, &[("0x10", "PCM", 0, "s.wav", "null")]),
        &[("s.wav", Pcm { sample_rate: 8000, channels: 2, samples: vec![0; 4] }.to_wav())],
    );
    let err = replace_with_oac(&awc, "x.awc", &stereo.oac()).unwrap_err();
    assert_eq!(err.to_string(), "s.wav has 2 channels; GTA V's sounds are mono: save it as mono (1 channel)");
    let outside = OacDir::new("outside", &oac_text(false, &[("0x10", "PCM", 0, "..\\secret.wav", "null")]), &[]);
    let err = replace_with_oac(&awc, "x.awc", &outside.oac()).unwrap_err();
    assert_eq!(err.to_string(), "../secret.wav is not a path next to the .oac");
}

#[test]
fn an_exported_container_imports_onto_itself_unchanged() {
    let awc = container(&[(0x10, &[1, 2, 3], 8000), (siren(), &[4, 5], 22050)]);
    let dir = OacDir::new("roundtrip", "", &[]);
    let files = crate::audio::export_oac(&awc, "bank.awc").unwrap();
    let main = crate::openformats::write_files(&dir.0, &files).unwrap();
    assert_eq!(main, dir.oac());
    let out = replace_with_oac(&awc, "bank.awc", &main).unwrap();
    let back = Awc::parse(out.data, None).unwrap();
    for i in 0..2 {
        let id = awc.sounds[i].id;
        let at = back.sounds.iter().position(|s| s.id == id).unwrap();
        assert_eq!(back.decode_sound(at).unwrap().samples, awc.decode_sound(i).unwrap().samples);
        assert_eq!((back.sounds[at].sample_rate, back.sounds[at].codec), (awc.sounds[i].sample_rate, Codec::Pcm16));
        assert_eq!(back.playback(at), awc.playback(i));
    }
    assert!(out.notes.is_empty());
}

/// A GTA V stream of two ADPCM channels (ids 0x200 and 0x201, 48 kHz, 4088 samples each) in one block.
fn adpcm_stream(first: &[i16], second: &[i16]) -> Awc {
    adpcm_stream_from(0x200, first, second)
}

/// A stream of two channels with the ids `first_id` and the one after it.
fn adpcm_stream_from(first_id: u32, first: &[i16], second: &[i16]) -> Awc {
    use rage_formats::awc::{CHUNK_STREAM_FORMAT, encode_adpcm};
    let block_size = 2048 * 3;
    let mut format = Vec::new();
    for v in [1u32, block_size as u32, 2] {
        format.extend_from_slice(&v.to_le_bytes());
    }
    for c in 0..2u32 {
        let mut entry = [0u8; 16];
        entry[0..4].copy_from_slice(&(first_id + c).to_le_bytes());
        entry[4..8].copy_from_slice(&4088u32.to_le_bytes());
        entry[10..12].copy_from_slice(&48000u16.to_le_bytes());
        entry[12] = 4;
        format.extend_from_slice(&entry);
    }
    let mut block = vec![0u8; block_size];
    for (c, pcm) in [first, second].into_iter().enumerate() {
        block[c * 24 + 4..c * 24 + 8].copy_from_slice(&1u32.to_le_bytes());
        block[c * 24 + 12..c * 24 + 16].copy_from_slice(&4088u32.to_le_bytes());
        let encoded = encode_adpcm(pcm);
        let at = 2048 * (1 + c);
        block[at..at + encoded.len()].copy_from_slice(&encoded);
    }
    let chunks = [(CHUNK_STREAM_FORMAT, format), (CHUNK_DATA, block)];
    let head = 16 + 4 + chunks.len() * 8;
    let mut out = b"ADAT".to_vec();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0xFF04u16.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(head as u32).to_le_bytes());
    out.extend_from_slice(&(2u32 << 29).to_le_bytes());
    let mut at = head;
    for (kind, payload) in &chunks {
        out.extend_from_slice(&(((*kind as u64) << 56) | ((payload.len() as u64) << 28) | at as u64).to_le_bytes());
        at += payload.len();
    }
    for (_, payload) in chunks {
        out.extend(payload);
    }
    Awc::parse(out, None).unwrap()
}

fn tone(n: usize, period: usize) -> Vec<i16> {
    (0..n).map(|i| (8000.0 * (i as f64 * std::f64::consts::TAU / period as f64).sin()) as i16).collect()
}

#[test]
fn a_channel_of_a_stream_takes_a_wav_and_the_other_keeps_its_audio() {
    let (a, b) = (tone(4088, 50), tone(4088, 80));
    let awc = adpcm_stream(&a, &b);
    assert_eq!(awc.sounds.len(), 2);
    let new = tone(3000, 30);
    let out =
        replace_with_wavs(&awc, "music.awc", &[wav("00000201.wav", 1, 48000, &new)], WavsTo::Named(None)).unwrap();
    assert_eq!(out.data.len(), awc.data.len(), "the layout stays");
    assert_eq!(out.changes.len(), 1);
    assert_eq!((out.changes[0].id, out.changes[0].codec), (0x201, Codec::Adpcm));
    assert_eq!(out.notes, ["A channel given shorter audio is silent after it"]);
    let back = Awc::parse(out.data, None).unwrap();
    let pcm = back.decode_stream().unwrap();
    let channel = |c: usize| -> Vec<i16> { pcm.samples.iter().skip(c).step_by(2).copied().collect() };
    assert_eq!(channel(0), awc.decode_stream().unwrap().samples.iter().step_by(2).copied().collect::<Vec<_>>());
    let tail = channel(1)[3200..].iter().map(|s| s.abs()).max().unwrap();
    assert!(tail < 100, "silence after the new audio: {tail}");
    let err = (i32::from(channel(1)[2000]) - i32::from(new[2000])).abs();
    assert!(err < 1500, "{err}");
}

#[test]
fn a_stream_takes_audio_only_that_fits_its_channel() {
    let awc = adpcm_stream(&tone(4088, 50), &tone(4088, 80));
    let to = |name: &str, rate: u32, n: usize| {
        replace_with_wavs(&awc, "music.awc", &[wav(name, 1, rate, &tone(n, 40))], WavsTo::Sound(0x200))
            .unwrap_err()
            .to_string()
    };
    assert!(to("x.wav", 48000, 5000).contains("cannot write music.awc"), "too long");
    // A WAV that names no channel does not add one.
    let err =
        replace_with_wavs(&awc, "music.awc", &[wav("other.wav", 1, 48000, &[1, 2])], WavsTo::NamedOrNew).unwrap_err();
    assert!(err.to_string().starts_with("other.wav is not named after a sound of music.awc"), "{err}");
    // Neither added nor deleted, and no .oac.
    let err = without_sounds(&awc, "music.awc", &[0x200]).unwrap_err();
    assert!(err.to_string().contains("channels can be replaced"), "{err}");
}

#[test]
fn a_wav_of_another_sample_rate_is_converted_to_the_channels() {
    let awc = adpcm_stream(&tone(4088, 50), &tone(4088, 80));
    // 2,000 Hz at 44,100 Hz: 3,000 frames last 68 ms, 3,265 samples at 48,000 Hz.
    let new: Vec<i16> =
        (0..3000).map(|i| (8000.0 * (i as f64 * std::f64::consts::TAU * 2000.0 / 44100.0).sin()) as i16).collect();
    let out = replace_with_wavs(&awc, "music.awc", &[wav("x.wav", 1, 44100, &new)], WavsTo::Sound(0x200)).unwrap();
    assert_eq!(
        (out.changes[0].new_rate, out.notes[0].as_str()),
        (48000, "x.wav is converted from 44100 Hz to 48000 Hz")
    );
    assert!((out.changes[0].new_secs - 3000.0 / 44100.0).abs() < 0.001, "{}", out.changes[0].new_secs);
    // Too long once converted: 4,000 frames at 44,100 Hz are 4,354 at 48,000 Hz.
    let err = replace_with_wavs(&awc, "music.awc", &[wav("x.wav", 1, 44100, &tone(4000, 40))], WavsTo::Sound(0x200));
    assert!(err.unwrap_err().to_string().contains("cannot write music.awc"));
}

#[test]
fn a_stereo_wav_is_mixed_down_for_a_stream_channel() {
    let awc = adpcm_stream(&tone(4088, 50), &tone(4088, 80));
    let both: Vec<i16> = (0..1000).flat_map(|_| [6000, -2000]).collect();
    let out = replace_with_wavs(&awc, "music.awc", &[wav("x.wav", 2, 48000, &both)], WavsTo::Sound(0x201)).unwrap();
    assert_eq!(out.notes[0], "x.wav has 2 channels and is mixed down to mono");
    let back = Awc::parse(out.data, None).unwrap().decode_stream().unwrap();
    let level = back.samples.iter().skip(1).step_by(2).nth(900).copied().unwrap();
    assert!((i32::from(level) - 2000).abs() < 200, "{level}");
}

#[test]
fn a_stereo_wav_gives_a_stream_one_channel_each() {
    let awc = adpcm_stream(&tone(4088, 50), &tone(4088, 80));
    let both: Vec<i16> = (0..1000).flat_map(|_| [6000, -2000]).collect();
    let out = replace_with_wavs(&awc, "music.awc", &[wav("x.wav", 2, 48000, &both)], WavsTo::Stream).unwrap();
    let ids: Vec<u32> = out.changes.iter().map(|c| c.id).collect();
    assert_eq!(ids, [0x200, 0x201]);
    assert_eq!(out.changes[1].source, "x.wav (channel 2)");
    let back = Awc::parse(out.data, None).unwrap().decode_stream().unwrap();
    let at = |c: usize| back.samples.iter().skip(c).step_by(2).nth(900).copied().unwrap();
    assert!((i32::from(at(0)) - 6000).abs() < 300, "{}", at(0));
    assert!((i32::from(at(1)) + 2000).abs() < 300, "{}", at(1));
}

#[test]
fn a_wav_for_a_whole_stream_has_its_number_of_channels() {
    let awc = adpcm_stream(&tone(4088, 50), &tone(4088, 80));
    let err = replace_with_wavs(&awc, "music.awc", &[wav("x.wav", 1, 48000, &[1, 2])], WavsTo::Stream).unwrap_err();
    assert!(err.to_string().contains("x.wav has 1 channel and music.awc has 2"), "{err}");
    let two = [wav("a.wav", 2, 48000, &[1, 2]), wav("b.wav", 2, 48000, &[1, 2])];
    let err = replace_with_wavs(&awc, "music.awc", &two, WavsTo::Stream).unwrap_err();
    assert!(err.to_string().contains("one WAV file replaces the channels"), "{err}");
}

#[test]
fn a_wav_named_after_a_stream_channel_with_high_bits_goes_to_it() {
    let awc = adpcm_stream_from(0xE000_0200, &tone(4088, 50), &tone(4088, 80));
    assert_eq!(awc.sounds[1].id, 0xE000_0201, "stream channels keep all bits of their id");
    let out =
        replace_with_wavs(&awc, "music.awc", &[wav("e0000201.wav", 1, 48000, &tone(3000, 30))], WavsTo::Named(None))
            .unwrap();
    assert_eq!(out.changes[0].id, 0xE000_0201);
}
