//! Writing GTA IV sounds: banks and streams with new audio.
//!
//! Beyond what the [parent module](super) describes:
//! * a bank of sounds starts with a u64 offset of its sound table, at `0x08`
//!   a u64 offset of its marker table, `0x10` the number of sounds, `0x14`
//!   that of markers, `0x18` where the audio starts (in 2 KiB steps). The
//!   audio of every sound starts on 2 KiB;
//! * tables have 16 bytes per entry: u64 offset behind the table, hash,
//!   size; sorted by hash, while what they point at has an order of its own.
//!   A few banks list a sound several times;
//! * a sound's info: u64 offset of its audio, `0x08` hash, `0x0C` bytes,
//!   `0x10` samples, `0x14` the sample a loop starts at (-1: none), `0x18` u16
//!   rate, `0x1A` i16 headroom, `0x1C` codec. ADPCM sounds go on with `0x20`
//!   a u64 (0x38), `0x28` the samples again, `0x34` a count and then three
//!   bytes of decoder state (i16 value, u8 step) for every 4096 samples; the
//!   first one is what decoding starts with. Two samples are a byte; the
//!   last one of an odd number is not stored;
//! * markers: a kind and the size of the rest, then 16 bytes each, of which
//!   the last four are a time in milliseconds;
//! * a stream also has at `0x1C` the offset of its marker table, `0x28` the
//!   number of markers, and at `0x00` a table with the first sample and the
//!   rate of every block;
//! * a block of a stream lists, behind its per-channel table, the first and
//!   last sample of every 2 KiB of the channels. Where the number of 2 KiB
//!   per channel is odd, channel 0 is followed by a copy of its next 2 KiB.
//!
//! Only files this module writes back byte for byte are changed.

use super::{IMA, Ima, IvaudError, PCM16, err, u32_at, u64_at};
use crate::awc::Pcm;

/// Audio is stored in units of this many bytes, also inside the blocks of streams.
const UNIT: usize = 0x800;
/// Samples between two stored decoder states: those of one unit.
const STATE_EVERY: usize = 4096;
const BANK_TABLE: usize = 0x1C;
const STREAM_TABLE: usize = 0x30;
const PCM_INFO: usize = 0x20;
const ADPCM_INFO: usize = 0x38;
/// The highest sample rate of the game's sounds.
const MAX_RATE: u32 = 48_000;
/// What a marker list starts with.
const MARKERS: u32 = 0x7DEE_F8B7;

/// A sound of a bank, or a channel of a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sound {
    pub hash: u32,
    pub samples: u32,
    /// The sample the sound goes on at after its end, if it is a loop.
    pub loop_start: Option<u32>,
    pub rate: u16,
    headroom: u16,
    codec: u32,
    /// The info from `0x20` on.
    more: Vec<u8>,
    data: Vec<u8>,
    /// How often it is in the table of its bank.
    entries: usize,
}

impl Sound {
    pub fn duration_secs(&self) -> f32 {
        if self.rate == 0 { 0.0 } else { self.samples as f32 / f32::from(self.rate) }
    }

    pub fn codec_name(&self) -> String {
        match self.codec {
            IMA => "IMA ADPCM".into(),
            PCM16 => "PCM".into(),
            c => format!("codec {c:#x}"),
        }
    }

