//! Texture dictionaries (`.ytd`).
//!
//! Root structure (`rage::pgDictionary<grcTexture>`, 64 bytes, both layouts):
//! `0x20` name-hash list (pointer, count), `0x30` texture pointer list (pointer, count).
//!
//! Legacy textures (`grcTexturePC`, resource version 13) keep D3D9 format codes:
//! `0x28` name, `0x40` usage, `0x50` width, height, depth, stride, `0x58` format,
//! `0x5D` mip levels, `0x70` data pointer.
//!
//! Enhanced textures (`rage::sga::Texture`, resource version 5) use DXGI formats:
//! `0x18` width, height, depth, `0x1E` dimension, `0x1F` format, `0x22` mip levels,
//! `0x28` name, `0x38` data pointer, `0x40` usage.
//!
//! Red Dead Redemption 2 (RSC8, resource version 2) uses the same structure,
//! 0xB0 bytes long, with `0x08` block count and `0x0C` bytes per block. Its
//! pixel data lies as tightly as in a DDS file: every slice with its mip
//! levels, one row after another. Only the space reserved for it (the block
//! count) is larger, see [`rdr2_reserved_blocks`]; the rest is zero. (Checked
//! against every texture in the game.)
//!
//! GTA IV (`.wtd`, RSC5 type 8) uses 32-bit pointers. Root: `0x10` name-hash
//! list (pointer, u16 count), `0x18` texture pointer list (pointer, u16 count).
//! Textures (`grcTexturePC`, 0x50 bytes): `0x14` name (`pack:/<name>.dds`),
//! `0x1C` width, height, `0x20` D3D9 format, `0x24` stride, `0x27` mip
//! levels, `0x48` data pointer (`0x44` in a few dictionaries of older builds).

use rage_resource::{Resource, ResourceError};

use crate::texture::{Dimension, Format, Texture, mip_side};

/// Resource versions of texture dictionaries.
pub const VERSION_LEGACY: u32 = 13;
pub const VERSION_ENHANCED: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// GTA V Legacy (`grcTexturePC`, 144-byte textures, D3D9 formats).
    Legacy,
    /// GTA V Enhanced (`rage::sga::Texture`, 128-byte textures, DXGI formats).
    Enhanced,
    /// Red Dead Redemption 2 (`rage::sga::Texture`, 176-byte textures, DXGI formats).
    Rdr2,
    /// GTA IV (`grcTexturePC`, 80-byte textures, D3D9 formats, 32-bit pointers).
    Gta4,
}

impl Layout {
    pub fn texture_size(self) -> usize {
        match self {
            Self::Legacy => 144,
            Self::Enhanced => 128,
            Self::Rdr2 => 0xB0,
            Self::Gta4 => 0x50,
        }
    }
}

/// Where a texture came from inside the resource; needed to write the dictionary back.
#[derive(Debug, Clone)]
pub struct Stored {
    /// The texture structure as read (keeps fields OpenRAGE does not interpret).
    pub template: Vec<u8>,
    /// Address of the pixel data.
    pub data_ptr: u64,
}

#[derive(Debug, Clone)]
pub struct TextureDictionary {
    pub textures: Vec<Texture>,
    /// Textures that could not be read (name or index, reason).
    pub errors: Vec<String>,
    pub layout: Layout,
    pub version: u32,
    /// The 64-byte root structure as read.
    pub root: Vec<u8>,
    /// Parallel to `textures`.
    pub stored: Vec<Stored>,
}

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

/// Reads a texture dictionary.
pub fn parse(res: &Resource) -> Result<TextureDictionary, ResourceError> {
    match res.version {
        VERSION_ENHANCED => parse_layout(res, true),
        VERSION_LEGACY => parse_layout(res, false),
        // Rare older dictionaries: use whichever layout reads cleanly.
        _ => {
            let legacy = parse_layout(res, false);
            match legacy {
                Ok(d) if d.errors.is_empty() && !d.textures.is_empty() => Ok(d),
                _ => match parse_layout(res, true) {
                    Ok(d) if d.errors.is_empty() => Ok(d),
                    _ => Err(bad(format!("unsupported texture dictionary version {}", res.version))),
                },
            }
        }
    }
}

fn parse_layout(res: &Resource, enhanced: bool) -> Result<TextureDictionary, ResourceError> {
    parse_at(res, Resource::ROOT, enhanced)
}

/// Resource version of Red Dead Redemption 2 texture dictionaries.
pub const VERSION_RDR2: u32 = 2;

