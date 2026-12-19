//! Reading everything a `.wad` says; what is not known is refused.

use rage_resource::{Resource, ResourceError};

use super::channel::{Channel, Classes};
use super::{Animation, Dictionary, PAGE_MAP_SIZE, Shape, TYPE, Track, bad, name_hash, ptr};

/// Reads the dictionary.
pub fn read(res: &Resource) -> Result<Dictionary, ResourceError> {
    let root = Resource::ROOT;
    if res.version != TYPE || !res.graphics.is_empty() || (res.u32(root + 0x08)?, res.u32(root + 0x0C)?) != (0, 1) {
        return Err(bad("not a GTA IV animation dictionary"));
    }
    let count = u64::from(res.u16(root + 0x1C)?);
    if res.u16(root + 0x14)? != res.u16(root + 0x1C)? || count == 0 {
        return Err(bad("the dictionary has no names or no animations"));
    }
    let (hashes, list) = (ptr(res, root + 0x10)?, ptr(res, root + 0x18)?);
    let classes = read_classes(res, ptr(res, list)?)?;
    let animations = (0..count)
        .map(|i| {
            let at = ptr(res, list + i * 4)?;
            let path = res.string(ptr(res, at + 0x1C)?)?;
            read_animation(res, at, classes, res.u32(hashes + i * 4)?, path.clone()).map_err(|e| match e {
                ResourceError::Format(what) => bad(format!("{path}: {what}")),
                other => other,
            })
        })
        .collect::<Result<_, _>>()?;
    Ok(Dictionary {
        class: res.u32(root)?,
        classes,
        page_map: res.bytes(ptr(res, root + 0x04)?, PAGE_MAP_SIZE)?.to_vec(),
        animations,
    })
}

/// The class pointers, found by the first channel of an animation.
fn read_classes(res: &Resource, animation: u64) -> Result<Classes, ResourceError> {
    if res.u16(animation + 0x24)? == 0 {
        return Err(bad("an animation without tracks"));
    }
    let track = ptr(res, ptr(res, animation + 0x20)?)?;
    let group = ptr(res, ptr(res, track + 0x08)?)?;
    Classes::of(res, res.u32(animation)?, ptr(res, group + 0x04)?)
}

fn read_animation(
    res: &Resource,
    at: u64,
    classes: Classes,
    hash: u32,
    path: String,
) -> Result<Animation, ResourceError> {
    let mut a = Animation {
        path,
        hash,
        words: [res.u32(at + 0x04)?, res.u32(at + 0x10)?, res.u32(at + 0x28)?, res.u32(at + 0x2C)?],
        frames: res.u16(at + 0x08)?.into(),
        stride: res.u16(at + 0x0A)?.into(),
        duration: f32::from_bits(res.u32(at + 0x0C)?),
        tracks: Vec::new(),
    };
    if a.name().is_empty() || name_hash(a.name()) != hash {
        return Err(bad("its name does not fit its hash"));
    }
    let (blocks, tracks) = (res.u16(at + 0x18)? as usize, u64::from(res.u16(at + 0x24)?));
    let ranges = a.block_frames();
    if a.frames == 0 || a.stride == 0 || blocks != ranges.len() || res.u32(at)? != classes.animation {
        return Err(bad(format!("{} frames in {blocks} blocks of {}", a.frames, a.stride)));
    }
    let list = ptr(res, at + 0x20)?;
    for t in 0..tracks {
        let track = read_track(res, ptr(res, list + t * 4)?, blocks, classes)?;
        // Whether the values make sense.
        track.values(&ranges)?;
        a.tracks.push(track);
    }
    let list = ptr(res, at + 0x14)?;
    for (b, frames) in ranges.iter().enumerate() {
        let block = ptr(res, list + b as u64 * 4)?;
        if (u64::from(res.u16(block + 0x04)?), res.u32(block + 0x0C)? as usize) != (tracks, frames.len()) {
            return Err(bad("a block of another size than its animation says"));
        }
    }
    Ok(a)
}

fn read_track(res: &Resource, at: u64, blocks: usize, classes: Classes) -> Result<Track, ResourceError> {
    let mut track = Track {
        kind: res.u8(at)?,
        format: res.u8(at + 1)?,
        bone: res.u16(at + 2)?,
        blocks: Vec::with_capacity(blocks),
    };
    Shape::of(track.format)?;
    if res.u16(at + 0x0C)? as usize != blocks {
        return Err(bad("a track with another number of blocks than its animation"));
    }
    let groups = ptr(res, at + 0x08)?;
    for b in 0..blocks as u64 {
        let group = ptr(res, groups + b * 4)?;
        let count = res.u32(group + 0x14)?;
        if count == 0 || count > 4 {
            return Err(bad(format!("a track with {count} channels")));
        }
        let channels = (0..u64::from(count)).map(|k| Channel::read(res, ptr(res, group + 4 + k * 4)?, classes));
        track.blocks.push(channels.collect::<Result<_, _>>()?);
    }
    Ok(track)
}
