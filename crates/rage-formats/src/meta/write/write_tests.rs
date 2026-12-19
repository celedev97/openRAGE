//! The writer on a small made-up file: every field type, long arrays, refusals.

use super::*;
use rage_core::hash::joaat;

fn nm(name: &str) -> u32 {
    names::register([name]);
    joaat(name)
}

fn entry(name: &str, offset: usize, kind: u8, key: u32) -> Entry {
    Entry { name: if name.is_empty() { ARRAYINFO } else { nm(name) }, offset, kind, key }
}

/// The structures of the test file: (name, size, entries).
fn structures() -> Vec<(u32, u32, Vec<Entry>)> {
    let item = nm("titem");
    let root = vec![
        entry("tname", 0x00, ty::HASH, 0),
        entry("tsmall", 0x04, ty::SBYTE, 0),
        entry("tyes", 0x05, ty::BOOLEAN, 0),
        entry("tshortflags", 0x06, ty::SHORT_FLAGS, nm("tflags")),
        entry("ttext", 0x08, ty::CHAR_POINTER, 0),
        entry("tpos", 0x20, ty::FLOAT_XYZ, 0),
        entry("", 0, ty::STRUCTURE_POINTER, 0),
        entry("tpointed", 0x30, ty::ARRAY, 0),
        entry("", 0, ty::STRUCTURE, item),
        entry("titems", 0x40, ty::ARRAY, 0),
        entry("", 0, ty::HASH, 0),
        entry("thashes", 0x50, ty::ARRAY, 0),
        entry("", 0, ty::FLOAT_XYZ, 0),
        entry("tpoints", 0x60, ty::ARRAY, 0),
        entry("", 0, ty::USHORT, 0),
        entry("tshorts", 0x70, ty::ARRAY, 0),
        entry("tinner", 0x80, ty::STRUCTURE, item),
        entry("tkind", 0x90, ty::INT_ENUM, nm("tenum")),
        entry("tflagset", 0x94, ty::INT_FLAGS2, nm("tflags")),
        entry("tone", 0x98, ty::STRUCTURE_POINTER, 0),
        entry("tblock", 0xA0, ty::DATA_BLOCK_POINTER, 0),
        entry("tchars", 0xA8, ty::ARRAY_OF_CHARS, 8),
        entry("", 0, ty::UBYTE, 0),
        entry("tbytes", 0xB0, ty::ARRAY_OF_BYTES, 4),
    ];
    vec![(nm("troot"), 0xC0, root), (item, 0x10, vec![entry("tid", 0, ty::UINT, 0), entry("tscale", 4, ty::FLOAT, 0)])]
}

fn add_structures(b: &mut Pages, root: BlockId) {
    let structs = structures();
    let mut list = vec![0u8; structs.len() * 32];
    for ((name, size, entries), info) in structs.iter().zip(list.as_chunks_mut::<32>().0) {
        info[..4].copy_from_slice(&name.to_le_bytes());
        info[0x18..0x1C].copy_from_slice(&size.to_le_bytes());
        info[0x1E] = entries.len() as u8;
    }
    let list = b.add(Segment::System, list);
    b.pointer(root, 0x20, list, 0);
    for (i, (_, _, entries)) in structs.iter().enumerate() {
        let mut data = Vec::new();
        for e in entries {
            data.extend_from_slice(&e.name.to_le_bytes());
            data.extend_from_slice(&(e.offset as u32).to_le_bytes());
            data.extend_from_slice(&[e.kind, 0, 0, 0]);
            data.extend_from_slice(&e.key.to_le_bytes());
        }
        let data = b.add(Segment::System, data);
        b.pointer(list, i * 32 + 0x10, data, 0);
    }
}

fn add_enums(b: &mut Pages, root: BlockId) {
    let enums = [("tenum", [("tred", 3u32), ("tblue", 7)]), ("tflags", [("tfirst", 0), ("tsecond", 5)])];
    let mut list = vec![0u8; enums.len() * 24];
    for ((name, values), info) in enums.iter().zip(list.as_chunks_mut::<24>().0) {
        info[..4].copy_from_slice(&nm(name).to_le_bytes());
        info[0x10] = values.len() as u8;
    }
    let list = b.add(Segment::System, list);
    b.pointer(root, 0x28, list, 0);
    for (i, (_, values)) in enums.iter().enumerate() {
        let data = values.iter().flat_map(|(n, v)| [nm(n).to_le_bytes(), v.to_le_bytes()].concat()).collect();
        let data = b.add(Segment::System, data);
        b.pointer(list, i * 24 + 8, data, 0);
    }
}

