//! Writing GTA V audio containers: a container rebuilt with new audio for
//! some of its sounds.
//!
//! Only containers of single sounds (no multi-channel stream) are written;
//! sounds can also be added.
//! Every stream keeps its id and its chunks; a replaced sound gets a new
//! format chunk (sample count, rate, codec; loop point kept when it still
//! lies inside the sound, or the fields an `.oac` gives), new data, and new
//! peak values. Its seek table, which would point into the old data, is left
//! out; its facial animation (a clip resource) can be kept, removed or set.
//! The result is not encrypted, which the game reads as well; a chunk index
//! table (each stream's first chunk) is written when the container had one.
//!
//! The layout follows CodeWalker's writer: header, stream words, chunk words,
//! then format and peak chunks, seek tables, other chunks (4-byte aligned)
//! and the data (16-byte aligned).

use super::*;

/// IMA ADPCM samples in one 2048-byte block: four header bytes, then two
/// samples per byte.
pub const ADPCM_BLOCK_SAMPLES: usize = 4088;

/// Samples per peak value.
const PEAK_WINDOW: usize = 4096;

/// Offsets and sizes of chunks have 28 bits.
const MAX_CHUNK_END: usize = 1 << 28;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum WriteError {
    #[error("streamed audio (music, radio, cutscenes) cannot be replaced yet, only containers of single sounds")]
    Stream,
    #[error("only GTA V audio containers can be written")]
    NotGtaV,
    #[error("the container is no multi-channel stream")]
    NotStream,
    #[error("channel {channel} is stored as {codec}; only IMA ADPCM streams can be written")]
    StreamCodec { channel: usize, codec: String },
    #[error("the stream has no channel {0}")]
    NoChannel(usize),
    #[error("channel {channel} has room for {max} samples; the new audio has {got} (cut it or shorten it)")]
    TooLong { channel: usize, max: usize, got: usize },
    #[error("the stream cannot be written: {0}")]
    Damaged(String),
    #[error("the container has no sound {0:08x}")]
    NoSound(u32),
    #[error("sound {id:08x} is mono; the new audio has {channels} channels (save it as mono)")]
    Channels { id: u32, channels: u16 },
    #[error("sound {id:08x}: a sample rate of {rate} Hz cannot be stored (at most 65535 Hz)")]
    Rate { id: u32, rate: u32 },
    #[error("sound {0:08x}: the new audio is empty")]
    Empty(u32),
    #[error("sound {0:08x}: only PCM and ADPCM can be written")]
    Codec(u32),
    #[error("the container would be too large (at most 256 MiB, 7 chunks per sound)")]
    TooLarge,
    #[error("a container needs at least one sound")]
    NoSoundsLeft,
}

/// The codec a replaced sound is stored with: the one it had, PCM or ADPCM; ADPCM for any other.
pub fn codec_for(old: Codec) -> Codec {
    if old == Codec::Pcm16 { Codec::Pcm16 } else { Codec::Adpcm }
}

/// Encodes 16-bit samples as IMA ADPCM in 2048-byte blocks (the layout
/// [`decode_adpcm`] reads): step index (byte 0), predictor (i16 at 2), then
/// 4-bit samples, low nibble first. The encoder's state runs on from block to
/// block; the last block is only as long as its samples need.
pub fn encode_adpcm(samples: &[i16]) -> Vec<u8> {
    encode_adpcm_from(samples, &mut AdpcmState::default())
}

/// The state of an IMA ADPCM encoder: what the decoder has reached after the samples so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdpcmState {
    predictor: i32,
    index: i32,
}

/// [`encode_adpcm`] from `state` (left at the state after the last sample), for audio written in several pieces:
/// every unit starts with the state, so a piece that goes on from the last one has no click at the join.
pub fn encode_adpcm_from(samples: &[i16], state: &mut AdpcmState) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len().div_ceil(ADPCM_BLOCK_SAMPLES) * 4 + samples.len().div_ceil(2));
    let (mut predictor, mut index) = (state.predictor, state.index);
    for block in samples.chunks(ADPCM_BLOCK_SAMPLES) {
        out.push(index as u8);
        out.push(0);
        out.extend_from_slice(&(predictor as i16).to_le_bytes());
        for pair in block.chunks(2) {
            let mut byte = 0u8;
            for (i, &s) in pair.iter().enumerate() {
                let nibble = adpcm_nibble(i32::from(s), &mut predictor, &mut index);
                byte |= nibble << (4 * i);
            }
            out.push(byte);
        }
    }
    *state = AdpcmState { predictor, index };
    out
}

