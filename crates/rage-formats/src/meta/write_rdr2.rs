//! XML → resource metadata of Red Dead Redemption 2 (`.ymap`, `.ytyp`, some
//! `.ymt`): builds the file from the XML [`Meta::to_xml`] writes, with the
//! structures and enums of the file it came from.
//!
//! The XML does not describe the layout, so the original is the template: its
//! structure and enum infos go back unchanged, the data is built anew, laid
//! out like the game's own files (measured):
//!
//! * the root is `0x60` bytes; everything starts at a multiple of 16;
//! * a data block holds items of one type, named after the structure or the
//!   data type; the types keep the original's order;
//! * an array is never split. A type has one block, or more where one would
//!   pass 1 MB (pointers have 20 bits for the offset) or where each array has
//!   a block of its own, as the grass of a map has;
//! * the page counts (`+0x08` of the root points to them) are 1 for a system
//!   segment below 64 KB or a multiple of it, otherwise 2. There is no
//!   graphics segment.
//!
//! Root `+0x50` of a map points to the ids of its objects: their count
//! (u32), then 16 bytes each, in an order of their own. The first 8 bytes are
//! the object's `id` in the XML; the others are in no other place. The ids of
//! objects that are still there are kept, those of removed ones go, and a new
//! object gets one whose second half is made from its first.
//!
//! Such a list can name ids that no object has; those stay. Objects can share
//! an `id`, which is listed once, and an `id` of 0 is none and not listed.
//!
//! Root `+0x40` points to a block of checksums or a signature: 12 bytes of
//! header (`01 00 00 00 01 01 00 00`, rarely another kind, then the length),
//! and that many bytes that look random, always a multiple of 16. How they are
//! made is not known, and the original's would not belong to the new content.
//! So the block is written empty, all zeros, as a few of the game's own files
//! have it. (`0x38` of GTA V's layout, its file name, is not the same field.)
//!
//! Before anything is written, the original is rebuilt from its own XML and
//! compared: a file with parts the XML does not show is refused instead of
//! losing them.

mod content;
mod data;
mod lend;

use std::collections::{HashMap, HashSet};

use rage_resource::Resource;
use roxmltree::{Document, ParsingOptions};

use super::*;
use content::{Content, Padding};
use data::Data;
use lend::{Borrowed, Lent, borrow_schema};

type R<T> = Result<T, String>;

const ROOT_SIZE: usize = 0x60;
/// Where the root points to the page counts, the structure infos, the enum
/// infos, the data blocks, the checksums and the ids of the objects.
const PAGES: usize = 0x08;
const STRUCTS: usize = 0x28;
const ENUMS: usize = 0x30;
const BLOCKS: usize = 0x38;
const CHECKSUMS: usize = 0x40;
const OBJECT_IDS: usize = 0x50;
/// The empty checksum block; its header says it has no data.
const NO_CHECKSUMS: [u8; 0x50] = [0; 0x50];
/// The size of an enum's entry.
const ENUM_ENTRY_SIZE: usize = 16;
const OBJECT_ID_SIZE: usize = 16;
/// Segments larger than this are made of pages of this size (the last may be smaller).
const PAGE: usize = 0x1_0000;

/// The blocks of a file built from XML.
struct Built {
    root_block: usize,
    blocks: Vec<Block>,
    /// The `id` of every object, in the order of the XML.
    ids: Vec<u64>,
}

/// The meta file `template` with the content of `xml`, which is the file's
/// XML ([`Meta::to_xml`]) with changes.
///
/// Fields the XML leaves out become zero. Refused are XML that does not fit
/// the file's structures, and files that hold something their XML does not
/// show.
pub fn from_xml(template: &Resource, xml: &str) -> Result<Resource, MetaError> {
    from_xml_with(template, &[], xml)
}

/// Like [`from_xml`], with the structures and enums `others` have and the template lacks added,
/// so the XML can use them: a `.ytyp` with rooms and portals can lend its structures to one
/// without. The first of the files that has a structure by a name gives it.
pub fn from_xml_with(template: &Resource, others: &[Resource], xml: &str) -> Result<Resource, MetaError> {
    from_xml_checked(template, others, xml, true).map_err(MetaError::Invalid)
}

