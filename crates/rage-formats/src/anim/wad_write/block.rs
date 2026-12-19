//! A block: the channels of every track for some frames, in one piece.

use rage_resource::ResourceError;

use super::channel::{Classes, Parts};
use super::{GROUP_SIZE, Shape, Track, bad};

/// Set in a group whose components each have a channel.
const PER_COMPONENT: u8 = 0x10;

/// A block's memory.
pub(super) struct Chunk {
    pub(super) data: Vec<u8>,
    /// Where pointers into the block itself are, and what they point at.
    pub(super) pointers: Vec<(usize, usize)>,
    /// Where each track's channel group is.
    pub(super) groups: Vec<usize>,
}

fn put(data: &mut Vec<u8>, words: &[u32]) -> usize {
    let at = data.len();
    data.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    at
}

impl Chunk {
    /// Block `b` of the tracks, of `frames` frames, laid out as the game's:
    /// the list of groups, every group with its channels and their data, then
    /// the constant vectors and quaternions.
    pub(super) fn new(tracks: &[Track], b: usize, frames: usize, classes: Classes) -> Result<Self, ResourceError> {
        let count = tracks.len();
        let mut out = Self { data: vec![0; 0x10 + count * 4], pointers: vec![(0, 0x10)], groups: Vec::new() };
        let mut constants: Vec<(usize, Vec<u32>)> = Vec::new();
        for (t, track) in tracks.iter().enumerate() {
            let channels = track.blocks.get(b).ok_or_else(|| bad("a track with too few blocks"))?;
            let per_component = !matches!(track.shape()?, Shape::Number | Shape::Events) && !channels[0].is_whole();
            let holds = track.format | if per_component { PER_COMPONENT } else { 0 };
            let what = u32::from_le_bytes([track.kind, holds, track.bone as u8, (track.bone >> 8) as u8]);
            let group = put(&mut out.data, &[what, 0, 0, 0, 0, channels.len() as u32]);
            debug_assert_eq!(out.data.len(), group + GROUP_SIZE);
            out.groups.push(group);
            out.pointers.push((0x10 + t * 4, group));
            for (k, channel) in channels.iter().enumerate() {
                let Parts { head, data, pointers, at_end } = channel.parts(classes);
                let at = put(&mut out.data, &head);
                out.pointers.push((group + 4 + k * 4, at));
                if at_end {
                    constants.push((at + 0x08, data));
                    continue;
                }
                let data = put(&mut out.data, &data);
                out.pointers.extend(pointers.into_iter().map(|(field, offset)| (at + field, data + offset)));
            }
        }
        let aligned = |data: &mut Vec<u8>| data.resize(data.len().next_multiple_of(16), 0);
        aligned(&mut out.data);
        for (field, words) in constants {
            let at = put(&mut out.data, &words);
            out.pointers.push((field, at));
        }
        let size = u32::try_from(out.data.len()).map_err(|_| bad("a block that is too large"))?;
        out.data[0x04..0x08].copy_from_slice(&(count as u32 * 0x1_0001).to_le_bytes());
        out.data[0x08..0x0C].copy_from_slice(&size.to_le_bytes());
        out.data[0x0C..0x10].copy_from_slice(&(frames as u32).to_le_bytes());
        Ok(out)
    }
}
