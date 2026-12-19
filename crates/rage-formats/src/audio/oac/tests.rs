use super::*;

/// An `.oac` like OpenIV writes (CRLF line ends, tabs), with tracks made up for the test.
const SAMPLE: &str = "Version 1 11\r\n{\r\n\tIsStream False\r\n\tDescriptorsInOrder True\r\n\tEntries\r\n\t{\r\n\
\t\tWaveTrack 0x005164F6\r\n\t\t{\r\n\t\t\tCompression PCM\r\n\t\t\tHeadroom -101\r\n\t\t\tLoopPoint -1\r\n\
\t\t\tLoopBegin 0\r\n\t\t\tLoopEnd 0\r\n\t\t\tPlayBegin 0\r\n\t\t\tPlayEnd 0\r\n\t\t\tWave sounds\\0x005164F6.wav\r\n\
\t\t\tAnimClip null\r\n\t\t\tEvents null\r\n\t\t\tUNKNOWN_23097A2B null\r\n\t\t}\r\n\
\t\tWaveTrack MY_LINE_01\r\n\t\t{\r\n\t\t\tCompression ADPCM\r\n\t\t\tHeadroom 154\r\n\t\t\tLoopPoint 100\r\n\
\t\t\tWave sounds\\MY_LINE_01.wav\r\n\t\t\tAnimClip sounds\\MY_LINE_01.yclip\r\n\t\t\tEvents something\r\n\t\t}\r\n\
\t}\r\n}\r\n";

#[test]
fn reads_tracks_with_ids_names_and_fields() {
    let oac = read_oac(SAMPLE).unwrap();
    assert_eq!(oac.version, "1 11");
    assert!(oac.in_order);
    let [a, b] = oac.tracks.as_slice() else { panic!("two tracks") };
    assert_eq!((a.id, a.codec, a.playback.headroom, a.playback.loop_point), (0x005164F6, Codec::Pcm16, -101, -1));
    assert_eq!(a.wave.as_deref(), Some("sounds/0x005164F6.wav"));
    assert_eq!((a.anim_clip.as_deref(), a.ignored.len()), (None, 0), "null fields are none");
    assert_eq!(b.id, joaat("my_line_01") & 0x1FFF_FFFF);
    assert_eq!((b.codec, b.playback.headroom, b.playback.loop_point), (Codec::Adpcm, 154, 100));
    assert_eq!(b.playback.play_end, 0, "missing fields are zero");
    assert_eq!(b.anim_clip.as_deref(), Some("sounds/MY_LINE_01.yclip"));
    assert_eq!(b.ignored, [("Events".to_owned(), 28)]);
}

#[test]
fn a_name_with_0x_is_an_id_and_others_are_hashed() {
    assert_eq!(track_id("0x1AAA0EE3"), Some(0x1AAA_0EE3));
    assert_eq!(track_id("0xFFFFFFFF"), Some(0x1FFF_FFFF));
    assert_eq!(track_id("STRIP_DANCING_MP_01"), Some(joaat("strip_dancing_mp_01") & 0x1FFF_FFFF));
    assert_eq!(track_id("0xZZ"), None);
}

#[test]
fn refuses_what_it_cannot_read() {
    assert_eq!(read_oac("hello").unwrap_err(), OacError::NotOac);
    assert_eq!(read_oac("Version 1 11\n{\n\tIsStream True\n}\n").unwrap_err(), OacError::Stream);
    let unclosed = "Version 1 11\n{\n\tEntries\n\t{\n";
    assert!(matches!(read_oac(unclosed), Err(OacError::Syntax { line: 4, .. })));
    let extra = "Version 1 11\n{\n}\n}\n";
    assert_eq!(read_oac(extra).unwrap_err().to_string(), "line 4: too many }");
    let bad = "Version 1 11\n{\n\tEntries\n\t{\n\t\tWaveTrack a\n\t\t{\n\t\t\tHeadroom loud\n\t\t}\n\t}\n}\n";
    assert_eq!(read_oac(bad).unwrap_err().to_string(), "line 7: Headroom: \"loud\" is not a number");
    let codec = "Version 1 11\n{\n\tEntries\n\t{\n\t\tWaveTrack a\n\t\t{\n\t\t\tCompression XMA\n\t\t}\n\t}\n}\n";
    assert_eq!(
        read_oac(codec).unwrap_err().to_string(),
        "line 7: compression XMA cannot be written (only PCM and ADPCM)"
    );
    let twice =
        "Version 1 11\n{\n\tEntries\n\t{\n\t\tWaveTrack a\n\t\t{\n\t\t}\n\t\tWaveTrack A\n\t\t{\n\t\t}\n\t}\n}\n";
    assert_eq!(read_oac(twice).unwrap_err().to_string(), "line 8: A has the same id as a (line 5)");
}

#[test]
fn deep_nesting_is_refused() {
    let text = format!("Version 1\n{}", "x\n{\n".repeat(20));
    assert!(matches!(read_oac(&text), Err(OacError::Syntax { .. })));
}