/// Like [`from_xml_with`] for a file made anew: the template lends its structures and enums
/// and the layout habits of its files, but is not itself written back, so it may hold
/// what its XML does not show (and need not list the ids of its objects).
pub fn new_from_xml(template: &Resource, others: &[Resource], xml: &str) -> Result<Resource, MetaError> {
    from_xml_checked(template, others, xml, false).map_err(MetaError::Invalid)
}

fn from_xml_checked(template: &Resource, lenders: &[Resource], xml: &str, keep: bool) -> R<Resource> {
    check_kind(template)?;
    let meta = parse(template).map_err(|e| e.to_string())?;
    let before = Content::of(&meta, &meta.blocks, meta.root_block)?;
    let (ids, others) = if keep { check_original(template, &meta, &before)? } else { Default::default() };
    let mut full = meta;
    let borrowed = borrow_schema(&mut full, template, lenders)?;
    let new = rebuild(&full, &before.padding, xml)?;
    let ids = has_object_ids(template)?.then(|| new_object_ids(&ids, &others, &new.ids));
    assemble(template, &new, ids.as_deref(), &borrowed)
}

/// Refuses what is not a metadata resource of the game, or has a graphics segment.
fn check_kind(template: &Resource) -> R<()> {
    if template.version != VERSION_RDR2 || is_gta6(&template.system) {
        return Err("this is not a metadata resource of Red Dead Redemption 2".into());
    }
    if !template.graphics.is_empty() {
        return Err("the file has a graphics segment, which is not understood".into());
    }
    Ok(())
}

fn has_object_ids(res: &Resource) -> R<bool> {
    Ok(object_ids_at(res)? != 0)
}

/// Checks that the original is rebuilt from its own XML without losing anything; its object ids,
/// and those of the list that no object has.
fn check_original(template: &Resource, meta: &Meta, before: &Content) -> R<(Vec<ObjectId>, HashSet<u64>)> {
    let own = own_xml(meta)?;
    let lost = |e: String| format!("the file holds data its XML does not show, so it cannot be written: {e}");
    let same = rebuild(meta, &before.padding, &own).map_err(lost)?;
    before.same_as(&Content::of(meta, &same.blocks, same.root_block)?).map_err(lost)?;
    let ids = listed_ids(template)?;
    // (Some lists also name ids no object of the file has: they stay.)
    let mut others: HashSet<u64> = ids.iter().map(first_half).collect();
    let own_ids: HashSet<u64> = same.ids.iter().copied().filter(|id| *id != 0).collect();
    if !ids.is_empty() && (others.len() != ids.len() || !own_ids.iter().all(|id| others.remove(id))) {
        return Err(lost("its list of object ids lacks some of its objects".into()));
    }
    Ok((ids, others))
}

/// The whole XML of a file, however long, if all of it can be read.
pub fn whole_xml(res: &Resource) -> Result<String, MetaError> {
    own_xml(&parse(res)?).map_err(MetaError::Invalid)
}

fn own_xml(meta: &Meta) -> R<String> {
    let mut w = Writer::with_limit(usize::MAX);
    meta.node(&mut w, 0, meta.root_block, 0, Tag::Structure, 0, 0);
    let (xml, problems) = w.finish();
    match problems.first() {
        Some(p) => Err(format!("parts of the file cannot be read ({p}), so it cannot be written")),
        None => Ok(xml),
    }
}

/// The blocks for the data of `xml`, with the structures of `meta`.
fn rebuild(meta: &Meta, padding: &Padding, xml: &str) -> R<Built> {
    let options = ParsingOptions { nodes_limit: u32::MAX, ..Default::default() };
    let doc = Document::parse_with_options(xml, options).map_err(|e| format!("the XML cannot be read: {e}"))?;
    let root = doc.root_element();
    let hash = meta.block(meta.root_block).ok_or("the file has no root block")?.name;
    let expected = names::field(hash);
    if root.tag_name().name() != expected {
        return Err(format!("the root element is <{}>, the file needs <{expected}>", root.tag_name().name()));
    }
    // (Older versions of OpenRAGE wrote name="".)
    if root.attribute("name").is_some_and(|name| !name.is_empty()) {
        return Err("the file holds no name, so the root element cannot have a name attribute".into());
    }
    Data::build(meta, padding, hash, root)
}

