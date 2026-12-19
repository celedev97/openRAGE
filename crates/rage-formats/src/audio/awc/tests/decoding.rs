use super::support::{build, format_chunk, message, pcm_bytes, rdr2_format};
use super::*;

#[test]
fn a_short_format_chunk_is_damaged() {
    let streams = [(1, vec![(CHUNK_FORMAT, vec![0u8; 19]), (CHUNK_DATA, vec![0; 4])])];
    assert_eq!(
        message(Awc::parse(build(0, &streams), None).unwrap_err()),
        "damaged audio container: short format chunk"
    );
    let streams = [(1, vec![(CHUNK_FORMAT_RDR2, vec![0u8; 31]), (CHUNK_DATA, vec![0; 4])])];
    assert_eq!(
        message(Awc::parse(build(0, &streams), None).unwrap_err()),
        "damaged audio container: short format chunk"
    );
}

#[test]
fn a_stream_without_a_format_chunk_gives_no_sound() {
    let awc = Awc::parse(build(0, &[(1, vec![(CHUNK_DATA, vec![0; 4])])]), None).unwrap();
    assert!(awc.sounds.is_empty());
    assert_eq!(message(awc.decode_sound(0).unwrap_err()), "damaged audio container: no such sound");
}

#[test]
fn a_sound_without_data_cannot_be_decoded() {
    let awc = Awc::parse(build(0, &[(1, vec![(CHUNK_FORMAT, format_chunk(4, 8000, 0))])]), None).unwrap();
    assert_eq!(message(awc.decode_sound(0).unwrap_err()), "damaged audio container: sound without data");
}

#[test]
fn decoded_pcm_is_cut_to_the_sample_count() {
    let streams = [(1, vec![(CHUNK_FORMAT, format_chunk(2, 8000, 0)), (CHUNK_DATA, pcm_bytes(&[1, 2, 3, 4]))])];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    assert_eq!(awc.decode_sound(0).unwrap().samples, [1, 2]);
}

#[test]
fn unsupported_codecs_are_refused() {
    let streams = [(1, vec![(CHUNK_FORMAT, format_chunk(2, 8000, 9)), (CHUNK_DATA, vec![0; 4])])];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    assert_eq!(awc.sounds[0].codec, Codec::Other(9));
    assert_eq!(message(awc.decode_sound(0).unwrap_err()), "damaged audio container: unsupported codec 9");
}

#[test]
fn adpcm_sounds_are_decoded() {
    let mut block = vec![0u8; 4];
    block.push(0xF7);
    let streams = [(1, vec![(CHUNK_FORMAT, format_chunk(2, 8000, 4)), (CHUNK_DATA, block)])];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    let pcm = awc.decode_sound(0).unwrap();
    assert_eq!((pcm.channels, pcm.sample_rate, pcm.samples), (1, 8000, vec![11, -19]));
}

#[test]
fn adpcm_continues_over_blocks_and_stops_at_the_sample_count() {
    let mut data = vec![0u8; 2048];
    data[0] = 0;
    data[4..].fill(0x00);
    data.extend_from_slice(&[10, 0, 0xE8, 0x03, 0x07, 0x00]);
    let all = decode_adpcm(&data, 100_000);
    assert_eq!(all.len(), 2 * 2044 + 4);
    assert!(all[..2 * 2044].iter().all(|s| *s == 0), "zero nibbles add nothing at the lowest step");
    assert_eq!(
        all[2 * 2044..],
        [1034, 1039, 1043, 1047],
        "the second block starts from its own predictor and step index"
    );
    assert_eq!(decode_adpcm(&data, 3).len(), 3);
    assert!(decode_adpcm(&data, 0).is_empty());
    assert!(decode_adpcm(&[1, 2, 3], 10).is_empty(), "a block shorter than its header");
}