    /// Decodes the sound.
    pub fn decode(&self) -> Result<Vec<i16>, IvaudError> {
        match self.codec {
            IMA => {
                let mut out = Vec::with_capacity(self.samples as usize);
                super::append_ima(&mut out, &mut first_state(&self.more), &self.data, self.samples as usize);
                Ok(out)
            }
            PCM16 => Ok(self.data.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s)).collect()),
            c => Err(err(format!("sound {:08x}: codec {c:#x} (only IMA ADPCM and PCM are read)", self.hash))),
        }
    }

    /// Gives it new audio, in the codec it has (ADPCM if that is not PCM).
    fn set(&mut self, samples: &[i16], rate: u32) -> Result<(), IvaudError> {
        if samples.is_empty() {
            return Err(err("the new audio is empty"));
        }
        if rate == 0 || rate > MAX_RATE {
            return Err(err(format!("a sample rate of {rate} Hz: the game's sounds have at most {MAX_RATE} Hz")));
        }
        self.samples = u32::try_from(samples.len()).map_err(|_| err("the new audio is too long"))?;
        self.rate = rate as u16;
        // A loop that started behind the new end starts over.
        self.loop_start = self.loop_start.map(|s| if s < self.samples { s } else { 0 });
        if self.codec == PCM16 {
            self.data = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
            return Ok(());
        }
        let mut samples = samples.to_vec();
        if samples.len() % 2 == 1 {
            samples.extend(samples.last().copied());
            self.samples += 1;
        }
        let (data, states) = encode(&samples);
        let mut more = if self.codec == IMA { self.more[..ADPCM_INFO - PCM_INFO].to_vec() } else { vec![0; 0x18] };
        more[0x00..0x08].copy_from_slice(&(ADPCM_INFO as u64).to_le_bytes());
        more[0x08..0x0C].copy_from_slice(&self.samples.to_le_bytes());
        more[0x14..0x18].copy_from_slice(&(states.len() as u32).to_le_bytes());
        for s in states {
            more.extend((s.predictor as i16).to_le_bytes());
            more.push(s.index as u8);
        }
        (self.codec, self.more, self.data) = (IMA, more, data);
        Ok(())
    }

    fn read(d: &[u8], at: usize, size: usize) -> Result<Self, IvaudError> {
        if size < PCM_INFO {
            return Err(err("a sound with too little information"));
        }
        let more = d.get(at + PCM_INFO..at + size).ok_or_else(|| err(format!("truncated at {at:#x}")))?.to_vec();
        let start = u32_at(d, at + 0x14)?;
        let rate = u32_at(d, at + 0x18)?;
        Ok(Self {
            hash: u32_at(d, at + 0x08)?,
            samples: u32_at(d, at + 0x10)?,
            loop_start: (start != u32::MAX).then_some(start),
            rate: rate as u16,
            headroom: (rate >> 16) as u16,
            codec: u32_at(d, at + 0x1C)?,
            more,
            data: Vec::new(),
            entries: 1,
        })
    }

    fn info(&self, data_at: usize) -> Vec<u8> {
        let mut out = (data_at as u64).to_le_bytes().to_vec();
        for w in [
            self.hash,
            self.data.len() as u32,
            self.samples,
            self.loop_start.unwrap_or(u32::MAX),
            u32::from(self.rate) | u32::from(self.headroom) << 16,
            self.codec,
        ] {
            out.extend(w.to_le_bytes());
        }
        out.extend(&self.more);
        out
    }
}

/// The state decoding starts with; `more` is an ADPCM sound's info from `0x20` on.
pub(super) fn first_state(more: &[u8]) -> Ima {
    match more.get(0x18..0x1B) {
        Some(s) => Ima { predictor: i16::from_le_bytes([s[0], s[1]]).into(), index: i32::from(s[2]).min(88) },
        None => Ima::default(),
    }
}

/// Encodes an even number of samples as IMA ADPCM; also returns the decoder's states for the sound's info.
fn encode(samples: &[i16]) -> (Vec<u8>, Vec<Ima>) {
    let mut state = Ima { predictor: samples[0].into(), index: 0 };
    let count = (samples.len() / 2 / UNIT).max(1);
    let mut states = Vec::with_capacity(count);
    let mut data = vec![0u8; samples.len() / 2];
    for (i, &s) in samples.iter().enumerate() {
        if i.is_multiple_of(STATE_EVERY) && states.len() < count {
            states.push(state);
        }
        data[i / 2] |= state.encode(s) << (4 * (i % 2));
    }
    (data, states)
}

/// What is known about a sound besides its audio: a hash and a list of things at times.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Marker {
    hash: u32,
    data: Vec<u8>,
}

impl Marker {
    /// Moves what is behind the new end (in milliseconds) to the end; whether something was.
    fn shorten(&mut self, end: u32) -> bool {
        let word = |d: &[u8], at: usize| u32_at(d, at).unwrap_or(0);
        if word(&self.data, 0) != MARKERS {
            return false;
        }
        let mut moved = false;
        for at in (0x14..self.data.len()).step_by(0x10) {
            if word(&self.data, at) > end {
                self.data[at..at + 4].copy_from_slice(&end.to_le_bytes());
                moved = true;
            }
        }
        moved
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bank,
    Stream { block_size: usize },
}

/// A bank of sounds or a streamed sound, with all its file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundFile {
    kind: Kind,
    /// The sounds of a bank or the channels of a stream, in the order they are stored.
    pub sounds: Vec<Sound>,
    markers: Vec<Marker>,
}

/// What entries of a table point at.
struct Entry {
    hash: u32,
    at: usize,
    size: usize,
    /// How many entries point at it.
    count: usize,
}

