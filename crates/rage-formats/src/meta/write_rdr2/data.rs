//! Building the data blocks from XML.

use std::collections::{HashMap, HashSet};

use rage_core::hash::joaat;
use roxmltree::Node;

use super::super::pso::write::{attr, element_children, float, int, text, tokens, value};
use super::super::xml_values::{floats, number, split_numbers};
use super::content::Padding;
use super::*;

/// Pointers have 20 bits for the offset and 12 for the block.
const MAX_BLOCK: usize = 1 << 20;
const MAX_BLOCKS: usize = 0xFFF;
const CHARS: u32 = ty::SBYTE as u32;
const POINTERS: u32 = ty::STRUCTURE_POINTER as u32;
const MAX_DEPTH: usize = 64;

/// A place in a block: the block and the offset in it.
#[derive(Clone, Copy)]
struct Place {
    block: usize,
    at: usize,
}

impl Place {
    fn plus(self, bytes: usize) -> Self {
        Self { at: self.at + bytes, ..self }
    }
}

/// A pointer to write once the blocks have their final numbers.
struct Fix {
    from: Place,
    to: Place,
}

/// A field or item to fill: where, the array infos before it, the structure it
/// belongs to (a map finds its types there), and how deep it is nested.
#[derive(Clone, Copy)]
struct Field<'a> {
    at: Place,
    infos: &'a [Entry],
    owner: &'a StructInfo,
    depth: usize,
}

pub(super) struct Data<'a> {
    meta: &'a Meta,
    blocks: Vec<Block>,
    /// The block of each type that still takes items.
    open: HashMap<u32, usize>,
    /// Types whose arrays have a block each.
    separate: HashSet<u32>,
    fixes: Vec<Fix>,
    padding: &'a Padding,
    /// The hash of `id`, the field with an object's id.
    id_field: u32,
    ids: Vec<u64>,
}

impl<'a> Data<'a> {
    /// The blocks for a root structure of type `hash` with the fields of `root`.
    pub(super) fn build(meta: &'a Meta, padding: &'a Padding, hash: u32, root: Node<'_, '_>) -> R<Built> {
        let mut data = Self {
            meta,
            blocks: Vec::new(),
            open: HashMap::new(),
            separate: separate_types(meta),
            fixes: Vec::new(),
            padding,
            id_field: joaat("id"),
            ids: Vec::new(),
        };
        let at = data.alloc(hash, data.info(hash)?.size)?;
        data.structure(at, hash, root, 0)?;
        data.finish(at.block)
    }

