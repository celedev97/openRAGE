//! Audio wave containers (`.awc`).
//!
//! Layout (little-endian): `ADAT` magic, version (u16), flags (u16), stream
//! count, data offset; optional chunk indices (flag 1); per stream a word with
//! the id (29 bits) and chunk count (3 bits); then per chunk a 64-bit word
//! with type (8 bits), size (28) and offset (28).
//!
//! * Single sounds: a `format` chunk (samples, sample rate, codec) and a `data`
//!   chunk per stream; flag 2 means the data chunks are encrypted.
//! * Streams (music, radio; flag 4): stream 0 has a `streamformat` chunk with
//!   the channels and a `data` chunk split into blocks; flag 8 means every
//!   block is encrypted.
//! * Some files are encrypted as a whole (no `ADAT` magic in the clear).
//!
//! Encryption is XXTEA with the game's AWC key; the caller passes the
//! decryption function.
//!
//! Red Dead Redemption 2 uses the same container, unencrypted, mostly with
//! Vorbis: a sound's format chunk (`0x76`) holds the three Vorbis headers
//! (each with a 32-bit length) after 32 bytes of samples, rate and codec;
//! a stream keeps each channel's headers in a chunk (`0x7F`) of a stream
//! named after the channel. The data is cut into 2048-byte units of Vorbis
//! packets, each with a 16-bit length.
//!
//! GTA VI keeps RDR2's layout with two more optional tables in front of the
//! streams (flags `0x20` and `0x40`) and Opus instead of Vorbis: the same
//! 2048-byte units of packets, always 48 kHz, mono or stereo (channel count
//! at 29 of the format chunk). A format chunk counts samples of all channels
//! together. The encoder's lookahead ([`OPUS_PRE_SKIP`] samples) is not stored.

use rage_core::bytes::LeRead;

const MAGIC: u32 = 0x5441_4441; // "ADAT"

/// Most samples reserved up front for a sound whose length comes from the file
/// (a minute and a half of 48 kHz audio); longer sounds grow as they decode.
/// A crafted header could otherwise ask for gigabytes before a byte is read.
const PREALLOCATE_SAMPLES: usize = 1 << 22;

/// Decrypts a buffer in place with the AWC key.
pub type Decrypt<'a> = &'a dyn Fn(&mut [u8]);

/// Per channel of a stream, per block: data, samples to skip, samples.
type StreamBlocks<'a> = Vec<Vec<(&'a [u8], usize, usize)>>;

mod resample;
mod stream;
mod stream_write;
mod write;

pub use write::{
    ADPCM_BLOCK_SAMPLES, AdpcmState, Anim, NewSound, Order, Playback, WriteError, codec_for, encode_adpcm,
    encode_adpcm_from,
};

pub const CHUNK_DATA: u8 = 0x55;
pub const CHUNK_FORMAT: u8 = 0xFA;
pub const CHUNK_STREAM_FORMAT: u8 = 0x48;
pub const CHUNK_SEEK_TABLE: u8 = 0xA3;
pub const CHUNK_MARKERS: u8 = 0xBD;
pub const CHUNK_PEAK: u8 = 0x36;
/// A sound's facial animation: a clip resource, as in a `.yclip` file.
pub const CHUNK_ANIMATION: u8 = 0x5C;
/// RDR2: a sound's format, with the Vorbis headers.
pub const CHUNK_FORMAT_RDR2: u8 = 0x76;
/// RDR2: a stream channel's Vorbis headers.
pub const CHUNK_VORBIS_HEADERS: u8 = 0x7F;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AwcError {
    #[error("not an audio container")]
    NotAwc,
    #[error("the audio is encrypted and the AWC key is not available")]
    NoKey,
    #[error("damaged audio container: {0}")]
    Damaged(String),
}

fn damaged(msg: impl Into<String>) -> AwcError {
    AwcError::Damaged(msg.into())
}

/// Audio codecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Pcm16,
    Adpcm,
    Vorbis,
    Opus,
    Other(u8),
}

