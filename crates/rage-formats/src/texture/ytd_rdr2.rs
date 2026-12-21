//! Writing Red Dead Redemption 2's texture dictionaries (`.ytd`, resource
//! version 2): replacing textures by ones of any size and format, adding and
//! removing them, and making a dictionary from scratch.
//!
//! When every edit replaces a texture with one of the same shape, only its
//! pixels are overwritten. Any other edit writes the dictionary anew, the way
//! the game's own are laid out (measured on 69,001 of them, checked on all 88,377):
//!
//! * system segment: root (64 bytes), texture structures, pages info, pointer
//!   list, names, name hashes in ascending order; blocks 16-byte aligned. The
//!   pages info is 16 bytes and 8 more for each page (the game fills them in
//!   while loading), so it must not be smaller: with room for fewer pages the
//!   game overwrites what follows it and stops with a RAGE error;
//! * graphics segment: the pixels of each texture, largest first, at
//!   multiples of 256. Each takes the space [`rdr2_reserved_blocks`] gives,
//!   its tight rows first, then zeros;
//! * a few textures keep their pixels at the end of the system segment
//!   ([`FLAGS_IN_SYSTEM`]); they stay there;
//! * a segment is one page when it is smaller than 64 KB or a multiple of it;
//!   otherwise its last, incomplete 64 KB are a page of their own, which no
//!   block crosses into. Segments of 64 KB and more are filled up here, so
//!   there is always one page.
//!
//! The structures of kept textures are the originals, so fields OpenRAGE does
//! not interpret survive. In a new texture they have the values they have in
//! all of the game's: they do not vary.

use rage_core::hash::joaat;
use rage_resource::{Resource, ResourceError};

use crate::texture::ytd::{Layout, TextureDictionary, VERSION_RDR2, rdr2_reserved_blocks};
use crate::texture::ytd_write::{Edit, check_pixel_data, find_texture, overwrite_pixels, same_shape};
use crate::texture::{Dimension, Format, Texture};

const GRAPHICS: u64 = 0x6000_0000;
const ROOT_SIZE: usize = 64;
const TEXTURE_SIZE: usize = 0xB0;
/// Segments larger than this are made of pages of this size (the last may be smaller).
const PAGE: usize = 0x1_0000;
const PIXEL_ALIGN: usize = 256;
/// Bytes of the pages info before the room for the page addresses.
const PAGES_INFO: usize = 16;
/// Most bytes of a segment: its size shares a 32-bit word with flags.
const MAX_SEGMENT: usize = 0x7FFF_FFF0;
/// Largest side of a texture (Direct3D 12).
const MAX_SIDE: u32 = 16384;
/// Most slices of an array or a volume (Direct3D 12).
const MAX_SLICES: u32 = 2048;
/// Most textures of a dictionary the reader takes.
const MAX_TEXTURES: usize = 4096;

/// Texture flags (`0x10`) when the pixels are in graphics memory.
const FLAGS: u32 = 0x1800_8002;
/// Texture flags when the pixels are in the system segment; `0x44` is then [`IN_SYSTEM`].
#[cfg(test)]
const FLAGS_IN_SYSTEM: u32 = 0x1840_8002;
#[cfg(test)]
const IN_SYSTEM: u32 = 0x0100_0000;

/// The pixel formats textures of the game have.
const FORMATS: [Format; 24] = [
    Format::BC1_UNORM,
    Format::BC1_UNORM_SRGB,
    Format::BC2_UNORM,
    Format::BC3_UNORM,
    Format::BC3_UNORM_SRGB,
    Format::BC4_UNORM,
    Format::BC5_UNORM,
    Format::BC6H_UF16,
    Format::BC7_UNORM,
    Format::BC7_UNORM_SRGB,
    Format::B5G5R5A1_UNORM,
    Format::B8G8R8A8_UNORM,
    Format::B8G8R8A8_UNORM_SRGB,
    Format::R8G8B8A8_UNORM,
    Format::R8G8B8A8_UNORM_SRGB,
    Format::R10G10B10A2_UNORM,
    Format::R11G11B10_FLOAT,
    Format::R16G16B16A16_FLOAT,
    Format::R32G32B32A32_FLOAT,
    Format::R16_UNORM,
    Format::R16_FLOAT,
    Format::R32_FLOAT,
    Format::R8_UNORM,
    Format::A8_UNORM,
];