/// A file with the structures above and these blocks, the first one the root.
fn template(blocks: &[(&str, Segment, Vec<u8>)]) -> Resource {
    let mut b = Pages::new();
    let mut head = vec![0u8; ROOT_SIZE];
    head[0x1C] = 1;
    head[0x48] = 2;
    head[0x4A] = 2;
    head[0x4C] = blocks.len() as u8;
    let root = b.add(Segment::System, head);
    b.add_pages_info(root, 8);
    add_structures(&mut b, root);
    add_enums(&mut b, root);
    let mut infos = vec![0u8; blocks.len() * 16];
    for ((name, _, data), info) in blocks.iter().zip(infos.as_chunks_mut::<16>().0) {
        info[..4].copy_from_slice(&nm(name).to_le_bytes());
        info[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    }
    let infos = b.add(Segment::System, infos);
    b.pointer(root, 0x30, infos, 0);
    for (i, (_, segment, data)) in blocks.iter().enumerate() {
        let data = b.add(*segment, data.clone());
        b.pointer(infos, i * 16 + 8, data, 0);
    }
    // The encrypted list: its length, then the bytes.
    let list = b.add(Segment::System, [&[0, 0, 0, 16][..], &[0xAB; 16]].concat());
    b.pointer(root, 0x40, list, 0);
    Resource::from_rsc7(&b.build(VERSION).unwrap()).unwrap()
}

fn with_root(root: Vec<u8>) -> Resource {
    template(&[("troot", Segment::System, root)])
}

fn empty() -> Resource {
    with_root(vec![0; 0xC0])
}

const FULL: &str = r#"<troot>
 <tname>tfirst</tname>
 <tsmall value="-5" />
 <tyes value="true" />
 <tshortflags>tsecond</tshortflags>
 <ttext>a &lt;text&gt;</ttext>
 <tpos x="1.5" y="-2" z="0.1" />
 <tpointed>
  <Item type="titem">
   <tid value="4000000000" />
   <tscale value="0.25" />
  </Item>
  <Item />
 </tpointed>
 <titems itemType="titem">
  <Item>
   <tid value="1" />
   <tscale value="1" />
  </Item>
  <Item>
   <tid value="2" />
   <tscale value="2" />
  </Item>
 </titems>
 <thashes>
  <Item>tred</Item>
  <Item>hash_12345678</Item>
 </thashes>
 <tpoints>
  <Item>1, 2, 3, 0</Item>
 </tpoints>
 <tshorts>1 2 65535</tshorts>
 <tinner>
  <tid value="9" />
  <tscale value="3" />
 </tinner>
 <tkind>tblue</tkind>
 <tflagset>tfirst, tsecond</tflagset>
 <tone type="titem">
  <tid value="11" />
  <tscale value="4" />
 </tone>
 <tblock>01 02 FF</tblock>
 <tchars>abc</tchars>
 <tbytes>1 2 3 255</tbytes>
</troot>
"#;

fn written(res: &Resource, xml: &str) -> Resource {
    Resource::from_rsc7(&from_xml(res, xml).unwrap()).unwrap()
}

fn body(res: &Resource) -> String {
    let (xml, errors) = to_xml(res).unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    xml.strip_prefix(xml::HEADER).unwrap().trim_start().to_owned()
}

fn refused(res: &Resource, xml: &str) -> String {
    from_xml(res, xml).unwrap_err().to_string()
}

#[test]
fn every_field_type_comes_back() {
    let first = written(&empty(), FULL);
    assert_eq!(body(&first), FULL);
    // The result is a template like any other.
    let again = written(&first, FULL);
    assert_eq!(parse(&first).unwrap().content().unwrap(), parse(&again).unwrap().content().unwrap());
    assert_eq!(body(&written(&first, &FULL.replace("0.25", "7.5"))), FULL.replace("0.25", "7.5"));
}

#[test]
fn long_arrays_go_on_in_the_next_block() {
    let items: String = (0..3000).map(|i| format!("<Item><tid value=\"{i}\"/></Item>")).collect();
    let res = written(&empty(), &format!("<troot><titems>{items}</titems></troot>"));
    let sizes: Vec<usize> = parse(&res).unwrap().blocks.iter().map(|b| b.data.len()).collect();
    assert_eq!(sizes, [0xC0, 0x4000, 0x4000, 3000 * 16 - 0x8000]);
    let xml = body(&res);
    assert!((0..3000).all(|i| xml.contains(&format!("<tid value=\"{i}\" />"))));
}

#[test]
fn types_in_graphics_memory_stay_there_with_a_block_per_array() {
    // `titems`: one item in block 2.
    let mut root = vec![0u8; 0xC0];
    (root[0x40], root[0x48], root[0x4A]) = (2, 1, 1);
    let res = template(&[("troot", Segment::System, root), ("titem", Segment::Graphics, vec![0; 0x10])]);
    let xml = r#"<troot><tone type="titem"/><titems><Item/><Item/></titems></troot>"#;
    let res = written(&res, xml);
    let meta = parse(&res).unwrap();
    let sizes: Vec<_> = meta.blocks.iter().filter(|b| b.name == nm("titem")).map(|b| b.data.len()).collect();
    assert_eq!(sizes, [0x20, 0x10]);
    assert_eq!(block_segments(&res, &meta).unwrap()[&nm("titem")], Segment::Graphics);
}

#[test]
fn the_encrypted_list_stays_only_with_unchanged_data() {
    assert_eq!(encrypted_list(&written(&empty(), "<troot/>")).unwrap().len(), 20);
    assert_eq!(encrypted_list(&written(&empty(), FULL)), None);
}

#[test]
fn the_name_of_the_file_is_written() {
    assert_eq!(parse(&written(&empty(), "<troot name=\"a file\"/>")).unwrap().name, "a file");
}

#[test]
fn data_the_xml_does_not_show_is_refused() {
    let mut root = vec![0u8; 0xC0];
    root[0x1C] = 1; // between `ttext` and `tpos`
    let e = refused(&with_root(root), "<troot/>");
    assert!(e.contains("does not show"), "{e}");
}

#[test]
fn a_value_behind_the_three_numbers_of_a_vector_is_kept() {
    let at = |res: &Resource| parse(res).unwrap().blocks[0].data.as_slice().u32_at(0x2C).unwrap();
    let plain = written(&empty(), FULL);
    assert_eq!(at(&plain), NO_VALUE);
    let xml = FULL.replace("z=\"0.1\"", "z=\"0.1\" w=\"0.7\"");
    let valued = written(&plain, &xml);
    assert_eq!(at(&valued), 0.7f32.to_bits());
    assert_eq!(body(&valued), xml);
    // In arrays the marker is read as NaN.
    let xml = FULL.replace("1, 2, 3, 0", "1, 2, 3, NaN");
    assert_eq!(body(&written(&plain, &xml)), xml);
}

#[test]
fn what_does_not_fit_is_refused() {
    let res = empty();
    for (xml, message) in [
        ("<other/>", "holds a other"),
        ("<troot><nothere/></troot>", "no field nothere"),
        ("<troot><tsmall value=\"200\"/></troot>", "tsmall: 200 is not between"),
        ("<troot><tsmall value=\"1\"/><tsmall value=\"1\"/></troot>", "twice"),
        ("<troot><tkind>tgreen</tkind></troot>", "\"tgreen\" is not a value"),
        ("<troot><tflagset>tfirst, tthird</tflagset></troot>", "\"tthird\" is not a flag"),
        ("<troot><tone type=\"tother\"/></troot>", "\"tother\" is not described"),
        ("<troot><tone><tid value=\"1\"/></tone></troot>", "type attribute"),
        ("<troot><tchars>much too long</tchars></troot>", "longer than"),
        ("<troot><tbytes>1 2</tbytes></troot>", "2 items where"),
        ("<troot><tblock>0G</tblock></troot>", "not bytes in hex"),
        ("<troot><tpos x=\"1\" y=\"1\"/></troot>", "no z"),
        ("<troot><error>broken</error></troot>", "broken"),
        ("<troot>", ""),
    ] {
        let e = refused(&res, xml);
        assert!(e.contains(message), "{xml}: {e}");
    }
}

#[test]
fn other_games_are_refused() {
    let mut res = empty();
    res.version = VERSION_RDR2;
    assert!(refused(&res, "<troot/>").contains("only GTA V"));
}