impl Codec {
    fn from_byte(b: u8) -> Self {
        match b {
            0 => Self::Pcm16,
            4 => Self::Adpcm,
            8 => Self::Vorbis,
            11 => Self::Opus,
            other => Self::Other(other),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Pcm16 => "PCM".into(),
            Self::Adpcm => "IMA ADPCM".into(),
            Self::Vorbis => "Vorbis".into(),
            Self::Opus => "Opus".into(),
            Self::Other(c) => format!("codec {c}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Chunk {
    pub kind: u8,
    pub offset: usize,
    pub size: usize,
}

/// One sound: a single stream, or one channel of a multi-channel stream.
#[derive(Debug, Clone)]
pub struct Sound {
    /// Name hash (joaat of the sound's name).
    pub id: u32,
    pub samples: u32,
    pub sample_rate: u32,
    pub codec: Codec,
    /// Channel index inside a multi-channel stream.
    pub channel: Option<usize>,
    /// Vorbis: where its three headers are (offset and size in the data).
    pub headers: Option<(usize, usize)>,
    /// Channels of a single sound (GTA VI's Opus sounds can be stereo).
    pub channels: u8,
}

impl Sound {
    pub fn duration_secs(&self) -> f32 {
        if self.sample_rate == 0 { 0.0 } else { self.samples as f32 / self.sample_rate as f32 }
    }
}

#[derive(Debug, Clone)]
pub struct StreamFormat {
    pub block_count: usize,
    pub block_size: usize,
    pub channels: usize,
}

#[derive(Debug, Clone)]
pub struct Awc {
    /// Decrypted file contents.
    pub data: Vec<u8>,
    pub flags: u16,
    /// Per stream: id and chunks.
    pub streams: Vec<(u32, Vec<Chunk>)>,
    pub sounds: Vec<Sound>,
    pub stream_format: Option<StreamFormat>,
    /// Whether the file needed decryption.
    pub encrypted: bool,
}

fn u16_at(d: &[u8], o: usize) -> Result<u16, AwcError> {
    d.u16_at(o).ok_or_else(|| damaged("truncated"))
}

fn u32_at(d: &[u8], o: usize) -> Result<u32, AwcError> {
    d.u32_at(o).ok_or_else(|| damaged("truncated"))
}

fn u64_at(d: &[u8], o: usize) -> Result<u64, AwcError> {
    d.u64_at(o).ok_or_else(|| damaged("truncated"))
}

fn read_flags_and_count(data: &[u8]) -> Result<(u16, usize), AwcError> {
    let flags = u16_at(data, 6)?;
    let count = u32_at(data, 8)? as usize;
    if count > 1 << 16 {
        return Err(damaged("too many streams"));
    }
    Ok((flags, count))
}

/// Makes `data` readable: when it does not start with the magic, decrypts
/// it. Returns whether it was encrypted.
fn unlock(data: &mut [u8], decrypt: Option<Decrypt>) -> Result<bool, AwcError> {
    if u32_at(data, 0)? == MAGIC {
        return Ok(false);
    }
    let decrypt = decrypt.ok_or(AwcError::NoKey)?;
    decrypt(data);
    if u32_at(data, 0)? != MAGIC {
        return Err(AwcError::NotAwc);
    }
    Ok(true)
}

/// Where a chunk table that starts at `from` ends: after the table of `count`
/// words, the chunks they count.
fn table_end(data: &[u8], from: usize, count: usize) -> Option<usize> {
    let words = data.get(from..from + count * 4)?.as_chunks::<4>().0;
    Some(from + count * 4 + words.iter().map(|w| usize::from(w[3] >> 5) * 8).sum::<usize>())
}

/// Whether the chunks of a table that starts at `from` are inside the file.
fn table_fits(data: &[u8], from: usize, count: usize) -> bool {
    let Some(end) = table_end(data, from, count) else { return false };
    data.get(from + count * 4..end).is_some_and(|table| {
        table.as_chunks::<8>().0.iter().all(|c| {
            let v = u64::from_le_bytes(*c);
            (v & 0x0FFF_FFFF) + ((v >> 28) & 0x0FFF_FFFF) <= data.len() as u64
        })
    })
}

/// GTA VI's two more tables (size in bytes), by the header flags.
fn gta6_tables_len(flags: u16, count: usize) -> usize {
    (if flags & 0x20 != 0 { (count + 1) * 4 } else { 0 }) + if flags & 0x40 != 0 { 4 } else { 0 }
}

/// Whether a stream has chunks only RDR2's containers have.
fn has_rdr2_chunks(streams: &[(u32, Vec<Chunk>)]) -> bool {
    streams.iter().flat_map(|(_, c)| c).any(|c| matches!(c.kind, CHUNK_FORMAT_RDR2 | CHUNK_VORBIS_HEADERS))
}

/// Where the stream table starts, and whether the container is GTA VI's.
fn chunk_table_start(data: &[u8], flags: u16, count: usize) -> Result<(usize, bool), AwcError> {
    let mut o = 16;
    if flags & 1 != 0 {
        o += 2 * count;
    }
    // GTA VI: two more tables, if only with them the chunk table ends
    // where the header says the data starts.
    let extra = gta6_tables_len(flags, count);
    let header_end = u32_at(data, 12)? as usize;
    // The tables' bytes read as stream words can add up to the same end
    // by chance: then the chunks decide.
    let gta6 = extra > 0
        && table_end(data, o + extra, count) == Some(header_end)
        && (table_end(data, o, count) != Some(header_end) || !table_fits(data, o, count));
    if gta6 {
        o += extra;
    }
    Ok((o, gta6))
}

/// The stream table: id and chunk count of every stream.
fn read_stream_infos(data: &[u8], count: usize, o: &mut usize) -> Result<Vec<(u32, usize)>, AwcError> {
    let mut infos = Vec::with_capacity(count.min(data.len() / 4));
    for _ in 0..count {
        let v = u32_at(data, *o)?;
        infos.push((v & 0x1FFF_FFFF, (v >> 29) as usize));
        *o += 4;
    }
    Ok(infos)
}

/// The chunks of every stream; they have to be inside the file.
fn read_stream_chunks(
    data: &[u8],
    infos: Vec<(u32, usize)>,
    o: &mut usize,
) -> Result<Vec<(u32, Vec<Chunk>)>, AwcError> {
    let mut streams = Vec::with_capacity(infos.len());
    for (id, chunk_count) in infos {
        let mut chunks = Vec::with_capacity(chunk_count);
        for _ in 0..chunk_count {
            let v = u64_at(data, *o)?;
            *o += 8;
            let chunk = Chunk {
                kind: (v >> 56) as u8,
                size: ((v >> 28) & 0x0FFF_FFFF) as usize,
                offset: (v & 0x0FFF_FFFF) as usize,
            };
            if chunk.offset + chunk.size > data.len() {
                return Err(damaged("chunk outside the file"));
            }
            chunks.push(chunk);
        }
        streams.push((id, chunks));
    }
    Ok(streams)
}

impl Awc {
    /// Parses a container. `decrypt` decrypts a buffer with the AWC key
    /// (`None`: no key available).
    pub fn parse(data: Vec<u8>, decrypt: Option<Decrypt>) -> Result<Self, AwcError> {
        Self::parse_for(data, decrypt, false)
    }

    /// Parses a Red Dead Redemption 2 container: never encrypted, whatever its flags say.
    pub fn parse_rdr2(data: Vec<u8>) -> Result<Self, AwcError> {
        Self::parse_for(data, None, true)
    }

    fn parse_for(mut data: Vec<u8>, decrypt: Option<Decrypt>, rdr2: bool) -> Result<Self, AwcError> {
        let encrypted = unlock(&mut data, decrypt)?;
        let (flags, count) = read_flags_and_count(&data)?;
        let (mut o, gta6) = chunk_table_start(&data, flags, count)?;
        let infos = read_stream_infos(&data, count, &mut o)?;
        let streams = read_stream_chunks(&data, infos, &mut o)?;

        // RDR2's containers are not encrypted; their flag bits mean other things.
        let rdr2 = rdr2 || gta6 || has_rdr2_chunks(&streams);
        let mut awc = Awc { data, flags, streams, sounds: Vec::new(), stream_format: None, encrypted };
        awc.read_contents(decrypt, rdr2)?;
        Ok(awc)
    }

    /// Reads the format chunks and decrypts the sample data.
    fn read_contents(&mut self, decrypt: Option<Decrypt>, rdr2: bool) -> Result<(), AwcError> {
        if self.flags & 4 != 0 {
            self.read_stream_contents(decrypt, rdr2)
        } else {
            self.read_sound_contents(decrypt, rdr2)
        }
    }

    fn read_stream_contents(&mut self, decrypt: Option<Decrypt>, rdr2: bool) -> Result<(), AwcError> {
        self.read_stream_format()?;
        if self.flags & 8 != 0 && !rdr2 {
            self.decrypt_stream_blocks(decrypt.ok_or(AwcError::NoKey)?)?;
        }
        Ok(())
    }

    fn read_sound_contents(&mut self, decrypt: Option<Decrypt>, rdr2: bool) -> Result<(), AwcError> {
        self.read_formats()?;
        if self.flags & 2 != 0 && !rdr2 {
            self.decrypt_data_chunks(decrypt.ok_or(AwcError::NoKey)?);
        }
        Ok(())
    }

    fn decrypt_data_chunks(&mut self, decrypt: Decrypt) {
        for (_, chunks) in &self.streams {
            for c in chunks.iter().filter(|c| c.kind == CHUNK_DATA) {
                decrypt(&mut self.data[c.offset..c.offset + c.size]);
            }
        }
    }

    /// Decrypts the data of a stream, block by block.
    fn decrypt_stream_blocks(&mut self, decrypt: Decrypt) -> Result<(), AwcError> {
        let (Some(format), Some(chunk)) = (&self.stream_format, self.chunk(0, CHUNK_DATA).cloned()) else {
            return Err(damaged("stream without data"));
        };
        let mut start = chunk.offset;
        let end = chunk.offset + chunk.size;
        while start < end {
            let len = format.block_size.min(end - start);
            decrypt(&mut self.data[start..start + len]);
            start += len;
        }
        Ok(())
    }

    pub fn chunk(&self, stream: usize, kind: u8) -> Option<&Chunk> {
        self.streams.get(stream)?.1.iter().find(|c| c.kind == kind)
    }

    fn read_formats(&mut self) -> Result<(), AwcError> {
        for (i, (id, _)) in self.streams.iter().enumerate() {
            if let Some(f) = self.chunk(i, CHUNK_FORMAT_RDR2) {
                // Samples, loop start, rate, headroom, …, codec at 28, header
                // size at 30, then the Vorbis headers.
                let d = &self.data[f.offset..f.offset + f.size];
                if d.len() < 32 {
                    return Err(damaged("short format chunk"));
                }
                let codec = Codec::from_byte(d[28]);
                if codec == Codec::Opus {
                    // Samples of all channels together, always at 48 kHz
                    // (whatever the rate field says).
                    let channels = d[29].clamp(1, 2);
                    self.sounds.push(Sound {
                        id: *id,
                        samples: u32_at(d, 0)? / u32::from(channels),
                        sample_rate: OPUS_RATE,
                        codec,
                        channel: None,
                        headers: None,
                        channels,
                    });
                    continue;
                }
                let header_size = u16_at(d, 30)? as usize;
                // Without headers of its own, a Vorbis sound has them in a
                // headers chunk of the same stream.
                let headers = if header_size > 0 {
                    Some((f.offset + 32, header_size.min(f.size - 32)))
                } else {
                    self.chunk(i, CHUNK_VORBIS_HEADERS).map(|c| (c.offset, c.size))
                };
                self.sounds.push(Sound {
                    id: *id,
                    samples: u32_at(d, 0)?,
                    sample_rate: u16_at(d, 8)? as u32,
                    codec,
                    channel: None,
                    headers,
                    channels: 1,
                });
                continue;
            }
            let Some(f) = self.chunk(i, CHUNK_FORMAT) else { continue };
            let d = &self.data[f.offset..f.offset + f.size];
            if d.len() < 20 {
                return Err(damaged("short format chunk"));
            }
            self.sounds.push(Sound {
                id: *id,
                samples: u32_at(d, 0)?,
                sample_rate: u16_at(d, 8)? as u32,
                codec: Codec::from_byte(d[19]),
                channel: None,
                headers: None,
                channels: 1,
            });
        }
        Ok(())
    }
}

/// Decoded audio: 16-bit samples, interleaved if there are several channels.
#[derive(Debug, Clone)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

impl Pcm {
    pub fn duration_secs(&self) -> f32 {
        let frames = self.samples.len() / self.channels.max(1) as usize;
        if self.sample_rate == 0 { 0.0 } else { frames as f32 / self.sample_rate as f32 }
    }

    /// A `.wav` file (16-bit PCM).
    pub fn to_wav(&self) -> Vec<u8> {
        let data_len = (self.samples.len() * 2) as u32;
        let block_align = self.channels * 2;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&self.sample_rate.to_le_bytes());
        out.extend_from_slice(&(self.sample_rate * block_align as u32).to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }
}

const IMA_INDEX: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];
const IMA_STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

/// IMA ADPCM in 2048-byte blocks: step index (byte 0), predictor (i16 at 2),
/// then 4-bit samples, low nibble first.
pub fn decode_adpcm(data: &[u8], samples: usize) -> Vec<i16> {
    // Two samples per byte at most, whatever `samples` asks for.
    let mut out = Vec::with_capacity(samples.min(data.len().saturating_mul(2)));
    for block in data.chunks(2048) {
        if block.len() < 4 || out.len() >= samples {
            break;
        }
        let mut index = (block[0] as i32).clamp(0, 88);
        let mut predictor = i16::from_le_bytes([block[2], block[3]]) as i32;
        for &byte in &block[4..] {
            for nibble in [byte & 0xF, byte >> 4] {
                if out.len() >= samples {
                    return out;
                }
                let step = IMA_STEP[index as usize];
                let mut diff = step >> 3;
                if nibble & 1 != 0 {
                    diff += step >> 2;
                }
                if nibble & 2 != 0 {
                    diff += step >> 1;
                }
                if nibble & 4 != 0 {
                    diff += step;
                }
                if nibble & 8 != 0 {
                    diff = -diff;
                }
                predictor = (predictor + diff).clamp(-32768, 32767);
                index = (index + IMA_INDEX[nibble as usize]).clamp(0, 88);
                out.push(predictor as i16);
            }
        }
    }
    out
}

/// Decodes MPEG audio (the Enhanced edition's codec) to mono samples.
pub fn decode_mp3(data: &[u8]) -> Result<Vec<i16>, AwcError> {
    if data.is_empty() {
        return Ok(Vec::new());
    }
    match decode_mpeg_frames(data) {
        Ok(pcm) => Ok(pcm),
        // Recognising MPEG audio needs two frames in a row; a block may hold
        // only one. Decode it twice and keep the second copy.
        Err(_) if data.len() < 8192 => {
            let doubled = [data, data].concat();
            let pcm = decode_mpeg_frames(&doubled)?;
            Ok(pcm[pcm.len() / 2..].to_vec())
        }
        Err(e) => Err(e),
    }
}

fn decode_mpeg_frames(data: &[u8]) -> Result<Vec<i16>, AwcError> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let err = |e: symphonia::core::errors::Error| damaged(format!("MP3: {e}"));
    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(data.to_vec())), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(err)?;
    let params = format
        .default_track(TrackType::Audio)
        .and_then(|t| t.codec_params.as_ref())
        .and_then(|p| p.audio())
        .cloned()
        .ok_or_else(|| damaged("MP3 without audio"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &{
            let mut opts = AudioDecoderOptions::default();
            opts.gapless = false;
            opts
        })
        .map_err(err)?;
    let mut out = Vec::new();
    let mut frame: Vec<i16> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // Padding after the last frame ends the stream.
            Err(_) => break,
        };
        let Ok(buf) = decoder.decode(&packet) else { continue };
        let channels = buf.spec().channels().count().max(1);
        frame.clear();
        buf.copy_to_vec_interleaved(&mut frame);
        // Rockstar's streams are mono per channel; mix down just in case.
        out.extend(frame.chunks(channels).map(|c| (c.iter().map(|&s| s as i32).sum::<i32>() / channels as i32) as i16));
    }
    Ok(out)
}