/// The id of an object of a map; the first 8 bytes are its `id` in the XML.
pub type ObjectId = [u8; OBJECT_ID_SIZE];

fn first_half(id: &ObjectId) -> u64 {
    u64::from_le_bytes(id[..8].try_into().unwrap_or_default())
}

fn object_ids_at(res: &Resource) -> R<u64> {
    res.u64(Resource::ROOT + OBJECT_IDS as u64).map_err(|e| e.to_string())
}

/// The ids of the objects of a map, as its root lists them; none if it has no list.
pub fn object_ids(res: &Resource) -> Result<Vec<ObjectId>, MetaError> {
    listed_ids(res).map_err(MetaError::Invalid)
}

fn listed_ids(res: &Resource) -> R<Vec<ObjectId>> {
    let at = object_ids_at(res)?;
    if at == 0 {
        return Ok(Vec::new());
    }
    let bytes = || res.bytes(at + 4, res.u32(at)? as usize * OBJECT_ID_SIZE);
    Ok(bytes().map_err(|e| e.to_string())?.as_chunks().0.to_vec())
}

/// The ids of the objects named by `firsts`: those of `old` keep their order,
/// as do the `others` in it, which no object has; new ones follow.
fn new_object_ids(old: &[ObjectId], others: &HashSet<u64>, firsts: &[u64]) -> Vec<ObjectId> {
    let wanted: HashSet<u64> = firsts.iter().chain(others).copied().collect();
    let mut out: Vec<ObjectId> = old.iter().filter(|id| wanted.contains(&first_half(id))).copied().collect();
    let mut known: HashSet<u64> = out.iter().map(first_half).collect();
    for first in firsts {
        if *first != 0 && known.insert(*first) {
            let mut id = [0; OBJECT_ID_SIZE];
            id[..8].copy_from_slice(&first.to_le_bytes());
            // Any second half will do (splitmix64 of the first), with the
            // variant bits all ids have there (RFC 4122).
            let mut h = first.wrapping_add(0x9E37_79B9_7F4A_7C15);
            h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            id[8..].copy_from_slice(&(h ^ (h >> 31)).to_le_bytes());
            id[8] = id[8] & 0x3F | 0x80;
            out.push(id);
        }
    }
    out
}

/// The system segment being put together.
struct Segment {
    data: Vec<u8>,
}

impl Segment {
    /// Adds bytes at the next multiple of 16; returns their address.
    fn add(&mut self, bytes: &[u8]) -> u64 {
        self.data.resize(self.data.len().next_multiple_of(16), 0);
        let at = self.data.len();
        self.data.extend_from_slice(bytes);
        Resource::ROOT + at as u64
    }

    fn point(&mut self, at: usize, to: u64) {
        self.data[at..at + 8].copy_from_slice(&to.to_le_bytes());
    }

    /// Adds the data blocks; the block infos that say where they are.
    fn add_blocks(&mut self, blocks: &[Block]) -> Vec<u8> {
        let mut infos = Vec::with_capacity(blocks.len() * BLOCK_INFO_SIZE as usize);
        for block in blocks {
            let at = self.add(&block.data);
            infos.extend(block.name.to_le_bytes());
            infos.extend((block.data.len() as u32).to_le_bytes());
            infos.extend(at.to_le_bytes());
        }
        infos
    }

    /// Adds the page counts, as the last of the file.
    fn add_page_counts(&mut self) {
        let mut pages = [0; 16];
        let size = self.data.len().next_multiple_of(16) + pages.len();
        pages[8] = if size < PAGE || size.is_multiple_of(PAGE) { 1 } else { 2 };
        let at = self.add(&pages);
        self.point(PAGES, at);
    }

    /// An info taken from another file, with its entries copied here.
    fn lend(&mut self, raw: &Borrowed, entries_at: usize) -> Vec<u8> {
        let mut info = raw.info.clone();
        let entries = if raw.entries.is_empty() { 0 } else { self.add(&raw.entries) };
        info[entries_at..][..8].copy_from_slice(&entries.to_le_bytes());
        info
    }

