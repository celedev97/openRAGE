//! Writing GTA IV animation dictionaries (`.wad`), and their text form.
//!
//! The whole file is understood and laid out anew. Beyond what
//! [`crate::wad`] describes (counted on the 761 dictionaries of `anim.img`
//! and samples of the cutscenes'):
//! * root: `0x04` the page map the game fills in while loading, `0x10` joaat
//!   hashes of the names (sorted) with their count, `0x18` the animations;
//! * animation (0x30): `0x0A` frames a block can hold minus one (a multiple
//!   of 16, minus one), `0x10` a number all animations with the same tracks
//!   share, `0x14` its blocks (pointer list, u16 count), `0x28` flags;
//! * block: one piece of memory with everything the tracks need for its
//!   frames. `0x00` pointer list of the channel groups (one per track), u16
//!   count, `0x08` its size, `0x0C` its frames;
//! * track: `0x01` what it holds (0 vector, 1 quaternion, 2 number, 3 whole
//!   numbers: events); a quaternion with three channels is a turn by three
//!   angles (only in `food.wad`);
//! * channel group (0x18): the track's kind, what it holds (plus `0x10` for
//!   vectors and quaternions in a channel per component) and bone, then up to
//!   four channels and their number;
//! * the class pointers of the structures have the same distance from each
//!   other; The Ballad of Gay Tony has others than the rest.
//!
//! The text form has every animation with the stored values of every frame:
//!
//! ```text
//! animation walk
//!   frames 31
//!   duration 1
//!   track rotation 417
//!     0 0 0 1
//! ```
//!
//! A track has one line per frame, or a single one when nothing changes. An
//! event track has a line `frame value` wherever its value changes.

use rage_resource::rsc5::{At, Pages, Rsc5Editor, flags as page_flags};
use rage_resource::{Resource, ResourceError};

mod block;
mod channel;
mod check;
mod read;
mod text;

pub use check::{Checked, check};
pub use read::read;
pub use text::Changes;

use block::Chunk;
use channel::{Channel, Classes};

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

fn ptr(res: &Resource, at: u64) -> Result<u64, ResourceError> {
    res.u32(at).map(u64::from)
}

/// Resource type of a `.wad`.
const TYPE: u32 = 1;
const PAGE_MAP_SIZE: usize = 0x210;
const ANIMATION_SIZE: usize = 0x30;
const TRACK_SIZE: usize = 0x10;
const GROUP_SIZE: usize = 0x18;
/// Most frames in one block of an animation this module lays out.
const BLOCK_FRAMES: usize = 256;

/// What a track holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Vector,
    Quaternion,
    /// A rotation stored as three angles.
    Angles,
    Number,
    Events,
}

impl Shape {
    fn of(format: u8) -> Result<Self, ResourceError> {
        Ok(match format {
            0 => Self::Vector,
            1 => Self::Quaternion,
            2 => Self::Number,
            3 => Self::Events,
            f => return Err(bad(format!("a track of an unknown format ({f})"))),
        })
    }

    /// Numbers per frame.
    fn width(self) -> usize {
        match self {
            Self::Vector | Self::Angles => 3,
            Self::Quaternion => 4,
            Self::Number | Self::Events => 1,
        }
    }
}

/// The values of a track: the bits of `width` numbers for every frame.
type Values = Vec<Vec<u32>>;

#[derive(Debug, Clone, PartialEq)]
struct Track {
    kind: u8,
    format: u8,
    bone: u16,
    /// The channels of each block.
    blocks: Vec<Vec<Channel>>,
}

#[derive(Debug, Clone, PartialEq)]
struct Animation {
    /// `pack:/<name>.anim`.
    path: String,
    hash: u32,
    /// The words at 0x04, 0x10, 0x28 and 0x2C, kept as they are.
    words: [u32; 4],
    frames: usize,
    /// Frames from the start of one block to that of the next.
    stride: usize,
    duration: f32,
    tracks: Vec<Track>,
}

