//! RSC "meta" resources (resource version 2): `.ymap`, `.ytyp` and some `.ymt`.
//!
//! The file describes its own layout. The root structure (`rage::Meta`, after the
//! 16-byte resource header) holds:
//!
//! | offset | field |
//! |---|---|
//! | `0x1C` | root block (1-based) |
//! | `0x20` / `0x28` / `0x30` | structure infos / enum infos / data blocks |
//! | `0x38` | name |
//! | `0x48` / `0x4A` / `0x4C` | counts (i16) of the three lists |
//!
//! * Structure info (32 bytes): name `0x00`, entries `0x10`, size `0x18`, entry count `0x1E`.
//! * Entry (16 bytes): name, data offset, data type, unused, reference index, reference key.
//! * Enum info (24 bytes): name, key, entries `0x08`, count `0x10`; entries are (name, value).
//! * Data block (16 bytes): structure name, length, pointer.
//!
//! Pointers inside block data are packed: bits 0–11 the 1-based block, bits 12–31
//! the offset in it. Arrays are 16 bytes: pointer, count (u16), capacity (u16).

pub mod names;
pub mod psin;
pub mod pso;
pub mod rbf;
pub mod xml;

mod access;
mod node;
mod write;
pub mod write_rdr2;
mod xml_values;

pub use write::from_xml;

use rage_core::bytes::{LeRead, f16_to_f32};
use std::collections::HashMap;

use rage_resource::{Resource, ResourceError};

use node::Tag;
use xml::Writer;

/// Resource version of meta files.
pub const VERSION: u32 = 2;
/// Resource version of Red Dead Redemption 2's meta files (`.ymap`, `.ytyp`):
/// the same format with the header fields from `0x1C` moved 8 bytes on (root
/// block `0x20` (4 bytes on), lists `0x28`/`0x30`/`0x38` (8 on)). `0x40` is no
/// name there, but leads to a checksum block ([`write_rdr2`]).
pub const VERSION_RDR2: u32 = 3;