/// The three Vorbis header packets, each after a 32-bit length.
fn vorbis_headers(d: &[u8]) -> Result<[&[u8]; 3], AwcError> {
    let mut at = 0;
    let mut packets = [&d[..0]; 3];
    for p in &mut packets {
        let len = u32_at(d, at)? as usize;
        *p = d.get(at + 4..at + 4 + len).ok_or_else(|| damaged("Vorbis header outside its chunk"))?;
        at += 4 + len;
    }
    Ok(packets)
}

/// Decodes Vorbis packets (16-bit length each) stored in 2048-byte units;
/// returns the first channel's samples.
pub fn decode_vorbis(headers: &[u8], data: &[u8]) -> Result<Vec<i16>, AwcError> {
    use lewton::audio::{PreviousWindowRight, read_audio_packet};
    use lewton::header::{read_header_ident, read_header_setup};
    let [ident, _comment, setup] = vorbis_headers(headers)?;
    let ident = read_header_ident(ident).map_err(|e| damaged(format!("Vorbis ident header: {e:?}")))?;
    let setup = read_header_setup(setup, ident.audio_channels, (ident.blocksize_0, ident.blocksize_1))
        .map_err(|e| damaged(format!("Vorbis setup header: {e:?}")))?;
    let mut window = PreviousWindowRight::new();
    let mut out = Vec::new();
    for unit in data.chunks(2048) {
        let mut at = 0;
        while at + 2 <= unit.len() {
            let len = u16::from_le_bytes([unit[at], unit[at + 1]]) as usize;
            if len == 0 || len == 0xFFFF || at + 2 + len > unit.len() {
                break;
            }
            let packet = &unit[at + 2..at + 2 + len];
            at += 2 + len;
            let pcm = read_audio_packet(&ident, &setup, packet, &mut window)
                .map_err(|e| damaged(format!("Vorbis packet: {e:?}")))?;
            if let Some(first) = pcm.first() {
                out.extend_from_slice(first);
            }
        }
    }
    Ok(out)
}