#[test]
fn adpcm_clamps_its_state() {
    // A step index above 88 is clamped; a predictor at the top stays there.
    let block = [200u8, 0, 0xFF, 0x7F, 0x07];
    let out = decode_adpcm(&block, 2);
    assert_eq!(out, [32767, 32767]);
    let down = [0u8, 0, 0x00, 0x80, 0x0F];
    assert_eq!(decode_adpcm(&down, 1), [-32768]);
}

#[test]
fn mp3_without_data_is_empty_and_garbage_is_an_error() {
    assert!(decode_mp3(&[]).unwrap().is_empty());
    let err = message(decode_mp3(&[0x12; 300]).unwrap_err());
    assert!(err.starts_with("damaged audio container: MP3"), "{err}");
    let err = message(decode_mp3(&vec![0x12; 20_000]).unwrap_err());
    assert!(err.starts_with("damaged audio container: MP3"), "{err}");
}

#[test]
fn vorbis_headers_are_checked_for_length() {
    let d = [3u8, 0, 0, 0, 1, 2];
    assert_eq!(message(vorbis_headers(&d).unwrap_err()), "damaged audio container: Vorbis header outside its chunk");
    assert_eq!(message(vorbis_headers(&[1, 0]).unwrap_err()), "damaged audio container: truncated");
}

#[test]
fn vorbis_headers_that_are_not_vorbis_are_refused() {
    let mut d = Vec::new();
    for p in [&b"\x01vorbis"[..], b"\x03vorbis", b"\x05vorbis"] {
        d.extend_from_slice(&(p.len() as u32).to_le_bytes());
        d.extend_from_slice(p);
    }
    let err = message(decode_vorbis(&d, &[0; 16]).unwrap_err());
    assert!(err.starts_with("damaged audio container: Vorbis ident header"), "{err}");
    assert!(decode_vorbis(&[1], &[]).is_err());
}

#[test]
fn a_vorbis_sound_keeps_its_headers_in_its_format_chunk() {
    let headers = [7u8; 20];
    let streams = [(3, vec![(CHUNK_FORMAT_RDR2, rdr2_format(100, 32000, 8, 1, &headers)), (CHUNK_DATA, vec![0; 8])])];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    let sound = &awc.sounds[0];
    assert_eq!((sound.codec, sound.samples, sound.sample_rate, sound.channels), (Codec::Vorbis, 100, 32000, 1));
    let format = awc.chunk(0, CHUNK_FORMAT_RDR2).unwrap();
    assert_eq!(sound.headers, Some((format.offset + 32, 20)));
}

#[test]
fn a_vorbis_sound_without_headers_of_its_own_uses_the_headers_chunk() {
    let streams = [(
        3,
        vec![
            (CHUNK_FORMAT_RDR2, rdr2_format(100, 32000, 8, 1, &[])),
            (CHUNK_VORBIS_HEADERS, vec![9; 12]),
            (CHUNK_DATA, vec![0; 8]),
        ],
    )];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    let chunk = awc.chunk(0, CHUNK_VORBIS_HEADERS).unwrap();
    assert_eq!(awc.sounds[0].headers, Some((chunk.offset, 12)));
    let without = [(3, vec![(CHUNK_FORMAT_RDR2, rdr2_format(100, 32000, 8, 1, &[])), (CHUNK_DATA, vec![0; 8])])];
    let awc = Awc::parse(build(0, &without), None).unwrap();
    assert_eq!(awc.sounds[0].headers, None);
    assert_eq!(message(awc.decode_sound(0).unwrap_err()), "damaged audio container: Vorbis sound without headers");
}

#[test]
fn header_sizes_beyond_the_chunk_are_cut() {
    let mut format = rdr2_format(100, 32000, 8, 1, &[1, 2, 3, 4]);
    format[30..32].copy_from_slice(&500u16.to_le_bytes());
    let streams = [(3, vec![(CHUNK_FORMAT_RDR2, format), (CHUNK_DATA, vec![0; 8])])];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    let at = awc.chunk(0, CHUNK_FORMAT_RDR2).unwrap().offset;
    assert_eq!(awc.sounds[0].headers, Some((at + 32, 4)));
}

