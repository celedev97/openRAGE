//! What a meta file holds, without where it is stored: to compare a file
//! with the one written from its XML.

use super::super::xml_values::take_pointer;
use super::*;

/// What a structure refers to.
enum Target {
    Bytes { ptr: u64, count: usize, size: usize },
    Structs { ptr: u64, count: usize, info: u32 },
    Pointers { ptr: u64, count: usize },
    Arrays { ptr: u64, count: usize, infos: Vec<Entry> },
    Block { ptr: u64 },
}

/// What a pointer field of type `kind` at `at` points to, its pointer cleared;
/// `None` for fields that are no pointers.
fn pointer_target(kind: u8, bytes: &mut [u8], at: usize) -> R<Option<Target>> {
    Ok(match kind {
        ty::STRUCTURE_POINTER => Some(Target::Pointers { ptr: take_pointer(bytes, at)?, count: 0 }),
        ty::CHAR_POINTER => {
            let size = usize::from(u16_at(bytes, at + 8)?);
            Some(Target::Bytes { ptr: take_pointer(bytes, at)?, count: usize::from(size > 0), size })
        }
        ty::DATA_BLOCK_POINTER => Some(Target::Block { ptr: take_pointer(bytes, at)? }),
        _ => None,
    })
}

impl Meta {
    /// Everything the file holds, from the root on, without where it is
    /// stored: the bytes of each structure with its pointers cleared, then
    /// what they point to. Two files with the same content differ at most in
    /// the order and division of their blocks.
    pub fn content(&self) -> Result<Vec<u8>, MetaError> {
        let root = self.block(self.root_block).ok_or_else(|| MetaError::Invalid("no root block".into()))?;
        let mut out = root.name.to_le_bytes().to_vec();
        self.struct_content(&mut out, root.name, &root.data, 0).map_err(MetaError::Invalid)?;
        Ok(out)
    }

    /// Whether both files have the same data blocks, byte for byte.
    pub fn same_blocks(&self, other: &Meta) -> bool {
        self.root_block == other.root_block
            && self.blocks.len() == other.blocks.len()
            && self.blocks.iter().zip(&other.blocks).all(|(a, b)| a.name == b.name && a.data == b.data)
    }

    fn struct_content(&self, out: &mut Vec<u8>, name: u32, data: &[u8], depth: usize) -> R<()> {
        let info = self.structs.get(&name).ok_or_else(|| format!("structure {} not found", names::field(name)))?;
        let mut bytes = data.get(..info.size).ok_or("structure beyond its block")?.to_vec();
        let mut targets = Vec::new();
        self.targets(info, &mut bytes, 0, &mut targets, depth)?;
        out.extend_from_slice(&bytes);
        targets.into_iter().try_for_each(|t| self.target_content(out, t, depth + 1))
    }

    /// Clears the pointers of the structure at `base` of `bytes` and lists what they point to.
    fn targets(&self, info: &StructInfo, bytes: &mut [u8], base: usize, out: &mut Vec<Target>, depth: usize) -> R<()> {
        if depth > 64 {
            return Err("structures nested too deeply".into());
        }
        let mut infos: Vec<Entry> = Vec::new();
        for e in &info.entries {
            if e.name == ARRAYINFO {
                infos.push(*e);
                continue;
            }
            let field = Field { bytes: &mut *bytes, at: base + e.offset };
            self.field_targets(e, &infos, field, out, depth)?;
            infos.clear();
        }
        Ok(())
    }

    /// Clears the pointers of one field and lists what they point to.
    fn field_targets(&self, e: &Entry, infos: &[Entry], f: Field<'_>, out: &mut Vec<Target>, depth: usize) -> R<()> {
        let Field { bytes, at } = f;
        match e.kind {
            ty::STRUCTURE => {
                let inner = self.structs.get(&e.key).ok_or("structure not found")?;
                self.targets(inner, bytes, at, out, depth + 1)
            }
            ty::ARRAY => self.array_field(Field { bytes, at }, infos, out),
            // The marker for "no value" and zero say the same.
            ty::FLOAT_XYZ if vector_padding(bytes, at).is_none() => {
                bytes.get_mut(at + 12..at + 16).ok_or("vector beyond its structure")?.fill(0);
                Ok(())
            }
            kind => pointer_target(kind, bytes, at).map(|t| out.extend(t)),
        }
    }