const ARRAYINFO: u32 = 0x100;
/// The size of a map's key.
const MAP_KEY_SIZE: usize = 4;
/// Zero-ended strings are cut off here.
const MAX_STRING: usize = 1 << 20;

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MetaError {
    #[error(transparent)]
    Resource(#[from] ResourceError),
    #[error("invalid meta file: {0}")]
    Invalid(String),
}

/// Data types of structure entries.
mod ty {
    pub const BOOLEAN: u8 = 0x01;
    /// 64-bit unsigned integer (RDR2, e.g. entity ids).
    pub const ULONG: u8 = 0x08;
    /// RDR2: another 64-bit integer (guids).
    pub const ULONG2: u8 = 0x17;
    /// RDR2: half-precision float.
    pub const HALF: u8 = 0x20;
    /// RDR2: a 3D vector in 16 bytes.
    pub const VEC3_PADDED: u8 = 0x31;
    /// RDR2: 4×4 float matrix.
    pub const MATRIX: u8 = 0x36;
    /// An array of fixed length inside the structure: as many items as the
    /// entry's key says, of the type of the array info before it, then the
    /// count in use (u32). Without such an array info (RDR2): 32 bytes shown as bytes.
    pub const FIXED_ARRAY: u8 = 0x53;
    /// RDR2: a map; the entry's key holds the key and value type indices.
    pub const MAP: u8 = 0x71;
    /// GTA VI: 2D vector, 3D vector without padding, 3×4 matrix.
    pub const VEC2: u8 = 0x30;
    pub const VEC3: u8 = 0x32;
    pub const MATRIX34: u8 = 0x35;
    /// GTA VI: another 32-bit name hash, a 64-bit one, a 16-bit enum.
    pub const HASH2: u8 = 0x4D;
    pub const HASH64: u8 = 0x4F;
    pub const SHORT_ENUM: u8 = 0x61;
    /// GTA VI: an array with a 32-bit count: count, capacity (u32 each), pointer.
    pub const ARRAY32: u8 = 0x5C;
    /// GTA VI: 16-byte values of unknown layout (shown as bytes).
    pub const OPAQUE16B: u8 = 0x67;
    /// GTA VI: pointer to a zero-ended string.
    pub const STRING_POINTER: u8 = 0x42;
    /// GTA VI: a hash table; its key is like a map's, the halves swapped.
    pub const HASH_TABLE: u8 = 0x75;
    /// GTA VI: a map of slots; laid out like a hash table's header, a slot whose key is zero is free.
    pub const SLOT_MAP: u8 = 0x73;
    pub const STRUCTURE: u8 = 0x05;
    pub const STRUCTURE_POINTER: u8 = 0x07;
    pub const SBYTE: u8 = 0x10;
    pub const UBYTE: u8 = 0x11;
    pub const SSHORT: u8 = 0x12;
    pub const USHORT: u8 = 0x13;
    pub const SINT: u8 = 0x14;
    pub const UINT: u8 = 0x15;
    pub const FLOAT: u8 = 0x21;
    pub const FLOAT_XYZ: u8 = 0x33;
    pub const FLOAT_XYZW: u8 = 0x34;
    pub const ARRAY_OF_CHARS: u8 = 0x40;
    pub const CHAR_POINTER: u8 = 0x44;
    pub const HASH: u8 = 0x4A;
    pub const ARRAY_OF_BYTES: u8 = 0x50;
    pub const ARRAY: u8 = 0x52;
    pub const DATA_BLOCK_POINTER: u8 = 0x59;
    pub const BYTE_ENUM: u8 = 0x60;
    pub const INT_ENUM: u8 = 0x62;
    pub const INT_FLAGS1: u8 = 0x63;
    pub const SHORT_FLAGS: u8 = 0x64;
    pub const INT_FLAGS2: u8 = 0x65;
}

#[derive(Debug, Clone, Copy, Default)]
struct Entry {
    name: u32,
    offset: usize,
    kind: u8,
    key: u32,
}

#[derive(Debug, Clone)]
struct StructInfo {
    size: usize,
    align: usize,
    entries: Vec<Entry>,
}

#[derive(Debug, Clone)]
struct Block {
    name: u32,
    data: Vec<u8>,
}

/// A parsed meta file.
#[derive(Debug, Clone)]
pub struct Meta {
    /// The name stored in the file (often empty, always in RDR2 and GTA VI).
    pub name: String,
    pub root_block: usize,
    structs: HashMap<u32, StructInfo>,
    enums: HashMap<u32, Vec<(u32, i32)>>,
    blocks: Vec<Block>,
    /// Bit where the offset of a packed pointer starts (12, or 20 in RDR2).
    offset_shift: u32,
    /// GTA VI: a sorted map names its key in the low half of the entry's key.
    gta6: bool,
}

/// The name of a block that holds the items of a map.
const MAP_BLOCK: u32 = 0x101;

/// Whether a resource with this version is a meta file.
pub fn is_meta(version: u32) -> bool {
    version == VERSION || version == VERSION_RDR2
}

/// Whether this is the system part of a GTA VI meta file. They are laid out
/// like Red Dead Redemption 2's ([`VERSION_RDR2`]).
pub fn is_gta6(system: &[u8]) -> bool {
    system.get(0x10..0x18) == Some(b"0DRP\x7a\0\0\0")
}

/// Size of a structure info, an entry, an enum info and a data block info.
const STRUCT_INFO_SIZE: u64 = 32;
const ENTRY_SIZE: u64 = 16;
const ENUM_INFO_SIZE: u64 = 24;
const BLOCK_INFO_SIZE: u64 = 16;
/// Most structures, enums and blocks a file may list; most values an enum may list.
const MAX_LIST: usize = 0x10000;

/// The counts of the structure, enum and block lists.
fn list_counts(res: &Resource) -> Result<(usize, usize, usize), MetaError> {
    let root = Resource::ROOT;
    let i16_at = |off: u64| -> Result<usize, MetaError> { Ok((res.u16(root + off)? as i16).max(0) as usize) };
    let (struct_count, enum_count, block_count) = (i16_at(0x48)?, i16_at(0x4A)?, i16_at(0x4C)?);
    if block_count == 0 || block_count > MAX_LIST || struct_count > MAX_LIST || enum_count > MAX_LIST {
        return Err(MetaError::Invalid(format!("{block_count} blocks, {struct_count} structures")));
    }
    Ok((struct_count, enum_count, block_count))
}

/// The name of the file, empty when it has none. Only GTA V's layout has one:
/// RDR2 has a checksum block in its place, GTA VI a list.
fn meta_name(res: &Resource) -> Result<String, MetaError> {
    if res.version == VERSION_RDR2 {
        return Ok(String::new());
    }
    let name_ptr = res.u64(Resource::ROOT + 0x38)?;
    Ok(if name_ptr != 0 { res.string(name_ptr).unwrap_or_default() } else { String::new() })
}

fn read_struct(res: &Resource, at: u64) -> Result<(u32, StructInfo), MetaError> {
    let entries_ptr = res.u64(at + 0x10)?;
    let size = res.u32(at + 0x18)? as usize;
    let count = (res.u16(at + 0x1E)? as i16).max(0) as u64;
    let mut entries = Vec::with_capacity(count as usize);
    for e in 0..count {
        let p = entries_ptr + e * ENTRY_SIZE;
        entries.push(Entry {
            name: res.u32(p)?,
            offset: res.u32(p + 4)? as i32 as usize,
            kind: res.u8(p + 8)?,
            key: res.u32(p + 12)?,
        });
    }
    // GTA VI: the alignment as a power of two (zero in the older games, whose maps do not need it).
    let align = 1 << res.u8(at + 9)?.min(4);
    Ok((res.u32(at)?, StructInfo { size, align, entries }))
}

fn read_structs(res: &Resource, infos: u64, count: usize) -> Result<HashMap<u32, StructInfo>, MetaError> {
    let mut structs = HashMap::new();
    for i in 0..count as u64 {
        let (name, info) = read_struct(res, infos + i * STRUCT_INFO_SIZE)?;
        structs.insert(name, info);
    }
    Ok(structs)
}

/// One enum value as (name, value).
fn read_enum_value(res: &Resource, entries_ptr: u64, e: u64) -> Result<(u32, i32), MetaError> {
    // GTA V: (name, value), 8 bytes; RDR2: (value, name), 16 bytes.
    if res.version == VERSION_RDR2 {
        let p = entries_ptr + e * 16;
        Ok((res.u32(p + 8)?, res.u32(p)? as i32))
    } else {
        let p = entries_ptr + e * 8;
        Ok((res.u32(p)?, res.u32(p + 4)? as i32))
    }
}

fn read_enum(res: &Resource, at: u64) -> Result<(u32, Vec<(u32, i32)>), MetaError> {
    let entries_ptr = res.u64(at + 8)?;
    let count = res.u32(at + 0x10)? as u64;
    let mut entries = Vec::with_capacity(count.min(MAX_LIST as u64) as usize);
    for e in 0..count.min(MAX_LIST as u64) {
        entries.push(read_enum_value(res, entries_ptr, e)?);
    }
    Ok((res.u32(at)?, entries))
}

fn read_enums(res: &Resource, infos: u64, count: usize) -> Result<HashMap<u32, Vec<(u32, i32)>>, MetaError> {
    let mut enums = HashMap::new();
    for i in 0..count as u64 {
        let (name, values) = read_enum(res, infos + i * ENUM_INFO_SIZE)?;
        enums.insert(name, values);
    }
    Ok(enums)
}

fn read_blocks(res: &Resource, infos: u64, count: usize) -> Result<Vec<Block>, MetaError> {
    let mut blocks = Vec::with_capacity(count);
    for i in 0..count as u64 {
        let at = infos + i * BLOCK_INFO_SIZE;
        let len = res.u32(at + 4)? as usize;
        let ptr = res.u64(at + 8)?;
        let data = if len == 0 { Vec::new() } else { res.bytes(ptr, len)?.to_vec() };
        blocks.push(Block { name: res.u32(at)?, data });
    }
    Ok(blocks)
}

/// The structures, enums and blocks the lists at `0x20`, `0x28` and `0x30` hold.
type Lists = (HashMap<u32, StructInfo>, HashMap<u32, Vec<(u32, i32)>>, Vec<Block>);

fn read_lists(res: &Resource, shift: u64, (structs, enums, blocks): (usize, usize, usize)) -> Result<Lists, MetaError> {
    let root = Resource::ROOT;
    let structs = read_structs(res, res.u64(root + 0x20 + shift)?, structs)?;
    let enums = read_enums(res, res.u64(root + 0x28 + shift)?, enums)?;
    let blocks = read_blocks(res, res.u64(root + 0x30 + shift)?, blocks)?;
    Ok((structs, enums, blocks))
}

pub fn parse(res: &Resource) -> Result<Meta, MetaError> {
    let counts = list_counts(res)?;
    let rdr2 = res.version == VERSION_RDR2;
    let shift = if rdr2 { 8 } else { 0 };
    let root_block = res.u32(Resource::ROOT + if rdr2 { 0x20 } else { 0x1C })? as usize;
    let name = meta_name(res)?;
    let (structs, enums, blocks) = read_lists(res, shift, counts)?;
    let offset_shift = if rdr2 { 20 } else { 12 };
    Ok(Meta { name, root_block, structs, enums, blocks, offset_shift, gta6: is_gta6(&res.system) })
}

/// Parses a meta file and writes it as XML (see [`Meta::to_xml`]).
pub fn to_xml(res: &Resource) -> Result<(String, Vec<String>), MetaError> {
    Ok(parse(res)?.to_xml())
}

fn le<T>(data: &[u8], at: usize, n: usize, v: Option<T>) -> Result<T, String> {
    v.ok_or_else(|| format!("read of {n} bytes at {at:#x} beyond block of {:#x}", data.len()))
}

fn u16_at(d: &[u8], at: usize) -> Result<u16, String> {
    le(d, at, 2, d.u16_at(at))
}

fn u32_at(d: &[u8], at: usize) -> Result<u32, String> {
    le(d, at, 4, d.u32_at(at))
}

fn u64_at(d: &[u8], at: usize) -> Result<u64, String> {
    le(d, at, 8, d.u64_at(at))
}

fn f32_at(d: &[u8], at: usize) -> Result<f32, String> {
    le(d, at, 4, d.f32_at(at))
}

fn vector(d: &[u8], at: usize, n: usize) -> Result<Vec<f32>, String> {
    (0..n).map(|i| f32_at(d, at + i * 4)).collect()
}

/// Splits a packed pointer into (1-based block, offset): bits 0–11 and
/// 12–31 in GTA V; RDR2 starts the offset at bit 20.
fn unpack_with(ptr: u64, offset_shift: u32) -> (usize, usize) {
    ((ptr & 0xFFF) as usize, ((ptr >> offset_shift) & 0xFFFFF) as usize)
}

/// `<tag x="…" y="…" …/>` contents for a vector.
fn vector_attrs(name: &str, v: &[f32]) -> String {
    let mut s = name.to_owned();
    for (axis, value) in ["x", "y", "z", "w"].iter().zip(v) {
        s.push_str(&format!(" {axis}=\"{}\"", xml::float(*value)));
    }
    s
}

/// A 64-bit name hash; nothing for 0.
fn hash64_text(hash: u64) -> String {
    if hash == 0 { String::new() } else { format!("hash_{hash:016X}") }
}

/// Where an entry is read: the output level, the block it lives in, and the position.
#[derive(Clone, Copy)]
struct Site<'a> {
    level: usize,
    block_id: usize,
    data: &'a [u8],
    at: usize,
    depth: usize,
}

