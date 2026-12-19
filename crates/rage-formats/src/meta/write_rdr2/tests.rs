use rage_core::hash::{jenkins_bytes, joaat};

use super::*;

fn h(name: &str) -> u32 {
    jenkins_bytes(name.as_bytes())
}

const AI: u32 = ARRAYINFO;

/// (name, offset, kind, key)
type E = (u32, u32, u8, u32);

/// The test file's structures: a map with two objects, one of them with a
/// note, and fields of every other kind.
fn structures() -> Vec<(u32, u32, Vec<E>)> {
    let root = vec![
        (joaat("name"), 8, ty::HASH, 0),
        (joaat("flags"), 12, ty::INT_FLAGS2, joaat("eFlags")),
        (joaat("mode"), 16, ty::INT_ENUM, joaat("eMode")),
        (joaat("small"), 20, ty::INT_FLAGS1, joaat("eFlags")),
        (joaat("half"), 22, ty::HALF, 0),
        (AI, 0, ty::STRUCTURE_POINTER, 0),
        (joaat("entities"), 24, ty::ARRAY, 5),
        (AI, 0, ty::FLOAT, 0),
        (joaat("heights"), 40, ty::ARRAY, 7),
        (AI, 0, ty::USHORT, 0),
        (AI, 0, ty::ARRAY, 9),
        (joaat("rows"), 56, ty::ARRAY, 10),
        (AI, 0, ty::HASH, 0),
        (AI, 0, ty::STRUCTURE, joaat("Bounds")),
        (joaat("boxes"), 72, ty::MAP, 12 << 16 | 13),
        (AI, 0, ty::UBYTE, 0),
        (joaat("bytes"), 96, ty::ARRAY_OF_BYTES, 3),
        (AI, 0, ty::STRUCTURE, joaat("Bounds")),
        (joaat("box"), 112, ty::STRUCTURE, joaat("Bounds")),
        (joaat("extra"), 144, ty::STRUCTURE, joaat("Extra")),
        (joaat("code"), 200, ty::ARRAY_OF_CHARS, 8),
    ];
    let extra = vec![
        (joaat("wide"), 0, ty::SHORT_FLAGS, joaat("eWide")),
        (joaat("size"), 4, ty::UINT, 0),
        (AI, 0, ty::UBYTE, 0),
        (joaat("verts"), 8, ty::DATA_BLOCK_POINTER, 1),
        (AI, 0, ty::HASH, 0),
        (joaat("tags"), 16, ty::FIXED_ARRAY, 4),
        (AI, 0, ty::ULONG2, 0),
        (joaat("masks"), 40, ty::ARRAY_OF_BYTES, 2),
    ];
    let object = vec![
        (joaat("id"), 0, ty::ULONG, 0),
        (joaat("owner"), 8, ty::ULONG2, 0),
        (joaat("position"), 16, ty::FLOAT_XYZ, 0),
        (joaat("note"), 32, ty::CHAR_POINTER, 0),
        (joaat("tint"), 48, ty::SINT, 0),
    ];
    let bounds = vec![(joaat("min"), 0, ty::FLOAT_XYZW, 0), (joaat("solid"), 16, ty::BOOLEAN, 0)];
    vec![
        (h("CMapData"), 208, root),
        (joaat("Object"), 64, object),
        (joaat("Bounds"), 32, bounds),
        (joaat("Extra"), 56, extra),
        (joaat("Spare"), 16, vec![(joaat("tag"), 0, ty::INT_ENUM, joaat("eSpare"))]),
    ]
}

/// A file with these structures, an empty root and the object ids `ids`.
fn empty(ids: Option<&[ObjectId]>) -> Resource {
    without(ids, &[], &[])
}