    /// Copies a list of infos from `res`, with the entries each of them points to.
    fn copy_infos(&mut self, res: &Resource, list: &InfoList, lent: &[Borrowed]) -> Result<(), ResourceError> {
        if list.count == 0 && lent.is_empty() {
            return Ok(());
        }
        let mut infos = if list.count == 0 {
            Vec::new()
        } else {
            let from = res.u64(Resource::ROOT + list.root_at as u64)?;
            res.bytes(from, list.count * list.size)?.to_vec()
        };
        for i in 0..list.count {
            let at = i * list.size;
            let entries = infos.u64_at(at + list.entries_at).unwrap_or_default();
            if entries != 0 {
                let count = (list.entry_count)(&infos[at..]).unwrap_or_default();
                let copied = self.add(res.bytes(entries, count * list.entry_size)?);
                infos[at + list.entries_at..][..8].copy_from_slice(&copied.to_le_bytes());
            }
        }
        for raw in lent {
            infos.extend(self.lend(raw, list.entries_at));
        }
        let at = self.add(&infos);
        self.point(list.root_at, at);
        Ok(())
    }
}

/// A list of structure or enum infos: where the root points to it, its length,
/// and where an info has its entries.
struct InfoList {
    root_at: usize,
    count: usize,
    size: usize,
    entries_at: usize,
    entry_size: usize,
    entry_count: fn(&[u8]) -> Option<usize>,
}

/// The structure infos and the enum infos of a file with `structs` and `enums` of them.
fn info_lists(structs: usize, enums: usize) -> [InfoList; 2] {
    [
        InfoList {
            root_at: STRUCTS,
            count: structs,
            size: STRUCT_INFO_SIZE as usize,
            entries_at: 0x10,
            entry_size: ENTRY_SIZE as usize,
            entry_count: |info| info.u16_at(0x1E).map(usize::from),
        },
        InfoList {
            root_at: ENUMS,
            count: enums,
            size: ENUM_INFO_SIZE as usize,
            entries_at: 0x08,
            entry_size: ENUM_ENTRY_SIZE,
            entry_count: |info| info.u32_at(0x10).map(|n| n as usize),
        },
    ]
}

/// The finished resource: the original's root, structures and enums
/// with the new blocks.
fn assemble(res: &Resource, new: &Built, ids: Option<&[ObjectId]>, lent: &Lent) -> R<Resource> {
    let text = |e: ResourceError| e.to_string();
    let (structs, enums, _) = list_counts(res).map_err(|e| e.to_string())?;
    let mut out = Segment { data: new_root(res, new, lent, (structs, enums))? };
    let blocks = out.add_blocks(&new.blocks);
    let lists = info_lists(structs, enums);
    out.copy_infos(res, &lists[0], &lent.structs).map_err(text)?;
    out.copy_infos(res, &lists[1], &lent.enums).map_err(text)?;
    let at = out.add(&blocks);
    out.point(BLOCKS, at);
    if res.u64(Resource::ROOT + CHECKSUMS as u64).map_err(text)? != 0 {
        let at = out.add(&NO_CHECKSUMS);
        out.point(CHECKSUMS, at);
    }
    if let Some(ids) = ids {
        let mut list = (ids.len() as u32).to_le_bytes().to_vec();
        list.extend(ids.as_flattened());
        let at = out.add(&list);
        out.point(OBJECT_IDS, at);
    }
    out.add_page_counts();
    Ok(Resource { version: res.version, system: out.data, graphics: Vec::new() })
}

/// The root of the new file: the original's, with the pointers cleared and the counts of the new content.
fn new_root(res: &Resource, new: &Built, lent: &Lent, (structs, enums): (usize, usize)) -> R<Vec<u8>> {
    let mut root = res.bytes(Resource::ROOT, ROOT_SIZE).map_err(|e| e.to_string())?.to_vec();
    for pointer in [PAGES, STRUCTS, ENUMS, BLOCKS, CHECKSUMS, OBJECT_IDS] {
        root[pointer..pointer + 8].fill(0);
    }
    root[0x20..0x24].copy_from_slice(&(new.root_block as u32).to_le_bytes());
    let count = i16::try_from(new.blocks.len()).map_err(|_| "too many data blocks".to_owned())?;
    root[0x4C..0x4E].copy_from_slice(&count.to_le_bytes());
    lent.set_counts(&mut root, structs, enums)?;
    Ok(root)
}

#[cfg(test)]
mod tests;