/// The entry being read, the array infos right before it (the last one
/// describes its items; the one before that the items of those, when they
/// are arrays too) and the structure it belongs to.
#[derive(Clone, Copy)]
struct EntryCtx<'a> {
    entry: &'a Entry,
    array_infos: &'a [Entry],
    owner: &'a StructInfo,
}

/// The info of the items of an array, and the infos for arrays inside it.
fn split_infos(infos: &[Entry]) -> (Entry, &[Entry]) {
    match infos.split_last() {
        Some((last, rest)) => (*last, rest),
        None => (Entry::default(), &[]),
    }
}

/// Whether entries of this type are arrays (16 bytes: where and how many).
fn is_array(kind: u8) -> bool {
    matches!(kind, ty::ARRAY | ty::ARRAY32)
}

/// Where an array is: its packed pointer, its item count, and the output level and depth.
#[derive(Clone, Copy)]
struct ArrayRef {
    ptr: u64,
    count: usize,
    level: usize,
    depth: usize,
}

type ItemText = fn(&[u8]) -> String;

/// How the items of a number array are read: their size, the numbers per line
/// (`None`: one `Item` element per line) and how one is written.
struct ArrayItems {
    size: usize,
    columns: Option<usize>,
    text: ItemText,
}

/// Little-endian floats (up to four), separated by commas.
fn float4_text(b: &[u8]) -> String {
    b.as_chunks::<4>().0.iter().map(|c| xml::float(f32::from_le_bytes(*c))).collect::<Vec<_>>().join(", ")
}

fn integer_items(kind: u8) -> Option<ArrayItems> {
    let (size, text): (usize, ItemText) = match kind {
        ty::UINT => (4, |b| u32::from_le_bytes(b.try_into().unwrap_or_default()).to_string()),
        ty::USHORT => (2, |b| u16::from_le_bytes(b.try_into().unwrap_or_default()).to_string()),
        ty::UBYTE => (1, |b| b[0].to_string()),
        ty::BOOLEAN => (1, |b| (b[0] != 0).to_string()),
        ty::ULONG | ty::ULONG2 => (8, |b| u64::from_le_bytes(b.try_into().unwrap_or_default()).to_string()),
        ty::SINT => (4, |b| i32::from_le_bytes(b.try_into().unwrap_or_default()).to_string()),
        ty::SSHORT => (2, |b| i16::from_le_bytes(b.try_into().unwrap_or_default()).to_string()),
        _ => return None,
    };
    Some(ArrayItems { size, columns: Some(10), text })
}

fn other_items(kind: u8) -> Option<ArrayItems> {
    let (size, columns, text): (usize, Option<usize>, ItemText) = match kind {
        ty::FLOAT => (4, Some(10), |b| xml::float(f32::from_le_bytes(b.try_into().unwrap_or_default()))),
        ty::FLOAT_XYZ | ty::FLOAT_XYZW => (16, None, float4_text),
        ty::VEC3_PADDED => (16, None, |b| float4_text(&b[..12])),
        ty::VEC3 => (12, None, float4_text),
        ty::VEC2 => (8, None, float4_text),
        ty::HASH64 => (8, None, |b| hash64_text(u64::from_le_bytes(b.try_into().unwrap_or_default()))),
        ty::HASH | ty::HASH2 => (4, None, |b| names::value(u32::from_le_bytes(b.try_into().unwrap_or_default()))),
        _ => return None,
    };
    Some(ArrayItems { size, columns, text })
}

fn array_items(kind: u8) -> Option<ArrayItems> {
    integer_items(kind).or_else(|| other_items(kind))
}

/// What the pairs of one map share.
struct MapPairs<'a> {
    level: usize,
    id: usize,
    block: &'a Block,
    stride: usize,
    /// Where the value starts in a pair.
    value_at: usize,
    key_kind: u8,
    value_entry: Entry,
    value_info: Entry,
    owner: &'a StructInfo,
    depth: usize,
}

fn matrix_entry(w: &mut Writer, site: &Site, kind: u8, ename: &str) -> Result<(), String> {
    let Site { level, data, at, .. } = *site;
    if kind == ty::MATRIX {
        let m = vector(data, at, 16)?;
        let rows: Vec<String> =
            m.chunks(4).map(|r| r.iter().map(|v| xml::float(*v)).collect::<Vec<_>>().join(" ")).collect();
        w.raw_array(level, ename, &rows, 1);
    } else {
        let v: Vec<String> = vector(data, at, 12)?.into_iter().map(xml::float).collect();
        w.raw_array(level, ename, &v, 4);
    }
    Ok(())
}

