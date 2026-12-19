//! The channels values are stored in.

use rage_resource::{Resource, ResourceError};

use super::{Shape, Values, bad, ptr};

const RAW: u8 = 1;
const CONSTANT: u8 = 4;
const QUANTISED: u8 = 6;
const INTS: u8 = 7;
const QUATERNION: u8 = 9;
const INT: u8 = 11;
const RUNS: u8 = 12;
const VECTOR: u8 = 13;

/// The fourth number of a constant vector.
const VECTOR_END: u32 = 0x7FC0_0001;

/// Numbers are kept as their bits: some of the game's are not numbers.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Channel {
    /// A float for every frame.
    Raw(Vec<u32>),
    Constant(u32),
    /// `offset + n * scale`, each `n` of `bits` bits.
    Quantised {
        bits: u32,
        count: u32,
        scale: u32,
        offset: u32,
        data: Vec<u32>,
    },
    Quaternion([u32; 4]),
    Vector([u32; 4]),
    /// A whole number for every frame.
    Ints(Vec<u32>),
    Int(u32),
    /// Whole numbers that each stay for some frames ([`Runs`]).
    Runs(Runs),
}

/// Values and for how many frames they stay. The lengths are Rice coded from
/// the lowest bit on: as many zeros as `length >> shift`, a one, the lower
/// `shift` bits, and a zero.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Runs {
    pub(super) values: Vec<u32>,
    pub(super) bits: u32,
    pub(super) shift: u32,
    pub(super) code: Vec<u32>,
}

/// How a channel is stored.
pub(super) struct Parts {
    pub(super) head: Vec<u32>,
    pub(super) data: Vec<u32>,
    /// Pointers of the structure into the data: the field, and the offset in the data.
    pub(super) pointers: Vec<(usize, usize)>,
    /// Whether the data goes to the end of the block (aligned) instead of right behind the structure.
    pub(super) at_end: bool,
}

/// The class pointers of a file: those of channels have fixed distances from
/// the animations', which depend on the program the file was made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Classes {
    pub(super) animation: u32,
    distances: &'static [(u8, u32); 8],
}

const DISTANCES: [[(u8, u32); 8]; 3] = [
    // The main game and The Lost and Damned.
    [
        (RAW, 2504),
        (CONSTANT, 2072),
        (QUANTISED, 3704),
        (INTS, 2600),
        (QUATERNION, 2312),
        (INT, 2168),
        (RUNS, 3864),
        (VECTOR, 2408),
    ],
    // The Ballad of Gay Tony.
    [
        (RAW, 9248),
        (CONSTANT, 9792),
        (QUANTISED, 11840),
        (INTS, 9488),
        (QUATERNION, 10024),
        (INT, 10176),
        (RUNS, 12216),
        (VECTOR, 10320),
    ],
    // Two of its map files, where the animations' class lies 120 bytes further.
    [
        (RAW, 9128),
        (CONSTANT, 9672),
        (QUANTISED, 11720),
        (INTS, 9368),
        (QUATERNION, 9904),
        (INT, 10056),
        (RUNS, 12096),
        (VECTOR, 10200),
    ],
];

impl Classes {
    /// The classes of the file whose animations have the class `animation`; `channel` is any of its channels.
    pub(super) fn of(res: &Resource, animation: u32, channel: u64) -> Result<Self, ResourceError> {
        let own = (res.u8(channel + 5)?, res.u32(channel)?.wrapping_sub(animation));
        let distances = DISTANCES.iter().find(|d| d.contains(&own));
        let distances =
            distances.ok_or_else(|| bad(format!("a channel of kind {} with a class that is not known", own.0)))?;
        Ok(Self { animation, distances })
    }

    #[cfg(test)]
    pub(super) fn test(animation: u32, table: usize) -> Self {
        Self { animation, distances: &DISTANCES[table] }
    }

    /// The class of channels of this kind (all that are read are in the table).
    fn channel(&self, kind: u8) -> u32 {
        let distance = self.distances.iter().find(|(k, _)| *k == kind).map_or(0, |(_, d)| *d);
        self.animation.wrapping_add(distance)
    }
}

fn words(res: &Resource, at: u64, count: usize) -> Result<Vec<u32>, ResourceError> {
    let bytes = res.bytes(at, count * 4)?;
    Ok(bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect())
}

