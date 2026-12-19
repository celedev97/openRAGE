use super::*;

/// A WAV file with the given format fields and sample bytes; `extra` goes between `fmt ` and `data`.
fn wav(tag: u16, channels: u16, rate: u32, bits: u16, extra: &[u8], data: &[u8]) -> Vec<u8> {
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&tag.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    let align = channels * bits / 8;
    fmt.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    fmt.extend_from_slice(&align.to_le_bytes());
    fmt.extend_from_slice(&bits.to_le_bytes());
    let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
    out.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    out.extend_from_slice(&fmt);
    out.extend_from_slice(extra);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}

#[test]
fn reads_what_to_wav_writes() {
    let pcm = Pcm { sample_rate: 32000, channels: 2, samples: vec![1, -2, 300, -32768, 32767, 0] };
    let back = read_wav(&pcm.to_wav()).unwrap();
    assert_eq!((back.sample_rate, back.channels, back.samples), (32000, 2, pcm.samples));
}

#[test]
fn skips_other_chunks_and_their_padding() {
    // An odd-sized LIST chunk is followed by a pad byte.
    let list = b"LIST\x03\0\0\0abc\0";
    let pcm = read_wav(&wav(PCM, 1, 22050, 16, list, &[1, 0, 2, 0])).unwrap();
    assert_eq!(pcm.samples, vec![1, 2]);
}

#[test]
fn converts_other_bit_depths_to_16_bits() {
    assert_eq!(read_wav(&wav(PCM, 1, 8000, 8, &[], &[0, 128, 255])).unwrap().samples, vec![-32768, 0, 32512]);
    assert_eq!(read_wav(&wav(PCM, 1, 8000, 24, &[], &[0xAA, 0x34, 0x12])).unwrap().samples, vec![0x1234]);
    assert_eq!(read_wav(&wav(PCM, 1, 8000, 32, &[], &[0, 0, 0x34, 0x12])).unwrap().samples, vec![0x1234]);
    let floats: Vec<u8> = [0.5f32, -1.0, 2.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    assert_eq!(read_wav(&wav(FLOAT, 1, 8000, 32, &[], &floats)).unwrap().samples, vec![16384, -32768, 32767]);
}

#[test]
fn refuses_what_it_cannot_read() {
    assert_eq!(read_wav(b"OggS\0\0\0\0\0\0\0\0").unwrap_err(), WavError::NotWav);
    assert!(matches!(read_wav(&wav(2, 1, 8000, 4, &[], &[0; 8])), Err(WavError::Unsupported(_))));
    let mut no_data = wav(PCM, 1, 8000, 16, &[], &[]);
    no_data.truncate(no_data.len() - 8);
    assert_eq!(read_wav(&no_data).unwrap_err(), WavError::Damaged("no data chunk"));
}

#[test]
fn a_cut_off_file_keeps_its_whole_frames() {
    let mut data = wav(PCM, 2, 8000, 16, &[], &[1, 0, 2, 0, 3, 0, 4, 0]);
    data.truncate(data.len() - 3);
    assert_eq!(read_wav(&data).unwrap().samples, vec![1, 2]);
}