/// Reads a texture dictionary from Red Dead Redemption 2's archives: version 2
/// in RDR2's own layout; a few old ones there use GTA V's layouts.
pub fn parse_rdr2(res: &Resource) -> Result<TextureDictionary, ResourceError> {
    if res.version == VERSION_RDR2 { parse_rdr2_at(res, Resource::ROOT) } else { parse(res) }
}

/// Reads a Red Dead Redemption 2 texture dictionary located at `root`.
pub fn parse_rdr2_at(res: &Resource, root: u64) -> Result<TextureDictionary, ResourceError> {
    let list = res.u64(root + 0x30)?;
    let count = res.u16(root + 0x38)? as u64;
    let mut dict = new_dictionary(res, (root, 64), Layout::Rdr2, count)?;
    read_textures(&mut dict, res, count, |i| res.u64(entry_pointer(list, i, 8)?), read_rdr2);
    Ok(dict)
}

/// Reads one texture: its description with the pixel data, and the address of the data.
type ReadTexture = fn(&Resource, u64) -> Result<(Texture, u64), ResourceError>;

/// An empty dictionary for `count` textures, with its root of
/// `root.1` bytes at `root.0`.
fn new_dictionary(
    res: &Resource,
    (root, root_size): (u64, usize),
    layout: Layout,
    count: u64,
) -> Result<TextureDictionary, ResourceError> {
    if count > 4096 {
        return Err(bad(format!("implausible texture count {count}")));
    }
    Ok(TextureDictionary {
        textures: Vec::with_capacity(count as usize),
        errors: Vec::new(),
        layout,
        version: res.version,
        root: res.bytes(root, root_size)?.to_vec(),
        stored: Vec::with_capacity(count as usize),
    })
}

/// Address of entry `i` of a pointer list at `list`, `stride` bytes apart. The
/// list address and the count come from the file, so the sum may not fit.
fn entry_pointer(list: u64, i: u64, stride: u64) -> Result<u64, ResourceError> {
    i.checked_mul(stride).and_then(|at| list.checked_add(at)).ok_or(ResourceError::BadPointer(list))
}

/// Reads `count` textures into `dict` with `read`, texture `i` at the
/// address `pointer(i)` reads; one that cannot be read is listed among the
/// dictionary's errors.
fn read_textures(
    dict: &mut TextureDictionary,
    res: &Resource,
    count: u64,
    pointer: impl Fn(u64) -> Result<u64, ResourceError>,
    read: ReadTexture,
) {
    let layout = dict.layout;
    for i in 0..count {
        let result = pointer(i).and_then(|ptr| {
            let (tex, data_ptr) = read(res, ptr)?;
            Ok((tex, Stored { template: res.bytes(ptr, layout.texture_size())?.to_vec(), data_ptr }))
        });
        match result {
            Ok((t, s)) => {
                dict.textures.push(t);
                dict.stored.push(s);
            }
            Err(e) => dict.errors.push(format!("texture #{i}: {e}")),
        }
    }
}

/// Reads a GTA IV texture dictionary (`.wtd`).
pub fn parse_gta4(res: &Resource) -> Result<TextureDictionary, ResourceError> {
    parse_gta4_at(res, Resource::ROOT)
}

/// Reads a GTA IV texture dictionary located at `root` (e.g. one embedded in a drawable).
pub fn parse_gta4_at(res: &Resource, root: u64) -> Result<TextureDictionary, ResourceError> {
    let list = res.u32(root + 0x18)? as u64;
    let count = res.u16(root + 0x1C)? as u64;
    let mut dict = new_dictionary(res, (root, 32), Layout::Gta4, count)?;
    read_textures(&mut dict, res, count, |i| res.u32(entry_pointer(list, i, 4)?).map(u64::from), read_gta4);
    Ok(dict)
}

/// The texture name without GTA IV's `pack:/` prefix and `.dds` suffix.
pub fn gta4_texture_name(stored: &str) -> &str {
    let name = stored.strip_prefix("pack:/").unwrap_or(stored);
    let len = name.len();
    if len > 4 && name[len - 4..].eq_ignore_ascii_case(".dds") { &name[..len - 4] } else { name }
}

fn read_gta4(res: &Resource, p: u64) -> Result<(Texture, u64), ResourceError> {
    let name = gta4_texture_name(&res.string(res.u32(p + 0x14)? as u64)?).to_owned();
    let code = res.u32(p + 0x20)?;
    let format = Format::from_d3d9(code).ok_or_else(|| bad(format!("{name}: unknown D3D9 format {code:#x}")))?;
    let mut tex = Texture {
        width: res.u16(p + 0x1C)? as u32,
        height: res.u16(p + 0x1E)? as u32,
        depth: 1,
        levels: res.u8(p + 0x27)?.max(1) as u32,
        format,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: Vec::new(),
        name,
    };
    // A few dictionaries from older builds keep the data pointer 4 bytes earlier.
    let data_ptr = [0x48, 0x44]
        .into_iter()
        .map(|o| res.u32(p + o).map(u64::from))
        .find(|v| v.as_ref().map_or(true, |&v| v >= 0x6000_0000))
        .unwrap_or(Ok(0))?;
    read_data(res, &mut tex, data_ptr)?;
    Ok((tex, data_ptr))
}