/// The nibble that brings the decoder closest to `sample`; moves its state on.
fn adpcm_nibble(sample: i32, predictor: &mut i32, index: &mut i32) -> u8 {
    let step = IMA_STEP[*index as usize];
    let mut diff = sample - *predictor;
    let mut nibble = 0u8;
    if diff < 0 {
        nibble = 8;
        diff = -diff;
    }
    // The decoder adds step/8 and, per bit, step, step/2 and step/4.
    let mut delta = step >> 3;
    for (bit, part) in [(4, step), (2, step >> 1), (1, step >> 2)] {
        if diff >= part {
            nibble |= bit;
            diff -= part;
            delta += part;
        }
    }
    *predictor = if nibble & 8 != 0 { *predictor - delta } else { *predictor + delta }.clamp(-32768, 32767);
    *index = (*index + IMA_INDEX[usize::from(nibble)]).clamp(0, 88);
    nibble
}

/// The peak of a window of samples as the game stores it: twice the largest magnitude.
fn peak(samples: &[i16]) -> u16 {
    samples.iter().map(|&s| (i32::from(s).unsigned_abs() * 2).min(65535) as u16).max().unwrap_or(0)
}

/// Peak values of the windows after the first (whose peak is in the format chunk).
fn peak_chunk(samples: &[i16]) -> Vec<u8> {
    let count = samples.len().saturating_sub(PEAK_WINDOW) / PEAK_WINDOW;
    (1..=count).flat_map(|n| peak(&samples[n * PEAK_WINDOW..(n + 1) * PEAK_WINDOW]).to_le_bytes()).collect()
}

/// How a sound plays: the fields of its format chunk besides sample count, rate and codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playback {
    /// How much (in hundredths of a decibel) the sound was made louder; the game turns it down again.
    pub headroom: i16,
    /// The sample it loops back to; -1: it does not loop.
    pub loop_point: i32,
    pub loop_begin: u16,
    pub loop_end: u16,
    pub play_begin: u8,
    pub play_end: u16,
}

impl Default for Playback {
    /// No headroom, no loop, the whole sound.
    fn default() -> Self {
        Self { headroom: 0, loop_point: -1, loop_begin: 0, loop_end: 0, play_begin: 0, play_end: 0 }
    }
}

impl Awc {
    /// How the sound of a stream plays, from its format chunk; `None` without one (or in another game's layout).
    pub fn playback(&self, stream: usize) -> Option<Playback> {
        let c = self.chunk(stream, CHUNK_FORMAT)?;
        let f = self.data.get(c.offset..c.offset + c.size)?;
        Some(Playback {
            headroom: f.u16_at(10)?.cast_signed(),
            loop_point: f.u32_at(4)?.cast_signed(),
            loop_begin: f.u16_at(12)?,
            loop_end: f.u16_at(14)?,
            play_begin: *f.get(18)?,
            play_end: f.u16_at(16)?,
        })
    }
}

/// A sound's format chunk for new audio: `old` (or a new one, `size` bytes) with sample count, rate, codec and
/// peak written over. `playback`, when given, sets the other fields; else the loop point stays if it is still
/// inside the sound, and headroom and the play and loop ranges (of the old audio) are cleared.
fn format_chunk(old: Option<&[u8]>, size: usize, sound: &NewSound, codec: Codec) -> Vec<u8> {
    let samples = &sound.pcm.samples;
    let mut f = old.map_or_else(|| vec![0; size], <[u8]>::to_vec);
    f.resize(f.len().max(20), 0);
    let count = samples.len() as u32;
    f[0..4].copy_from_slice(&count.to_le_bytes());
    let loop_point = i32::from_le_bytes([f[4], f[5], f[6], f[7]]);
    let kept = if old.is_some() && loop_point >= 0 && (loop_point as u32) < count { loop_point } else { -1 };
    let p = sound.playback.unwrap_or(Playback { loop_point: kept, ..Playback::default() });
    f[4..8].copy_from_slice(&p.loop_point.to_le_bytes());
    f[8..10].copy_from_slice(&(sound.pcm.sample_rate as u16).to_le_bytes());
    f[10..12].copy_from_slice(&p.headroom.to_le_bytes());
    f[12..14].copy_from_slice(&p.loop_begin.to_le_bytes());
    f[14..16].copy_from_slice(&p.loop_end.to_le_bytes());
    f[16..18].copy_from_slice(&p.play_end.to_le_bytes());
    f[18] = p.play_begin;
    f[19] = match codec {
        Codec::Pcm16 => 0,
        _ => 4,
    };
    if f.len() >= 24 {
        // The peak of the first window; the upper half is kept.
        let first = peak(&samples[..samples.len().min(PEAK_WINDOW)]);
        f[20..22].copy_from_slice(&first.to_le_bytes());
    }
    f
}