/// Opus is always decoded at this rate.
pub const OPUS_RATE: u32 = 48_000;
/// Samples the Opus encoder puts in front of a sound (its lookahead). The
/// containers do not store it; this is what GTA VI's sounds measure.
pub const OPUS_PRE_SKIP: usize = 312;

/// The Opus packets of 2048-byte units: each unit holds packets with a
/// 16-bit length in front; a zero length ends the unit.
fn opus_packets(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    data.chunks(2048).flat_map(|unit| {
        let mut at = 0;
        std::iter::from_fn(move || {
            let len = usize::from(u16::from_le_bytes([*unit.get(at)?, *unit.get(at + 1)?]));
            if len == 0 || at + 2 + len > unit.len() {
                return None;
            }
            at += 2 + len;
            Some(&unit[at - len..at])
        })
    })
}

/// Channels of an Opus packet (1 or 2), from its first byte.
fn opus_packet_channels(packet: &[u8]) -> usize {
    if packet.first().is_some_and(|toc| toc & 4 != 0) { 2 } else { 1 }
}

/// Samples per channel an Opus packet decodes to at 48 kHz, from its first
/// bytes (RFC 6716, section 3.1); 0 for a packet that is not valid.
fn opus_packet_samples(packet: &[u8]) -> usize {
    let Some(&toc) = packet.first() else { return 0 };
    let config = toc >> 3;
    let frame = match config {
        // SILK: 10, 20, 40, 60 ms.
        0..=11 => [480, 960, 1920, 2880][usize::from(config & 3)],
        // Hybrid: 10, 20 ms.
        12..=15 => [480, 960][usize::from(config & 1)],
        // CELT: 2.5, 5, 10, 20 ms.
        _ => [120, 240, 480, 960][usize::from(config & 3)],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => usize::from(packet.get(1).copied().unwrap_or(0) & 0x3F),
    };
    frame * frames
}