/// Blocks (pixels for uncompressed formats) RDR2 reserves for a texture, as
/// its graphics memory would lay it out: each mip level's grid is rounded up
/// to multiples of 8 per axis, and made wider by 8 until it takes a multiple
/// of 256 bytes. With mip levels, width and height are first rounded up to
/// powers of two, and so is the number of slices. `None` for formats without
/// a known layout.
///
/// This is the block count of all but one of the 369,136 textures measured (a
/// render target, which reserves a little more).
pub fn rdr2_reserved_blocks(tex: &Texture) -> Option<usize> {
    if tex.format.block_bytes().is_none() {
        tex.format.bits_per_pixel()?;
    }
    let block = tex.format.block_or_pixel_bytes() as usize;
    let per_block = if tex.format.block_bytes().is_some() { 4 } else { 1 };
    let mipped = tex.levels > 1;
    let padded = |n: u32| if mipped { n.max(1).checked_next_power_of_two() } else { Some(n.max(1)) };
    let (width, height, slices) = (padded(tex.width)?, padded(tex.height)?, padded(tex.depth)?);
    let per_slice = (0..tex.levels).try_fold(0usize, |sum, level| {
        let grid = |side: u32| (mip_side(side, level).div_ceil(per_block) as usize).next_multiple_of(8);
        let (mut cols, rows) = (grid(width), grid(height));
        while !(cols * rows * block).is_multiple_of(256) {
            cols += 8;
        }
        sum.checked_add(cols.checked_mul(rows)?)
    })?;
    per_slice.checked_mul(slices as usize)
}

fn read_rdr2(res: &Resource, p: u64) -> Result<(Texture, u64), ResourceError> {
    let mut tex = sga_header(res, p, rdr2_dimension)?;
    let data_ptr = res.u64(p + 0x38)?;
    let (blocks, block) = (res.u32(p + 0x08)? as usize, res.u32(p + 0x0C)? as usize);
    let size =
        tex.expected_size().ok_or_else(|| bad(format!("{}: unsupported format {}", tex.name, tex.format.name())))?;
    if block != tex.format.block_or_pixel_bytes() as usize || blocks * block < size {
        return Err(bad(format!(
            "{}: stored size {blocks}×{block} does not match {}×{} {} with {} levels and {} slices",
            tex.name,
            tex.width,
            tex.height,
            tex.format.name(),
            tex.levels,
            tex.depth
        )));
    }
    let stored = res.bytes(data_ptr, blocks * block)?;
    tex.data = stored[..size].to_vec();
    Ok((tex, data_ptr))
}

/// The dimension an RDR2 texture's code stands for.
fn rdr2_dimension(code: u8) -> Dimension {
    match code {
        2 => Dimension::Cube,
        3 => Dimension::Texture3D,
        _ => Dimension::Texture2D,
    }
}

/// The dimension a GTA V Enhanced texture's code stands for.
fn enhanced_dimension(code: u8) -> Dimension {
    match code {
        2 => Dimension::Texture3D,
        3 => Dimension::Cube,
        _ => Dimension::Texture2D,
    }
}

/// Dimension and slice count of an Enhanced or RDR2 texture, its dimension
/// code read with `dimension`.
fn sga_shape(res: &Resource, p: u64, dimension: fn(u8) -> Dimension) -> Result<(Dimension, u32), ResourceError> {
    let depth = res.u16(p + 0x1C)? as u32;
    let dimension = dimension(res.u8(p + 0x1E)?);
    Ok((dimension, if dimension == Dimension::Cube { depth.max(6) } else { depth.max(1) }))
}

/// The description (without pixel data) of a texture in the layout GTA V
/// Enhanced and RDR2 share; only their dimension codes differ.
fn sga_header(res: &Resource, p: u64, dimension: fn(u8) -> Dimension) -> Result<Texture, ResourceError> {
    let name = res.string(res.u64(p + 0x28)?)?;
    let (dimension, depth) = sga_shape(res, p, dimension)?;
    Ok(Texture {
        width: res.u16(p + 0x18)? as u32,
        height: res.u16(p + 0x1A)? as u32,
        depth,
        levels: res.u8(p + 0x22)?.max(1) as u32,
        format: Format(res.u8(p + 0x1F)? as u32),
        dimension,
        usage: (res.u32(p + 0x40)? & 0x1F) as u8,
        data: Vec::new(),
        name,
    })
}