/// Like [`empty`], without the structures and enums by these names.
fn without(ids: Option<&[ObjectId]>, skip_structs: &[&str], skip_enums: &[&str]) -> Resource {
    let mut out = Segment { data: vec![0; ROOT_SIZE] };
    let structs: Vec<_> =
        structures().into_iter().filter(|(n, ..)| !skip_structs.iter().any(|s| joaat(s) == *n)).collect();
    let mut infos = Vec::new();
    for (name, size, entries) in &structs {
        let bytes: Vec<u8> = entries
            .iter()
            .flat_map(|(name, offset, kind, key)| [*name, *offset, u32::from(*kind), *key])
            .flat_map(u32::to_le_bytes)
            .collect();
        let at = out.add(&bytes);
        infos.extend([*name, 1, 0x400, 0].map(u32::to_le_bytes).concat());
        infos.extend(at.to_le_bytes());
        infos.extend(size.to_le_bytes());
        infos.extend([0, entries.len() as u8, 0, 0]);
        let n = infos.len();
        infos[n - 4..].copy_from_slice(&((entries.len() as u32) << 16).to_le_bytes());
    }
    let at = out.add(&infos);
    out.point(STRUCTS, at);
    let mut infos = Vec::new();
    // 20 bits take two units of 16.
    let mut wide = vec![("red", 0); 20];
    wide[19] = ("blue", 19);
    let enums = [
        ("eFlags", vec![("red", 0), ("blue", 2)]),
        ("eMode", vec![("off", 0), ("on", 7)]),
        ("eWide", wide),
        ("eSpare", vec![("spare_one", 1), ("spare_two", 2)]),
    ];
    let enums: Vec<_> = enums.into_iter().filter(|(n, _)| !skip_enums.contains(n)).collect();
    let enum_count = enums.len();
    for (name, values) in enums {
        let bytes = values.iter().flat_map(|(n, v)| [*v, 0, joaat(n), 0]).flat_map(u32::to_le_bytes);
        let at = out.add(&bytes.collect::<Vec<u8>>());
        infos.extend([joaat(name), 0].map(u32::to_le_bytes).concat());
        infos.extend(at.to_le_bytes());
        infos.extend([values.len() as u32, 0].map(u32::to_le_bytes).concat());
    }
    let at = out.add(&infos);
    out.point(ENUMS, at);
    let mut root = vec![0; 208];
    root[72] = 1; // a map starts with 1
    let at = out.add(&root);
    let block = [h("CMapData").to_le_bytes(), 208u32.to_le_bytes()].concat();
    let at = out.add(&[block, at.to_le_bytes().to_vec()].concat());
    out.point(BLOCKS, at);
    // A header, the length 16 and as many bytes.
    let at = out.add(&[&[1, 0, 0, 0, 1, 1, 0, 0, 16, 0, 0, 0][..], &[0xA5; 16]].concat());
    out.point(CHECKSUMS, at);
    if let Some(ids) = ids {
        let at = out.add(&[&(ids.len() as u32).to_le_bytes(), ids.as_flattened()].concat());
        out.point(OBJECT_IDS, at);
    }
    out.data[0x10..0x18].copy_from_slice(b"0DRP\x79\0\0\0");
    out.data[0x20] = 1;
    out.data[0x48] = structs.len() as u8;
    out.data[0x4A] = enum_count as u8;
    out.data[0x4C] = 1;
    out.data.resize(out.data.len().next_multiple_of(16), 0);
    Resource { version: VERSION_RDR2, system: out.data, graphics: Vec::new() }
}

const FILLED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<CMapData>
 <name>test_map</name>
 <flags>red, blue</flags>
 <mode>on</mode>
 <small>blue</small>
 <half value="-0.5" />
 <entities>
  <Item type="Object">
   <id value="18446744073709551615" />
   <owner value="5" />
   <position x="1.5" y="-2" z="0.1" />
   <note>first &amp; best</note>
   <tint value="-1" />
  </Item>
  <Item />
  <Item type="Object">
   <id value="7" />
   <owner value="0" />
   <position x="0" y="0" z="0" />
   <note></note>
   <tint value="0" />
  </Item>
 </entities>
 <heights>0.1 2 -3.5</heights>
 <rows>
  <Item>1 2 65535</Item>
  <Item />
 </rows>
 <boxes>
  <Item key="adder">
   <Value>
    <min x="1" y="2" z="3" w="4" />
    <solid value="true" />
   </Value>
  </Item>
  <Item key="banshee">
   <Value>
    <min x="5" y="6" z="7" w="8" />
    <solid value="false" />
   </Value>
  </Item>
 </boxes>
 <bytes>1 2 255</bytes>
 <box>
  <min x="0" y="0" z="0" w="1" />
  <solid value="true" />
 </box>
 <extra>
  <wide>blue</wide>
  <size value="3" />
  <verts>01 02 FF</verts>
  <tags>
   <Item>adder</Item>
   <Item>banshee</Item>
  </tags>
  <masks>18446744073709551615 1</masks>
 </extra>
 <code>abc</code>