#[test]
fn vorbis_headers_outside_the_file_are_refused_when_decoding() {
    let streams = [(3, vec![(CHUNK_FORMAT_RDR2, rdr2_format(100, 32000, 8, 1, &[1, 2])), (CHUNK_DATA, vec![0; 8])])];
    let mut awc = Awc::parse(build(0, &streams), None).unwrap();
    awc.sounds[0].headers = Some((1 << 20, 10));
    assert_eq!(message(awc.decode_sound(0).unwrap_err()), "damaged audio container: Vorbis headers outside the file");
}

#[test]
fn a_mono_opus_sound_is_read_at_48_khz() {
    let mut unit = vec![0u8; 2048];
    unit[..6].copy_from_slice(&[1, 0, 0xF8, 1, 0, 0xF8]);
    let frames = 2 * 960 - OPUS_PRE_SKIP as u32;
    let streams = [(5, vec![(CHUNK_FORMAT_RDR2, rdr2_format(frames, 32000, 11, 1, &[])), (CHUNK_DATA, unit)])];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    let sound = &awc.sounds[0];
    assert_eq!((sound.codec, sound.channels, sound.samples, sound.sample_rate), (Codec::Opus, 1, frames, OPUS_RATE));
    let pcm = awc.decode_sound(0).unwrap();
    assert_eq!((pcm.channels, pcm.samples.len()), (1, frames as usize));
}

#[test]
fn opus_channel_counts_are_clamped_to_one_or_two() {
    let unit = vec![0u8; 2048];
    for (given, want) in [(0u8, 1u8), (1, 1), (2, 2), (6, 2)] {
        let streams =
            [(5, vec![(CHUNK_FORMAT_RDR2, rdr2_format(1000, 32000, 11, given, &[])), (CHUNK_DATA, unit.clone())])];
        let awc = Awc::parse(build(0, &streams), None).unwrap();
        assert_eq!(awc.sounds[0].channels, want, "{given}");
        assert_eq!(awc.sounds[0].samples, 1000 / u32::from(want));
    }
}

#[test]
fn opus_data_is_decoded_to_the_requested_length() {
    let mut unit = vec![0u8; 2048];
    unit[..6].copy_from_slice(&[1, 0, 0xFC, 1, 0, 0xFC]);
    assert_eq!(decode_opus(&unit, 2, 100).unwrap().len(), 200);
    assert_eq!(decode_opus(&unit, 2, 100_000).unwrap().len(), (2 * 960 - OPUS_PRE_SKIP) * 2);
    assert!(decode_opus(&[], 1, 10).unwrap().is_empty());
}

#[test]
fn a_damaged_opus_packet_is_an_error() {
    let mut unit = vec![0u8; 2048];
    unit[..5].copy_from_slice(&[3, 0, 0xFB, 0xFF, 0xFF]);
    let err = message(decode_opus(&unit, 1, 10).unwrap_err());
    assert!(err.starts_with("damaged audio container: Opus packet"), "{err}");
}

#[test]
fn adpcm_reserves_no_more_than_the_data_holds() {
    // A sample count from the file must not decide the allocation.
    assert!(decode_adpcm(&[], usize::MAX).is_empty());
}

#[test]
fn a_sound_claiming_billions_of_samples_decodes_what_is_there() {
    // Found by fuzzing: a 75-byte file asked for 8 GB up front.
    let streams = [(1, vec![(CHUNK_FORMAT, format_chunk(u32::MAX, 8000, 0)), (CHUNK_DATA, pcm_bytes(&[1, 2, 3, 4]))])];
    let awc = Awc::parse(build(0, &streams), None).unwrap();
    assert_eq!(awc.decode_sound(0).unwrap().samples, [1, 2, 3, 4]);
}
