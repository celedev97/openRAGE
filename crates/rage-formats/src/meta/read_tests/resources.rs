use super::support::{nm, put};
use super::*;

struct Image {
    system: Vec<u8>,
    version: u32,
    shift: usize,
}

impl Image {
    fn new(version: u32) -> Self {
        let shift = if version == VERSION_RDR2 { 8 } else { 0 };
        Self { system: vec![0; 0x800], version, shift }
    }

    fn at(offset: usize) -> u64 {
        Resource::ROOT + offset as u64
    }

    fn put(&mut self, at: usize, bytes: &[u8]) {
        put(&mut self.system, at, bytes);
    }

    fn resource(&self) -> Resource {
        Resource { version: self.version, system: self.system.clone(), graphics: vec![] }
    }

    /// One structure at 0x100 (entries at 0x200), one enum at 0x300 (values at 0x340), blocks at 0x400
    /// (data at 0x500 and 0x600) and the name at 0x700.
    fn filled(version: u32, name: bool) -> Self {
        let mut i = Self::new(version);
        let s = i.shift;
        i.put(0x1C + s - if s == 8 { 4 } else { 0 }, &1u32.to_le_bytes());
        i.put(0x20 + s, &Self::at(0x100).to_le_bytes());
        i.put(0x28 + s, &Self::at(0x300).to_le_bytes());
        i.put(0x30 + s, &Self::at(0x400).to_le_bytes());
        if name {
            i.put(0x38 + s, &Self::at(0x700).to_le_bytes());
            i.put(0x700, b"my.ymap\0");
        }
        i.put(0x48, &1i16.to_le_bytes());
        i.put(0x4A, &1i16.to_le_bytes());
        i.put(0x4C, &2i16.to_le_bytes());
        i.put(0x100, &nm("TS").to_le_bytes());
        i.put(0x110, &Self::at(0x200).to_le_bytes());
        i.put(0x118, &0x20u32.to_le_bytes());
        i.put(0x11E, &2i16.to_le_bytes());
        i.put(0x200, &nm("tb").to_le_bytes());
        i.put(0x204, &0u32.to_le_bytes());
        i.put(0x208, &[ty::BOOLEAN]);
        i.put(0x210, &nm("te").to_le_bytes());
        i.put(0x214, &4u32.to_le_bytes());
        i.put(0x218, &[ty::INT_ENUM]);
        i.put(0x21C, &nm("TE").to_le_bytes());
        i.put(0x300, &nm("TE").to_le_bytes());
        i.put(0x308, &Self::at(0x340).to_le_bytes());
        i.put(0x310, &2u32.to_le_bytes());
        if version == VERSION_RDR2 {
            i.put(0x340, &1i32.to_le_bytes());
            i.put(0x348, &nm("One").to_le_bytes());
            i.put(0x350, &2i32.to_le_bytes());
            i.put(0x358, &nm("Two").to_le_bytes());
        } else {
            i.put(0x340, &nm("One").to_le_bytes());
            i.put(0x344, &1i32.to_le_bytes());
            i.put(0x348, &nm("Two").to_le_bytes());
            i.put(0x34C, &2i32.to_le_bytes());
        }
        i.put(0x400, &nm("TS").to_le_bytes());
        i.put(0x404, &8u32.to_le_bytes());
        i.put(0x408, &Self::at(0x500).to_le_bytes());
        i.put(0x410, &nm("Other").to_le_bytes());
        i.put(0x414, &0u32.to_le_bytes());
        i.put(0x500, &[1, 0, 0, 0, 2, 0, 0, 0]);
        i
    }
}

const EXPECTED_FILLED: [&str; 4] = [" <tb value=\"true\" />", " <te>Two</te>", "</TS>", ""];

