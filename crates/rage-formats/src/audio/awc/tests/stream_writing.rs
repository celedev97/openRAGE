use super::support::build;
use super::*;

const UNIT_SAMPLES: usize = ADPCM_BLOCK_SAMPLES;

/// An ADPCM stream: each block holds, per channel, the samples given as units of 2048 bytes, behind a header
/// (channel infos and seek tables, one unit). `skip` samples at the start of every block after the first
/// repeat the end of the one before.
fn adpcm_stream(flags: u16, channels: &[Vec<i16>], samples_per_block: usize, skip: usize) -> Vec<u8> {
    let step = samples_per_block - skip;
    let total = channels[0].len();
    let block_count = (total - skip).div_ceil(step);
    let units = samples_per_block.div_ceil(UNIT_SAMPLES);
    let block_size = 2048 * (1 + channels.len() * units);
    let mut format = Vec::new();
    for v in [block_count as u32, block_size as u32, channels.len() as u32] {
        format.extend_from_slice(&v.to_le_bytes());
    }
    for c in 0..channels.len() {
        let mut entry = [0u8; 16];
        entry[0..4].copy_from_slice(&(0x200 + c as u32).to_le_bytes());
        entry[4..8].copy_from_slice(&(total as u32).to_le_bytes());
        entry[10..12].copy_from_slice(&48000u16.to_le_bytes());
        entry[12] = 4;
        format.extend_from_slice(&entry);
    }
    let mut data = Vec::new();
    for b in 0..block_count {
        let mut block = vec![0u8; block_size];
        let first = (b * step) as isize - if b == 0 { 0 } else { skip as isize };
        let skipped = if b == 0 { 0 } else { skip };
        for (c, pcm) in channels.iter().enumerate() {
            let o = c * 24;
            let segment: Vec<i16> = (0..samples_per_block)
                .map(|i| usize::try_from(first + i as isize).ok().and_then(|p| pcm.get(p)).copied().unwrap_or(0))
                .collect();
            block[o + 4..o + 8].copy_from_slice(&(units as u32).to_le_bytes());
            block[o + 8..o + 12].copy_from_slice(&(skipped as u32).to_le_bytes());
            block[o + 12..o + 16].copy_from_slice(&(samples_per_block as u32).to_le_bytes());
            let encoded = encode_adpcm(&segment);
            let at = 2048 + c * units * 2048;
            block[at..at + encoded.len()].copy_from_slice(&encoded);
        }
        data.extend(block);
    }
    build(flags, &[(0, vec![(CHUNK_STREAM_FORMAT, format), (CHUNK_DATA, data)])])
}

fn tone(n: usize, period: usize, amplitude: i16) -> Vec<i16> {
    (0..n).map(|i| (f64::from(amplitude) * (i as f64 * std::f64::consts::TAU / period as f64).sin()) as i16).collect()
}

fn channel(awc: &Awc, c: usize) -> Vec<i16> {
    let pcm = awc.decode_stream().unwrap();
    pcm.samples.iter().skip(c).step_by(usize::from(pcm.channels)).copied().collect()
}

/// The largest difference once the encoder has settled (it starts from silence).
fn max_error(a: &[i16], b: &[i16]) -> i32 {
    a.iter().zip(b).skip(300).map(|(x, y)| (i32::from(*x) - i32::from(*y)).abs()).max().unwrap_or(0)
}

fn three_channels(total: usize) -> Vec<Vec<i16>> {
    vec![tone(total, 50, 8000), tone(total, 80, 12000), tone(total, 33, 5000)]
}

#[test]
fn only_adpcm_streams_can_be_written() {
    let awc = Awc::parse(adpcm_stream(0xFF04, &three_channels(9000), 2 * UNIT_SAMPLES, 0), None).unwrap();
    assert_eq!(awc.stream_writable(), Ok(()));
    // Not a stream at all.
    let single = Awc::parse(build(0xFF00, &[(7, vec![(CHUNK_DATA, vec![0; 16])])]), None).unwrap();
    assert_eq!(single.stream_writable(), Err(WriteError::NotStream));
    // Another codec.
    let mut pcm_codec = awc.clone();
    pcm_codec.sounds[1].codec = Codec::Pcm16;
    assert_eq!(pcm_codec.stream_writable(), Err(WriteError::StreamCodec { channel: 1, codec: "PCM".into() }));
}