/// Where a chunk goes in the file: format and peak chunks first, the data last.
fn chunk_rank(kind: u8) -> u8 {
    match kind {
        CHUNK_FORMAT | CHUNK_PEAK | CHUNK_STREAM_FORMAT => 0,
        CHUNK_SEEK_TABLE => 1,
        CHUNK_DATA => 3,
        _ => 2,
    }
}

fn chunk_align(kind: u8) -> usize {
    if kind == CHUNK_DATA { 16 } else { 4 }
}

/// A stream to write: its id and its chunks (kind, content).
type StreamOut = (u32, Vec<(u8, Vec<u8>)>);

/// What happens to a sound's facial animation (chunk [`CHUNK_ANIMATION`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anim<'a> {
    /// It stays as it is (or there is none).
    #[default]
    Keep,
    /// The sound has none.
    Remove,
    /// This clip resource (the bytes of a `.yclip` file).
    Set(&'a [u8]),
}

/// New audio for one sound: mono samples at a sample rate.
#[derive(Debug, Clone, Copy)]
pub struct NewSound<'a> {
    pub id: u32,
    pub pcm: &'a Pcm,
    /// How it is stored; `None`: as before ([`codec_for`]), PCM for a new sound.
    pub codec: Option<Codec>,
    /// Its format fields; `None`: see [`format_chunk`].
    pub playback: Option<Playback>,
    pub anim: Anim<'a>,
}

impl<'a> NewSound<'a> {
    pub fn new(id: u32, pcm: &'a Pcm) -> Self {
        Self { id, pcm, codec: None, playback: None, anim: Anim::Keep }
    }
}

/// The order of the streams in a written container.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// As in the container; new sounds after its own.
    Kept,
    /// As the new sounds are given; the container's other sounds after them.
    Given,
    /// By id.
    ById,
}

impl Awc {
    /// The container with new audio for the given sounds (by id), as a file.
    pub fn with_sounds_replaced(&self, new: &[NewSound]) -> Result<Vec<u8>, WriteError> {
        if let Some(n) = new.iter().find(|n| !self.sounds.iter().any(|s| s.id == n.id)) {
            return Err(WriteError::NoSound(n.id));
        }
        self.with_sounds(new, Order::Kept)
    }

    /// Whether the container can be written again with other sounds, or why not.
    pub fn writable(&self) -> Result<(), WriteError> {
        if self.stream_format.is_some() {
            return Err(WriteError::Stream);
        }
        if has_rdr2_chunks(&self.streams) || self.sounds.iter().any(|s| s.codec == Codec::Opus) {
            return Err(WriteError::NotGtaV);
        }
        Ok(())
    }

    /// The container without the sounds `ids`, as a file; at least one sound has to stay.
    pub fn without_sounds(&self, ids: &[u32]) -> Result<Vec<u8>, WriteError> {
        self.writable()?;
        if let Some(id) = ids.iter().find(|id| !self.streams.iter().any(|(s, _)| s == *id)) {
            return Err(WriteError::NoSound(*id));
        }
        let streams: Vec<StreamOut> = self
            .streams
            .iter()
            .filter(|(id, _)| !ids.contains(id))
            .map(|(id, chunks)| (*id, self.kept_chunks(chunks)))
            .collect();
        if streams.is_empty() {
            return Err(WriteError::NoSoundsLeft);
        }
        assemble(self.plain_flags(), &streams)
    }