    fn info(&self, hash: u32) -> R<&'a StructInfo> {
        self.meta.structs.get(&hash).ok_or_else(|| not_described(&names::field(hash)))
    }

    /// `size` zero bytes in a block of type `name`.
    fn alloc(&mut self, name: u32, size: usize) -> R<Place> {
        if size > MAX_BLOCK {
            return Err(format!("{size} bytes are more than the {MAX_BLOCK} a block holds"));
        }
        let open = self
            .open
            .get(&name)
            .copied()
            .filter(|b| !self.separate.contains(&name) && self.blocks[*b].data.len() + size <= MAX_BLOCK);
        let block = open.unwrap_or_else(|| {
            self.blocks.push(Block { name, data: Vec::new() });
            self.open.insert(name, self.blocks.len() - 1);
            self.blocks.len() - 1
        });
        let data = &mut self.blocks[block].data;
        let at = data.len();
        data.resize(at + size, 0);
        Ok(Place { block, at })
    }

    fn put(&mut self, at: Place, bytes: &[u8]) -> R<()> {
        let room = self.blocks[at.block].data.get_mut(at.at..at.at + bytes.len());
        room.ok_or("a field lies beyond its structure")?.copy_from_slice(bytes);
        Ok(())
    }

    /// A structure of type `hash`, its fields from the children of `node`.
    fn structure(&mut self, at: Place, hash: u32, node: Node<'_, '_>, depth: usize) -> R<()> {
        if depth > MAX_DEPTH {
            return Err("structures nested too deeply".into());
        }
        let info = self.info(hash)?;
        let mut fields = fields_of(node, hash)?;
        let mut start = 0;
        for (i, entry) in info.entries.iter().enumerate() {
            if entry.name == ARRAYINFO {
                continue;
            }
            let name = names::field(entry.name);
            if let Some(child) = fields.remove(name.as_str()) {
                let field = Field { at: at.plus(entry.offset), infos: &info.entries[start..i], owner: info, depth };
                self.entry(field, entry, child).map_err(|e| format!("{name}: {e}"))?;
            }
            start = i + 1;
        }
        match fields.keys().min() {
            Some(n) => Err(format!("{} has no field {n}", names::field(hash))),
            None => Ok(()),
        }
    }

    fn entry(&mut self, f: Field<'_>, e: &Entry, node: Node<'_, '_>) -> R<()> {
        match e.kind {
            ty::ARRAY => self.array(f, node),
            ty::MAP => self.map(f, e, node),
            ty::ARRAY_OF_BYTES => self.inline_array(f, e, node),
            ty::ARRAY_OF_CHARS => {
                let s = text(node);
                // The game's strings always end in a zero inside the field
                // (measured: none of them fills it).
                if s.len() >= e.key as usize {
                    let most = (e.key as usize).saturating_sub(1);
                    return Err(format!("\"{s}\" is longer than the {most} characters the field holds"));
                }
                self.put(f.at, s.as_bytes())
            }
            ty::FIXED_ARRAY => self.fixed_array(f, e, node),
            ty::DATA_BLOCK_POINTER => self.data_block(f, e, node),
            ty::CHAR_POINTER => self.string(f.at, &text(node)),
            ty::STRUCTURE => self.structure(f.at, e.key, node, f.depth + 1),
            ty::STRUCTURE_POINTER => self.pointed_structure(f.at, node, f.depth),
            ty::INT_ENUM => {
                let v = self.enum_value(e, text(node).trim())?;
                self.put(f.at, &v.to_le_bytes())
            }
            ty::INT_FLAGS1 | ty::INT_FLAGS2 | ty::SHORT_FLAGS => {
                let bytes = self.flag_bytes(e, &text(node))?;
                self.put(f.at, &bytes)
            }
            ty::HASH => self.put(f.at, &names::parse_value(text(node).trim()).to_le_bytes()),
            ty::MATRIX => self.put(f.at, &floats(&tokens(node), 16)?),
            kind => {
                let bytes = match vector_len(kind) {
                    Some(n) => {
                        let mut bytes = vector_bytes(node, n)?;
                        if matches!(kind, ty::FLOAT_XYZ | ty::VEC3_PADDED) && self.padding.repeats(e) {
                            bytes.extend_from_within(..4);
                        }
                        if kind == ty::FLOAT_XYZW && f32_at(&bytes, 12)?.is_nan() {
                            let xyz = bytes[..12].try_into().map_err(|_| "a vector of another size")?;
                            bytes[12..].copy_from_slice(&self.padding.nan(e, xyz).to_le_bytes());
                        }
                        bytes
                    }
                    None => number(kind, value(node)?)?,
                };
                if e.name == self.id_field && kind == ty::ULONG {
                    self.ids.extend(bytes.as_slice().u64_at(0));
                }
                self.put(f.at, &bytes)
            }
        }
    }

    /// An array kept in the structure itself, always with all its items.
    fn inline_array(&mut self, f: Field<'_>, e: &Entry, node: Node<'_, '_>) -> R<()> {
        let item = split_infos(f.infos).0;
        if item.kind != ty::STRUCTURE {
            return self.put(f.at, &inline_bytes(item.kind, e.key as usize, node)?);
        }
        let (size, count) = (self.info(item.key)?.size, (e.key & 0xFFFF) as usize);
        let items: Vec<_> = element_children(node).collect();
        if items.len() != count {
            return Err(wrong_count(items.len(), count));
        }
        for (i, child) in items.into_iter().enumerate() {
            self.structure(f.at.plus(i * size), item.key, child, f.depth + 1)?;
        }
        Ok(())
    }

    /// An array of up to as many items as the entry's key says, then the count
    /// in use; without an info of its items 32 bytes ([`super::super::fixed_array`]).
    fn fixed_array(&mut self, f: Field<'_>, e: &Entry, node: Node<'_, '_>) -> R<()> {
        let len = e.key as usize;
        let info = f.infos.last().filter(|_| len > 0);
        let Some((kind, layout)) = info.and_then(|i| Some((i.kind, array_items(i.kind)?))) else {
            return self.put(f.at, &inline_bytes(ty::FIXED_ARRAY, 32, node)?);
        };
        let items = item_texts(&layout, node);
        if items.len() > len {
            return Err(wrong_count(items.len(), len));
        }
        for (i, s) in items.iter().enumerate() {
            self.put(f.at.plus(i * layout.size), &array_item(kind, s)?)?;
        }
        self.put(f.at.plus(len * layout.size), &(items.len() as u32).to_le_bytes())
    }

    /// Bytes in a block of their own; the entry's key is the index of the
    /// field with their number, which comes before.
    fn data_block(&mut self, f: Field<'_>, e: &Entry, node: Node<'_, '_>) -> R<()> {
        let digits = tokens(node).concat();
        let data = inline_bytes(ty::DATA_BLOCK_POINTER, digits.len() / 2, node)?;
        if let Some(size) = f.owner.entries.get(e.key as usize).filter(|s| s.kind == ty::UINT && s.offset < e.offset) {
            let at = f.at.at.checked_sub(e.offset).ok_or("a data block outside a structure")? + size.offset;
            let told = u32_at(&self.blocks[f.at.block].data, at)? as usize;
            if told != data.len() {
                return Err(format!("{} says {told} bytes, there are {}", names::field(size.name), data.len()));
            }
        }
        if data.is_empty() {
            return Ok(());
        }
        let name = f.infos.last().map_or(ty::UBYTE, |i| i.kind);
        self.blocks.push(Block { name: u32::from(name), data });
        self.fixes.push(Fix { from: f.at, to: Place { block: self.blocks.len() - 1, at: 0 } });
        Ok(())
    }

    /// The bytes of a flags field: the names of the bits, or numbers.
    fn flag_bytes(&self, e: &Entry, s: &str) -> R<Vec<u8>> {
        let mut bytes = vec![0; self.meta.flags_size(e)];
        let values = self.meta.enums.get(&e.key).map(Vec::as_slice).unwrap_or_default();
        for t in s.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            let too_large = || format!("{t} does not fit the field");
            if let Some((_, bit)) = values.iter().find(|(n, _)| names::field(*n) == t) {
                let bit = usize::try_from(*bit).map_err(|_| too_large())?;
                *bytes.get_mut(bit / 8).ok_or_else(too_large)? |= 1 << (bit % 8);
                continue;
            }
            for (i, b) in self.enum_value(e, t)?.to_le_bytes().into_iter().enumerate().filter(|(_, b)| *b != 0) {
                *bytes.get_mut(i).ok_or_else(too_large)? |= b;
            }
        }
        Ok(bytes)
    }

    /// The value behind the names the reader writes for an enum or flags of 32 bits.
    fn enum_value(&self, e: &Entry, s: &str) -> R<u32> {
        let values = self.meta.enums.get(&e.key).map(Vec::as_slice).unwrap_or_default();
        let named = |name: &str| values.iter().find(|(n, _)| names::field(*n) == name).map(|(_, v)| *v);
        let plain = |s: &str| -> R<u32> {
            let v = int(s).map_err(|_| format!("\"{s}\" is not a value of {}", names::field(e.key)))?;
            i32::try_from(v).map(|v| v as u32).or_else(|_| u32::try_from(v)).map_err(|_| format!("{s} is too large"))
        };
        if e.kind == ty::INT_ENUM {
            return named(s).map_or_else(|| plain(s), |v| Ok(v as u32));
        }
        // Flags: the names of the bits, or a number.
        s.split(',').map(str::trim).filter(|t| !t.is_empty()).try_fold(0, |all, t| match named(t) {
            Some(bit) if (0..32).contains(&bit) => Ok(all | 1 << bit),
            _ => Ok(all | plain(t)?),
        })
    }

    /// A string: pointer, length, and size with the terminator.
    fn string(&mut self, at: Place, s: &str) -> R<()> {
        if s.is_empty() {
            return Ok(());
        }
        let len = u16::try_from(s.len()).ok().filter(|n| *n < u16::MAX).ok_or("the string is too long")?;
        let to = self.alloc(CHARS, s.len() + 1)?;
        self.put(to, s.as_bytes())?;
        self.fixes.push(Fix { from: at, to });
        self.put(at.plus(8), &len.to_le_bytes())?;
        self.put(at.plus(10), &(len + 1).to_le_bytes())
    }

    /// A structure in a place of its own, with the pointer to it at `at`;
    /// without a `type` there is none.
    fn pointed_structure(&mut self, at: Place, node: Node<'_, '_>, depth: usize) -> R<()> {
        let Some(name) = node.attribute("type") else {
            return match element_children(node).next() {
                Some(_) => Err(format!("<{}> has no type", node.tag_name().name())),
                None => Ok(()),
            };
        };
        let known = |h: &u32| names::field(*h) == name;
        let hash = Some(names::parse(name)).filter(|h| self.meta.structs.contains_key(h));
        let hash = hash.or_else(|| self.meta.structs.keys().copied().find(known)).ok_or_else(|| not_described(name))?;
        let to = self.alloc(hash, self.info(hash)?.size)?;
        self.fixes.push(Fix { from: at, to });
        self.structure(to, hash, node, depth + 1)
    }

    /// An array: its items in a block of their type, and at the field the
    /// pointer, the count and the capacity.
    fn array(&mut self, f: Field<'_>, node: Node<'_, '_>) -> R<()> {
        let (item, inner) = split_infos(f.infos);
        let kind = u32::from(item.kind);
        let children: Vec<_> = element_children(node).collect();
        match item.kind {
            ty::STRUCTURE => {
                // (The type of an empty array need not be described.)
                let size = if children.is_empty() { 0 } else { self.info(item.key)?.size };
                let to = self.items(f.at, item.key, size, children.len())?;
                self.each(children, |data, i, child| data.structure(to.plus(i * size), item.key, child, f.depth + 1))
            }
            ty::STRUCTURE_POINTER => {
                let to = self.items(f.at, POINTERS, 8, children.len())?;
                self.each(children, |data, i, child| data.pointed_structure(to.plus(i * 8), child, f.depth))
            }
            ty::ARRAY => {
                if f.depth > MAX_DEPTH {
                    return Err("arrays nested too deeply".into());
                }
                let to = self.items(f.at, kind, 16, children.len())?;
                self.each(children, |data, i, child| {
                    data.array(Field { at: to.plus(i * 16), infos: inner, depth: f.depth + 1, ..f }, child)
                })
            }
            ty::INT_ENUM | ty::INT_FLAGS1 | ty::INT_FLAGS2 => {
                let to = self.items(f.at, kind, 4, children.len())?;
                self.each(children, |data, i, child| {
                    let v = data.enum_value(&item, text(child).trim())?;
                    data.put(to.plus(i * 4), &v.to_le_bytes())
                })
            }
            _ => self.numbers(f.at, item.kind, node),
        }
    }

    /// An array of numbers, hashes or vectors.
    fn numbers(&mut self, at: Place, kind: u8, node: Node<'_, '_>) -> R<()> {
        let layout = array_items(kind).ok_or_else(|| format!("unexpected array item type {kind:#04x}"))?;
        let items = item_texts(&layout, node);
        let to = self.items(at, u32::from(kind), layout.size, items.len())?;
        for (i, s) in items.iter().enumerate() {
            self.put(to.plus(i * layout.size), &array_item(kind, s)?)?;
        }
        Ok(())
    }

    fn each<'n, 'i>(
        &mut self,
        items: Vec<Node<'n, 'i>>,
        mut f: impl FnMut(&mut Self, usize, Node<'n, 'i>) -> R<()>,
    ) -> R<()> {
        items.into_iter().enumerate().try_for_each(|(i, n)| f(self, i, n).map_err(|e| format!("item {i}: {e}")))
    }

    /// Room for the items of the array at `at`.
    fn items(&mut self, at: Place, block_name: u32, size: usize, count: usize) -> R<Place> {
        if count == 0 {
            return Ok(at);
        }
        let n =
            u16::try_from(count).map_err(|_| format!("{count} items are more than the {} of an array", u16::MAX))?;
        let to = self.alloc(block_name, count * size)?;
        self.fixes.push(Fix { from: at, to });
        self.put(at.plus(8), &n.to_le_bytes())?;
        self.put(at.plus(10), &n.to_le_bytes())?;
        Ok(to)
    }

    /// A map: `1`, then pointer, count and capacity of its pairs.
    fn map(&mut self, f: Field<'_>, e: &Entry, node: Node<'_, '_>) -> R<()> {
        self.put(f.at, &[1])?;
        let pairs: Vec<_> = element_children(node).collect();
        if pairs.is_empty() {
            return Ok(());
        }
        let (key, value) = map_entry_indices(e.key, false);
        let key = f.owner.entries.get(key).ok_or("map key type not found")?.kind;
        let index = value;
        let value = *f.owner.entries.get(index).ok_or("map value type not found")?;
        let info = index.checked_sub(1).and_then(|i| f.owner.entries.get(i)).copied().unwrap_or_default();
        // Key and value start at multiples of 8.
        let stride = (8 + self.meta.map_value_size(&value)).next_multiple_of(8);
        let n = u16::try_from(pairs.len()).map_err(|_| format!("{} pairs are more than a map holds", pairs.len()))?;
        let to = self.alloc(MAP_BLOCK, pairs.len() * stride)?;
        self.fixes.push(Fix { from: f.at.plus(8), to });
        self.put(f.at.plus(16), &n.to_le_bytes())?;
        self.put(f.at.plus(18), &n.to_le_bytes())?;
        self.each(pairs, |data, i, pair| {
            let at = to.plus(i * stride);
            let text = attr(pair, "key")?;
            let bits = match key {
                ty::HASH | ty::UINT | ty::INT_ENUM => names::parse_value(text.trim()),
                _ => u32::try_from(int(text)?).map_err(|_| format!("the key {text} is too large"))?,
            };
            data.put(at, &bits.to_le_bytes())?;
            let item = element_children(pair).find(|c| c.tag_name().name() == "Value").ok_or("it has no Value")?;
            let field = Field { at: at.plus(8), infos: std::slice::from_ref(&info), depth: f.depth + 1, ..f };
            data.entry(field, &value, item)
        })
    }

    /// Puts the blocks in the original's order and writes the pointers between them.
    fn finish(mut self, root: usize) -> R<Built> {
        let rank = |name: u32| self.meta.blocks.iter().position(|b| b.name == name).unwrap_or(usize::MAX);
        let mut order: Vec<usize> = (0..self.blocks.len()).collect();
        order.sort_by_cached_key(|&i| (rank(self.blocks[i].name), self.blocks[i].name, i));
        if order.len() > MAX_BLOCKS {
            return Err(format!("{} blocks are more than the {MAX_BLOCKS} a file holds", order.len()));
        }
        let mut number = vec![0; order.len()];
        for (n, &i) in order.iter().enumerate() {
            number[i] = n + 1;
        }
        for Fix { from, to } in std::mem::take(&mut self.fixes) {
            let pointer = number[to.block] as u64 | (to.at as u64) << self.meta.offset_shift;
            self.put(from, &pointer.to_le_bytes())?;
        }
        let mut blocks: Vec<Option<Block>> = self.blocks.into_iter().map(Some).collect();
        let blocks = order.iter().filter_map(|&i| blocks[i].take()).collect();
        Ok(Built { root_block: number[root], blocks, ids: self.ids })
    }
}