#[test]
fn a_gta5_meta_resource_is_parsed_and_written() {
    let image = Image::filled(VERSION, true);
    let meta = parse(&image.resource()).unwrap();
    assert_eq!(meta.name, "my.ymap");
    assert_eq!(meta.root_block, 1);
    assert_eq!(meta.offset_shift, 12);
    assert_eq!(meta.blocks.len(), 2);
    assert!(meta.blocks[1].data.is_empty());
    assert_eq!(meta.enums[&nm("TE")], [(nm("One"), 1), (nm("Two"), 2)]);
    assert_eq!(meta.structs[&nm("TS")].size, 0x20);
    let (xml, errors) = to_xml(&image.resource()).unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    let expected = format!("{}\n<TS name=\"my.ymap\">\n{}", xml::HEADER, EXPECTED_FILLED.join("\n"));
    assert_eq!(xml, expected);
}

#[test]
fn an_rdr2_meta_resource_has_its_fields_moved_and_enum_values_swapped() {
    // What its 0x40 points to is no name, even if it looks like one.
    let image = Image::filled(VERSION_RDR2, true);
    let meta = parse(&image.resource()).unwrap();
    assert_eq!(meta.name, "");
    assert_eq!(meta.offset_shift, 20);
    assert_eq!(meta.root_block, 1);
    assert_eq!(meta.enums[&nm("TE")], [(nm("One"), 1), (nm("Two"), 2)]);
    let expected = format!("{}\n<TS>\n{}", xml::HEADER, EXPECTED_FILLED.join("\n"));
    assert_eq!(meta.to_xml().0, expected);
}

#[test]
fn a_gta6_meta_has_no_name() {
    let mut image = Image::filled(VERSION_RDR2, true);
    image.put(0x10, b"0DRP\x7a\0\0\0");
    assert_eq!(parse(&image.resource()).unwrap().name, "");
}

#[test]
fn an_unreadable_name_pointer_gives_an_empty_name() {
    let mut image = Image::filled(VERSION, true);
    image.put(0x38, &0x10u64.to_le_bytes());
    assert_eq!(parse(&image.resource()).unwrap().name, "");
}

#[test]
fn damaged_meta_resources_are_errors() {
    let image = Image::filled(VERSION, true);
    let message = |image: &Image| match parse(&image.resource()) {
        Err(e) => e.to_string(),
        Ok(_) => "parsed".to_owned(),
    };

    let mut no_blocks = Image::filled(VERSION, true);
    no_blocks.put(0x4C, &0i16.to_le_bytes());
    assert_eq!(message(&no_blocks), "invalid meta file: 0 blocks, 1 structures");

    let mut negative = Image::filled(VERSION, true);
    negative.put(0x4C, &(-1i16).to_le_bytes());
    assert_eq!(message(&negative), "invalid meta file: 0 blocks, 1 structures");

    let mut bad_struct_list = Image::filled(VERSION, true);
    bad_struct_list.put(0x20, &0x10u64.to_le_bytes());
    assert!(matches!(parse(&bad_struct_list.resource()), Err(MetaError::Resource(ResourceError::BadPointer(0x20)))));

    let mut bad_entries = Image::filled(VERSION, true);
    bad_entries.put(0x110, &Image::at(0x7F8).to_le_bytes());
    assert!(matches!(parse(&bad_entries.resource()), Err(MetaError::Resource(ResourceError::OutOfBounds { .. }))));

    let mut bad_block = Image::filled(VERSION, true);
    bad_block.put(0x404, &0x10000u32.to_le_bytes());
    assert!(matches!(parse(&bad_block.resource()), Err(MetaError::Resource(ResourceError::OutOfBounds { .. }))));

    let mut bad_enum = Image::filled(VERSION, true);
    bad_enum.put(0x308, &Image::at(0x7FC).to_le_bytes());
    assert!(matches!(parse(&bad_enum.resource()), Err(MetaError::Resource(_))));

    let short = Resource { version: VERSION, system: vec![0; 0x20], graphics: vec![] };
    assert!(matches!(parse(&short), Err(MetaError::Resource(ResourceError::OutOfBounds { .. }))));
    assert_eq!(message(&image), "parsed");
}