</CMapData>
"#;

fn register() {
    names::register([
        "Object",
        "Bounds",
        "name",
        "flags",
        "mode",
        "small",
        "half",
        "entities",
        "heights",
        "rows",
        "boxes",
        "bytes",
        "box",
        "id",
        "owner",
        "position",
        "note",
        "tint",
        "min",
        "solid",
        "red",
        "blue",
        "off",
        "on",
        "test_map",
        "adder",
        "banshee",
        "extra",
        "Extra",
        "wide",
        "size",
        "verts",
        "tags",
        "masks",
        "code",
        "Spare",
        "tag",
        "spare_one",
        "spare_two",
        "Spare",
        "tag",
        "one",
        "two",
    ]);
}

fn filled() -> Resource {
    register();
    from_xml(&empty(None), FILLED).unwrap()
}

#[test]
fn every_kind_of_field_reads_back_as_written() {
    let file = filled();
    assert_eq!(whole_xml(&file).unwrap(), FILLED);
    // Written again from its own XML, not a byte changes.
    assert_eq!(from_xml(&file, FILLED).unwrap().system, file.system);
}

#[test]
fn the_file_is_laid_out_like_the_games() {
    let file = filled();
    assert_eq!(file.system.len() % 16, 0);
    let root = |at: usize| file.system.as_slice().u64_at(at).unwrap();
    for at in [PAGES, STRUCTS, ENUMS, BLOCKS, CHECKSUMS] {
        assert_eq!(root(at) % 16, 0, "{at:#x}");
    }
    let pages = (root(PAGES) - Resource::ROOT) as usize;
    assert_eq!(file.system[pages..pages + 16], [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
    let meta = parse(&file).unwrap();
    assert_eq!(meta.name, "");
    let names: Vec<u32> = meta.blocks.iter().map(|b| b.name).collect();
    assert!(names.contains(&h("CMapData")) && names.contains(&joaat("Object")) && names.contains(&MAP_BLOCK));
    assert_eq!(meta.blocks_of(joaat("Object"))[0].len(), 128);
}

#[test]
fn the_checksums_of_the_original_are_not_carried_over() {
    register();
    let mut old = empty(None);
    let block = |res: &Resource| (res.system.as_slice().u64_at(CHECKSUMS).unwrap() - Resource::ROOT) as usize;
    let at = block(&old);
    assert_eq!(old.system[at + 8], 16);
    let new = from_xml(&old, FILLED).unwrap();
    let at = block(&new);
    assert_eq!(new.system[at..at + 0x50], [0; 0x50]);
    // Nothing else lies in the block.
    let others = [PAGES, STRUCTS, ENUMS, BLOCKS].map(|p| new.system.as_slice().u64_at(p).unwrap() - Resource::ROOT);
    assert!(others.iter().all(|o| !(at..at + 0x50).contains(&(*o as usize))));
    // The name="" older versions wrote is no change.
    let named = FILLED.replace("<CMapData>", "<CMapData name=\"\">");
    assert_eq!(from_xml(&old, &named).unwrap().system, new.system);
    // A file without the block gets none.
    old.system[CHECKSUMS..CHECKSUMS + 8].fill(0);
    assert_eq!(from_xml(&old, FILLED).unwrap().system.as_slice().u64_at(CHECKSUMS), Some(0));
}

#[test]
fn values_and_items_can_be_changed() {
    let file = filled();
    let edited = FILLED
        .replace("<tint value=\"-1\" />", "<tint value=\"12\" />")
        .replace("first &amp; best", "a much longer note than before")
        .replace("<heights>0.1 2 -3.5</heights>", "<heights />")
        .replace("  <Item />\n </rows>", "  <Item>9</Item>\n  <Item />\n </rows>");
    let new = from_xml(&file, &edited).unwrap();
    assert_eq!(whole_xml(&new).unwrap(), edited);
}

#[test]
fn the_list_of_object_ids_follows_the_objects() {
    register();
    let id = |first: u64, rest: u8| -> ObjectId {
        let mut id = [rest; 16];
        id[..8].copy_from_slice(&first.to_le_bytes());
        id
    };
    let (a, b, gone) = (id(7, 0x81), id(u64::MAX, 0x82), id(99, 0x83));
    // The template has no objects, so its list is empty.
    let file = from_xml(&empty(Some(&[])), FILLED).unwrap();
    let made = object_ids(&file).unwrap();
    assert_eq!(made.iter().map(first_half).collect::<Vec<_>>(), [u64::MAX, 7]);
    assert!(made.iter().all(|id| id[8] & 0xC0 == 0x80));
    // Known ids stay in their order, others go, new ones follow.
    assert_eq!(new_object_ids(&[a, gone, b], &HashSet::new(), &[u64::MAX, 7]), [a, b]);
    let more = new_object_ids(&[a, b], &HashSet::new(), &[5, 7, u64::MAX]);
    assert_eq!((&more[..2], first_half(&more[2]), more.len()), (&[a, b][..], 5, 3));
    // A file without a list gets none.
    assert!(object_ids(&filled()).unwrap().is_empty());
}

#[test]
fn listed_ids_no_object_has_stay_and_missing_ones_are_refused() {
    register();
    let other = [1; 16];
    let file = from_xml(&empty(Some(&[other])), FILLED).unwrap();
    let ids = object_ids(&file).unwrap();
    assert_eq!((ids[0], ids.len()), (other, 3));
    assert_eq!(object_ids(&from_xml(&file, FILLED).unwrap()).unwrap(), ids);
    // A list without one of the objects.
    let mut lacking = file;
    let list = (lacking.system.as_slice().u64_at(OBJECT_IDS).unwrap() - Resource::ROOT) as usize;
    lacking.system[list] = 2;
    let err = from_xml(&lacking, FILLED).map(|_| ()).unwrap_err().to_string();
    assert!(err.contains("object ids"), "{err}");
}

#[test]
fn xml_that_does_not_fit_is_refused() {
    let file = filled();
    for (from, to, message) in [
        ("<CMapData>", "<CMapData name=\"other\">", "name attribute"),
        ("<tint value=\"-1\" />", "<tint value=\"3000000000\" />", "is not between"),
        ("<code>abc</code>", "<code>abcdefgh</code>", "longer than the 7 characters"),
        ("<tint value=\"-1\" />", "<color value=\"1\" />", "no field color"),
        ("<tint value=\"-1\" />", "<tint value=\"1\" /><tint value=\"1\" />", "twice"),
        ("type=\"Object\"", "type=\"CPed\"", "CPed is not described"),
        ("<mode>on</mode>", "<mode>fast</mode>", "\"fast\" is not a value"),
        ("<bytes>1 2 255</bytes>", "<bytes>1 2</bytes>", "2 items where the structure holds 3"),
        ("<half value=\"-0.5\" />", "<half value=\"70000\" />", "more than the field holds"),
        ("<small>blue</small>", "<small>256</small>", "does not fit"),
        ("01 02 FF", "01 02 FF 04", "size says 3 bytes, there are 4"),
        ("<Item>adder</Item>", &"<Item>adder</Item>".repeat(4), "5 items where the structure holds 4"),
    ] {
        let err = from_xml(&file, &FILLED.replacen(from, to, 1)).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains(message), "{to}: {err}");
    }
    assert!(from_xml(&file, "no xml").is_err());
}

#[test]
fn files_with_more_than_their_xml_shows_are_refused() {
    let mut file = empty(None);
    register();
    let xml = whole_xml(&file).unwrap();
    assert!(from_xml(&file, &xml).is_ok());
    // A bit of `flags` the enum has no name for.
    let blocks = (file.system.as_slice().u64_at(BLOCKS).unwrap() - Resource::ROOT) as usize;
    let root = (file.system.as_slice().u64_at(blocks + 8).unwrap() - Resource::ROOT) as usize;
    file.system[root + 13] = 1;
    let err = from_xml(&file, &xml).map(|_| ()).unwrap_err().to_string();
    assert!(err.contains("its XML does not show") && err.contains("byte 0xd of a CMapData"), "{err}");
    let gta5 = Resource { version: VERSION, ..empty(None) };
    assert!(from_xml(&gta5, &xml).is_err());
}

#[test]
fn a_long_array_has_a_block_of_its_own_type_and_two_pages() {
    let many: Vec<String> = (0..40_000).map(|i| i.to_string()).collect();
    let edited = FILLED.replace("0.1 2 -3.5", &many.join(" "));
    let new = from_xml(&filled(), &edited).unwrap();
    let pages = (new.system.as_slice().u64_at(PAGES).unwrap() - Resource::ROOT) as usize;
    assert_eq!(new.system[pages + 8], 2);
    let meta = parse(&new).unwrap();
    assert_eq!(meta.blocks_of(u32::from(ty::FLOAT))[0].len(), 160_000);
    let too_many = FILLED.replace("0.1 2 -3.5", &"1 ".repeat(70_000));
    assert!(from_xml(&filled(), &too_many).map(|_| ()).unwrap_err().to_string().contains("more than the 65535"));
}

#[test]
fn the_unused_number_of_vectors_is_kept_as_the_file_has_it() {
    let mut file = filled();
    let place = |file: &Resource| {
        let blocks = (file.system.as_slice().u64_at(BLOCKS).unwrap() - Resource::ROOT) as usize;
        let info = (blocks..).step_by(16).find(|i| file.system.as_slice().u32_at(*i) == Some(joaat("Object"))).unwrap();
        (file.system.as_slice().u64_at(info + 8).unwrap() - Resource::ROOT) as usize + 16 + 12
    };
    let at = place(&file);
    assert_eq!(file.system.as_slice().f32_at(at), Some(0.0));
    // Some files repeat `x` there; then edited vectors do so too.
    file.system[at..at + 4].copy_from_slice(&1.5f32.to_le_bytes());
    let new = from_xml(&file, &FILLED.replace("x=\"1.5\"", "x=\"8\"")).unwrap();
    assert_eq!(new.system.as_slice().f32_at(place(&new)), Some(8.0));
    // Anything else is not understood.
    file.system[at..at + 4].copy_from_slice(&9f32.to_le_bytes());
    assert!(from_xml(&file, FILLED).map(|_| ()).unwrap_err().to_string().contains("its XML does not show"));
}

#[test]
fn a_fourth_number_that_is_none_keeps_its_bits() {
    let file = filled();
    let none = FILLED.replace("z=\"3\" w=\"4\"", "z=\"3\" w=\"NaN\"");
    let mut file = from_xml(&file, &none).unwrap();
    let usual = [3f32, f32::NAN].map(f32::to_le_bytes).concat();
    let at = file.system.windows(8).position(|w| w == usual).unwrap();
    file.system[at + 4..at + 8].fill(0xFF);
    let new = from_xml(&file, &none.replace("z=\"3\"", "z=\"9\"")).unwrap();
    let edited = [&9f32.to_le_bytes()[..], &[0xFF; 4]].concat();
    assert!(new.system.windows(8).any(|w| w == edited));
}

#[test]
fn fourth_numbers_that_are_none_can_differ_within_a_field() {
    let none = FILLED.replace("z=\"3\" w=\"4\"", "z=\"3\" w=\"NaN\"").replace("z=\"7\" w=\"8\"", "z=\"7\" w=\"NaN\"");
    let mut file = from_xml(&filled(), &none).unwrap();
    let with = |z: f32, bits: u32| [z.to_le_bytes(), bits.to_le_bytes()].concat();
    for (z, bits) in [(3f32, u32::MAX), (7f32, 0x7FFF_FFFF)] {
        let at = file.system.windows(8).position(|w| w == with(z, f32::NAN.to_bits())).unwrap();
        file.system[at..at + 8].copy_from_slice(&with(z, bits));
    }
    let new = from_xml(&file, &none.replace("<tint value=\"-1\" />", "<tint value=\"12\" />")).unwrap();
    for (z, bits) in [(3f32, u32::MAX), (7f32, 0x7FFF_FFFF)] {
        assert!(new.system.windows(8).any(|w| w == with(z, bits)), "{z}");
    }
}

#[test]
fn objects_can_share_an_id_or_have_none() {
    register();
    let shared = FILLED.replace("18446744073709551615\" />\n   <owner", "7\" />\n   <owner");
    let file = from_xml(&empty(Some(&[])), &shared).unwrap();
    let ids = object_ids(&file).unwrap();
    assert_eq!(ids.iter().map(first_half).collect::<Vec<_>>(), [7]);
    assert_eq!(object_ids(&from_xml(&file, &shared).unwrap()).unwrap(), ids);
    // An id of 0 is none, so the list does not have it.
    let without = FILLED.replace("<id value=\"7\" />", "<id value=\"0\" />");
    let file = from_xml(&empty(Some(&[])), &without).unwrap();
    let ids = object_ids(&file).unwrap();
    assert_eq!(ids.iter().map(first_half).collect::<Vec<_>>(), [u64::MAX]);
    assert_eq!(object_ids(&from_xml(&file, &without).unwrap()).unwrap(), ids);
}

#[test]
fn files_lend_their_structures_to_a_file_that_lacks_them() {
    register();
    let base = without(None, &["Spare"], &["eSpare"]);
    let lender = empty(None);
    let xml = FILLED.replace(
        "  <Item />\n  <Item type=\"Object\">",
        "  <Item type=\"Spare\">\n   <tag>spare_two</tag>\n  </Item>\n  <Item type=\"Object\">",
    );
    assert_ne!(xml, FILLED);
    assert!(new_from_xml(&base, &[], &xml).is_err());
    let new = new_from_xml(&base, std::slice::from_ref(&lender), &xml).unwrap();
    assert_eq!(whole_xml(&new).unwrap(), xml);
    // The result has them: it is a template of its own, and nothing is added twice.
    assert_eq!(new.u16(Resource::ROOT + 0x48).unwrap(), 5);
    assert_eq!(new.u16(Resource::ROOT + 0x4A).unwrap(), 4);
    assert!(from_xml(&new, &xml).is_ok());
    let again = new_from_xml(&new, &[lender], &xml).unwrap();
    assert_eq!(again.u16(Resource::ROOT + 0x48).unwrap(), 5);
}

#[test]
fn files_that_define_a_structure_differently_are_refused() {
    register();
    let base = without(None, &["Spare"], &["eSpare"]);
    let first = empty(None);
    let mut second = empty(None);
    let value = joaat("spare_two").to_le_bytes();
    let at = second.system.windows(4).position(|w| w == value).unwrap();
    second.system[at + 4] ^= 1;
    let xml = FILLED.replace(
        "  <Item />\n  <Item type=\"Object\">",
        "  <Item type=\"Spare\">\n   <tag>spare_two</tag>\n  </Item>\n  <Item type=\"Object\">",
    );
    assert!(new_from_xml(&base, &[first.clone(), first.clone()], &xml).is_ok());
    let err = new_from_xml(&base, &[first, second], &xml).err().unwrap().to_string();
    assert!(err.contains("defined differently"), "{err}");
}

#[test]
fn a_file_made_anew_may_use_a_template_that_holds_more_than_its_xml_shows() {
    register();
    let mut file = empty(None);
    let xml = whole_xml(&file).unwrap();
    let blocks = (file.system.as_slice().u64_at(BLOCKS).unwrap() - Resource::ROOT) as usize;
    let root = (file.system.as_slice().u64_at(blocks + 8).unwrap() - Resource::ROOT) as usize;
    file.system[root + 13] = 1;
    assert!(from_xml(&file, &xml).is_err());
    let new = new_from_xml(&file, &[], FILLED).unwrap();
    assert_eq!(whole_xml(&new).unwrap(), FILLED);
}