/// The types the original has in several blocks although two of them would
/// fit into one.
fn separate_types(meta: &Meta) -> HashSet<u32> {
    let fits = |pair: &[Block]| pair[0].name == pair[1].name && pair[0].data.len() + pair[1].data.len() <= MAX_BLOCK;
    meta.blocks.windows(2).filter(|pair| fits(pair)).map(|pair| pair[0].name).collect()
}

fn not_described(name: &str) -> String {
    format!("the structure {name} is not described in the original file, so it cannot be written")
}

fn wrong_count(n: usize, len: usize) -> String {
    format!("{n} items where the structure holds {len}")
}

/// The children of a structure's element by name, each at most once.
fn fields_of<'a, 'i>(node: Node<'a, 'i>, hash: u32) -> R<HashMap<&'a str, Node<'a, 'i>>> {
    let mut fields = HashMap::new();
    for child in element_children(node) {
        let name = child.tag_name().name();
        if name == "error" {
            return Err(format!("the XML holds an error from reading the original: {}", text(child)));
        }
        if fields.insert(name, child).is_some() {
            return Err(format!("{} has the field {name} twice", names::field(hash)));
        }
    }
    Ok(fields)
}

/// A vector's `x`, `y`, … attributes.
fn vector_bytes(node: Node<'_, '_>, n: usize) -> R<Vec<u8>> {
    let values: Vec<f32> = ["x", "y", "z", "w"][..n].iter().map(|a| float(attr(node, a)?)).collect::<R<_>>()?;
    Ok(values.iter().flat_map(|v| v.to_le_bytes()).collect())
}

