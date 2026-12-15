//! Rebuilding a Red Dead Redemption 2 texture dictionary with other
//! textures: new sizes, formats and mip counts, added and removed textures.
//!
//! The dictionary is laid out like the game's own: in the system segment the
//! root, the textures (176-byte structures, the first of the dictionary used
//! as the template for new ones), the list of texture pointers, the sorted
//! name hashes, the pages-info block and the names; in the graphics segment
//! the pixel data of every texture in the padded layout of
//! [`rdr2_storage`](crate::ytd::rdr2_storage), each aligned to 4 KiB (512
//! bytes for the small ones). The sizes of both segments are what the
//! archive stores as the resource's flags.

use rage_resource::{Resource, ResourceError};

use super::{Merged, bad, name_hash};
use crate::texture::{Dimension, Texture};
use crate::ytd::{TextureDictionary, rdr2_storage};

const SYSTEM_BASE: u64 = 0x5000_0000;
const GRAPHICS_BASE: u64 = 0x6000_0000;
const TEXTURE_SIZE: usize = 0xB0;
/// Where the embedded shader resource view starts in a texture structure.
const VIEW_AT: u64 = 0x68;

/// The dictionary with `list` as its textures (texture, template structure), sorted by name hash.
pub(super) fn build(dict: &TextureDictionary, merged: Merged) -> Result<Resource, ResourceError> {
    let mut list: Vec<(Texture, Vec<u8>)> = merged.list.into_iter().map(|(t, template, _)| (t, template)).collect();
    list.sort_by_key(|(t, _)| name_hash(&t.name));
    let count = list.len();

    let mut system = Segment::new();
    let mut graphics = Segment::new();
    let root = system.alloc(64);
    let textures: Vec<usize> = list.iter().map(|_| system.alloc(TEXTURE_SIZE)).collect();
    let list_at = system.alloc(count * 8);
    let hashes_at = system.alloc(count * 4);
    let has_pages_info = u64::from_le_bytes(dict.root[8..16].try_into().expect("8 bytes")) != 0;

    // Pixel data first: the size of the graphics segment says how many pages it has.
    let mut data_at = Vec::new();
    for (tex, _) in &list {
        let (blocks, rows) =
            rdr2_storage(tex).ok_or_else(|| bad(format!("{}: unsupported format {}", tex.name, tex.format.name())))?;
        let size = blocks * tex.format.block_or_pixel_bytes() as usize;
        let at = graphics.alloc_aligned(size, if size < 0x1000 { 0x200 } else { 0x1000 });
        let mut from = 0;
        for (row_at, len) in rows {
            let src =
                tex.data.get(from..from + len).ok_or_else(|| bad(format!("{}: pixel data too short", tex.name)))?;
            graphics.bytes[at + row_at..at + row_at + len].copy_from_slice(src);
            from += len;
        }
        data_at.push((at, blocks));
    }
    let graphics_len = graphics.finish();
    let pages_at = has_pages_info.then(|| system.alloc(16 + 8 * (1 + graphics_pages(graphics_len))));
    let name_at: Vec<usize> = list.iter().map(|(t, _)| system.alloc(t.name.len() + 1)).collect();

    let addr = |at: usize| SYSTEM_BASE + at as u64;
    let mut root_bytes = dict.root.clone();
    root_bytes.resize(64, 0);
    let counts = (count as u16).to_le_bytes();
    for at in [0x28, 0x2A, 0x38, 0x3A] {
        root_bytes[at..at + 2].copy_from_slice(&counts);
    }
    root_bytes[0x20..0x28].copy_from_slice(&addr(hashes_at).to_le_bytes());
    root_bytes[0x30..0x38].copy_from_slice(&addr(list_at).to_le_bytes());
    if let Some(at) = pages_at {
        root_bytes[8..16].copy_from_slice(&addr(at).to_le_bytes());
        system.bytes[at + 8] = 1;
        system.bytes[at + 9] = graphics_pages(graphics_len) as u8;
    }
    system.bytes[root..root + 64].copy_from_slice(&root_bytes);

    for (i, (tex, template)) in list.iter().enumerate() {
        let mut t = template.clone();
        t.resize(TEXTURE_SIZE, 0);
        let (data, blocks) = data_at[i];
        write_fields(&mut t, tex, blocks);
        t[0x28..0x30].copy_from_slice(&addr(name_at[i]).to_le_bytes());
        t[0x30..0x38].copy_from_slice(&(addr(textures[i]) + VIEW_AT).to_le_bytes());
        t[0x38..0x40].copy_from_slice(&(GRAPHICS_BASE + data as u64).to_le_bytes());
        system.bytes[textures[i]..textures[i] + TEXTURE_SIZE].copy_from_slice(&t);
        system.bytes[list_at + i * 8..list_at + i * 8 + 8].copy_from_slice(&addr(textures[i]).to_le_bytes());
        system.bytes[hashes_at + i * 4..hashes_at + i * 4 + 4].copy_from_slice(&name_hash(&tex.name).to_le_bytes());
        system.bytes[name_at[i]..name_at[i] + tex.name.len()].copy_from_slice(tex.name.as_bytes());
    }
    system.finish();
    Ok(Resource { version: dict.version, system: system.bytes, graphics: graphics.bytes })
}

/// Pages of the graphics segment as the game's own dictionaries have them:
/// one, and another for what does not fill a multiple of 64 KiB.
fn graphics_pages(len: usize) -> usize {
    if len.is_multiple_of(0x10000) { 1 } else { 2 }
}

/// A texture's shape written into its structure (pointers are set by the caller).
fn write_fields(t: &mut [u8], tex: &Texture, blocks: usize) {
    t[0x08..0x0C].copy_from_slice(&(blocks as u32).to_le_bytes());
    t[0x0C..0x10].copy_from_slice(&tex.format.block_or_pixel_bytes().to_le_bytes());
    t[0x18..0x1A].copy_from_slice(&(tex.width as u16).to_le_bytes());
    t[0x1A..0x1C].copy_from_slice(&(tex.height as u16).to_le_bytes());
    t[0x1C..0x1E].copy_from_slice(&(tex.depth.max(1) as u16).to_le_bytes());
    t[0x1E] = match tex.dimension {
        Dimension::Texture2D => 1,
        Dimension::Cube => 2,
        Dimension::Texture3D => 3,
    };
    t[0x1F] = tex.format.0 as u8;
    t[0x22] = tex.levels as u8;
    let usage = u32::from_le_bytes(t[0x40..0x44].try_into().expect("4 bytes"));
    let usage = (usage & !0x1F) | (u32::from(tex.usage) & 0x1F);
    t[0x40..0x44].copy_from_slice(&usage.to_le_bytes());
}

/// A segment under construction: blocks are appended, 16-byte aligned.
struct Segment {
    bytes: Vec<u8>,
}

impl Segment {
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    fn alloc(&mut self, len: usize) -> usize {
        self.alloc_aligned(len, 16)
    }

    fn alloc_aligned(&mut self, len: usize, align: usize) -> usize {
        let at = self.bytes.len().next_multiple_of(align);
        self.bytes.resize(at + len, 0);
        at
    }

    /// Pads the segment to a multiple of 16 bytes (the unit of the sizes the
    /// archive stores); returns its size.
    fn finish(&mut self) -> usize {
        let len = self.bytes.len().next_multiple_of(16);
        self.bytes.resize(len, 0);
        len
    }
}
