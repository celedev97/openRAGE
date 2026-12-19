//! Reading `.wav` files (RIFF WAVE) into 16-bit samples.
//!
//! Integer PCM of 8, 16, 24 or 32 bits and 32-bit float are read, also in a
//! `WAVE_FORMAT_EXTENSIBLE` header; every sample becomes 16 bits. Chunks other
//! than `fmt ` and `data` (`LIST`, `cue `, …) are skipped.

use crate::awc::Pcm;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum WavError {
    #[error("not a WAV file")]
    NotWav,
    #[error("damaged WAV file: {0}")]
    Damaged(&'static str),
    #[error("unsupported WAV audio: {0}")]
    Unsupported(String),
}

const PCM: u16 = 1;
const FLOAT: u16 = 3;
const EXTENSIBLE: u16 = 0xFFFE;

struct Format {
    tag: u16,
    channels: u16,
    rate: u32,
    bits: u16,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

fn read_format(d: &[u8]) -> Result<Format, WavError> {
    let short = WavError::Damaged("short format chunk");
    let mut tag = u16_at(d, 0).ok_or(short)?;
    if tag == EXTENSIBLE {
        // The real format is the first two bytes of the sub-format GUID.
        tag = u16_at(d, 24).ok_or(WavError::Damaged("short extensible format chunk"))?;
    }
    Ok(Format {
        tag,
        channels: u16_at(d, 2).ok_or(WavError::Damaged("short format chunk"))?,
        rate: u32_at(d, 4).ok_or(WavError::Damaged("short format chunk"))?,
        bits: u16_at(d, 14).ok_or(WavError::Damaged("short format chunk"))?,
    })
}

/// One sample of `bytes` (little-endian) as 16 bits.
fn sample(tag: u16, bits: u16, b: &[u8]) -> i16 {
    match (tag, bits) {
        (PCM, 8) => ((i16::from(b[0])) - 128) << 8,
        (PCM, 16) => i16::from_le_bytes([b[0], b[1]]),
        (PCM, 24) => i16::from_le_bytes([b[1], b[2]]),
        (PCM, 32) => i16::from_le_bytes([b[2], b[3]]),
        _ => {
            let f = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            (f * 32768.0).round().clamp(-32768.0, 32767.0) as i16
        }
    }
}

/// The format and the sample bytes of a RIFF WAVE file.
fn riff_chunks(data: &[u8]) -> Result<(Format, &[u8]), WavError> {
    let mut format = None;
    let mut samples = None;
    let mut at = 12;
    while let (Some(id), Some(len)) = (data.get(at..at + 4), u32_at(data, at + 4)) {
        let body = at + 8;
        // A writer that stopped early can leave the last chunk short.
        let end = body.saturating_add(len as usize).min(data.len());
        match id {
            b"fmt " => format = Some(read_format(&data[body..end])?),
            b"data" => samples = Some(&data[body..end]),
            _ => {}
        }
        // Chunks are padded to an even length.
        at = end + (len as usize & 1);
    }
    let format = format.ok_or(WavError::Damaged("no format chunk"))?;
    let bytes = samples.ok_or(WavError::Damaged("no data chunk"))?;
    Ok((format, bytes))
}

/// An error for a format this reader cannot turn into samples.
fn check_format(format: &Format) -> Result<(), WavError> {
    let supported = matches!((format.tag, format.bits), (PCM, 8 | 16 | 24 | 32) | (FLOAT, 32));
    if !supported {
        let kind = if format.tag == FLOAT {
            "float"
        } else if format.tag == PCM {
            "PCM"
        } else {
            "compressed"
        };
        return Err(WavError::Unsupported(format!(
            "{} bit {kind} audio (format {}); save it as 16-bit PCM",
            format.bits, format.tag
        )));
    }
    if format.channels == 0 || format.rate == 0 {
        return Err(WavError::Damaged("no channels or no sample rate"));
    }
    Ok(())
}

/// Reads a WAV file; samples stay interleaved when it has several channels.
pub fn read_wav(data: &[u8]) -> Result<Pcm, WavError> {
    if data.get(0..4) != Some(b"RIFF") || data.get(8..12) != Some(b"WAVE") {
        return Err(WavError::NotWav);
    }
    let (format, bytes) = riff_chunks(data)?;
    check_format(&format)?;
    let width = usize::from(format.bits / 8);
    let frame = width * usize::from(format.channels);
    let used = bytes.len() / frame * frame;
    let samples = bytes[..used].chunks_exact(width).map(|b| sample(format.tag, format.bits, b)).collect();
    Ok(Pcm { sample_rate: format.rate, channels: format.channels, samples })
}

#[cfg(test)]
mod tests;