/// Decodes Opus packets to interleaved samples of `channels` channels.
fn decode_opus_packets<'a>(packets: impl Iterator<Item = &'a [u8]>, channels: usize) -> Result<Vec<i16>, AwcError> {
    /// The longest an Opus packet can be: 120 ms.
    const MAX_FRAME: usize = 5760;
    let mut decoder =
        opus_rs::OpusDecoder::new(OPUS_RATE as i32, channels).map_err(|e| damaged(format!("Opus decoder: {e}")))?;
    let mut frame = vec![0f32; MAX_FRAME * channels];
    let mut out = Vec::new();
    for packet in packets {
        let n = decoder.decode(packet, MAX_FRAME, &mut frame).map_err(|e| damaged(format!("Opus packet: {e}")))?;
        out.extend(frame[..n * channels].iter().map(|s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16));
    }
    Ok(out)
}

/// Decodes a sound stored as Opus: `frames` samples per channel, after the
/// encoder's lookahead.
pub fn decode_opus(data: &[u8], channels: usize, frames: usize) -> Result<Vec<i16>, AwcError> {
    let mut out = decode_opus_packets(opus_packets(data), channels)?;
    out.drain(..(OPUS_PRE_SKIP * channels).min(out.len()));
    out.truncate(frames * channels);
    Ok(out)
}