    /// The flags of a written container: nothing encrypted (bits 1 and 3); the chunk index table (bit 0) as before.
    pub(super) fn plain_flags(&self) -> u16 {
        self.flags & !0b1010
    }

    /// The chunks of a sound that stays as it is.
    fn kept_chunks(&self, chunks: &[Chunk]) -> Vec<(u8, Vec<u8>)> {
        chunks.iter().map(|c| (c.kind, self.data[c.offset..c.offset + c.size].to_vec())).collect()
    }

    /// The container with the given sounds: the ones it has get new audio, others are added. Its sounds that
    /// are not given stay as they are.
    pub fn with_sounds(&self, new: &[NewSound], order: Order) -> Result<Vec<u8>, WriteError> {
        self.writable()?;
        for n in new {
            check_new_sound(n)?;
        }
        // A new sound's format chunk is as long as the container's (24 bytes with the first peak, or 20).
        let format_size = self
            .streams
            .iter()
            .enumerate()
            .find_map(|(i, _)| self.chunk(i, CHUNK_FORMAT).map(|c| c.size))
            .unwrap_or(20);
        let mut streams: Vec<StreamOut> = self
            .streams
            .iter()
            .map(|(id, chunks)| match new.iter().find(|n| n.id == *id) {
                Some(n) => {
                    let old = self.sounds.iter().find(|s| s.id == *id).map_or(Codec::Pcm16, |s| s.codec);
                    let codec = n.codec.unwrap_or_else(|| codec_for(old));
                    (*id, self.replaced_chunks(chunks, n, codec))
                }
                None => (*id, self.kept_chunks(chunks)),
            })
            .collect();
        for n in new.iter().filter(|n| !self.streams.iter().any(|(id, _)| *id == n.id)) {
            streams.push((n.id, fresh_chunks(n, format_size)));
        }
        match order {
            Order::Kept => {}
            Order::Given => {
                let rank = |id: &u32| new.iter().position(|n| n.id == *id).unwrap_or(new.len());
                streams.sort_by_key(|(id, _)| rank(id));
            }
            Order::ById => streams.sort_by_key(|(id, _)| *id),
        }
        assemble(self.plain_flags(), &streams)
    }

    /// The chunks of a sound with new audio: format, data and peaks rebuilt, the seek table left out, the
    /// animation as `n` says, the rest kept.
    fn replaced_chunks(&self, chunks: &[Chunk], n: &NewSound, codec: Codec) -> Vec<(u8, Vec<u8>)> {
        let mut out: Vec<(u8, Vec<u8>)> = chunks
            .iter()
            .filter_map(|c| {
                let old = &self.data[c.offset..c.offset + c.size];
                let bytes = match c.kind {
                    CHUNK_FORMAT => format_chunk(Some(old), 20, n, codec),
                    CHUNK_PEAK => peak_chunk(&n.pcm.samples),
                    CHUNK_DATA => data_chunk(&n.pcm.samples, codec),
                    CHUNK_SEEK_TABLE => return None,
                    CHUNK_ANIMATION => match n.anim {
                        Anim::Keep => old.to_vec(),
                        Anim::Remove => return None,
                        Anim::Set(clip) => clip.to_vec(),
                    },
                    _ => old.to_vec(),
                };
                Some((c.kind, bytes))
            })
            .collect();
        if let Anim::Set(clip) = n.anim
            && !out.iter().any(|(k, _)| *k == CHUNK_ANIMATION)
        {
            out.push((CHUNK_ANIMATION, clip.to_vec()));
        }
        out
    }
}

/// The chunks of a sound the container did not have.
fn fresh_chunks(n: &NewSound, format_size: usize) -> Vec<(u8, Vec<u8>)> {
    let codec = n.codec.unwrap_or(Codec::Pcm16);
    let mut out = vec![(CHUNK_FORMAT, format_chunk(None, format_size, n, codec))];
    if format_size >= 24 {
        out.push((CHUNK_PEAK, peak_chunk(&n.pcm.samples)));
    }
    if let Anim::Set(clip) = n.anim {
        out.push((CHUNK_ANIMATION, clip.to_vec()));
    }
    out.push((CHUNK_DATA, data_chunk(&n.pcm.samples, codec)));
    out
}