/// An edited dictionary.
#[derive(Clone)]
pub struct Edited {
    pub resource: Resource,
    /// True if only pixels were overwritten (layout untouched).
    pub in_place: bool,
    pub replaced: usize,
    pub added: usize,
    pub removed: usize,
}

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

/// A texture of the dictionary to be written.
struct Slot<'a> {
    name: String,
    texture: &'a Texture,
    /// Its structure, as read or as the game writes it.
    template: Vec<u8>,
    in_system: bool,
    /// Bytes it took in the dictionary it was read from, for the pixels it still has.
    stored: usize,
}

/// Applies `edits` to the dictionary `dict` read from `res`.
pub fn apply(res: &Resource, dict: &TextureDictionary, edits: &[Edit]) -> Result<Edited, ResourceError> {
    check_dictionary(dict)?;
    for e in edits {
        if let Edit::Set(t) = e {
            check_texture(t)?;
        }
    }
    let same = |e: &Edit| match e {
        Edit::Set(t) => find_texture(dict, &t.name).is_some_and(|i| same_shape(&dict.textures[i], t)),
        Edit::Remove(_) => false,
    };
    if edits.iter().all(same) {
        let resource = overwrite_pixels(res, dict, edits)?;
        return Ok(Edited { resource, in_place: true, replaced: edits.len(), added: 0, removed: 0 });
    }
    let mut slots = slots_of(dict);
    let (mut replaced, mut added, mut removed) = (0, 0, 0);
    for e in edits {
        match e {
            Edit::Remove(name) => {
                let i = find_slot(&slots, name).ok_or_else(|| bad(format!("{name}: no such texture")))?;
                slots.remove(i);
                removed += 1;
            }
            Edit::Set(t) => match find_slot(&slots, &t.name) {
                Some(i) => {
                    slots[i].texture = t;
                    slots[i].stored = 0;
                    replaced += 1;
                }
                None => {
                    slots.push(new_slot(t));
                    added += 1;
                }
            },
        }
    }
    let resource = write(&dict.root, slots)?;
    Ok(Edited { resource, in_place: false, replaced, added, removed })
}

/// A new dictionary with these textures.
pub fn create(textures: &[Texture]) -> Result<Resource, ResourceError> {
    for t in textures {
        check_texture(t)?;
    }
    let mut root = vec![0u8; ROOT_SIZE];
    root[0x18] = 1;
    write(&root, textures.iter().map(new_slot).collect())
}

/// Writes a dictionary anew without changes (used to verify the writer).
pub fn rebuild(dict: &TextureDictionary) -> Result<Resource, ResourceError> {
    check_dictionary(dict)?;
    write(&dict.root, slots_of(dict))
}

fn check_dictionary(dict: &TextureDictionary) -> Result<(), ResourceError> {
    if let Some(e) = dict.errors.first() {
        return Err(bad(format!("dictionary has unreadable textures ({e}); refusing to rewrite it")));
    }
    if dict.layout != Layout::Rdr2 {
        return Err(bad("not a Red Dead Redemption 2 dictionary (version 2)"));
    }
    Ok(())
}

/// Whether the game can take `t`: refused here instead of written wrong.
fn check_texture(t: &Texture) -> Result<(), ResourceError> {
    let fail = |why: String| Err(bad(format!("{}: {why}", t.name)));
    if t.name.is_empty() || t.name.contains('\0') {
        return Err(bad(format!("{:?} is no name for a texture", t.name)));
    }
    if !FORMATS.contains(&t.format) {
        let known: Vec<String> = FORMATS.iter().map(|f| f.name()).collect();
        return fail(format!(
            "no texture of Red Dead Redemption 2 has the format {}; it uses {}",
            t.format.name(),
            known.join(", ")
        ));
    }
    if !(1..=MAX_SIDE).contains(&t.width) || !(1..=MAX_SIDE).contains(&t.height) {
        return fail(format!("{}×{} is no size for a texture (1 to {MAX_SIDE} per side)", t.width, t.height));
    }
    if t.format.block_bytes().is_some() && !(t.width.is_multiple_of(4) && t.height.is_multiple_of(4)) {
        return fail(format!(
            "{}×{}: the sides of a {} texture must be multiples of 4",
            t.width,
            t.height,
            t.format.name()
        ));
    }
    let full = u32::BITS - t.width.max(t.height).leading_zeros();
    if !(1..=full).contains(&t.levels) {
        return fail(format!("{} mip levels; a {}×{} texture has 1 to {full}", t.levels, t.width, t.height));
    }
    match t.dimension {
        Dimension::Cube if t.depth != 6 => return fail(format!("a cube map of {} sides instead of 6", t.depth)),
        Dimension::Texture3D if t.levels > 1 => {
            return fail("volume textures with mip levels are not supported (the game has none)".into());
        }
        _ if !(1..=MAX_SLICES).contains(&t.depth) => return fail(format!("{} slices", t.depth)),
        _ => {}
    }
    check_pixel_data(t)
}