/// Arrays kept in the structure itself: bytes, characters, or a fixed array.
fn inline_array(w: &mut Writer, site: &Site, entry: &Entry, infos: &[Entry], ename: &str) -> Result<(), String> {
    let len = entry.key as usize;
    match entry.kind {
        ty::ARRAY_OF_BYTES => {
            let kind = split_infos(infos).0.kind;
            // Vectors (the rows of an instance's matrix, say): one a line.
            if let Some(items) = other_items(kind).filter(|_| vector_len(kind).is_some()) {
                let bytes = site.data.get(site.at..site.at + len * items.size).ok_or("array beyond its block")?;
                let rows: Vec<String> = bytes.chunks_exact(items.size).map(items.text).collect();
                w.raw_array(site.level, ename, &rows, 1);
            } else {
                let text = byte_array_text(site.data, site.at, len, kind)?;
                w.text(site.level, ename, &text.join(" "));
            }
        }
        ty::ARRAY_OF_CHARS => chars_entry(w, site, len, ename),
        _ => fixed_array(w, site, len, infos.last(), ename)?,
    }
    Ok(())
}

/// The pointer and item count of an array: `ARRAY` is pointer, count (u16),
/// capacity (u16); GTA VI's `ARRAY32` is count, capacity (u32 each), pointer.
fn array_header(data: &[u8], at: usize, kind: u8) -> Result<(u64, usize), String> {
    if kind == ty::ARRAY32 {
        Ok((u64_at(data, at + 8)?, u32_at(data, at)? as usize))
    } else {
        Ok((u64_at(data, at)?, u16_at(data, at + 8)? as usize))
    }
}

/// Writes the items of a number array.
fn write_items(w: &mut Writer, level: usize, ename: &str, items: &ArrayItems, bytes: &[u8]) {
    let v: Vec<String> = bytes.chunks_exact(items.size).map(items.text).collect();
    match items.columns {
        Some(columns) => w.raw_array(level, ename, &v, columns),
        None => w.item_array(level, ename, &v),
    }
}

/// An array of fixed length: `len` items, then the count in use;
/// only the items in use are written. Without an array info of plain numbers,
/// 32 bytes are written as bytes.
fn fixed_array(w: &mut Writer, site: &Site, len: usize, info: Option<&Entry>, ename: &str) -> Result<(), String> {
    let items = info.and_then(|i| array_items(i.kind)).filter(|_| len > 0);
    let Some(items) = items else { return opaque_entry(w, site, ty::FIXED_ARRAY, ename) };
    let Site { level, data, at, .. } = *site;
    let used = (u32_at(data, at + len * items.size)? as usize).min(len);
    let bytes = data.get(at..at + used * items.size).ok_or("array beyond its block")?;
    write_items(w, level, ename, &items, bytes);
    Ok(())
}

fn opaque_entry(w: &mut Writer, site: &Site, kind: u8, ename: &str) -> Result<(), String> {
    let Site { level, data, at, .. } = *site;
    let size = if kind == ty::FIXED_ARRAY { 32 } else { 16 };
    let b: Vec<String> =
        (0..size).map(|i| byte_at(data, at + i).map(|v| format!("{v:02X}"))).collect::<Result<_, _>>()?;
    w.raw_array(level, ename, &b, 16);
    Ok(())
}

fn chars_entry(w: &mut Writer, site: &Site, n: usize, ename: &str) {
    let Site { level, data, at, .. } = *site;
    let bytes = data.get(at..(at + n).min(data.len())).unwrap_or_default();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    w.text(level, ename, &String::from_utf8_lossy(&bytes[..end]));
}

fn byte_at(data: &[u8], at: usize) -> Result<u8, String> {
    data.get(at).copied().ok_or_else(|| format!("offset {at:#x} beyond block"))
}

/// The items of an `ARRAY_OF_BYTES` entry as text, by the type of its items.
fn byte_array_text(data: &[u8], at: usize, n: usize, item_kind: u8) -> Result<Vec<String>, String> {
    let items = |size: usize, f: &dyn Fn(usize) -> Result<String, String>| (0..n).map(|i| f(at + i * size)).collect();
    match item_kind {
        ty::SBYTE => items(1, &|p| byte_at(data, p).map(|b| (b as i8).to_string())),
        ty::UBYTE => items(1, &|p| byte_at(data, p).map(|b| b.to_string())),
        ty::SSHORT => items(2, &|p| u16_at(data, p).map(|v| (v as i16).to_string())),
        ty::USHORT => items(2, &|p| u16_at(data, p).map(|v| v.to_string())),
        ty::SINT => items(4, &|p| u32_at(data, p).map(|v| (v as i32).to_string())),
        ty::UINT => items(4, &|p| u32_at(data, p).map(|v| v.to_string())),
        ty::FLOAT => items(4, &|p| f32_at(data, p).map(xml::float)),
        ty::ULONG | ty::ULONG2 => items(8, &|p| u64_at(data, p).map(|v| v.to_string())),
        _ => {
            Ok(vec![(0..n).map(|i| byte_at(data, at + i).map(|b| format!("{b:02X}"))).collect::<Result<String, _>>()?])
        }
    }
}

/// The names of the bits set in the bytes of a flags field.
fn flag_names(values: &[(u32, i32)], bytes: &[u8]) -> String {
    let set = |bit: i32| usize::try_from(bit).is_ok_and(|b| bytes.get(b / 8).is_some_and(|v| v & (1 << (b % 8)) != 0));
    let names: Vec<String> = values.iter().filter(|(_, bit)| set(*bit)).map(|(n, _)| names::field(*n)).collect();
    names.join(", ")
}

/// How many floats a vector entry has.
fn vector_len(kind: u8) -> Option<usize> {
    match kind {
        ty::FLOAT_XYZ | ty::VEC3_PADDED | ty::VEC3 => Some(3),
        ty::FLOAT_XYZW => Some(4),
        ty::VEC2 => Some(2),
        _ => None,
    }
}

/// What the game's files have behind the three numbers of a vector: no value.
const NO_VALUE: u32 = 0x7F80_0001;

/// The value behind the three numbers of a 16-byte vector, if there is one.
fn vector_padding(data: &[u8], at: usize) -> Option<u32> {
    u32_at(data, at + 12).ok().filter(|v| !matches!(*v, 0 | NO_VALUE))
}

/// The text of a plain number (or boolean) entry; `None` for other kinds.
fn number_text(kind: u8, ename: &str, data: &[u8], at: usize) -> Result<Option<String>, String> {
    let text = match kind {
        ty::BOOLEAN | ty::BYTE_ENUM | ty::UBYTE | ty::SBYTE => byte_text(kind, data, at)?,
        ty::HALF | ty::SHORT_ENUM | ty::USHORT | ty::SSHORT => short_text(kind, data, at)?,
        ty::FLOAT | ty::SINT | ty::UINT => word_text(kind, ename, data, at)?,
        ty::ULONG | ty::ULONG2 => u64_at(data, at)?.to_string(),
        _ => return Ok(None),
    };
    Ok(Some(text))
}

fn byte_text(kind: u8, data: &[u8], at: usize) -> Result<String, String> {
    let b = byte_at(data, at)?;
    Ok(match kind {
        ty::BOOLEAN => (if b != 0 { "true" } else { "false" }).to_owned(),
        ty::SBYTE => (b as i8).to_string(),
        _ => b.to_string(),
    })
}