/// The samples as stored: 16-bit PCM, or IMA ADPCM padded to whole 32-bit words (as the game's are).
fn data_chunk(samples: &[i16], codec: Codec) -> Vec<u8> {
    if codec == Codec::Pcm16 {
        return samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    }
    let mut out = encode_adpcm(samples);
    out.resize(out.len().div_ceil(4) * 4, 0);
    out
}

fn check_new_sound(n: &NewSound) -> Result<(), WriteError> {
    if n.pcm.channels != 1 {
        return Err(WriteError::Channels { id: n.id, channels: n.pcm.channels });
    }
    if n.pcm.sample_rate == 0 || n.pcm.sample_rate > u32::from(u16::MAX) {
        return Err(WriteError::Rate { id: n.id, rate: n.pcm.sample_rate });
    }
    if n.pcm.samples.is_empty() {
        return Err(WriteError::Empty(n.id));
    }
    if n.codec.is_some_and(|c| !matches!(c, Codec::Pcm16 | Codec::Adpcm)) {
        return Err(WriteError::Codec(n.id));
    }
    if n.id > 0x1FFF_FFFF {
        return Err(WriteError::NoSound(n.id));
    }
    Ok(())
}

/// Lays out a container: header, chunk index table (flag bit 0), stream and chunk words, then the chunks.
fn assemble(flags: u16, streams: &[StreamOut]) -> Result<Vec<u8>, WriteError> {
    if streams.iter().any(|(_, c)| c.len() > 7) {
        return Err(WriteError::TooLarge);
    }
    let chunk_count: usize = streams.iter().map(|(_, c)| c.len()).sum();
    let index_table = if flags & 1 != 0 { streams.len() * 2 } else { 0 };
    let table_end = 16 + index_table + streams.len() * 4 + chunk_count * 8;
    let (offsets, body) = lay_out(streams, table_end, chunk_count)?;
    let mut out = Vec::with_capacity(table_end + body.len());
    write_tables(&mut out, flags, streams, table_end, index_table > 0, &offsets);
    out.extend_from_slice(&body);
    Ok(out)
}

/// The chunks' bytes after the tables (which end at `table_end`), and each chunk's offset in the file.
fn lay_out(
    streams: &[StreamOut],
    table_end: usize,
    chunk_count: usize,
) -> Result<(Vec<Vec<usize>>, Vec<u8>), WriteError> {
    // Chunks in file order: by rank, then stream, then their order in the stream.
    let mut order: Vec<(u8, usize, usize)> = Vec::with_capacity(chunk_count);
    for (s, (_, chunks)) in streams.iter().enumerate() {
        for (c, (kind, _)) in chunks.iter().enumerate() {
            order.push((chunk_rank(*kind), s, c));
        }
    }
    order.sort();
    let mut offsets: Vec<Vec<usize>> = streams.iter().map(|(_, c)| vec![0; c.len()]).collect();
    let mut body = Vec::new();
    for &(_, s, c) in &order {
        let (kind, bytes) = &streams[s].1[c];
        let align = chunk_align(*kind);
        body.resize((table_end + body.len()).div_ceil(align) * align - table_end, 0);
        offsets[s][c] = table_end + body.len();
        body.extend_from_slice(bytes);
        if table_end + body.len() > MAX_CHUNK_END {
            return Err(WriteError::TooLarge);
        }
    }
    Ok((offsets, body))
}

/// Header, chunk index table, stream and chunk words.
fn write_tables(
    out: &mut Vec<u8>,
    flags: u16,
    streams: &[StreamOut],
    table_end: usize,
    index_table: bool,
    offsets: &[Vec<usize>],
) {
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(streams.len() as u32).to_le_bytes());
    out.extend_from_slice(&(table_end as u32).to_le_bytes());
    if index_table {
        // Each stream's first chunk, counted over all streams.
        let mut first = 0usize;
        for (_, chunks) in streams {
            out.extend_from_slice(&(first as u16).to_le_bytes());
            first += chunks.len();
        }
    }
    for (id, chunks) in streams {
        out.extend_from_slice(&((id & 0x1FFF_FFFF) | ((chunks.len() as u32) << 29)).to_le_bytes());
    }
    for (s, (_, chunks)) in streams.iter().enumerate() {
        for (c, (kind, bytes)) in chunks.iter().enumerate() {
            let word = (u64::from(*kind) << 56) | ((bytes.len() as u64) << 28) | offsets[s][c] as u64;
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
}