fn slots_of(dict: &TextureDictionary) -> Vec<Slot<'_>> {
    let slot = |(texture, stored): (_, &crate::texture::ytd::Stored)| {
        let texture: &Texture = texture;
        let mut template = stored.template.clone();
        template.resize(TEXTURE_SIZE, 0);
        let in_system = (Resource::ROOT..GRAPHICS).contains(&stored.data_ptr);
        let word = |at: usize| u32::from_le_bytes([template[at], template[at + 1], template[at + 2], template[at + 3]]);
        // As the reader found it: the pixels fit, so the product does too.
        let stored = word(0x08) as usize * word(0x0C) as usize;
        Slot { name: texture.name.clone(), texture, template, in_system, stored }
    };
    dict.textures.iter().zip(&dict.stored).map(slot).collect()
}

fn find_slot(slots: &[Slot], name: &str) -> Option<usize> {
    slots.iter().position(|s| s.name.eq_ignore_ascii_case(name))
}

/// A texture that was not in the dictionary: its structure with the fields
/// that are the same in every texture of the game.
fn new_slot(texture: &Texture) -> Slot<'_> {
    let mut t = vec![0u8; TEXTURE_SIZE];
    put_u64(&mut t, 0x00, 0x1_4091_00B0);
    put_u32(&mut t, 0x10, FLAGS);
    t[0x20] = 0x0D;
    put_u32(&mut t, 0x24, 0x1_0000);
    put_u64(&mut t, 0x68, 0x1_4091_0080);
    t[0x80] = 5;
    Slot { name: texture.name.clone(), texture, template: t, in_system: false, stored: 0 }
}

fn put_u16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

impl Slot<'_> {
    /// The bytes the texture takes: its pixels and the zeros after them. (One
    /// render target of the game takes more than the rule says; it keeps that.)
    fn reserved(&self) -> Result<usize, ResourceError> {
        rdr2_reserved_blocks(self.texture)
            .and_then(|n| n.checked_mul(self.texture.format.block_or_pixel_bytes() as usize))
            .map(|n| n.max(self.stored))
            .filter(|&n| n <= MAX_SEGMENT)
            .ok_or_else(|| bad(format!("{}: too large for a texture dictionary", self.name)))
    }
}

/// Writes size, format and kind of a texture into its structure.
fn put_shape(s: &mut [u8], t: &Texture, reserved: usize) {
    let block = t.format.block_or_pixel_bytes();
    put_u32(s, 0x08, (reserved / block as usize) as u32);
    put_u32(s, 0x0C, block);
    put_u16(s, 0x18, t.width as u16);
    put_u16(s, 0x1A, t.height as u16);
    put_u16(s, 0x1C, t.depth.max(1) as u16);
    // The kind, and the view the game makes of it.
    let (dimension, view) = match t.dimension {
        Dimension::Texture2D if t.depth <= 1 => (1, 0x401),
        Dimension::Texture2D => (1, 0x601),
        Dimension::Cube => (2, 0x802),
        Dimension::Texture3D => (3, 0xA03),
    };
    s[0x1E] = dimension;
    s[0x1F] = t.format.0 as u8;
    s[0x22] = t.levels as u8;
    put_u64(s, 0x78, view);
}

/// A segment being filled.
struct Segment {
    data: Vec<u8>,
    base: u64,
}

impl Segment {
    /// The address the next block gets at this alignment.
    fn reserve(&mut self, align: usize, len: usize) -> Result<u64, ResourceError> {
        let at = self.data.len().next_multiple_of(align);
        if at + len > MAX_SEGMENT - PAGE {
            return Err(bad("the textures are too large for one dictionary"));
        }
        self.data.resize(at + len, 0);
        Ok(self.base + at as u64)
    }

