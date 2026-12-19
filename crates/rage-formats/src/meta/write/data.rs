//! The data blocks built from the XML, the way the game's own files have them.

use super::values::{array_item, hex, inline_bytes, number, vector_field};
use super::*;

/// A pointer to fill in once the blocks have their numbers.
struct Fix {
    block: usize,
    at: usize,
    target: (usize, usize),
}

pub(super) struct Data<'a> {
    meta: &'a Meta,
    blocks: Vec<Block>,
    /// The block of each type that still takes items.
    open: HashMap<u32, usize>,
    fixes: Vec<Fix>,
    /// Types whose arrays start a block of their own.
    separate: HashSet<u32>,
    /// Blocks pointed to as a whole: no array goes on in them.
    data_blocks: HashSet<usize>,
    /// The blocks of each array over more than one, in the order the reader goes through them.
    spans: Vec<Vec<usize>>,
}

/// The items of an array: the type of its blocks, and how many of which size.
#[derive(Clone, Copy)]
pub(super) struct Items {
    pub block_name: u32,
    pub size: usize,
    pub count: usize,
}

/// The fields of a structure in the XML, by the hash of their names.
fn fields_of<'n, 'i>(hash: u32, node: Node<'n, 'i>) -> R<HashMap<u32, Node<'n, 'i>>> {
    let mut fields = HashMap::new();
    for child in element_children(node) {
        let name = child.tag_name().name();
        if name == "error" {
            return Err(format!("the XML holds an error from reading the original: {}", text(child)));
        }
        if fields.insert(names::parse(name), child).is_some() {
            return Err(format!("{} has the field {name} twice", names::field(hash)));
        }
    }
    Ok(fields)
}

/// Characters kept in the structure, at most `len`.
fn chars(len: usize, s: &str) -> R<Vec<u8>> {
    if s.len() > len {
        return Err(format!("\"{s}\" is longer than the {len} bytes the field holds"));
    }
    Ok(s.as_bytes().to_vec())
}

impl<'a> Data<'a> {
    pub(super) fn new(meta: &'a Meta, separate: HashSet<u32>) -> Self {
        let (data_blocks, spans) = (HashSet::new(), Vec::new());
        Self { meta, blocks: Vec::new(), open: HashMap::new(), fixes: Vec::new(), separate, data_blocks, spans }
    }