    /// An array field: its pointer cleared, what it points to listed.
    fn array_field(&self, f: Field<'_>, infos: &[Entry], out: &mut Vec<Target>) -> R<()> {
        let Field { bytes, at } = f;
        let count = u16_at(bytes, at + 8)?;
        out.extend(self.array_target(take_pointer(bytes, at)?, count, infos)?);
        Ok(())
    }

    fn array_target(&self, ptr: u64, count: u16, infos: &[Entry]) -> R<Option<Target>> {
        let (item, inner) = split_infos(infos);
        let count = usize::from(count);
        if count == 0 {
            return Ok(None);
        }
        Ok(Some(match item.kind {
            ty::STRUCTURE => Target::Structs { ptr, count, info: item.key },
            ty::STRUCTURE_POINTER => Target::Pointers { ptr, count },
            ty::ARRAY => Target::Arrays { ptr, count, infos: inner.to_vec() },
            ty::INT_ENUM | ty::INT_FLAGS1 | ty::INT_FLAGS2 => Target::Bytes { ptr, count, size: 4 },
            kind => {
                let items = array_items(kind).ok_or_else(|| format!("unexpected array item type {kind:#04x}"))?;
                Target::Bytes { ptr, count, size: items.size }
            }
        }))
    }

    fn target_content(&self, out: &mut Vec<u8>, target: Target, depth: usize) -> R<()> {
        match target {
            Target::Bytes { ptr, count, size } => self.array(ptr, count, size).map(|b| out.extend(b)),
            Target::Structs { ptr, count, info } => self.structs_content(out, (ptr, count), info, depth),
            // No count: the pointer itself, not an array of them.
            Target::Pointers { ptr, count: 0 } => self.pointed_content(out, ptr, depth),
            Target::Pointers { ptr, count } => self.pointers_content(out, (ptr, count), depth),
            Target::Arrays { ptr, count, infos } => self.arrays_content(out, (ptr, count), &infos, depth),
            Target::Block { ptr } => {
                out.extend(self.block(self.unpack(ptr).0).map_or(&[][..], |b| &b.data));
                Ok(())
            }
        }
    }

    /// An array of `count` pointers to structures at `ptr`.
    fn pointers_content(&self, out: &mut Vec<u8>, (ptr, count): (u64, usize), depth: usize) -> R<()> {
        for p in self.array(ptr, count, 8)?.as_chunks::<8>().0 {
            self.pointed_content(out, u64::from_le_bytes(*p), depth)?;
        }
        Ok(())
    }

    /// An array of `count` structures of type `info` at `ptr`.
    fn structs_content(&self, out: &mut Vec<u8>, (ptr, count): (u64, usize), info: u32, depth: usize) -> R<()> {
        let size = self.structs.get(&info).ok_or("array item structure not found")?.size;
        for item in self.array(ptr, count, size)?.chunks_exact(size.max(1)) {
            self.struct_content(out, info, item, depth)?;
        }
        Ok(())
    }

    /// An array of `count` arrays at `ptr`, each of items as `infos` describe them.
    fn arrays_content(&self, out: &mut Vec<u8>, (ptr, count): (u64, usize), infos: &[Entry], depth: usize) -> R<()> {
        let mut items = self.array(ptr, count, 16)?;
        for item in items.as_chunks_mut::<16>().0 {
            let count = u16_at(item, 8)?;
            let target = self.array_target(take_pointer(item, 0)?, count, infos)?;
            out.extend_from_slice(item);
            target.map_or(Ok(()), |t| self.target_content(out, t, depth + 1))?;
        }
        Ok(())
    }

    /// The structure a pointer leads to, its type in front.
    fn pointed_content(&self, out: &mut Vec<u8>, ptr: u64, depth: usize) -> R<()> {
        let (id, off) = self.unpack(ptr);
        let Some(block) = self.block(id).filter(|_| ptr != 0) else {
            out.extend_from_slice(&[0; 4]);
            return Ok(());
        };
        out.extend_from_slice(&block.name.to_le_bytes());
        self.struct_content(out, block.name, block.data.get(off..).ok_or("pointer beyond its block")?, depth)
    }
}

/// A field of a structure's bytes.
struct Field<'b> {
    bytes: &'b mut [u8],
    at: usize,
}