impl Channel {
    /// Reads the channel at `at`; `classes` are those of the file.
    pub(super) fn read(res: &Resource, at: u64, classes: Classes) -> Result<Self, ResourceError> {
        let kind = res.u8(at + 5)?;
        let channel = match kind {
            RAW | INTS => {
                let data = words(res, ptr(res, at + 0x08)?, res.u16(at + 0x0C)?.into())?;
                if kind == RAW { Self::Raw(data) } else { Self::Ints(data) }
            }
            CONSTANT => Self::Constant(res.u32(at + 0x08)?),
            INT => Self::Int(res.u32(at + 0x08)?),
            QUANTISED => {
                let (bits, count) = (res.u32(at + 0x0C)?, res.u32(at + 0x10)?);
                if bits == 0 || bits > 32 || count > 1 << 16 {
                    return Err(bad(format!("a channel of {count} values of {bits} bits")));
                }
                Self::Quantised {
                    bits,
                    count,
                    scale: res.u32(at + 0x14)?,
                    offset: res.u32(at + 0x18)?,
                    data: words(res, ptr(res, at + 0x08)?, (bits * count).div_ceil(32) as usize)?,
                }
            }
            QUATERNION | VECTOR => {
                let v = words(res, ptr(res, at + 0x08)?, 4)?;
                let v = [v[0], v[1], v[2], v[3]];
                if kind == QUATERNION { Self::Quaternion(v) } else { Self::Vector(v) }
            }
            RUNS => {
                let (bits, shift) = (res.u32(at + 0x14)?, res.u32(at + 0x18)?);
                if bits > 1 << 20 || shift > 16 {
                    return Err(bad("an event track of an unknown kind"));
                }
                Self::Runs(Runs {
                    values: words(res, ptr(res, at + 0x08)?, res.u16(at + 0x0C)?.into())?,
                    bits,
                    shift,
                    code: words(res, ptr(res, at + 0x10)?, bits.div_ceil(32) as usize)?,
                })
            }
            k => return Err(bad(format!("a channel of an unknown kind ({k})"))),
        };
        if res.u32(at)? != classes.channel(kind) {
            return Err(bad(format!("a channel of kind {kind} with another class than its kind's")));
        }
        Ok(channel)
    }

    /// Whether it holds all components of a vector or quaternion.
    pub(super) fn is_whole(&self) -> bool {
        matches!(self, Self::Quaternion(_) | Self::Vector(_))
    }

    /// Its structure, with `0` for pointers, and its data.
    pub(super) fn parts(&self, classes: Classes) -> Parts {
        let head = |kind: u8, more: &[u32]| [&[classes.channel(kind), u32::from(kind) << 8], more].concat();
        let parts = |head: Vec<u32>, data: &[u32]| {
            let pointers = if data.is_empty() { Vec::new() } else { vec![(0x08, 0)] };
            Parts { head, data: data.to_vec(), pointers, at_end: self.is_whole() }
        };
        match self {
            Self::Raw(v) => parts(head(RAW, &[0, v.len() as u32 * 0x1_0001]), v),
            Self::Ints(v) => parts(head(INTS, &[0, v.len() as u32 * 0x1_0001]), v),
            Self::Constant(v) => parts(head(CONSTANT, &[*v]), &[]),
            Self::Int(v) => parts(head(INT, &[*v]), &[]),
            Self::Quantised { bits, count, scale, offset, data } => {
                parts(head(QUANTISED, &[0, *bits, *count, *scale, *offset]), data)
            }
            Self::Quaternion(v) => parts(head(QUATERNION, &[0]), v),
            Self::Vector(v) => parts(head(VECTOR, &[0]), v),
            Self::Runs(r) => {
                let count = r.values.len();
                let head = head(RUNS, &[0, count as u32 * 0x1_0001, 0, r.bits, r.shift]);
                let mut out = parts(head, &[r.values.clone(), r.code.clone()].concat());
                out.pointers.push((0x10, count * 4));
                out
            }
        }
    }

    /// The number of every frame.
    fn column(&self, frames: usize) -> Result<Vec<u32>, ResourceError> {
        let exactly = |v: &Vec<u32>| match v.len() == frames {
            true => Ok(v.clone()),
            false => Err(bad(format!("{} values for {frames} frames", v.len()))),
        };
        match self {
            Self::Raw(v) | Self::Ints(v) => exactly(v),
            Self::Constant(v) | Self::Int(v) => Ok(vec![*v; frames]),
            Self::Quantised { bits, count, scale, offset, data } => {
                if *count as usize != frames {
                    return Err(bad(format!("{count} values for {frames} frames")));
                }
                let (scale, offset) = (f32::from_bits(*scale), f32::from_bits(*offset));
                Ok((0..frames).map(|i| (offset + packed(data, *bits, i) as f32 * scale).to_bits()).collect())
            }
            Self::Runs(r) => exactly(&r.frames()?),
            Self::Quaternion(_) | Self::Vector(_) => Err(bad("a constant in place of a single value")),
        }
    }
}