/// What a table at `at` points at, in the order it is stored.
fn read_table(d: &[u8], at: usize, count: usize) -> Result<Vec<Entry>, IvaudError> {
    if count > d.len() / 16 {
        return Err(err(format!("a table of {count} entries")));
    }
    let behind = at + count * 16;
    let mut all = (0..count)
        .map(|i| {
            let e = at + i * 16;
            let start = behind.checked_add(u64_at(d, e)?).filter(|s| *s <= d.len());
            let start = start.ok_or_else(|| err(format!("truncated at {e:#x}")))?;
            Ok((u32_at(d, e + 0x08)?, start, u32_at(d, e + 0x0C)? as usize))
        })
        .collect::<Result<Vec<_>, IvaudError>>()?;
    all.sort_by_key(|e| e.1);
    let same = all.chunk_by(|a, b| a == b);
    Ok(same.map(|e| Entry { hash: e[0].0, at: e[0].1, size: e[0].2, count: e.len() }).collect())
}

/// A table, sorted by hash, and its data; each with its hash and how often it is listed.
fn write_table(entries: &[(u32, Vec<u8>, usize)]) -> Vec<u8> {
    let mut at = 0;
    let mut list: Vec<(u32, usize, usize)> = Vec::with_capacity(entries.len());
    for (hash, data, count) in entries {
        list.extend(std::iter::repeat_n((*hash, at, data.len()), *count));
        at += data.len();
    }
    list.sort_by_key(|e| e.0);
    let mut out = Vec::with_capacity(entries.len() * 16 + at);
    for (hash, at, size) in list {
        out.extend((at as u64).to_le_bytes());
        out.extend(hash.to_le_bytes());
        out.extend((size as u32).to_le_bytes());
    }
    out.extend(entries.iter().flat_map(|(_, d, _)| d));
    out
}

