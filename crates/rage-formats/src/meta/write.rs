//! XML → RSC meta (`.ymap`, `.ytyp`, some `.ymt` of GTA V): builds the file
//! from the XML [`Meta::to_xml`] writes, with the structures and enums of the
//! file it came from.
//!
//! The XML does not describe the layout, so the original is the template: its
//! structure and enum infos are written back unchanged, and only the data
//! blocks are rebuilt, the way the game's own files have them (measured):
//!
//! * a block holds items of one type (a structure, or pointers, hashes,
//!   characters, …) and at most `0x4000` bytes; what does not fit goes on in
//!   the next block of that type, and items are never split;
//! * blocks of one type follow each other; the types keep the original's order;
//! * types the original keeps in graphics memory (the grass of a `.ymap`)
//!   stay there, and each of their arrays starts a block of its own.
//!
//! Root `0x40` points to an encrypted list the game's files carry (its length
//! in front, big-endian). Nothing here can write it: it is kept while the data
//! is unchanged and left out otherwise, as CodeWalker always does.
//!
//! Before anything is written, the original is rebuilt from its own XML and
//! compared ([`Meta::content`]): a file with parts the XML does not show is
//! refused instead of losing them.

use std::collections::{HashMap, HashSet};

use rage_resource::builder::{BlockId, Builder as Pages, Segment};
use roxmltree::{Document, Node};

use super::pso::write::{attr, element_children, float, int, text, tokens, value};
use super::*;
use data::{Data, Items};

mod content;
mod data;
mod values;

type R<T> = Result<T, String>;

const ROOT_SIZE: usize = 0x70;
/// The most bytes of a block.
const MAX_BLOCK: usize = 0x4000;
/// Pointers have 12 bits for the block.
const MAX_BLOCKS: usize = 0xFFF;
const GRAPHICS: u64 = 0x6000_0000;
/// Blocks of characters and of structure pointers are named after their data type.
const CHARS: u32 = ty::SBYTE as u32;
const POINTERS: u32 = ty::STRUCTURE_POINTER as u32;

impl Meta {
    /// The data of the XML as a meta file with this one's structures.
    fn rebuilt(&self, xml: &str, separate: &HashSet<u32>) -> R<Meta> {
        let options = roxmltree::ParsingOptions { nodes_limit: u32::MAX, ..Default::default() };
        let doc = Document::parse_with_options(xml, options).map_err(|e| e.to_string())?;
        let root = doc.root_element();
        let hash = self.block(self.root_block).ok_or("no root block")?.name;
        let (name, expected) = (root.tag_name().name(), names::field(hash));
        if names::parse(name) != hash {
            return Err(format!("the XML holds a {name}, the original file a {expected}"));
        }
        let mut data = Data::new(self, separate.clone());
        let place = data.alloc(Items { block_name: hash, size: self.info_size(hash)?, count: 1 })?[0];
        data.structure(place, hash, root, 0)?;
        data.finish(place.0, root.attribute("name").unwrap_or_default().to_owned())
    }

    fn info_size(&self, hash: u32) -> R<usize> {
        self.structs.get(&hash).map(|s| s.size).ok_or_else(|| format!("structure {} not found", names::field(hash)))
    }

    /// Refuses a file whose own XML does not give back all it holds.
    fn check_rebuilds(&self, content: &[u8], separate: &HashSet<u32>) -> Result<(), MetaError> {
        let (own, problems) = self.to_xml_with_limit(usize::MAX);
        if let Some(p) = problems.first() {
            return Err(MetaError::Invalid(format!(
                "parts of the original cannot be read ({p}), so it cannot be written"
            )));
        }
        let lost = |e: String| {
            MetaError::Invalid(format!("the original holds data its XML does not show, so it cannot be written: {e}"))
        };
        let same = self.rebuilt(&own, separate).map_err(lost)?;
        match first_difference(content, &same.content()?) {
            Some(d) => Err(lost(d)),
            None => Ok(()),
        }
    }
}

/// Where two contents differ, for messages.
fn first_difference(a: &[u8], b: &[u8]) -> Option<String> {
    let at = a.iter().zip(b).position(|(x, y)| x != y);
    match at {
        Some(at) => Some(format!("byte {at:#x} is {:#04x}, written back it would be {:#04x}", a[at], b[at])),
        None if a.len() != b.len() => Some(format!("{} bytes, written back {}", a.len(), b.len())),
        None => None,
    }
}

/// Writes the meta file `template` anew with the data of `xml`, which is the
/// file's XML ([`to_xml`]) with changes. Returns a standalone RSC7 file.
///
/// Fields the XML leaves out become zero. Refused are files of other games,
/// XML that does not fit the file's structures, and files that hold something
/// their XML does not show.
pub fn from_xml(template: &Resource, xml: &str) -> Result<Vec<u8>, MetaError> {
    if template.version != VERSION {
        return Err(MetaError::Invalid("only GTA V's meta files can be written".into()));
    }
    let meta = parse(template)?;
    let content = meta.content()?;
    let segments = block_segments(template, &meta)?;
    let separate: HashSet<u32> = segments.iter().filter(|(_, s)| **s == Segment::Graphics).map(|(n, _)| *n).collect();
    meta.check_rebuilds(&content, &separate)?;
    let new = meta.rebuilt(xml, &separate).map_err(MetaError::Invalid)?;
    let unchanged = new.name == meta.name && new.content()? == content;
    assemble(template, &new, &segments, unchanged)
}