/// The `i`th of `bits`-wide values.
fn packed(data: &[u32], bits: u32, i: usize) -> u64 {
    let start = i * bits as usize;
    let word = |k: usize| u64::from(data.get(k).copied().unwrap_or(0));
    ((word(start / 32) | word(start / 32 + 1) << 32) >> (start % 32)) & ((1u64 << bits) - 1)
}

impl Runs {
    /// The value of every frame.
    pub(super) fn frames(&self) -> Result<Vec<u32>, ResourceError> {
        let mut at = 0;
        let mut bit = || {
            let b = self.code.get(at / 32).map(|w| w >> (at % 32) & 1);
            at += 1;
            b.ok_or_else(|| bad("an event track ends too early"))
        };
        let mut out = Vec::new();
        for &value in &self.values {
            let mut length = 0usize;
            while bit()? == 0 {
                length += 1 << self.shift;
            }
            for k in 0..self.shift {
                length += (bit()? as usize) << k;
            }
            if bit()? != 0 || out.len() + length > 1 << 16 {
                return Err(bad("an event track of an unknown kind"));
            }
            out.extend(std::iter::repeat_n(value, length));
        }
        Ok(out)
    }

    /// The code for the value of every frame: the shortest one whose `shift` is at least 2, as the
    /// game's (all 4,553 of `anim.img`).
    pub(super) fn encode(frames: &[u32]) -> Self {
        let runs: Vec<(u32, usize)> = frames.chunk_by(|a, b| a == b).map(|r| (r[0], r.len())).collect();
        let size = |shift: u32| runs.iter().map(|(_, n)| (n >> shift) as u32 + shift + 2).sum::<u32>();
        let shift = (2..=16).min_by_key(|&s| size(s)).unwrap_or(2);
        let mut bits: Vec<bool> = Vec::new();
        for (_, n) in &runs {
            bits.extend(std::iter::repeat_n(false, n >> shift));
            bits.push(true);
            bits.extend((0..shift).map(|k| n >> k & 1 == 1));
            bits.push(false);
        }
        let word = |w: &[bool]| w.iter().enumerate().fold(0, |v, (k, &b)| v | u32::from(b) << k);
        Self {
            values: runs.iter().map(|(v, _)| *v).collect(),
            bits: bits.len() as u32,
            shift,
            code: bits.chunks(32).map(word).collect(),
        }
    }
}

/// The values of a block's frames.
pub(super) fn decode(channels: &[Channel], shape: Shape, frames: usize) -> Result<Values, ResourceError> {
    match (shape, channels) {
        (Shape::Quaternion, [Channel::Quaternion(v)]) => Ok(vec![v.to_vec(); frames]),
        (Shape::Vector, [Channel::Vector(v)]) => Ok(vec![v[..3].to_vec(); frames]),
        _ if channels.len() == shape.width() => {
            let events = |c: &Channel| matches!(c, Channel::Ints(_) | Channel::Int(_) | Channel::Runs(_));
            if channels.iter().any(|c| events(c) != (shape == Shape::Events)) {
                return Err(bad("a track with channels of another kind"));
            }
            let columns: Vec<Vec<u32>> = channels.iter().map(|c| c.column(frames)).collect::<Result<_, _>>()?;
            Ok((0..frames).map(|f| columns.iter().map(|c| c[f]).collect()).collect())
        }
        _ => Err(bad(format!("a track with {} channels", channels.len()))),
    }
}

/// Channels for the values of a block's frames, which they keep exactly.
pub(super) fn encode(values: &[Vec<u32>], shape: Shape) -> Vec<Channel> {
    let first = &values[0];
    let constant = values.iter().all(|v| v == first);
    match shape {
        Shape::Events if constant => vec![Channel::Int(first[0])],
        Shape::Events => vec![Channel::Runs(Runs::encode(&values.iter().map(|v| v[0]).collect::<Vec<_>>()))],
        Shape::Quaternion if constant => vec![Channel::Quaternion([first[0], first[1], first[2], first[3]])],
        Shape::Vector if constant => vec![Channel::Vector([first[0], first[1], first[2], VECTOR_END])],
        _ => (0..shape.width())
            .map(|k| match values.iter().all(|v| v[k] == first[k]) {
                true => Channel::Constant(first[k]),
                false => Channel::Raw(values.iter().map(|v| v[k]).collect()),
            })
            .collect(),
    }
}