    fn add(&mut self, align: usize, bytes: &[u8]) -> Result<u64, ResourceError> {
        let address = self.reserve(align, bytes.len())?;
        self.put(address, bytes);
        Ok(address)
    }

    fn put(&mut self, address: u64, bytes: &[u8]) {
        let at = (address - self.base) as usize;
        self.data[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// The pixels of `t` with the zeros after them.
    fn add_pixels(&mut self, t: &Texture, reserved: usize) -> Result<u64, ResourceError> {
        let address = self.reserve(PIXEL_ALIGN, reserved)?;
        let size = t.expected_size().unwrap_or(0);
        self.put(address, &t.data[..size]);
        Ok(address)
    }

    /// Ends the segment, at a size that makes it one page.
    fn finish(mut self) -> Vec<u8> {
        let unit = if self.data.len() < PAGE { 16 } else { PAGE };
        self.data.resize(self.data.len().next_multiple_of(unit), 0);
        self.data
    }
}

/// The resource of a dictionary with these textures, in a fresh layout.
fn write(root: &[u8], mut slots: Vec<Slot>) -> Result<Resource, ResourceError> {
    // The game looks textures up by binary search over the sorted hashes.
    slots.sort_by_key(|s| joaat(&s.name));
    if let Some(w) = slots.windows(2).find(|w| joaat(&w[0].name) == joaat(&w[1].name)) {
        return Err(bad(format!("{} and {} are the same name for the game", w[0].name, w[1].name)));
    }
    if slots.len() > MAX_TEXTURES {
        return Err(bad(format!("{} textures; a dictionary holds at most {MAX_TEXTURES}", slots.len())));
    }
    let count = slots.len() as u32;
    let mut graphics = Segment { data: Vec::new(), base: GRAPHICS };
    let mut system = Segment { data: Vec::new(), base: Resource::ROOT };
    system.add(16, root)?;
    let structures = system.reserve(16, slots.len() * TEXTURE_SIZE)?;
    // The game writes the address of each page into the pages info while it loads: 8 bytes per page, after 16.
    let pages = system.reserve(16, PAGES_INFO + 8 * (1 + usize::from(slots.iter().any(|s| !s.in_system))))?;
    let list = system.reserve(16, slots.len() * 8)?;
    let names = slots
        .iter()
        .map(|s| system.add(16, &[s.name.as_bytes(), &[0]].concat()))
        .collect::<Result<Vec<u64>, ResourceError>>()?;
    let hashes: Vec<u8> = slots.iter().flat_map(|s| joaat(&s.name).to_le_bytes()).collect();
    let hashes = system.add(16, &hashes)?;
    // Pixels, largest first.
    let mut order = Vec::with_capacity(slots.len());
    for (i, s) in slots.iter().enumerate() {
        order.push((std::cmp::Reverse(s.reserved()?), i));
    }
    order.sort();
    for (std::cmp::Reverse(reserved), i) in order {
        let s = &slots[i];
        let pixels = if s.in_system { &mut system } else { &mut graphics }.add_pixels(s.texture, reserved)?;
        let at = structures + (i * TEXTURE_SIZE) as u64;
        let mut t = s.template.clone();
        put_shape(&mut t, s.texture, reserved);
        put_u64(&mut t, 0x28, names[i]);
        put_u64(&mut t, 0x30, at + 0x68);
        put_u64(&mut t, 0x38, pixels);
        system.put(at, &t);
        system.put(list + i as u64 * 8, &at.to_le_bytes());
    }
    let mut head = root.to_vec();
    head.resize(ROOT_SIZE, 0);
    put_u64(&mut head, 0x08, pages);
    for (at, address) in [(0x20, hashes), (0x30, list)] {
        // The game's empty dictionaries have no lists.
        put_u64(&mut head, at, if slots.is_empty() { 0 } else { address });
        put_u32(&mut head, at + 8, (count << 16) | count);
    }
    system.put(Resource::ROOT, &head);
    system.put(pages + 8, &[1, u8::from(!graphics.data.is_empty())]);
    Ok(Resource { version: VERSION_RDR2, system: system.finish(), graphics: graphics.finish() })
}

#[cfg(test)]
mod tests;
