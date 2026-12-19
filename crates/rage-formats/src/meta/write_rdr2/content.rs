//! What a file holds, without where it is: to see whether a rebuilt file
//! lost something.

use super::super::xml_values::take_pointer;
use super::*;

/// A structure as its bytes with the pointers cleared.
struct Part {
    kind: u32,
    bytes: Vec<u8>,
}

/// Everything a file's root leads to, depth first.
pub(super) struct Content {
    parts: Vec<Part>,
    pub(super) padding: Padding,
}

/// What files have in the unused fourth number of a 3D vector: zero, or `x`
/// again. Boxes have 4D vectors whose fourth number is none (NaN), with one of
/// two bit patterns (all bits set, with or without the sign). What they mean is
/// not known, so each vector keeps its own. Fields are told apart by name and offset.
#[derive(Default)]
pub(super) struct Padding {
    zero: HashSet<(u32, usize)>,
    repeated: HashSet<(u32, usize)>,
    /// By field and the bits of the other three numbers; and the first of each field.
    nan: HashMap<(u32, usize, [u8; 12]), u32>,
    first_nan: HashMap<(u32, usize), u32>,
}

impl Padding {
    /// Whether the field repeats `x`; fields without an example do as the others.
    pub(super) fn repeats(&self, e: &Entry) -> bool {
        let field = (e.name, e.offset);
        self.repeated.contains(&field) || !self.repeated.is_empty() && !self.zero.contains(&field)
    }

    /// The bits a fourth number that is none has behind these three; behind
    /// new ones, those of the field's first vector.
    pub(super) fn nan(&self, e: &Entry, xyz: [u8; 12]) -> u32 {
        let known = self.nan.get(&(e.name, e.offset, xyz)).or_else(|| self.first_nan.get(&(e.name, e.offset)));
        known.copied().unwrap_or(f32::NAN.to_bits())
    }

    /// Notes the bits of a fourth number that is none.
    fn note_nan(&mut self, e: &Entry, bytes: &[u8], at: usize) -> R<()> {
        let w = u32_at(bytes, at + 12)?;
        if !f32::from_bits(w).is_nan() {
            return Ok(());
        }
        self.first_nan.entry((e.name, e.offset)).or_insert(w);
        let xyz = bytes[at..at + 12].try_into().map_err(|_| "a vector beyond its structure")?;
        self.nan.entry((e.name, e.offset, xyz)).or_insert(w);
        Ok(())
    }

    /// Notes and clears the fourth number of the vector at `at`, unless it is
    /// something else than expected.
    fn take(&mut self, e: &Entry, bytes: &mut [u8], at: usize) -> R<()> {
        let (x, w) = (u32_at(bytes, at)?, u32_at(bytes, at + 12)?);
        if w != 0 && w != x {
            return Ok(());
        }
        if x != 0 {
            if w == 0 { &mut self.zero } else { &mut self.repeated }.insert((e.name, e.offset));
        }
        bytes[at + 12..at + 16].fill(0);
        Ok(())
    }
}

/// What a pointer leads to: items of `size` bytes.
enum Target {
    Plain { name: u32, ptr: u64, len: usize },
    Structures { ptr: u64, count: usize, kind: u32 },
    Pointers { ptr: u64, count: usize },
    Arrays { ptr: u64, count: usize, infos: Vec<Entry> },
    Pairs { ptr: u64, count: usize, value: Entry, info: Entry },
}

struct Walk<'a> {
    meta: &'a Meta,
    blocks: &'a [Block],
    out: Vec<Part>,
    padding: Padding,
}

impl Content {
    /// The content of `blocks` with the structures of `meta`.
    pub(super) fn of(meta: &Meta, blocks: &[Block], root: usize) -> R<Self> {
        let mut walk = Walk { meta, blocks, out: Vec::new(), padding: Padding::default() };
        let root = root.checked_sub(1).and_then(|i| blocks.get(i)).ok_or("the file has no root block")?;
        walk.structure(root.name, &root.data, 0)?;
        Ok(Self { parts: walk.out, padding: walk.padding })
    }