fn short_text(kind: u8, data: &[u8], at: usize) -> Result<String, String> {
    let v = u16_at(data, at)?;
    Ok(match kind {
        ty::HALF => xml::float(f16_to_f32(v)),
        ty::SSHORT => (v as i16).to_string(),
        _ => v.to_string(),
    })
}

fn word_text(kind: u8, ename: &str, data: &[u8], at: usize) -> Result<String, String> {
    if kind == ty::FLOAT {
        return Ok(xml::float(f32_at(data, at)?));
    }
    let v = u32_at(data, at)?;
    Ok(match kind {
        ty::SINT => (v as i32).to_string(),
        _ if ename == "color" => format!("0x{v:08X}"),
        _ => v.to_string(),
    })
}

/// The pointer, group count (hash tables only) and pair count of a map.
#[derive(Clone, Copy)]
struct MapHeader {
    ptr: u64,
    groups: usize,
    count: usize,
}

fn map_header(data: &[u8], at: usize, table: bool) -> Result<MapHeader, String> {
    let ptr = u64_at(data, at + 8)?;
    // A hash table has its groups of 16 places and its count in front; a slot map its slots and its count.
    let groups = if table { u32_at(data, at)? as usize } else { 0 };
    let count = if table { u32_at(data, at + 4)? as usize } else { u16_at(data, at + 16)? as usize };
    Ok(MapHeader { ptr, groups, count })
}

/// The key and value entry indices of a map entry's key; a hash table and
/// every map of GTA VI have them the other way round.
fn map_entry_indices(key: u32, table: bool) -> (usize, usize) {
    let (ki, vi) = ((key >> 16) as usize, (key & 0xFFFF) as usize);
    if table { (vi, ki) } else { (ki, vi) }
}

/// Where a slot map's pairs are: the slots whose key is not zero.
fn slot_map_pairs(
    block: &Block,
    off: usize,
    slots: usize,
    stride: usize,
    value_at: usize,
) -> Result<Vec<usize>, String> {
    let end = slots.checked_mul(stride).and_then(|len| off.checked_add(len));
    let bytes = end.and_then(|end| block.data.get(off..end)).ok_or("slot map beyond its block")?;
    let used = |i: &usize| bytes[i * stride..i * stride + value_at.min(stride)].iter().any(|b| *b != 0);
    Ok((0..slots).filter(used).map(|i| off + i * stride).collect())
}

/// Where a hash table's pairs are: its used places. Each group is 16 control
/// bytes (the top bit set: unused), then 16 places.
fn hash_table_pairs(block: &Block, off: usize, groups: usize, stride: usize) -> Result<Vec<usize>, String> {
    let group = 16 + 16 * stride;
    let end = groups.checked_mul(group).and_then(|len| off.checked_add(len));
    let bytes = end.and_then(|end| block.data.get(off..end)).ok_or("hash table beyond its block")?;
    let used = |g: usize| {
        let at = off + g * group;
        (0..16).filter(move |i| bytes[g * group + i] < 0x80).map(move |i| at + 16 + i * stride)
    };
    Ok((0..groups).flat_map(used).collect())
}

impl Meta {
    fn unpack(&self, ptr: u64) -> (usize, usize) {
        unpack_with(ptr, self.offset_shift)
    }

    fn block(&self, id: usize) -> Option<&Block> {
        id.checked_sub(1).and_then(|i| self.blocks.get(i))
    }

    /// Names of the structures used, the root first; e.g. `CMapData`.
    pub fn root_type(&self) -> Option<String> {
        self.block(self.root_block).map(|b| names::field(b.name))
    }

    /// The texts of a GTA VI language file (`#ldbmt`), by the hash of their
    /// label. They are in a map: groups of 16 control bytes (above `0x7f`: no
    /// item) and as many items of 16 bytes, the label's hash and a pointer to
    /// a struct with the text's pointer at 8.
    pub fn label_texts(&self) -> Vec<(u32, String)> {
        const GROUP: usize = 16 + 16 * 16;
        let text = |item: &[u8]| -> Option<String> {
            let (id, off) = self.unpack(item.u64_at(8)?);
            let (id, off) = self.unpack(self.block(id)?.data.as_slice().u64_at(off + 8)?);
            let start = self.block(id)?.data.get(off..)?;
            let end = start.iter().position(|b| *b == 0)?;
            Some(String::from_utf8_lossy(&start[..end]).into_owned())
        };
        let mut out = Vec::new();
        for block in self.blocks.iter().filter(|b| b.name == MAP_BLOCK) {
            for group in block.data.as_chunks::<GROUP>().0 {
                let (control, items) = group.split_at(16);
                for (item, _) in items.as_chunks::<16>().0.iter().zip(control).filter(|(_, c)| **c < 0x80) {
                    if let (Some(label), Some(text)) = (item.u32_at(0), text(item)) {
                        out.push((label, text));
                    }
                }
            }
        }
        out
    }

    /// Reads `count` items of `size` bytes starting at a packed pointer; long
    /// arrays continue in the following blocks.
    fn array(&self, ptr: u64, count: usize, size: usize) -> Result<Vec<u8>, String> {
        let (mut id, mut off) = self.unpack(ptr);
        let mut out = Vec::with_capacity(count * size);
        for _ in 0..count {
            let mut block = self.block(id).ok_or_else(|| format!("array block {id} missing"))?;
            if off + size > block.data.len() {
                id += 1;
                off = 0;
                block = self.block(id).ok_or_else(|| format!("array block {id} missing"))?;
            }
            out.extend_from_slice(block.data.get(off..off + size).ok_or("array item beyond block")?);
            off += size;
        }
        Ok(out)
    }

    fn enum_string(&self, entry: &Entry, value: i32) -> String {
        let Some(values) = self.enums.get(&entry.key) else { return value.to_string() };
        if matches!(entry.kind, ty::INT_FLAGS1 | ty::INT_FLAGS2 | ty::SHORT_FLAGS) {
            return flag_names(values, &value.to_le_bytes());
        }
        values.iter().find(|(_, v)| *v == value).map(|(n, _)| names::field(*n)).unwrap_or_else(|| value.to_string())
    }

    /// The file as XML, formatted like CodeWalker's export, plus the problems
    /// found while reading (also written as `<error>` elements).
    pub fn to_xml(&self) -> (String, Vec<String>) {
        self.to_xml_with_limit(xml::MAX_OUTPUT)
    }

    /// Like [`Meta::to_xml`] with another output limit.
    pub fn to_xml_with_limit(&self, limit: usize) -> (String, Vec<String>) {
        let mut w = Writer::with_limit(limit);
        self.node(&mut w, 0, self.root_block, 0, Tag::Structure, 0, 0);
        w.finish()
    }