fn put(d: &mut [u8], at: usize, v: usize) {
    d[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
}

/// How the audio of a stream's channels is spread over a block.
struct BlockLayout {
    header: usize,
    size: usize,
    channels: usize,
    /// Units of each channel in a full block.
    units: usize,
}

impl BlockLayout {
    fn new(size: usize, channels: usize) -> Result<Self, IvaudError> {
        let header = if channels > 3 { 0x1000 } else { UNIT };
        let units = (size.saturating_sub(header) / UNIT).saturating_sub(1) / channels;
        if units == 0 {
            return Err(err(format!("{channels} channels in blocks of {size} bytes")));
        }
        Ok(Self { header, size, channels, units })
    }

    fn blocks(&self, samples: usize) -> usize {
        samples.div_ceil(self.units * STATE_EVERY).max(1)
    }

    /// Writes a block: the units of every channel from `first` on.
    /// `header` is the memory the blocks' headers are made in, one after the other.
    fn write(&self, sounds: &[Sound], block: usize, header: &mut [u8]) -> Vec<u8> {
        let mut audio = vec![0u8; self.size - self.header];
        let samples = sounds[0].samples as usize;
        let first = block * self.units * STATE_EVERY;
        let here = (samples - first.min(samples)).min(self.units * STATE_EVERY);
        let is_last = first + here >= samples;
        let units = here.div_ceil(STATE_EVERY);
        let list = 0x18 + self.channels * 16;
        put(header, 0x00, 0x18);
        put(header, 0x08, list);
        put(header, 0x10, list);
        let mut at = 0;
        let mut copy = |header: &mut [u8], s: &Sound, at: usize, from: usize, count: usize| {
            for u in 0..count {
                let start = from + u * STATE_EVERY;
                let data = &s.data[(start / 2).min(s.data.len())..((start / 2) + UNIT).min(s.data.len())];
                audio[(at + u) * UNIT..][..data.len()].copy_from_slice(data);
                let end = (start + STATE_EVERY).min(first + here);
                put(header, list + (at + u) * 8, start);
                put(header, list + (at + u) * 8 + 4, end.wrapping_sub(1));
            }
        };
        for (c, sound) in sounds.iter().enumerate() {
            let entry = 0x18 + c * 16;
            put(header, entry, at);
            put(header, entry + 0x04, units);
            put(header, entry + 0x08, 0);
            put(header, entry + 0x0C, here);
            copy(header, sound, at, first, units);
            at += units;
            if c == 0 && self.channels > 1 && !is_last && units % 2 == 1 {
                copy(header, sound, at, first + here, 1);
                // The list says that nothing of it belongs to this block.
                put(header, list + at * 8 + 4, first + here - 1);
                at += 1;
            }
        }
        [&header[..self.header], &audio].concat()
    }

    /// Collects the audio of every channel.
    fn read(&self, d: &[u8], sounds: &mut [Sound]) -> Result<(), IvaudError> {
        let start = u32_at(d, 0x2C)? as usize;
        for b in 0..u32_at(d, 0x08)? as usize {
            let block = start + b * self.size;
            for (c, s) in sounds.iter_mut().enumerate() {
                let entry = block + 0x18 + c * 16;
                let at = block + self.header + u32_at(d, entry)? as usize * UNIT;
                let bytes = (u32_at(d, entry + 0x0C)? as usize) / 2;
                let data = d.get(at..at + bytes).ok_or_else(|| err(format!("channel {c} runs past the file")))?;
                s.data.extend(data);
            }
        }
        Ok(())
    }
}

impl SoundFile {
    /// Reads a bank or stream.
    pub fn parse(d: &[u8]) -> Result<Self, IvaudError> {
        if u32_at(d, 0x10)? == 0 { Self::parse_stream(d) } else { Self::parse_bank(d) }
    }

    /// Reads a file that is to be changed: one [`SoundFile::write`] gives back byte for byte.
    pub fn for_writing(d: &[u8]) -> Result<Self, IvaudError> {
        let file = Self::parse(d)?;
        if file.write()? != d {
            return Err(err("this sound file has a layout that cannot be written yet"));
        }
        Ok(file)
    }

    fn parse_bank(d: &[u8]) -> Result<Self, IvaudError> {
        if u64_at(d, 0x00)? != BANK_TABLE {
            return Err(err("not a GTA IV sound"));
        }
        let start = u32_at(d, 0x18)? as usize;
        let sounds = read_table(d, BANK_TABLE, u32_at(d, 0x10)? as usize)?;
        let sounds = sounds.into_iter().map(|Entry { at, size, count, .. }| {
            let mut s = Sound::read(d, at, size)?;
            s.entries = count;
            let (from, bytes) = (start.saturating_add(u64_at(d, at)?), u32_at(d, at + 0x0C)? as usize);
            let data = d.get(from..from.saturating_add(bytes));
            s.data = data.ok_or_else(|| err(format!("sound {:08x} runs past the file", s.hash)))?.to_vec();
            Ok(s)
        });
        Ok(Self {
            kind: Kind::Bank,
            sounds: sounds.collect::<Result<_, IvaudError>>()?,
            markers: read_markers(d, u64_at(d, 0x08)?, u32_at(d, 0x14)? as usize)?,
        })
    }

    fn parse_stream(d: &[u8]) -> Result<Self, IvaudError> {
        let info = super::info(d)?;
        let block_size = u32_at(d, 0x0C)? as usize;
        let sounds = read_table(d, u64_at(d, 0x14)?, info.channels)?;
        let mut sounds = sounds.into_iter().map(|e| Sound::read(d, e.at, e.size)).collect::<Result<Vec<_>, _>>()?;
        if sounds.len() != info.channels
            || sounds.iter().any(|s| (s.codec, s.samples, s.rate) != (IMA, sounds[0].samples, sounds[0].rate))
        {
            return Err(err("a stream that is not ADPCM, or whose channels differ, cannot be changed yet"));
        }
        BlockLayout::new(block_size, info.channels)?.read(d, &mut sounds)?;
        Ok(Self {
            kind: Kind::Stream { block_size },
            sounds,
            markers: read_markers(d, u64_at(d, 0x1C)?, u32_at(d, 0x28)? as usize)?,
        })
    }

    pub fn is_stream(&self) -> bool {
        self.kind != Kind::Bank
    }

    /// Gives the sound `hash` of a bank new audio (mono).
    pub fn replace(&mut self, hash: u32, pcm: &Pcm) -> Result<(), IvaudError> {
        if pcm.channels != 1 {
            return Err(err(format!("{} channels; the sounds of a bank are mono", pcm.channels)));
        }
        let sound = self.sounds.iter_mut().find(|s| s.hash == hash);
        sound.ok_or_else(|| err(format!("there is no sound {hash:08x}")))?.set(&pcm.samples, pcm.sample_rate)
    }

    /// Gives a stream new audio with as many channels as it has, or one for
    /// all of them. Returns whether markers behind the new end moved to it.
    pub fn replace_stream(&mut self, pcm: &Pcm) -> Result<bool, IvaudError> {
        let (own, new) = (self.sounds.len(), usize::from(pcm.channels));
        if !self.is_stream() || new == 0 || (new != 1 && new != own) {
            return Err(err(format!("{new} channels; this stream has {own}")));
        }
        let frames = pcm.samples.len() / new;
        for (c, sound) in self.sounds.iter_mut().enumerate() {
            let samples: Vec<i16> = pcm.samples.iter().skip(c % new).step_by(new).take(frames).copied().collect();
            sound.set(&samples, pcm.sample_rate)?;
        }
        let end = frames as u64 * 1000 / u64::from(pcm.sample_rate);
        let end = u32::try_from(end).unwrap_or(u32::MAX);
        Ok(self.markers.iter_mut().fold(false, |moved, m| m.shorten(end) | moved))
    }

    /// The file.
    pub fn write(&self) -> Result<Vec<u8>, IvaudError> {
        let total: usize = self.sounds.iter().map(|s| s.data.len() + UNIT).sum();
        if u32::try_from(total).is_err() {
            return Err(err("the file would be too large"));
        }
        match self.kind {
            Kind::Bank => Ok(self.write_bank()),
            Kind::Stream { block_size } => self.write_stream(block_size),
        }
    }

    fn marker_table(&self) -> Vec<u8> {
        write_table(&self.markers.iter().map(|m| (m.hash, m.data.clone(), 1)).collect::<Vec<_>>())
    }

    fn write_bank(&self) -> Vec<u8> {
        let mut at = 0usize;
        let mut infos = Vec::with_capacity(self.sounds.len());
        for s in &self.sounds {
            infos.push((s.hash, s.info(at), s.entries));
            at += s.data.len().next_multiple_of(UNIT);
        }
        let mut out = vec![0u8; BANK_TABLE];
        out.extend(write_table(&infos));
        let markers = out.len();
        out.extend(self.marker_table());
        out.resize(out.len().next_multiple_of(UNIT), 0);
        let start = out.len();
        put(&mut out, 0x00, BANK_TABLE);
        put(&mut out, 0x08, markers);
        put(&mut out, 0x10, self.sounds.iter().map(|s| s.entries).sum());
        put(&mut out, 0x14, self.markers.len());
        put(&mut out, 0x18, start);
        for s in &self.sounds {
            out.extend(&s.data);
            out.resize(out.len().next_multiple_of(UNIT), 0);
        }
        out
    }

    fn write_stream(&self, block_size: usize) -> Result<Vec<u8>, IvaudError> {
        let layout = BlockLayout::new(block_size, self.sounds.len())?;
        let samples = self.sounds[0].samples as usize;
        let blocks = layout.blocks(samples);
        let mut out = vec![0u8; STREAM_TABLE];
        out.extend(write_table(&self.sounds.iter().map(|s| (s.hash, s.info(0), 1)).collect::<Vec<_>>()));
        let markers = out.len();
        out.extend(self.marker_table());
        let seek = out.len();
        for b in 0..blocks {
            out.extend(((b * layout.units * STATE_EVERY) as u32).to_le_bytes());
            out.extend(u32::from(self.sounds[0].rate).to_le_bytes());
        }
        out.resize(out.len().next_multiple_of(UNIT), 0);
        let start = out.len();
        for (at, v) in [
            (0x00, seek),
            (0x08, blocks),
            (0x0C, block_size),
            (0x14, STREAM_TABLE),
            (0x1C, markers),
            (0x24, self.sounds.len()),
            (0x28, self.markers.len()),
            (0x2C, start),
        ] {
            put(&mut out, at, v);
        }
        let mut header =
            vec![0u8; layout.header.max(0x18 + layout.channels * 16 + (layout.units + 1) * layout.channels * 8)];
        for b in 0..blocks {
            out.extend(layout.write(&self.sounds, b, &mut header));
        }
        Ok(out)
    }
}

fn read_markers(d: &[u8], at: usize, count: usize) -> Result<Vec<Marker>, IvaudError> {
    let entries = read_table(d, at, count)?;
    entries
        .into_iter()
        .map(|Entry { hash, at, size, .. }| {
            let data = d.get(at..at + size).ok_or_else(|| err(format!("truncated at {at:#x}")))?;
            Ok(Marker { hash, data: data.to_vec() })
        })
        .collect()
}

#[cfg(test)]
mod tests;