    /// An error that names the first difference, if there is one.
    pub(super) fn same_as(&self, other: &Self) -> R<()> {
        for (a, b) in self.parts.iter().zip(&other.parts) {
            if a.kind != b.kind || a.bytes.len() != b.bytes.len() {
                return Err(format!("{} is not the same", names::field(a.kind)));
            }
            if let Some(at) = a.bytes.iter().zip(&b.bytes).position(|(x, y)| x != y) {
                let (x, y) = (a.bytes[at], b.bytes[at]);
                return Err(format!("byte {at:#x} of a {} is {x:#04x}, not {y:#04x}", names::field(a.kind)));
            }
        }
        if self.parts.len() == other.parts.len() { Ok(()) } else { Err("parts are missing".into()) }
    }
}

impl Walk<'_> {
    /// The bytes a pointer leads to.
    fn bytes(&self, ptr: u64, len: usize) -> R<&[u8]> {
        let (id, off) = self.meta.unpack(ptr);
        let block = id.checked_sub(1).and_then(|i| self.blocks.get(i)).ok_or("a pointer leads to no block")?;
        off.checked_add(len).and_then(|end| block.data.get(off..end)).ok_or_else(|| "data beyond its block".into())
    }

    fn structure(&mut self, kind: u32, data: &[u8], depth: usize) -> R<()> {
        let info = self.meta.structs.get(&kind).ok_or_else(|| format!("{} not found", names::field(kind)))?;
        let mut bytes = data.get(..info.size).ok_or("a structure lies beyond its block")?.to_vec();
        let mut targets = Vec::new();
        self.clear(info, &mut bytes, 0, &mut targets, depth)?;
        self.out.push(Part { kind, bytes });
        targets.into_iter().try_for_each(|t| self.target(t, depth + 1))
    }

    /// Clears the pointers of the structure at `base` of `bytes` and lists what they lead to.
    fn clear(
        &mut self,
        info: &StructInfo,
        bytes: &mut [u8],
        base: usize,
        out: &mut Vec<Target>,
        depth: usize,
    ) -> R<()> {
        if depth > 64 {
            return Err("structures nested too deeply".into());
        }
        let mut infos = Vec::new();
        for e in &info.entries {
            if e.name == ARRAYINFO {
                infos.push(*e);
                continue;
            }
            self.clear_entry(&Owned { entry: e, infos: &infos, owner: info }, bytes, base + e.offset, out, depth)?;
            infos.clear();
        }
        Ok(())
    }

    fn clear_entry(&mut self, o: &Owned, bytes: &mut [u8], at: usize, out: &mut Vec<Target>, depth: usize) -> R<()> {
        let meta = self.meta;
        let structure = |kind: u32| meta.structs.get(&kind).ok_or("structure not found");
        match o.entry.kind {
            ty::STRUCTURE => self.clear(structure(o.entry.key)?, bytes, at, out, depth + 1)?,
            ty::ARRAY => {
                let count = usize::from(u16_at(bytes, at + 8)?);
                out.extend(array_target(take_pointer(bytes, at)?, count, o.infos)?);
            }
            ty::ARRAY_OF_BYTES if split_infos(o.infos).0.kind == ty::STRUCTURE => {
                let item = structure(split_infos(o.infos).0.key)?;
                for i in 0..(o.entry.key & 0xFFFF) as usize {
                    self.clear(item, bytes, at + i * item.size, out, depth + 1)?;
                }
            }
            ty::STRUCTURE_POINTER => {
                let ptr = take_pointer(bytes, at)?;
                if ptr != 0 {
                    let name = self.pointed(ptr)?;
                    out.push(Target::Structures { ptr, count: 1, kind: name });
                }
            }
            ty::CHAR_POINTER => {
                let len = usize::from(u16_at(bytes, at + 8)?);
                let ptr = take_pointer(bytes, at)?;
                out.extend((len > 0).then_some(Target::Plain { name: u32::from(ty::SBYTE), ptr, len }));
            }
            ty::DATA_BLOCK_POINTER => {
                let ptr = take_pointer(bytes, at)?;
                if ptr != 0 {
                    let (id, off) = meta.unpack(ptr);
                    let block = id.checked_sub(1).and_then(|i| self.blocks.get(i));
                    let block = block.filter(|_| off == 0).ok_or("a pointer leads to no block's start")?;
                    out.push(Target::Plain { name: block.name, ptr, len: block.data.len() });
                }
            }
            ty::MAP => {
                let count = usize::from(u16_at(bytes, at + 16)?);
                let ptr = take_pointer(bytes, at + 8)?;
                let (_, value) = map_entry_indices(o.entry.key, false);
                let info = value.checked_sub(1).and_then(|i| o.owner.entries.get(i)).copied().unwrap_or_default();
                let value = *o.owner.entries.get(value).ok_or("map value type not found")?;
                out.extend((count > 0).then_some(Target::Pairs { ptr, count, value, info }));
            }
            ty::FLOAT_XYZ | ty::VEC3_PADDED => self.padding.take(o.entry, bytes, at)?,
            ty::FLOAT_XYZW => self.padding.note_nan(o.entry, bytes, at)?,
            _ => {}
        }
        Ok(())
    }

    /// The type of the structure a pointer leads to.
    fn pointed(&self, ptr: u64) -> R<u32> {
        let block = self.meta.unpack(ptr).0.checked_sub(1).and_then(|i| self.blocks.get(i));
        block.map(|b| b.name).ok_or_else(|| "a pointer leads to no block".into())
    }

    fn target(&mut self, target: Target, depth: usize) -> R<()> {
        match target {
            Target::Plain { name, ptr, len } => {
                let bytes = self.bytes(ptr, len)?.to_vec();
                self.out.push(Part { kind: name, bytes });
            }
            Target::Structures { ptr, count, kind } => {
                let size = self.meta.structs.get(&kind).ok_or("array item structure not found")?.size;
                let items = self.bytes(ptr, count * size)?.to_vec();
                items.chunks_exact(size.max(1)).try_for_each(|item| self.structure(kind, item, depth))?;
            }
            Target::Pointers { ptr, count } => {
                for p in self.bytes(ptr, count * 8)?.to_vec().as_chunks::<8>().0 {
                    let ptr = u64::from_le_bytes(*p);
                    if ptr == 0 {
                        self.out.push(Part { kind: 0, bytes: Vec::new() });
                    } else {
                        let kind = self.pointed(ptr)?;
                        self.target(Target::Structures { ptr, count: 1, kind }, depth)?;
                    }
                }
            }
            Target::Arrays { ptr, count, infos } => {
                for item in self.bytes(ptr, count * 16)?.to_vec().as_chunks_mut::<16>().0 {
                    let n = usize::from(u16_at(item, 8)?);
                    let inner = array_target(take_pointer(item, 0)?, n, &infos)?;
                    self.out.push(Part { kind: u32::from(ty::ARRAY), bytes: item.to_vec() });
                    inner.map_or(Ok(()), |t| self.target(t, depth + 1))?;
                }
            }
            Target::Pairs { ptr, count, value, info } => {
                let end = 8 + self.meta.map_value_size(&value);
                let stride = end.next_multiple_of(8);
                let owner = StructInfo { size: 0, align: 1, entries: Vec::new() };
                for pair in self.bytes(ptr, count * stride)?.to_vec().chunks_exact_mut(stride) {
                    // Between key and value, and behind the value, there is whatever was in memory.
                    pair[4..8].fill(0);
                    pair[end..].fill(0);
                    let mut targets = Vec::new();
                    let infos = std::slice::from_ref(&info);
                    self.clear_entry(&Owned { entry: &value, infos, owner: &owner }, pair, 8, &mut targets, depth)?;
                    self.out.push(Part { kind: MAP_BLOCK, bytes: pair.to_vec() });
                    targets.into_iter().try_for_each(|t| self.target(t, depth + 1))?;
                }
            }
        }
        Ok(())
    }
}

/// An entry, the array infos before it, and the structure that has them.
struct Owned<'a> {
    entry: &'a Entry,
    infos: &'a [Entry],
    owner: &'a StructInfo,
}

fn array_target(ptr: u64, count: usize, infos: &[Entry]) -> R<Option<Target>> {
    let (item, inner) = split_infos(infos);
    if count == 0 {
        return Ok(None);
    }
    Ok(Some(match item.kind {
        ty::STRUCTURE => Target::Structures { ptr, count, kind: item.key },
        ty::STRUCTURE_POINTER => Target::Pointers { ptr, count },
        ty::ARRAY => Target::Arrays { ptr, count, infos: inner.to_vec() },
        kind => {
            let size = match kind {
                ty::INT_ENUM | ty::INT_FLAGS1 | ty::INT_FLAGS2 => 4,
                _ => array_items(kind).ok_or_else(|| format!("unexpected array item type {kind:#04x}"))?.size,
            };
            Target::Plain { name: u32::from(kind), ptr, len: count * size }
        }
    }))
}