    /// [`Meta::to_xml`] without the items of the arrays of structures with
    /// these names: `<name folded="n" count="c" />` stands for each, and the
    /// bytes of its items are the `n`-th of the arrays returned. For arrays
    /// too long to read as text (the instances of a map file).
    pub fn to_xml_folding(&self, names: &[&str]) -> (String, Vec<String>, Vec<Vec<u8>>) {
        let mut w = Writer::new();
        w.fold = names.iter().map(|n| (*n).to_owned()).collect();
        self.node(&mut w, 0, self.root_block, 0, Tag::Structure, 0, 0);
        let folded = std::mem::take(&mut w.folded);
        let (text, errors) = w.finish();
        (text, errors, folded)
    }

    fn entry(&self, w: &mut Writer, site: &Site, ctx: &EntryCtx, ename: &str) -> Result<(), String> {
        let EntryCtx { entry, array_infos, owner } = *ctx;
        match entry.kind {
            ty::ARRAY | ty::ARRAY32 => self.array_node(w, site, entry.kind, array_infos, ename),
            ty::MAP | ty::HASH_TABLE | ty::SLOT_MAP => self.map_node(w, site, entry, owner, ename),
            ty::ARRAY_OF_BYTES if array_infos.last().is_some_and(|i| i.kind == ty::STRUCTURE) => {
                self.inline_structures(w, site, entry, array_infos[array_infos.len() - 1].key, ename)
            }
            ty::ARRAY_OF_BYTES | ty::ARRAY_OF_CHARS | ty::FIXED_ARRAY => {
                inline_array(w, site, entry, array_infos, ename)
            }
            ty::CHAR_POINTER => self.char_pointer(w, site, ename),
            ty::STRING_POINTER => self.string_pointer(w, site, ename),
            ty::DATA_BLOCK_POINTER => self.data_block_pointer(w, site, ename),
            ty::STRUCTURE | ty::STRUCTURE_POINTER => self.structure_entry(w, site, entry, ename),
            _ => self.scalar_entry(w, site, entry, ename),
        }
    }

    /// A string: pointer, length (u16), capacity (u16). GTA VI keeps strings
    /// of up to 15 bytes in the 16 bytes themselves: the last byte is then
    /// `0x80` plus the length (elsewhere it is padding, 0).
    fn char_pointer(&self, w: &mut Writer, site: &Site, ename: &str) -> Result<(), String> {
        let Site { level, data, at, .. } = *site;
        let last = data.get(at + 15).copied().unwrap_or_default();
        if last & 0x80 != 0 && usize::from(last & 0x7F) < 16 {
            let bytes = &data[at..at + usize::from(last & 0x7F)];
            w.text(level, ename, &String::from_utf8_lossy(bytes));
            return Ok(());
        }
        let ptr = u64_at(data, at)?;
        let len = u16_at(data, at + 8)? as usize;
        let text = if ptr == 0 || len == 0 { String::new() } else { self.string(ptr, len)? };
        w.text(level, ename, &text);
        Ok(())
    }

    fn string_pointer(&self, w: &mut Writer, site: &Site, ename: &str) -> Result<(), String> {
        let ptr = u64_at(site.data, site.at)?;
        let text = if ptr == 0 { String::new() } else { self.string(ptr, MAX_STRING)? };
        w.text(site.level, ename, &text);
        Ok(())
    }

    fn data_block_pointer(&self, w: &mut Writer, site: &Site, ename: &str) -> Result<(), String> {
        let (id, _) = self.unpack(u64_at(site.data, site.at)?);
        let bytes: Vec<String> = match self.block(id) {
            Some(b) => b.data.iter().map(|b| format!("{b:02X}")).collect(),
            None => Vec::new(),
        };
        w.raw_array(site.level, ename, &bytes, 32);
        Ok(())
    }

    /// GTA VI: structures kept in the structure itself, as many as the
    /// entry's key says.
    fn inline_structures(
        &self,
        w: &mut Writer,
        site: &Site,
        entry: &Entry,
        item: u32,
        ename: &str,
    ) -> Result<(), String> {
        let Site { level, block_id, at, depth, .. } = *site;
        let size = self.structs.get(&item).ok_or("array item structure not found")?.size;
        w.open(level, &format!("{ename} itemType=\"{}\"", names::field(item)));
        for n in 0..(entry.key & 0xFFFF) as usize {
            self.node(w, level + 1, block_id, at + n * size, Tag::Item, item, depth + 1);
        }
        w.close(level, ename);
        Ok(())
    }

    /// Nested structures, inline or through a pointer.
    fn structure_entry(&self, w: &mut Writer, site: &Site, entry: &Entry, ename: &str) -> Result<(), String> {
        let Site { level, block_id, data, at, depth } = *site;
        if entry.kind == ty::STRUCTURE {
            w.open(level, ename);
            self.node(w, level, block_id, at, Tag::None, entry.key, depth + 1);
            w.close(level, ename);
            return Ok(());
        }
        let ptr = u64_at(data, at)?;
        let (id, off) = self.unpack(ptr);
        match self.block(id) {
            Some(b) if ptr != 0 => {
                w.open(level, &format!("{ename} type=\"{}\"", names::field(b.name)));
                self.node(w, level, id, off, Tag::None, 0, depth + 1);
                w.close(level, ename);
            }
            _ => w.empty(level, ename),
        }
        Ok(())
    }

    /// Entries that are a plain value, a vector or an enum.
    fn scalar_entry(&self, w: &mut Writer, site: &Site, entry: &Entry, ename: &str) -> Result<(), String> {
        let Site { level, data, at, .. } = *site;
        if let Some(text) = number_text(entry.kind, ename, data, at)? {
            w.value(level, ename, &text);
            return Ok(());
        }
        if let Some(n) = vector_len(entry.kind) {
            // GTA V: some files have a value behind the three numbers, most only a marker.
            let more = entry.kind == ty::FLOAT_XYZ && self.offset_shift == 12 && vector_padding(data, at).is_some();
            w.empty(level, &vector_attrs(ename, &vector(data, at, n + usize::from(more))?));
            return Ok(());
        }
        if let Some(text) = self.enum_text(entry, data, at)? {
            w.string(level, ename, &text);
            return Ok(());
        }
        self.blob_entry(w, site, entry.kind, ename)
    }

    /// The bytes of a flags field. RDR2 has as many units (of 8, 16 or 32
    /// bits) as the enum has values: 48 values in a `SHORT_FLAGS` take 6 bytes.
    fn flags_size(&self, entry: &Entry) -> usize {
        let rdr2 = self.offset_shift == 20;
        let unit = match entry.kind {
            ty::INT_FLAGS1 if rdr2 => 1,
            ty::SHORT_FLAGS => 2,
            _ => 4,
        };
        let values = self.enums.get(&entry.key).filter(|_| rdr2 && !self.gta6).map_or(0, Vec::len);
        values.div_ceil(unit * 8).max(1) * unit
    }