#[test]
fn a_replaced_channel_reads_back_and_the_others_keep_their_bytes() {
    let total = 3 * 2 * UNIT_SAMPLES + 1500; // four blocks, the last one short
    let original = adpcm_stream(0xFF04, &three_channels(total), 2 * UNIT_SAMPLES, 0);
    let awc = Awc::parse(original.clone(), None).unwrap();
    let new = tone(total, 200, 12000);
    let out = awc.with_stream_channels_replaced(&[(1, &new)]).unwrap();
    assert_eq!(out.len(), original.len(), "the layout stays");

    let back = Awc::parse(out.clone(), None).unwrap();
    assert_eq!(back.sounds.len(), 3);
    let (c0, c1, c2) = (channel(&back, 0), channel(&back, 1), channel(&back, 2));
    assert_eq!(c1.len(), total);
    assert!(max_error(&c1, &new) < 1200, "ADPCM is lossy, but close: {}", max_error(&c1, &new));
    assert_eq!(c0, channel(&awc, 0));
    assert_eq!(c2, channel(&awc, 2));

    // Bytes of the other channels are the same; only channel 1's units differ.
    let blocks = awc.stream_channels().unwrap();
    let base = awc.data.as_ptr() as usize;
    for (c, ch) in blocks.iter().enumerate() {
        for (data, ..) in ch {
            let at = data.as_ptr() as usize - base;
            let same = out[at..at + data.len()] == original[at..at + data.len()];
            assert_eq!(same, c != 1, "channel {c}");
        }
    }
}

#[test]
fn blocks_that_repeat_the_end_of_the_one_before_still_join_up() {
    let total = 3 * 2 * UNIT_SAMPLES;
    let awc = Awc::parse(adpcm_stream(0xFF04, &three_channels(total), 2 * UNIT_SAMPLES, 24), None).unwrap();
    let new = tone(total, 160, 9000);
    let out = awc.with_stream_channels_replaced(&[(0, &new), (2, &new)]).unwrap();
    let back = Awc::parse(out, None).unwrap();
    for c in [0, 2] {
        let got = channel(&back, c);
        assert_eq!(got.len(), total);
        assert!(max_error(&got, &new) < 1200, "channel {c}: {}", max_error(&got, &new));
    }
    assert_eq!(channel(&back, 1), channel(&awc, 1));
}

#[test]
fn shorter_audio_is_followed_by_silence() {
    let total = 2 * 2 * UNIT_SAMPLES;
    let awc = Awc::parse(adpcm_stream(0xFF04, &three_channels(total), 2 * UNIT_SAMPLES, 0), None).unwrap();
    let new = tone(5000, 120, 10000);
    let out = awc.with_stream_channels_replaced(&[(2, &new)]).unwrap();
    let got = channel(&Awc::parse(out, None).unwrap(), 2);
    assert_eq!(got.len(), total);
    assert!(max_error(&got[..5000], &new) < 1200);
    assert!(got[5200..].iter().all(|&s| s.abs() < 64), "silence after the new audio");
}

#[test]
fn the_written_container_is_not_encrypted() {
    let awc =
        Awc::parse(adpcm_stream(0xFF04 | 0b1010, &three_channels(9000), 2 * UNIT_SAMPLES, 0), Some(&|_| {})).unwrap();
    let out = awc.with_stream_channels_replaced(&[(0, &tone(9000, 30, 5000))]).unwrap();
    assert_eq!(u16::from_le_bytes([out[6], out[7]]), 0xFF04);
    assert!(Awc::parse(out, None).is_ok());
}

#[test]
fn audio_that_does_not_fit_is_refused() {
    let awc = Awc::parse(adpcm_stream(0xFF04, &three_channels(9000), 2 * UNIT_SAMPLES, 0), None).unwrap();
    let id = awc.sounds[1].id;
    let replace = |c: usize, pcm: &[i16]| awc.with_stream_channels_replaced(&[(c, pcm)]).unwrap_err();
    assert_eq!(replace(1, &vec![0; 9001]), WriteError::TooLong { channel: 1, max: 9000, got: 9001 });
    assert_eq!(replace(1, &[]), WriteError::Empty(id));
    assert_eq!(replace(7, &[0]), WriteError::NoChannel(7));
}
