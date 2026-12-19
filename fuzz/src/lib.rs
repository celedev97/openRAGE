//! Shared helpers for the fuzz targets.

use std::path::PathBuf;

use rage_resource::Resource;

/// The most entries a target reads from one archive. Enough to reach every
/// code path; more only slows the fuzzer down on inputs with huge tables.
pub const MAX_ENTRIES: usize = 64;

/// Writes the input to a scratch file and returns its path. The archive
/// readers open files by path, so each run rewrites this one file. It lives
/// in `/dev/shm` when there is one, to keep the disk out of the loop.
pub fn scratch_file(data: &[u8], extension: &str) -> PathBuf {
    let shm = PathBuf::from("/dev/shm");
    let dir = if shm.is_dir() { shm } else { std::env::temp_dir() };
    let path = dir.join(format!("openrage-fuzz-{}.{extension}", std::process::id()));
    std::fs::write(&path, data).expect("the scratch file can be written");
    path
}

/// A resource made from raw input, without the compressed file around it, so
/// the fuzzer mutates the structures the parsers read rather than a deflate
/// stream.
///
/// Layout: `[selector: u8][version: u32 LE][split: u32 LE][pages...]`; the
/// pages before `split` (taken modulo their length) are system memory, the
/// rest graphics memory. Returns the selector and the resource.
pub fn resource(data: &[u8]) -> Option<(u8, Resource)> {
    let (&selector, rest) = data.split_first()?;
    let version = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?);
    let split = u32::from_le_bytes(rest.get(4..8)?.try_into().ok()?) as usize;
    let pages = &rest[8..];
    let split = split % (pages.len() + 1);
    let (system, graphics) = pages.split_at(split);
    Some((selector, Resource { version, system: system.to_vec(), graphics: graphics.to_vec() }))
}

/// The inverse of [`resource`], used to write seed inputs.
pub fn encode_resource(selector: u8, res: &Resource) -> Vec<u8> {
    let mut out = vec![selector];
    out.extend(res.version.to_le_bytes());
    out.extend((res.system.len() as u32).to_le_bytes());
    out.extend(&res.system);
    out.extend(&res.graphics);
    out
}