    /// Enum and flag values as their names.
    fn enum_text(&self, entry: &Entry, data: &[u8], at: usize) -> Result<Option<String>, String> {
        if matches!(entry.kind, ty::INT_FLAGS1 | ty::INT_FLAGS2 | ty::SHORT_FLAGS)
            && let Some(values) = self.enums.get(&entry.key)
        {
            let bytes = data.get(at..at + self.flags_size(entry)).ok_or("flags beyond their block")?;
            return Ok(Some(flag_names(values, bytes)));
        }
        let value = match entry.kind {
            // RDR2's 0x63 flags are a single byte.
            ty::INT_FLAGS1 if self.offset_shift == 20 => i32::from(byte_at(data, at)?),
            ty::INT_ENUM | ty::INT_FLAGS1 | ty::INT_FLAGS2 => u32_at(data, at)? as i32,
            ty::SHORT_FLAGS => i32::from(u16_at(data, at)?),
            _ => return Ok(None),
        };
        Ok(Some(self.enum_string(entry, value)))
    }

    /// Hashes, matrices and opaque byte blocks; anything else is an error.
    fn blob_entry(&self, w: &mut Writer, site: &Site, kind: u8, ename: &str) -> Result<(), String> {
        let Site { level, data, at, .. } = *site;
        match kind {
            ty::HASH | ty::HASH2 => w.string(level, ename, &names::value(u32_at(data, at)?)),
            ty::HASH64 => w.text(level, ename, &hash64_text(u64_at(data, at)?)),
            ty::MATRIX | ty::MATRIX34 => matrix_entry(w, site, kind, ename)?,
            ty::OPAQUE16B => opaque_entry(w, site, kind, ename)?,
            other => return Err(format!("unexpected data type {other:#04x}")),
        }
        Ok(())
    }

    fn string(&self, ptr: u64, len: usize) -> Result<String, String> {
        let (id, off) = self.unpack(ptr);
        let block = self.block(id).ok_or_else(|| format!("string block {id} missing"))?;
        let bytes = block.data.get(off..(off + len).min(block.data.len())).ok_or("string beyond block")?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    /// An RDR2 map: `1`, pointer at +8, count at +16. Each pair is the key
    /// (4 bytes, padded to 8) and the value; the entry's key names the
    /// owner's type entries for key (high 16 bits) and value (low 16 bits).
    fn map_node(
        &self,
        w: &mut Writer,
        site: &Site,
        entry: &Entry,
        owner: &StructInfo,
        ename: &str,
    ) -> Result<(), String> {
        let Site { level, data, at, depth, .. } = *site;
        let table = matches!(entry.kind, ty::HASH_TABLE | ty::SLOT_MAP);
        let header = map_header(data, at, table)?;
        if header.count == 0 {
            w.empty(level, ename);
            return Ok(());
        }
        let (pairs_at, pairs) = self.map_places(entry, owner, header, level + 1, depth + 1)?;
        w.open(level, ename);
        for (i, pair) in pairs.into_iter().enumerate() {
            if !self.map_pair(w, &pairs_at, i, pair)? {
                break;
            }
        }
        w.close(level, ename);
        Ok(())
    }

    /// What the pairs of a map share, and where each pair is.
    fn map_places<'a>(
        &'a self,
        entry: &Entry,
        owner: &'a StructInfo,
        header: MapHeader,
        level: usize,
        depth: usize,
    ) -> Result<(MapPairs<'a>, Vec<usize>), String> {
        let MapHeader { ptr, groups, count } = header;
        let table = matches!(entry.kind, ty::HASH_TABLE | ty::SLOT_MAP);
        let (ki, vi) = map_entry_indices(entry.key, table || self.gta6);
        let key_entry = *owner.entries.get(ki).ok_or("map key type not found")?;
        let value_entry = *owner.entries.get(vi).ok_or("map value type not found")?;
        // An array value's item type is the type entry before it.
        let value_info = vi.checked_sub(1).and_then(|i| owner.entries.get(i)).copied().unwrap_or_default();
        let value_size = self.map_value_size(&value_entry);
        let (id, off) = self.unpack(ptr);
        let block = self.block(id).ok_or_else(|| format!("map block {id} not found"))?;
        // GTA VI starts the value where its type's alignment allows.
        let (stride, value_at) = self.pair_layout(entry.kind, block, &value_entry, value_size);
        let pairs: Vec<usize> = if entry.kind == ty::SLOT_MAP {
            slot_map_pairs(block, off, groups, stride, value_at)?
        } else if table {
            hash_table_pairs(block, off, groups, stride)?
        } else {
            (0..count).map(|i| off + i * stride).collect()
        };
        if pairs.len() != count {
            return Err(format!("{} places used, the table names {count}", pairs.len()));
        }
        let key_kind = key_entry.kind;
        Ok((MapPairs { level, id, block, stride, value_at, key_kind, value_entry, value_info, owner, depth }, pairs))
    }

    /// The size of a map's pair and where its value starts.
    ///
    /// GTA VI describes the block of a hash table or slot map with a structure
    /// of its own: a group of a hash table (16 control bytes and 16 pairs),
    /// or one slot. With it the value starts where its alignment allows.
    /// Without it, and in a sorted map, the value follows 8 bytes of key.
    fn pair_layout(&self, kind: u8, block: &Block, value: &Entry, value_size: usize) -> (usize, usize) {
        let described = self.structs.get(&block.name).map(|s| s.size);
        let stride = match (kind, described) {
            (ty::SLOT_MAP, Some(slot)) => Some(slot),
            (ty::HASH_TABLE, Some(group)) if group > 16 && group.is_multiple_of(16) => Some((group - 16) / 16),
            _ => None,
        };
        let value_at = MAP_KEY_SIZE.next_multiple_of(self.value_align(value));
        match stride {
            Some(stride) if stride >= value_at + value_size => (stride, value_at),
            _ if kind == ty::SLOT_MAP => ((value_at + value_size).next_multiple_of(value_at), value_at),
            _ => ((8 + value_size).next_multiple_of(8), 8),
        }
    }

    /// The alignment of a GTA VI map value.
    fn value_align(&self, entry: &Entry) -> usize {
        match entry.kind {
            ty::STRUCTURE => self.structs.get(&entry.key).map_or(8, |s| s.align),
            ty::FLOAT_XYZ | ty::FLOAT_XYZW | ty::VEC3_PADDED | ty::MATRIX | ty::MATRIX34 => 16,
            ty::VEC3 => 4,
            _ => self.map_value_size(entry).min(8),
        }
    }

    /// The size of a map value, which sets the stride of the pairs.
    fn map_value_size(&self, value_entry: &Entry) -> usize {
        match value_entry.kind {
            ty::ARRAY | ty::ARRAY32 | ty::HASH_TABLE | ty::SLOT_MAP => 16,
            ty::MAP => 24,
            ty::STRUCTURE => self.structs.get(&value_entry.key).map_or(8, |s| s.size),
            ty::INT_FLAGS1 | ty::INT_FLAGS2 | ty::SHORT_FLAGS => self.flags_size(value_entry),
            ty::HASH | ty::HASH2 | ty::UINT | ty::SINT | ty::FLOAT | ty::INT_ENUM => 4,
            ty::BOOLEAN | ty::UBYTE | ty::SBYTE | ty::BYTE_ENUM => 1,
            ty::USHORT | ty::SSHORT => 2,
            ty::FLOAT_XYZ | ty::FLOAT_XYZW => 16,
            _ => 8,
        }
    }