fn decode_codec(sound: &Sound, all: &[u8], data: &[u8], samples: usize) -> Result<Vec<i16>, AwcError> {
    let mut out = match sound.codec {
        Codec::Pcm16 => data.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect(),
        Codec::Adpcm => decode_adpcm(data, samples),
        Codec::Vorbis => {
            let (at, len) = sound.headers.ok_or_else(|| damaged("Vorbis sound without headers"))?;
            decode_vorbis(all.get(at..at + len).ok_or_else(|| damaged("Vorbis headers outside the file"))?, data)?
        }
        Codec::Opus => return decode_opus(data, usize::from(sound.channels.max(1)), samples),
        Codec::Other(7) => decode_mp3(data)?,
        Codec::Other(c) => return Err(damaged(format!("unsupported codec {c}"))),
    };
    if samples > 0 && out.len() > samples {
        out.truncate(samples);
    }
    Ok(out)
}

impl Awc {
    /// Decodes a single sound (index into [`Awc::sounds`]) of a container
    /// without a multi-channel stream.
    pub fn decode_sound(&self, index: usize) -> Result<Pcm, AwcError> {
        let sound = self.sounds.get(index).ok_or_else(|| damaged("no such sound"))?;
        if self.stream_format.is_some() {
            return self.decode_stream();
        }
        let stream = self.streams.iter().position(|(id, _)| *id == sound.id).ok_or_else(|| damaged("no stream"))?;
        let chunk = self.chunk(stream, CHUNK_DATA).ok_or_else(|| damaged("sound without data"))?;
        let data = &self.data[chunk.offset..chunk.offset + chunk.size];
        let samples = decode_codec(sound, &self.data, data, sound.samples as usize)?;
        let channels = if sound.codec == Codec::Opus { u16::from(sound.channels.max(1)) } else { 1 };
        Ok(Pcm { sample_rate: sound.sample_rate, channels, samples })
    }