/// The memory each type of block is in.
fn block_segments(res: &Resource, meta: &Meta) -> Result<HashMap<u32, Segment>, MetaError> {
    let infos = res.u64(Resource::ROOT + 0x30)?;
    let mut out = HashMap::new();
    for (i, b) in meta.blocks.iter().enumerate() {
        let graphics = res.u64(infos + i as u64 * BLOCK_INFO_SIZE + 8)? >= GRAPHICS;
        out.entry(b.name).or_insert(if graphics { Segment::Graphics } else { Segment::System });
    }
    Ok(out)
}

/// Copies a list of infos and the entries each of them points to.
struct InfoList {
    /// Where the root points to the list.
    root_at: usize,
    size: u64,
    entries_at: u64,
    entry_size: u64,
}

impl InfoList {
    /// How many entries the info at `info` has: structure infos count them in 16 bits, enums in 32.
    fn entry_count(&self, res: &Resource, info: u64) -> Result<u64, MetaError> {
        Ok(if self.entry_size == ENTRY_SIZE {
            u64::from(res.u16(info + 0x1E)?)
        } else {
            u64::from(res.u32(info + 0x10)?)
        })
    }

    fn copy(&self, b: &mut Pages, root: BlockId, res: &Resource, count: usize) -> Result<(), MetaError> {
        if count == 0 {
            return Ok(());
        }
        let at = res.u64(Resource::ROOT + self.root_at as u64)?;
        let list = b.add(Segment::System, res.bytes(at, count * self.size as usize)?.to_vec());
        b.pointer(root, self.root_at, list, 0);
        for i in 0..count as u64 {
            let info = at + i * self.size;
            let entries = self.entry_count(res, info)?;
            if entries > 0 {
                let data = res.bytes(res.u64(info + self.entries_at)?, (entries * self.entry_size) as usize)?.to_vec();
                let block = b.add(Segment::System, data);
                b.pointer(list, (i * self.size + self.entries_at) as usize, block, 0);
            }
        }
        Ok(())
    }
}

/// The original's root with the new root block and block count, its pointers cleared.
fn new_head(res: &Resource, meta: &Meta) -> Result<Vec<u8>, MetaError> {
    let mut head = res.bytes(Resource::ROOT, ROOT_SIZE)?.to_vec();
    head[0x1C..0x20].copy_from_slice(&(meta.root_block as u32).to_le_bytes());
    for pointer in [0x08, 0x20, 0x28, 0x30, 0x38, 0x40] {
        head[pointer..pointer + 8].fill(0);
    }
    head[0x4C..0x4E].copy_from_slice(&(meta.blocks.len() as u16).to_le_bytes());
    Ok(head)
}

/// The data blocks and their infos, each block in the memory of its type.
fn add_blocks(b: &mut Pages, root: BlockId, meta: &Meta, segments: &HashMap<u32, Segment>) {
    let mut infos = Vec::with_capacity(meta.blocks.len() * BLOCK_INFO_SIZE as usize);
    for block in &meta.blocks {
        infos.extend_from_slice(&block.name.to_le_bytes());
        infos.extend_from_slice(&(block.data.len() as u32).to_le_bytes());
        infos.extend_from_slice(&[0; 8]);
    }
    let infos = b.add(Segment::System, infos);
    b.pointer(root, 0x30, infos, 0);
    for (i, block) in meta.blocks.iter().enumerate() {
        let segment = segments.get(&block.name).copied().unwrap_or(Segment::System);
        let data = b.add(segment, block.data.clone());
        b.pointer(infos, i * BLOCK_INFO_SIZE as usize + 8, data, 0);
    }
}

/// The finished file: the original's root, infos and enums with the new blocks.
fn assemble(
    res: &Resource,
    meta: &Meta,
    segments: &HashMap<u32, Segment>,
    unchanged: bool,
) -> Result<Vec<u8>, MetaError> {
    let (structs, enums, _) = list_counts(res)?;
    let mut b = Pages::new();
    let root = b.add(Segment::System, new_head(res, meta)?);
    b.add_pages_info(root, 0x08);
    InfoList { root_at: 0x20, size: STRUCT_INFO_SIZE, entries_at: 0x10, entry_size: ENTRY_SIZE }
        .copy(&mut b, root, res, structs)?;
    InfoList { root_at: 0x28, size: ENUM_INFO_SIZE, entries_at: 0x08, entry_size: 8 }.copy(&mut b, root, res, enums)?;
    add_blocks(&mut b, root, meta, segments);
    if !meta.name.is_empty() {
        let mut name = meta.name.clone().into_bytes();
        name.push(0);
        let name = b.add(Segment::System, name);
        b.pointer(root, 0x38, name, 0);
    }
    if let Some(list) = encrypted_list(res).filter(|_| unchanged) {
        let list = b.add(Segment::System, list);
        b.pointer(root, 0x40, list, 0);
    }
    Ok(b.build(res.version)?)
}

/// The encrypted list at root `0x40`: its length (big-endian), then the bytes.
fn encrypted_list(res: &Resource) -> Option<Vec<u8>> {
    let at = res.u64(Resource::ROOT + 0x40).ok().filter(|p| *p != 0)?;
    let len = u32::from_be_bytes(res.bytes(at, 4).ok()?.try_into().ok()?) as usize;
    res.bytes(at, len.checked_add(4)?).ok().map(<[u8]>::to_vec)
}

#[cfg(test)]
mod write_tests;