/// The items of an array as [`super::super::write_items`] writes them.
fn item_texts(layout: &ArrayItems, node: Node<'_, '_>) -> Vec<String> {
    match layout.columns {
        Some(_) => tokens(node),
        None => element_children(node).map(text).collect(),
    }
}

/// The bytes of one item of a number array, from the text the reader writes.
fn array_item(kind: u8, s: &str) -> R<Vec<u8>> {
    match kind {
        ty::FLOAT_XYZ | ty::FLOAT_XYZW => floats(&split_numbers(s), 4),
        ty::VEC3_PADDED => floats(&split_numbers(s), 3),
        ty::HASH => Ok(names::parse_value(s.trim()).to_le_bytes().to_vec()),
        _ => number(kind, s),
    }
}

/// The bytes of an array kept in the structure, `len` items as [`super::inline_array`] writes them.
fn inline_bytes(kind: u8, len: usize, node: Node<'_, '_>) -> R<Vec<u8>> {
    let items = tokens(node);
    if let Some(n) = vector_len(kind) {
        // (Vectors take 16 bytes; a padded one shows three of its four numbers.)
        let shown = if kind == ty::VEC3_PADDED { n } else { 4 };
        if items.len() != len * shown {
            return Err(wrong_count(items.len() / shown, len));
        }
        let rows: Vec<Vec<u8>> = items.chunks(shown).map(|row| floats(row, shown)).collect::<R<_>>()?;
        return Ok(rows
            .into_iter()
            .flat_map(|mut row| {
                row.resize(16, 0);
                row
            })
            .collect());
    }
    if matches!(
        kind,
        ty::SBYTE | ty::UBYTE | ty::SSHORT | ty::USHORT | ty::SINT | ty::UINT | ty::FLOAT | ty::ULONG | ty::ULONG2
    ) {
        if items.len() != len {
            return Err(wrong_count(items.len(), len));
        }
        return Ok(items.iter().map(|t| number(kind, t)).collect::<R<Vec<_>>>()?.concat());
    }
    let digits = items.concat();
    if digits.len() != len * 2 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("not {len} bytes in hexadecimal"));
    }
    (0..len).map(|i| u8::from_str_radix(&digits[i * 2..i * 2 + 2], 16).map_err(|e| e.to_string())).collect()
}