/// An animation dictionary with everything its file says.
#[derive(Debug, Clone, PartialEq)]
pub struct Dictionary {
    /// The class pointer of the root.
    class: u32,
    classes: Classes,
    page_map: Vec<u8>,
    animations: Vec<Animation>,
}

impl Animation {
    fn name(&self) -> &str {
        let name = self.path.strip_prefix("pack:/").unwrap_or(&self.path);
        name.strip_suffix(".anim").unwrap_or(name)
    }

    /// The frames of each block; every one starts on the last of the one before.
    fn block_frames(&self) -> Vec<std::ops::Range<usize>> {
        block_frames(self.frames, self.stride)
    }
}

fn block_frames(frames: usize, stride: usize) -> Vec<std::ops::Range<usize>> {
    let last = frames.saturating_sub(1);
    (0..last.div_ceil(stride.max(1)).max(1)).map(|b| b * stride..((b + 1) * stride).min(last) + 1).collect()
}

/// How far blocks of a new animation with `frames` are apart.
fn stride_for(frames: usize) -> usize {
    frames.min(BLOCK_FRAMES).next_multiple_of(16).max(16) - 1
}

impl Track {
    fn shape(&self) -> Result<Shape, ResourceError> {
        match Shape::of(self.format)? {
            Shape::Quaternion if self.blocks.first().is_some_and(|b| b.len() == 3) => Ok(Shape::Angles),
            shape => Ok(shape),
        }
    }

    /// The values of every frame of `animation`, whose track this is.
    fn values(&self, blocks: &[std::ops::Range<usize>]) -> Result<Values, ResourceError> {
        let shape = self.shape()?;
        let mut out: Values = Vec::new();
        for (b, (channels, frames)) in self.blocks.iter().zip(blocks).enumerate() {
            let values = channel::decode(channels, shape, frames.len())?;
            out.extend(values.into_iter().skip(usize::from(b > 0)));
        }
        Ok(out)
    }

    /// Replaces the values.
    fn set(&mut self, values: &Values, blocks: &[std::ops::Range<usize>]) -> Result<(), ResourceError> {
        let shape = self.shape()?;
        self.blocks = blocks.iter().map(|frames| channel::encode(&values[frames.clone()], shape)).collect();
        Ok(())
    }
}

/// The hash an animation is found by: that of its name. The movements of a
/// model's textures, `<model>_uv_<n>`, have the hash of the model plus n + 1.
fn name_hash(name: &str) -> u32 {
    let joaat = rage_core::hash::joaat;
    match name.rsplit_once("_uv_").and_then(|(model, n)| Some((model, n.parse::<u16>().ok()?))) {
        Some((model, n)) => joaat(model).wrapping_add(u32::from(n) + 1),
        None => joaat(name),
    }
}

impl Dictionary {
    /// The names of the animations.
    pub fn names(&self) -> Vec<&str> {
        self.animations.iter().map(Animation::name).collect()
    }

    /// Whether both have the same animations, in whatever order.
    pub fn same_as(&self, other: &Self) -> bool {
        let sorted = |d: &Self| {
            let mut all = d.animations.clone();
            all.sort_by_key(|a| a.hash);
            all
        };
        sorted(self) == sorted(other)
    }

    /// The RSC5 file; `flags` are those of the original's header.
    pub fn write(&self, flags: u32) -> Result<Vec<u8>, ResourceError> {
        // The root and the page map; everything else is added.
        let pages = Pages { count: 4, shift: 0 };
        let mut start = vec![0u8; pages.size()];
        start[..4].copy_from_slice(&self.class.to_le_bytes());
        start[0x0C..0x10].copy_from_slice(&1u32.to_le_bytes());
        start[0x04..0x08].copy_from_slice(&(Resource::ROOT as u32 + 0x20).to_le_bytes());
        start[0x20..0x20 + PAGE_MAP_SIZE].copy_from_slice(&self.page_map);
        let count = u16::try_from(self.animations.len()).map_err(|_| bad("too many animations"))?;
        for at in [0x14, 0x16, 0x1C, 0x1E] {
            start[at..at + 2].copy_from_slice(&count.to_le_bytes());
        }
        let resource = Resource { version: TYPE, system: start, graphics: Vec::new() };
        let mut e = Rsc5Editor::new(&resource, page_flags(pages, Pages::default(), flags))?;
        let mut order: Vec<&Animation> = self.animations.iter().collect();
        order.sort_by_key(|a| a.hash);
        if let Some(pair) = order.windows(2).find(|p| p[0].hash == p[1].hash) {
            return Err(bad(format!("two animations are called {:?}", pair[0].name())));
        }
        let hashes = e.add_system(order.iter().flat_map(|a| a.hash.to_le_bytes()).collect());
        e.point(At::Kept(Resource::ROOT + 0x10), hashes);
        let list = e.add_system(vec![0; order.len() * 4]);
        e.point(At::Kept(Resource::ROOT + 0x18), list);
        for (i, animation) in order.into_iter().enumerate() {
            let at = self.write_animation(&mut e, animation)?;
            e.point(At::In(list, i * 4), at);
        }
        e.build()
    }