/// Reads a texture dictionary located at `root` (e.g. one embedded in a drawable).
pub fn parse_at(res: &Resource, root: u64, enhanced: bool) -> Result<TextureDictionary, ResourceError> {
    let list = res.u64(root + 0x30)?;
    let count = res.u16(root + 0x38)? as u64;
    let (layout, read): (_, ReadTexture) =
        if enhanced { (Layout::Enhanced, read_enhanced) } else { (Layout::Legacy, read_legacy) };
    let mut dict = new_dictionary(res, (root, 64), layout, count)?;
    read_textures(&mut dict, res, count, |i| res.u64(entry_pointer(list, i, 8)?), read);
    Ok(dict)
}

fn read_data(res: &Resource, tex: &mut Texture, ptr: u64) -> Result<(), ResourceError> {
    let size =
        tex.expected_size().ok_or_else(|| bad(format!("{}: unsupported format {}", tex.name, tex.format.name())))?;
    tex.data = res.bytes(ptr, size)?.to_vec();
    Ok(())
}

fn read_legacy(res: &Resource, p: u64) -> Result<(Texture, u64), ResourceError> {
    let name = res.string(res.u64(p + 0x28)?)?;
    let code = res.u32(p + 0x58)?;
    // A few old dictionaries in RDR2 use this layout with a DXGI code in the low byte.
    let format = Format::from_d3d9(code)
        .or_else(|| {
            let dxgi = Format(code & 0xFF);
            (code > 0xFF && (dxgi.block_bytes().is_some() || dxgi.bits_per_pixel().is_some())).then_some(dxgi)
        })
        .ok_or_else(|| bad(format!("{name}: unknown D3D9 format {code:#x}")))?;
    let depth = res.u16(p + 0x54)? as u32;
    let mut tex = Texture {
        width: res.u16(p + 0x50)? as u32,
        height: res.u16(p + 0x52)? as u32,
        depth: depth.max(1),
        levels: res.u8(p + 0x5D)?.max(1) as u32,
        format,
        dimension: Dimension::Texture2D,
        usage: (res.u32(p + 0x40)? & 0x1F) as u8,
        data: Vec::new(),
        name,
    };
    let data_ptr = res.u64(p + 0x70)?;
    read_data(res, &mut tex, data_ptr)?;
    Ok((tex, data_ptr))
}

fn read_enhanced(res: &Resource, p: u64) -> Result<(Texture, u64), ResourceError> {
    let mut tex = sga_header(res, p, enhanced_dimension)?;
    let data_ptr = res.u64(p + 0x38)?;
    read_data(res, &mut tex, data_ptr)?;
    Ok((tex, data_ptr))
}

#[cfg(test)]
mod gta4_tests {
    use super::*;

    /// A one-texture GTA IV dictionary: 4×4 DXT1, one level.
    fn dictionary(data_offset: usize) -> Resource {
        let mut sys = vec![0u8; 0x100];
        let put = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut sys, 0x18, 0x5000_0040); // texture list
        sys[0x1C] = 1; // count
        put(&mut sys, 0x40, 0x5000_0080); // list[0]
        let t = 0x80;
        put(&mut sys, t + 0x14, 0x5000_00E0); // name
        sys[t + 0x1C] = 4; // width
        sys[t + 0x1E] = 4; // height
        put(&mut sys, t + 0x20, 0x3154_5844); // DXT1
        sys[t + 0x27] = 1; // levels
        put(&mut sys, t + data_offset, 0x6000_0000);
        sys[0xE0..0xE0 + 15].copy_from_slice(b"pack:/stone.dds");
        Resource { version: 8, system: sys, graphics: vec![0xAB; 8] }
    }

    #[test]
    fn reads_gta4_textures() {
        for offset in [0x48, 0x44] {
            let dict = parse_gta4(&dictionary(offset)).unwrap();
            assert!(dict.errors.is_empty(), "{:?}", dict.errors);
            let t = &dict.textures[0];
            assert_eq!((t.name.as_str(), t.width, t.height, t.levels), ("stone", 4, 4, 1));
            assert_eq!(t.format, Format::BC1_UNORM);
            assert_eq!(t.data, vec![0xAB; 8]);
        }
    }

    #[test]
    fn strips_pack_prefix_and_extension() {
        assert_eq!(gta4_texture_name("pack:/a_b.DDS"), "a_b");
        assert_eq!(gta4_texture_name("plain"), "plain");
    }
}

#[cfg(test)]
mod tests;