    /// The data of each channel of a multi-channel stream: per block the bytes
    /// and the number of samples the block contributes.
    fn stream_channels(&self) -> Result<StreamBlocks<'_>, AwcError> {
        // GTA V (and RDR2's Vorbis streams) describe each channel of a block
        // in 24 bytes; RDR2's PCM/ADPCM streams in 16 (no MPEG fields).
        // The right layout adds up to the first channel's sample count.
        let expected = self.sounds.first().map_or(0, |s| s.samples as i64);
        let miss = |blocks: &StreamBlocks<'_>| -> i64 {
            let total: i64 = blocks.first().map_or(0, |b| b.iter().map(|(_, skip, n)| *n as i64 - *skip as i64).sum());
            (total - expected).abs()
        };
        match (self.stream_channels_with(24), self.stream_channels_with(16)) {
            (Ok(a), Ok(b)) => Ok(if miss(&b) < miss(&a) { b } else { a }),
            (Ok(a), Err(_)) => Ok(a),
            (Err(_), Ok(b)) => Ok(b),
            (Err(e), Err(_)) => Err(e),
        }
    }

    fn stream_channels_with(&self, info_size: usize) -> Result<StreamBlocks<'_>, AwcError> {
        let format = self.stream_format.as_ref().ok_or_else(|| damaged("not a stream"))?;
        let chunk = self.chunk(0, CHUNK_DATA).ok_or_else(|| damaged("stream without data"))?;
        let mut channels = vec![Vec::new(); format.channels];
        let end = chunk.offset + chunk.size;
        let mut block = chunk.offset;
        while block < end {
            let block_end = (block + format.block_size).min(end);
            let d = &self.data[block..block_end];
            // Per channel (24 bytes): start, seek entries, samples to skip at the
            // start, samples, MPEG frames, data bytes. Then a seek table per channel, then the
            // channels' data from the next 2048-byte boundary.
            let mut infos = Vec::with_capacity(format.channels);
            for c in 0..format.channels {
                let o = c * info_size;
                infos.push((
                    u32_at(d, o + 4)? as usize,
                    u32_at(d, o + 8)? as usize,
                    u32_at(d, o + 12)? as usize,
                    if info_size >= 24 { u32_at(d, o + 20)? as usize } else { 0 },
                ));
            }
            let mut pos = format.channels * info_size + infos.iter().map(|(entries, ..)| entries * 4).sum::<usize>();
            pos = pos.div_ceil(0x800) * 0x800;
            for (c, (entries, skip, samples, bytes)) in infos.into_iter().enumerate() {
                // MPEG channels give their size in bytes and follow each other
                // (16-byte aligned); PCM/ADPCM channels fill 2048-byte units.
                let mpeg = self.sounds.get(c).is_some_and(|s| matches!(s.codec, Codec::Other(_)));
                let (len, next) = if bytes > 0 {
                    (bytes, bytes.div_ceil(16) * 16)
                } else if mpeg {
                    // An MPEG channel without data in this block.
                    (0, 0)
                } else {
                    (entries * 2048, entries * 2048)
                };
                // The last block of a file may stop right after the used bytes.
                let region =
                    d.get(pos..(pos + len).min(d.len())).ok_or_else(|| damaged("block data outside the block"))?;
                channels[c].push((region, skip, samples));
                pos += next;
            }
            block = block_end;
        }
        Ok(channels)
    }

    /// Decodes an Opus stream. Each block repeats the end of the one before
    /// (the samples to skip): those packets are left out, and each channel is
    /// decoded in one go. A stereo channel becomes two channels of the result.
    fn decode_opus_stream(&self) -> Result<Pcm, AwcError> {
        let blocks = self.stream_channels_with(24)?;
        let mut decoded: Vec<Vec<i16>> = Vec::new();
        for (blocks, sound) in blocks.iter().zip(&self.sounds) {
            let mut packets = Vec::new();
            for (data, skip, _) in blocks {
                let mut skipped = 0;
                for packet in opus_packets(data) {
                    if skipped < *skip {
                        skipped += opus_packet_samples(packet).max(1);
                    } else {
                        packets.push(packet);
                    }
                }
            }
            let channels = usize::from(sound.channels.max(1));
            let mut pcm = decode_opus_packets(packets.into_iter(), channels)?;
            pcm.drain(..(OPUS_PRE_SKIP * channels).min(pcm.len()));
            pcm.truncate(sound.samples as usize * channels);
            for c in 0..channels {
                decoded.push(pcm.iter().skip(c).step_by(channels).copied().collect());
            }
        }
        let frames = decoded.iter().map(Vec::len).max().unwrap_or(0);
        let mut samples = Vec::with_capacity(frames * decoded.len());
        for i in 0..frames {
            samples.extend(decoded.iter().map(|ch| ch.get(i).copied().unwrap_or(0)));
        }
        Ok(Pcm { sample_rate: OPUS_RATE, channels: decoded.len().max(1) as u16, samples })
    }

    /// Decodes a multi-channel stream to one interleaved signal.
    pub fn decode_stream(&self) -> Result<Pcm, AwcError> {
        if self.sounds.first().is_some_and(|s| s.codec == Codec::Opus) {
            return self.decode_opus_stream();
        }
        let channels = self.stream_channels()?;
        let mut decoded = Vec::with_capacity(channels.len());
        for (blocks, sound) in channels.iter().zip(&self.sounds) {
            let mut out = Vec::with_capacity((sound.samples as usize).min(PREALLOCATE_SAMPLES));
            for (b, (data, skip, samples)) in blocks.iter().enumerate() {
                let limit = if sound.codec == Codec::Adpcm { *samples } else { 0 };
                let mut pcm = decode_codec(sound, &self.data, data, limit).map_err(|e| {
                    let head: Vec<String> = data.iter().take(8).map(|x| format!("{x:02x}")).collect();
                    damaged(format!(
                        "channel {} block {b} ({} bytes: {}): {e}",
                        sound.channel.unwrap_or(0),
                        data.len(),
                        head.join(" ")
                    ))
                })?;
                // A block decodes to `samples`; MPEG decoders may add a frame
                // (info header) in front. The first `skip` samples overlap the
                // previous block.
                if pcm.len() > *samples {
                    pcm.drain(..pcm.len() - samples);
                }
                pcm.truncate(*samples);
                out.extend_from_slice(pcm.get((*skip).min(pcm.len())..).unwrap_or_default());
            }
            out.truncate(sound.samples as usize);
            decoded.push(out);
        }
        let frames = decoded.iter().map(Vec::len).max().unwrap_or(0);
        let mut samples = Vec::with_capacity(frames * decoded.len());
        for i in 0..frames {
            for ch in &decoded {
                samples.push(ch.get(i).copied().unwrap_or(0));
            }
        }
        let sample_rate = self.sounds.first().map_or(44100, |s| s.sample_rate);
        Ok(Pcm { sample_rate, channels: decoded.len().max(1) as u16, samples })
    }
}

#[cfg(test)]
mod tests;