    fn info(&self, hash: u32) -> R<&'a StructInfo> {
        self.meta.structs.get(&hash).ok_or_else(|| {
            format!(
                "the structure {} is not described in the original file, so it cannot be written",
                names::field(hash)
            )
        })
    }

    fn named(&self, name: &str) -> R<u32> {
        Some(names::parse(name)).filter(|h| self.meta.structs.contains_key(h)).ok_or_else(|| {
            format!("the structure \"{name}\" is not described in the original file, so it cannot be written")
        })
    }

    /// A new, empty block for items of type `name`.
    fn new_block(&mut self, name: u32) -> usize {
        self.blocks.push(Block { name, data: Vec::new() });
        self.open.insert(name, self.blocks.len() - 1);
        self.blocks.len() - 1
    }

    /// Room for items that follow each other: where each one is.
    pub(super) fn alloc(&mut self, items: Items) -> R<Vec<(usize, usize)>> {
        let Items { block_name, size, count } = items;
        if size == 0 || size > MAX_BLOCK {
            return Err(format!("an item of {size} bytes does not fit a block"));
        }
        let mut block = match self.open.get(&block_name) {
            Some(b) if !self.separate.contains(&block_name) => *b,
            _ => self.new_block(block_name),
        };
        let mut places = Vec::with_capacity(count);
        for _ in 0..count {
            if self.blocks[block].data.len() + size > MAX_BLOCK {
                block = self.new_block(block_name);
            }
            let data = &mut self.blocks[block].data;
            places.push((block, data.len()));
            data.resize(data.len() + size, 0);
        }
        Ok(places)
    }

    fn put(&mut self, (block, at): (usize, usize), bytes: &[u8]) -> R<()> {
        let dst = self.blocks[block].data.get_mut(at..at + bytes.len()).ok_or("a field lies beyond its structure")?;
        dst.copy_from_slice(bytes);
        Ok(())
    }

    /// A structure of type `hash` at `at`, its fields from the children of `node`.
    pub(super) fn structure(&mut self, at: (usize, usize), hash: u32, node: Node<'_, '_>, depth: usize) -> R<()> {
        if depth > 64 {
            return Err("structures nested too deeply".into());
        }
        let info = self.info(hash)?;
        let mut fields = fields_of(hash, node)?;
        let mut infos: Vec<Entry> = Vec::new();
        for entry in &info.entries {
            if entry.name == ARRAYINFO {
                infos.push(*entry);
                continue;
            }
            if let Some(child) = fields.remove(&entry.name) {
                self.entry((at.0, at.1 + entry.offset), entry, &infos, child, depth)
                    .map_err(|e| format!("{}: {e}", names::field(entry.name)))?;
            }
            infos.clear();
        }
        match fields.values().map(|n| n.tag_name().name()).min() {
            Some(n) => Err(format!("{} has no field {n}", names::field(hash))),
            None => Ok(()),
        }
    }

    fn entry(&mut self, at: (usize, usize), e: &Entry, infos: &[Entry], node: Node<'_, '_>, depth: usize) -> R<()> {
        match e.kind {
            ty::ARRAY => self.array(at, infos, node, depth),
            ty::STRUCTURE => self.structure(at, e.key, node, depth + 1),
            ty::CHAR_POINTER | ty::DATA_BLOCK_POINTER | ty::STRUCTURE_POINTER => {
                self.pointer_field(at, e.kind, node, depth)
            }
            _ => self.inline_value(e, infos, node).and_then(|bytes| self.put(at, &bytes)),
        }
    }

    /// A field that points to what the XML gives.
    fn pointer_field(&mut self, at: (usize, usize), kind: u8, node: Node<'_, '_>, depth: usize) -> R<()> {
        match kind {
            ty::CHAR_POINTER => self.string(at, &text(node)),
            ty::DATA_BLOCK_POINTER => self.data_block(at, node),
            _ => self.pointed_structure(at, node, depth),
        }
    }

    /// The bytes of a field kept in the structure: characters, bytes, a hash,
    /// enum, flags, vector or number.
    fn inline_value(&self, e: &Entry, infos: &[Entry], node: Node<'_, '_>) -> R<Vec<u8>> {
        match e.kind {
            ty::ARRAY_OF_BYTES => inline_bytes(split_infos(infos).0.kind, e.key as usize, node),
            ty::ARRAY_OF_CHARS => chars(e.key as usize, &text(node)),
            ty::HASH => Ok(names::parse_value(text(node).trim()).to_le_bytes().to_vec()),
            ty::INT_ENUM | ty::INT_FLAGS1 | ty::INT_FLAGS2 | ty::SHORT_FLAGS => self.enum_bytes(e, node),
            ty::FLOAT_XYZ | ty::FLOAT_XYZW => vector_field(e.kind, node),
            kind => value(node).and_then(|v| number(kind, v)),
        }
    }

    /// An enum or flags in 32 bits, short flags in 16.
    fn enum_bytes(&self, e: &Entry, node: Node<'_, '_>) -> R<Vec<u8>> {
        let v = self.enum_value(e, &text(node))?;
        if e.kind != ty::SHORT_FLAGS {
            return Ok(v.to_le_bytes().to_vec());
        }
        u16::try_from(v).map(|v| v.to_le_bytes().to_vec()).map_err(|_| format!("{v} does not fit the field"))
    }

    /// The value behind the names the reader writes for an enum or flags.
    fn enum_value(&self, e: &Entry, s: &str) -> R<u32> {
        let s = s.trim();
        let values = self.meta.enums.get(&e.key).map(Vec::as_slice).unwrap_or_default();
        let named = |name: &str| values.iter().find(|(n, _)| *n == names::parse(name)).map(|(_, v)| *v);
        let plain = |s: &str| -> R<u32> {
            let v = int(s).map_err(|_| format!("\"{s}\" is not a value of {}", names::field(e.key)))?;
            i32::try_from(v).map(|v| v as u32).or_else(|_| u32::try_from(v)).map_err(|_| format!("{s} is too large"))
        };
        if s.is_empty() && e.kind != ty::INT_ENUM {
            return Ok(0);
        }
        // Flags are the names of their bits; without names, the number.
        if e.kind == ty::INT_ENUM || values.is_empty() {
            return named(s).map_or_else(|| plain(s), |v| Ok(v as u32));
        }
        s.split(',').map(str::trim).filter(|t| !t.is_empty()).try_fold(0, |all, t| match named(t) {
            Some(bit) if (0..32).contains(&bit) => Ok(all | 1 << bit),
            _ => Err(format!("\"{t}\" is not a flag of {}", names::field(e.key))),
        })
    }

    fn string(&mut self, at: (usize, usize), s: &str) -> R<()> {
        if s.is_empty() {
            return Ok(());
        }
        let len = u16::try_from(s.len()).map_err(|_| "the string is too long".to_owned())?;
        let place = self.alloc(Items { block_name: CHARS, size: s.len() + 1, count: 1 })?[0];
        self.put(place, s.as_bytes())?;
        self.fixes.push(Fix { block: at.0, at: at.1, target: place });
        self.put((at.0, at.1 + 8), &len.to_le_bytes())?;
        self.put((at.0, at.1 + 10), &(len + 1).to_le_bytes())
    }

    /// A pointer to a block of its own, given in hex.
    fn data_block(&mut self, at: (usize, usize), node: Node<'_, '_>) -> R<()> {
        let data = hex(&text(node))?;
        if data.is_empty() {
            return Ok(());
        }
        self.blocks.push(Block { name: u32::from(ty::UBYTE), data });
        self.data_blocks.insert(self.blocks.len() - 1);
        self.fixes.push(Fix { block: at.0, at: at.1, target: (self.blocks.len() - 1, 0) });
        Ok(())
    }

    /// A structure in a place of its own, with the pointer to it at `at`; no `type`: no structure.
    fn pointed_structure(&mut self, at: (usize, usize), node: Node<'_, '_>, depth: usize) -> R<()> {
        let Some(type_name) = node.attribute("type") else {
            return match element_children(node).next() {
                Some(_) => Err("its type attribute is missing".into()),
                None => Ok(()),
            };
        };
        let hash = self.named(type_name)?;
        let place = self.alloc(Items { block_name: hash, size: self.info(hash)?.size, count: 1 })?[0];
        self.fixes.push(Fix { block: at.0, at: at.1, target: place });
        self.structure(place, hash, node, depth + 1)
    }

    /// An array: its items in blocks of their type, and pointer, count and capacity at `at`.
    fn array(&mut self, at: (usize, usize), infos: &[Entry], node: Node<'_, '_>, depth: usize) -> R<()> {
        let (item, inner) = split_infos(infos);
        let children: Vec<_> = element_children(node).collect();
        match item.kind {
            ty::STRUCTURE => self.structures(at, item.key, children, depth),
            ty::STRUCTURE_POINTER => self.pointers(at, children, depth),
            ty::ARRAY => self.arrays(at, inner, children, depth),
            ty::INT_ENUM | ty::INT_FLAGS1 | ty::INT_FLAGS2 => self.enums(at, &item, children),
            kind => self.numbers(at, kind, node, children),
        }
    }

    /// An array of structures of type `hash`.
    fn structures(&mut self, at: (usize, usize), hash: u32, children: Vec<Node<'_, '_>>, depth: usize) -> R<()> {
        if children.is_empty() {
            return Ok(());
        }
        let items = Items { block_name: hash, size: self.info(hash)?.size, count: children.len() };
        let places = self.array_places(at, items)?;
        places.into_iter().zip(children).try_for_each(|(p, child)| self.structure(p, hash, child, depth + 1))
    }

    /// An array of pointers to structures.
    fn pointers(&mut self, at: (usize, usize), children: Vec<Node<'_, '_>>, depth: usize) -> R<()> {
        let places = self.array_places(at, Items { block_name: POINTERS, size: 8, count: children.len() })?;
        places.into_iter().zip(children).try_for_each(|(p, child)| self.pointed_structure(p, child, depth))
    }

    /// An array of arrays, each of items as `inner` describes them.
    fn arrays(&mut self, at: (usize, usize), inner: &[Entry], children: Vec<Node<'_, '_>>, depth: usize) -> R<()> {
        let items = Items { block_name: u32::from(ty::ARRAY), size: 16, count: children.len() };
        let places = self.array_places(at, items)?;
        places.into_iter().zip(children).try_for_each(|(p, child)| self.array(p, inner, child, depth + 1))
    }

    /// An array of enum values or flags.
    fn enums(&mut self, at: (usize, usize), item: &Entry, children: Vec<Node<'_, '_>>) -> R<()> {
        let places =
            self.array_places(at, Items { block_name: u32::from(item.kind), size: 4, count: children.len() })?;
        places.into_iter().zip(children).try_for_each(|(p, child)| {
            let v = self.enum_value(item, &text(child))?;
            self.put(p, &v.to_le_bytes())
        })
    }

    /// An array of numbers, vectors or hashes: in columns of text, or one item per child.
    fn numbers(&mut self, at: (usize, usize), kind: u8, node: Node<'_, '_>, children: Vec<Node<'_, '_>>) -> R<()> {
        let layout = array_items(kind).ok_or_else(|| format!("unexpected item type {kind:#04x}"))?;
        let items = if layout.columns.is_some() { tokens(node) } else { children.into_iter().map(text).collect() };
        let places =
            self.array_places(at, Items { block_name: u32::from(kind), size: layout.size, count: items.len() })?;
        places.into_iter().zip(items).try_for_each(|(p, s)| self.put(p, &array_item(kind, &s)?))
    }

    fn array_places(&mut self, at: (usize, usize), items: Items) -> R<Vec<(usize, usize)>> {
        if items.count == 0 {
            return Ok(Vec::new());
        }
        let count = u16::try_from(items.count)
            .map_err(|_| format!("{} items are more than the {} an array holds", items.count, u16::MAX))?;
        let places = self.alloc(items)?;
        let mut blocks: Vec<usize> = places.iter().map(|p| p.0).collect();
        blocks.dedup();
        if blocks.len() > 1 {
            self.spans.push(blocks);
        }
        self.fixes.push(Fix { block: at.0, at: at.1, target: places[0] });
        self.put((at.0, at.1 + 8), &count.to_le_bytes())?;
        self.put((at.0, at.1 + 10), &count.to_le_bytes())?;
        Ok(places)
    }

    /// The blocks in the order they are written: blocks of one type stay
    /// together, as long arrays go on in the next block, and blocks pointed to
    /// as a whole come after those of arrays.
    fn order(&self) -> R<Vec<usize>> {
        let rank = |name: u32| self.meta.blocks.iter().position(|b| b.name == name).unwrap_or(usize::MAX);
        let first = |name: u32| self.blocks.iter().position(|b| b.name == name);
        let mut order: Vec<usize> = (0..self.blocks.len()).collect();
        let key = |i: usize| (rank(self.blocks[i].name), first(self.blocks[i].name), self.data_blocks.contains(&i), i);
        order.sort_by_key(|&i| key(i));
        if order.len() > MAX_BLOCKS {
            return Err(format!("{} blocks are more than the {MAX_BLOCKS} a file holds", order.len()));
        }
        Ok(order)
    }

    /// Every array over more than one block must find its next part in the next block.
    fn check_spans(&self, id: &[usize]) -> R<()> {
        let apart = |s: &Vec<usize>| s.windows(2).any(|w| id[w[1]] != id[w[0]] + 1);
        match self.spans.iter().any(apart) {
            true => Err("an array would not be read back whole: its blocks are apart".into()),
            false => Ok(()),
        }
    }

    /// Puts the blocks in order and writes the pointers between them; `root` becomes the root block.
    pub(super) fn finish(mut self, root: usize, name: String) -> R<Meta> {
        let order = self.order()?;
        let mut id = vec![0usize; order.len()];
        for (n, &i) in order.iter().enumerate() {
            id[i] = n + 1;
        }
        self.check_spans(&id)?;
        for f in std::mem::take(&mut self.fixes) {
            let pointer = id[f.target.0] as u64 | (f.target.1 as u64) << self.meta.offset_shift;
            self.put((f.block, f.at), &pointer.to_le_bytes())?;
        }
        let mut blocks: Vec<Option<Block>> = self.blocks.into_iter().map(Some).collect();
        Ok(Meta {
            name,
            root_block: id[root],
            structs: self.meta.structs.clone(),
            enums: self.meta.enums.clone(),
            blocks: order.iter().filter_map(|&i| blocks[i].take()).collect(),
            offset_shift: self.meta.offset_shift,
            gta6: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_data_block_does_not_come_between_the_blocks_of_an_array() {
        let meta = Meta {
            name: String::new(),
            root_block: 1,
            structs: HashMap::new(),
            enums: HashMap::new(),
            blocks: Vec::new(),
            offset_shift: 12,
            gta6: false,
        };
        let mut data = Data::new(&meta, HashSet::new());
        let root = data.new_block(0x1234);
        data.blocks[root].data = vec![0; 0x40];
        let bytes = |count| Items { block_name: u32::from(ty::UBYTE), size: 1, count };
        // An array in block A, a data block B, then an array that goes on from A into C.
        data.array_places((root, 0x00), bytes(0x3000)).unwrap();
        let doc = Document::parse("<b>01 02</b>").unwrap();
        data.data_block((root, 0x10), doc.root_element()).unwrap();
        data.array_places((root, 0x20), bytes(0x2000)).unwrap();
        let meta = data.finish(root, String::new()).unwrap();
        let sizes: Vec<usize> = meta.blocks.iter().map(|b| b.data.len()).collect();
        assert_eq!(sizes, [0x40, 0x4000, 0x1000, 2], "the array's blocks follow each other");
        let ptr = |at: usize| u64::from_le_bytes(meta.blocks[0].data[at..at + 8].try_into().unwrap());
        let read = meta.array(ptr(0x20), 0x2000, 1).unwrap();
        assert_eq!(read.len(), 0x2000);
        assert_eq!(meta.block(meta.unpack(ptr(0x10)).0).unwrap().data, [1, 2]);
    }

    #[test]
    fn an_array_whose_blocks_would_be_apart_is_refused() {
        let meta = Meta {
            name: String::new(),
            root_block: 1,
            structs: HashMap::new(),
            enums: HashMap::new(),
            blocks: Vec::new(),
            offset_shift: 12,
            gta6: false,
        };
        let mut data = Data::new(&meta, HashSet::new());
        data.spans.push(vec![0, 2]);
        assert!(data.check_spans(&[1, 2, 3]).unwrap_err().contains("apart"));
        assert!(data.check_spans(&[1, 3, 2]).is_ok());
    }
}