    /// One key/value pair of a map; `false` when it lies beyond its block, which ends the map.
    fn map_pair(&self, w: &mut Writer, m: &MapPairs, i: usize, pair: usize) -> Result<bool, String> {
        if pair + m.stride > m.block.data.len() {
            w.error(m.level, format!("map pair {i} beyond its block"));
            return Ok(false);
        }
        let key = match m.key_kind {
            ty::HASH | ty::UINT | ty::INT_ENUM => names::value(u32_at(&m.block.data, pair)?),
            _ => u32_at(&m.block.data, pair)?.to_string(),
        };
        w.open(m.level, &format!("Item key=\"{}\"", xml::escape(&key)));
        let site =
            Site { level: m.level + 1, block_id: m.id, data: &m.block.data, at: pair + m.value_at, depth: m.depth };
        if let Err(e) = self.entry(
            w,
            &site,
            &EntryCtx { entry: &m.value_entry, array_infos: std::slice::from_ref(&m.value_info), owner: m.owner },
            "Value",
        ) {
            w.error(m.level + 1, format!("map value: {e}"));
        }
        w.close(m.level, "Item");
        Ok(true)
    }

    /// An array (`ARRAY` or `ARRAY32`) and its items.
    fn array_node(&self, w: &mut Writer, site: &Site, kind: u8, infos: &[Entry], ename: &str) -> Result<(), String> {
        let Site { level, data, at, depth, .. } = *site;
        let (ptr, count) = array_header(data, at, kind)?;
        let loc = ArrayRef { ptr, count, level, depth };
        let (item, inner) = split_infos(infos);
        match item.kind {
            ty::STRUCTURE => self.structure_array(w, &loc, &item, ename),
            ty::STRUCTURE_POINTER => self.structure_pointer_array(w, &loc, ename),
            kind if is_array(kind) => self.array_array(w, &loc, kind, inner, ename),
            ty::INT_ENUM | ty::INT_FLAGS1 | ty::INT_FLAGS2 => self.enum_array(w, &loc, &item, ename),
            kind => self.number_array(w, &loc, kind, ename),
        }
    }

    /// An array of arrays; each item is written as an `Item` array.
    fn array_array(
        &self,
        w: &mut Writer,
        loc: &ArrayRef,
        kind: u8,
        inner: &[Entry],
        ename: &str,
    ) -> Result<(), String> {
        let ArrayRef { ptr, count, level, depth } = *loc;
        if count == 0 {
            w.empty(level, ename);
            return Ok(());
        }
        let items = self.array(ptr, count, 16)?;
        w.open(level, ename);
        for i in 0..count {
            let site = Site { level: level + 1, block_id: 0, data: &items, at: i * 16, depth: depth + 1 };
            if let Err(e) = self.array_node(w, &site, kind, inner, "Item") {
                w.error(level + 1, format!("Item: {e}"));
            }
        }
        w.close(level, ename);
        Ok(())
    }

    fn structure_array(&self, w: &mut Writer, loc: &ArrayRef, item: &Entry, ename: &str) -> Result<(), String> {
        let ArrayRef { ptr, count, level, depth } = *loc;
        let tag = format!("{ename} itemType=\"{}\"", names::field(item.key));
        if count == 0 {
            w.empty(level, &tag);
            return Ok(());
        }
        let info = self.structs.get(&item.key).ok_or("array item structure not found")?;
        if w.fold_array(level, ename, count, || self.array(ptr, count, info.size).ok()) {
            return Ok(());
        }
        let (mut id, mut off) = self.unpack(ptr);
        w.open(level, &tag);
        for n in 0..count {
            self.node(w, level + 1, id, off, Tag::Item, item.key, depth + 1);
            off += info.size;
            if n + 1 < count && self.block(id).is_some_and(|b| off >= b.data.len()) {
                id += 1;
                off = 0;
            }
        }
        w.close(level, ename);
        Ok(())
    }

    fn structure_pointer_array(&self, w: &mut Writer, loc: &ArrayRef, ename: &str) -> Result<(), String> {
        let ArrayRef { ptr, count, level, depth } = *loc;
        if count == 0 {
            w.empty(level, ename);
            return Ok(());
        }
        let ptrs = self.array(ptr, count, 8)?;
        w.open(level, ename);
        for p in ptrs.as_chunks::<8>().0 {
            let p = u64::from_le_bytes(*p);
            let (id, off) = self.unpack(p);
            if p == 0 {
                w.empty(level + 1, "Item");
            } else {
                self.node(w, level + 1, id, off, Tag::ItemAndType, 0, depth + 1);
            }
        }
        w.close(level, ename);
        Ok(())
    }

    /// An array of enum values (32 bits each), written as their names.
    fn enum_array(&self, w: &mut Writer, loc: &ArrayRef, item: &Entry, ename: &str) -> Result<(), String> {
        let bytes = self.array(loc.ptr, loc.count, 4)?;
        let v: Vec<String> =
            bytes.as_chunks::<4>().0.iter().map(|b| self.enum_string(item, i32::from_le_bytes(*b))).collect();
        w.item_array(loc.level, ename, &v);
        Ok(())
    }

    /// An array of plain numbers, hashes or vectors.
    fn number_array(&self, w: &mut Writer, loc: &ArrayRef, kind: u8, ename: &str) -> Result<(), String> {
        let Some(items) = array_items(kind) else { return Err(format!("unexpected array item type {kind:#04x}")) };
        let bytes = self.array(loc.ptr, loc.count, items.size)?;
        write_items(w, loc.level, ename, &items, &bytes);
        Ok(())
    }
}

#[cfg(test)]
mod read_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gta6_label_texts() {
        let block = |name, data: Vec<u8>| Block { name, data };
        let mut map = vec![0x80u8; 16];
        map[2] = 0x2a;
        map.resize(16 + 16 * 16, 0);
        map[16 + 32..16 + 36].copy_from_slice(&7u32.to_le_bytes());
        // Block 1, 16 bytes in; there the text is in block 3, 4 bytes in.
        map[16 + 40..16 + 48].copy_from_slice(&(1u64 | 16 << 20).to_le_bytes());
        let mut items = vec![0u8; 32];
        items[24..].copy_from_slice(&(3u64 | 4 << 20).to_le_bytes());
        let blocks = vec![block(9, items), block(MAP_BLOCK, map), block(0x10, b"abc\0Motel\0".to_vec())];
        let meta = Meta {
            name: String::new(),
            root_block: 1,
            structs: HashMap::new(),
            enums: HashMap::new(),
            blocks,
            offset_shift: 20,
            gta6: true,
        };
        assert_eq!(meta.label_texts(), [(7, "Motel".to_owned())]);
    }
}