    fn write_animation(&self, e: &mut Rsc5Editor, a: &Animation) -> Result<rage_resource::rsc5::Block, ResourceError> {
        let ranges = a.block_frames();
        let small =
            |n: usize, what: &str| u16::try_from(n).map_err(|_| bad(format!("{:?} has too many {what}", a.name())));
        let (frames, stride) = (small(a.frames, "frames")?, small(a.stride, "frames in a block")?);
        let (tracks, blocks) = (small(a.tracks.len(), "tracks")?, small(ranges.len(), "blocks")?);

        let mut head = vec![0u8; ANIMATION_SIZE];
        let mut put = |at: usize, v: u32| head[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(0x00, self.classes.animation);
        put(0x04, a.words[0]);
        put(0x08, u32::from(frames) | u32::from(stride) << 16);
        put(0x0C, a.duration.to_bits());
        put(0x10, a.words[1]);
        put(0x18, u32::from(blocks) * 0x1_0001);
        put(0x24, u32::from(tracks) * 0x1_0001);
        put(0x28, a.words[2]);
        put(0x2C, a.words[3]);
        let head = e.add_system(head);
        let name = e.add_system(a.path.bytes().chain([0]).collect());
        e.point(At::In(head, 0x1C), name);

        // The track list, the tracks, and each one's list of groups.
        let groups_at = a.tracks.len() * (4 + TRACK_SIZE);
        let mut about = vec![0u8; groups_at + a.tracks.len() * ranges.len() * 4];
        for (t, track) in a.tracks.iter().enumerate() {
            let at = a.tracks.len() * 4 + t * TRACK_SIZE;
            about[at..at + 2].copy_from_slice(&[track.kind, track.format]);
            about[at + 2..at + 4].copy_from_slice(&track.bone.to_le_bytes());
            about[at + 4..at + 8].copy_from_slice(&u32::from(stride).to_le_bytes());
            about[at + 0x0C..at + 0x10].copy_from_slice(&(u32::from(blocks) * 0x1_0001).to_le_bytes());
        }
        let about = e.add_system(about);
        for t in 0..a.tracks.len() {
            let at = a.tracks.len() * 4 + t * TRACK_SIZE;
            e.point_into(At::In(about, t * 4), about, at);
            e.point_into(At::In(about, at + 0x08), about, groups_at + t * ranges.len() * 4);
        }
        e.point(At::In(head, 0x20), about);

        let list = e.add_system(vec![0; ranges.len() * 4]);
        e.point(At::In(head, 0x14), list);
        for (b, frames) in ranges.iter().enumerate() {
            let chunk = Chunk::new(&a.tracks, b, frames.len(), self.classes)?;
            let block = e.add_system(chunk.data);
            for (from, to) in chunk.pointers {
                e.point_into(At::In(block, from), block, to);
            }
            for (t, group) in chunk.groups.into_iter().enumerate() {
                e.point_into(At::In(about, groups_at + (t * ranges.len() + b) * 4), block, group);
            }
            e.point(At::In(list, b * 4), block);
        }
        Ok(head)
    }
}

#[cfg(test)]
mod tests;