use crate::awc::{Anim, NewSound, Order, Pcm};

/// A GTA V container without sounds, to add some to.
fn empty_container() -> Awc {
    let mut out = b"ADAT".to_vec();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0xFF00u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&16u32.to_le_bytes());
    Awc::parse(out, None).unwrap()
}

/// A PCM sound and an ADPCM sound with a clip, with every field set to something else.
fn two_sounds() -> Awc {
    let a = Pcm { sample_rate: 48000, channels: 1, samples: vec![1, -2, 3, -32768, 32767] };
    let b = Pcm { sample_rate: 24000, channels: 1, samples: (0..5000).map(|i| (i % 700) as i16).collect() };
    let odd = Playback { headroom: -101, loop_point: 2, loop_begin: 3, loop_end: 4, play_begin: 5, play_end: 600 };
    let new = [
        NewSound { codec: Some(Codec::Pcm16), playback: Some(odd), ..NewSound::new(0x0051_64F6, &a) },
        NewSound {
            codec: Some(Codec::Adpcm),
            playback: Some(Playback { headroom: 154, ..Playback::default() }),
            anim: Anim::Set(b"RSC7 clip"),
            ..NewSound::new(0x1AAA_0EE3, &b)
        },
    ];
    Awc::parse(empty_container().with_sounds(&new, Order::Given).unwrap(), None).unwrap()
}

#[test]
fn an_exported_container_reads_back_with_the_same_entries() {
    let awc = two_sounds();
    let files = export_awc(&awc, "bank").unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["bank/0x005164F6.wav", "bank/0x1AAA0EE3.wav", "bank/0x1AAA0EE3.yclip", "bank.oac"]);
    assert_eq!(files[2].data, b"RSC7 clip");
    let oac = read_oac(std::str::from_utf8(&files[3].data).unwrap()).unwrap();
    assert_eq!((oac.version.as_str(), oac.in_order, oac.tracks.len()), ("1 11", true, 2));
    for (i, t) in oac.tracks.iter().enumerate() {
        assert_eq!((t.id, t.codec), (awc.sounds[i].id, awc.sounds[i].codec));
        assert_eq!(t.playback, awc.playback(i).unwrap());
        assert_eq!(t.wave, Some(format!("bank/0x{:08X}.wav", t.id)));
        assert!(t.ignored.is_empty());
        let wav = crate::wav::read_wav(&files[i].data).unwrap();
        assert_eq!((wav.channels, wav.sample_rate), (1, awc.sounds[i].sample_rate));
        assert_eq!(wav.samples, awc.decode_sound(i).unwrap().samples);
    }
    assert_eq!(oac.tracks[0].playback.play_end, 600);
    assert_eq!(oac.tracks[0].anim_clip, None);
    assert_eq!(oac.tracks[1].anim_clip.as_deref(), Some("bank/0x1AAA0EE3.yclip"));
}

#[test]
fn writes_the_lines_openiv_writes() {
    let oac = read_oac(SAMPLE).unwrap();
    let text = write_oac(&oac).unwrap();
    let first = "\t\tWaveTrack 0x005164F6\r\n\t\t{\r\n\t\t\tCompression PCM\r\n\t\t\tHeadroom -101\r\n\
\t\t\tLoopPoint -1\r\n\t\t\tLoopBegin 0\r\n\t\t\tLoopEnd 0\r\n\t\t\tPlayBegin 0\r\n\t\t\tPlayEnd 0\r\n\
\t\t\tWave sounds\\0x005164F6.wav\r\n\t\t\tAnimClip null\r\n\t\t\tEvents null\r\n\t\t\tUNKNOWN_23097A2B null\r\n\
\t\t\tUNKNOWN_E787895A null\r\n\t\t\tUNKNOWN_252C20D9 null\r\n\t\t}\r\n";
    let head = "Version 1 11\r\n{\r\n\tIsStream False\r\n\tDescriptorsInOrder True\r\n\tEntries\r\n\t{\r\n";
    assert!(text.starts_with(&format!("{head}{first}\t\tWaveTrack MY_LINE_01\r\n")), "{text}");
    assert!(text.contains("\t\t\tAnimClip sounds\\MY_LINE_01.yclip\r\n"));
    assert!(text.ends_with("\t\t}\r\n\t}\r\n}\r\n"));
}

#[test]
fn refuses_to_export_what_openformats_cannot_hold() {
    assert_eq!(export_awc(&empty_container(), "x").unwrap_err(), OacError::Empty);
    let mut vorbis = two_sounds();
    vorbis.sounds[1].codec = Codec::Vorbis;
    let err = export_awc(&vorbis, "x").unwrap_err();
    assert_eq!(err.to_string(), "Vorbis has no openFormats counterpart (only PCM and ADPCM)");
    let mut stream = two_sounds();
    stream.stream_format = Some(crate::awc::StreamFormat { block_count: 1, block_size: 2048, channels: 2 });
    assert_eq!(export_awc(&stream, "x").unwrap_err(), OacError::StreamExport);
}
