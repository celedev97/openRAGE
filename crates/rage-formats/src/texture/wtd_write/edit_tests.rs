use rage_resource::Resource;

use super::*;
use crate::texture::{Dimension, Format};
use crate::ytd::parse_gta4;

const DXT1: u32 = 0x3154_5844;

struct Tex {
    name: &'static str,
    width: u16,
    height: u16,
    code: u32,
    data: Vec<u8>,
}

fn tex(name: &'static str) -> Tex {
    Tex { name, width: 4, height: 4, code: DXT1, data: vec![0xAB; 8] }
}

struct Layout4 {
    capacity: u16,
    data_field: usize,
}

const OPEN: Layout4 = Layout4 { capacity: 8, data_field: 0x48 };

fn put(sys: &mut [u8], at: usize, bytes: &[u8]) {
    sys[at..at + bytes.len()].copy_from_slice(bytes);
}

/// A GTA IV dictionary as an RSC5 file: structures at 0x100.., names at 0x800.., lists at 0x30 and 0x40.
fn build(textures: &[Tex], layout: &Layout4) -> Vec<u8> {
    let mut sys = vec![0u8; 0x1000];
    let n = textures.len() as u16;
    put_u32(&mut sys, 0x10, 0x5000_0030);
    put_u16(&mut sys, 0x14, n);
    put_u16(&mut sys, 0x16, layout.capacity);
    put_u32(&mut sys, 0x18, 0x5000_0060);
    put_u16(&mut sys, 0x1C, n);
    put_u16(&mut sys, 0x1E, layout.capacity);
    let mut gfx = Vec::new();
    for (i, t) in textures.iter().enumerate() {
        let at = 0x100 + i * 0x80;
        put_u32(&mut sys, 0x30 + i * 4, name_hash(t.name));
        put_u32(&mut sys, 0x60 + i * 4, 0x5000_0000 + at as u32);
        put_u32(&mut sys, at + 0x14, 0x5000_0800 + (i * 0x40) as u32);
        put(&mut sys, 0x800 + i * 0x40, format!("pack:/{}.dds", t.name).as_bytes());
        put_u16(&mut sys, at + 0x1C, t.width);
        put_u16(&mut sys, at + 0x1E, t.height);
        put_u32(&mut sys, at + 0x20, t.code);
        sys[at + 0x27] = 1;
        gfx.resize(gfx.len().next_multiple_of(256), 0);
        put_u32(&mut sys, at + layout.data_field, 0x6000_0000 + gfx.len() as u32);
        put_u32(&mut sys, at + 0x40, 0x1111_1111);
        gfx.extend_from_slice(&t.data);
    }
    gfx.resize(gfx.len().next_multiple_of(256).max(256), 0);
    let (flags, ..) = rage_resource::rsc5_flags_for(sys.len(), gfx.len(), 0xC000_0000);
    rage_resource::write_rsc5(8, flags, &sys, &gfx).unwrap()
}

fn open(file: &[u8]) -> (Resource, u32, u32, TextureDictionary) {
    let (kind, flags) = rage_resource::rsc5_header(file).unwrap();
    let res = Resource::from_rsc5(file).unwrap();
    let dict = parse_gta4(&res).unwrap();
    assert!(dict.errors.is_empty(), "{:?}", dict.errors);
    (res, kind, flags, dict)
}

fn texture(name: &str, size: u32, format: Format, fill: u8) -> Texture {
    let t = Texture {
        name: name.into(),
        width: size,
        height: size,
        depth: 1,
        levels: 1,
        format,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: Vec::new(),
    };
    let n = t.expected_size().unwrap();
    Texture { data: vec![fill; n], ..t }
}

fn error_of(result: Result<EditResult, ResourceError>) -> String {
    match result {
        Err(e) => e.to_string(),
        Ok(_) => panic!("expected an error"),
    }
}

fn names(d: &TextureDictionary) -> Vec<&str> {
    let mut n: Vec<&str> = d.textures.iter().map(|t| t.name.as_str()).collect();
    n.sort();
    n
}

#[test]
fn only_gta_iv_dictionaries_are_accepted() {
    let (res, kind, flags, mut dict) = open(&build(&[tex("a")], &OPEN));
    dict.layout = Layout::Legacy;
    assert_eq!(error_of(apply(&res, kind, flags, &dict, &[])), "not a GTA IV texture dictionary");
}

#[test]
fn a_dictionary_with_unreadable_textures_is_not_rewritten() {
    let (res, kind, flags, mut dict) = open(&build(&[tex("a")], &OPEN));
    dict.errors.push("texture #1: broken".into());
    let msg = error_of(apply(&res, kind, flags, &dict, &[]));
    assert_eq!(msg, "dictionary has unreadable textures (texture #1: broken); refusing to rewrite it");
}

#[test]
fn replacements_gta_iv_cannot_take_are_refused() {
    let (res, kind, flags, dict) = open(&build(&[tex("a")], &OPEN));
    let run = |t: Texture| error_of(apply(&res, kind, flags, &dict, &[Edit::Set(t)]));
    let short = Texture { data: vec![0; 3], ..texture("a", 4, Format::BC1_UNORM, 0) };
    assert_eq!(run(short), "a: pixel data is shorter than its format and size require");
    let array = Texture { depth: 2, data: vec![0; 16], ..texture("a", 4, Format::BC1_UNORM, 0) };
    assert_eq!(run(array), "a: BC1 textures cannot go into GTA IV");
    assert_eq!(run(texture("a", 4, Format::BC6H_UF16, 0)), "a: BC6H_UF16 textures cannot go into GTA IV");
}

#[test]
fn removing_a_missing_texture_names_it() {
    let (res, kind, flags, dict) = open(&build(&[tex("a")], &OPEN));
    assert_eq!(error_of(apply(&res, kind, flags, &dict, &[Edit::Remove("zzz".into())])), "zzz: no such texture");
}

#[test]
fn adding_to_an_empty_dictionary_needs_a_template() {
    let (res, kind, flags, dict) = open(&build(&[], &OPEN));
    let edits = [Edit::Set(texture("a", 4, Format::BC1_UNORM, 1))];
    let msg = error_of(apply(&res, kind, flags, &dict, &edits));
    assert_eq!(msg, "cannot add a texture to an empty dictionary (no template texture)");
}

#[test]
fn a_texture_a_shader_uses_cannot_be_removed_but_others_can() {
    let (res, kind, flags, dict) = open(&build(&[tex("a"), tex("b")], &OPEN));
    let used = dict.textures.iter().position(|t| t.name == "a").unwrap();
    let used_addr = res.u32(res.u32(Resource::ROOT + 0x18).unwrap() as u64 + used as u64 * 4).unwrap() as u64;
    let in_use = [(used_addr, "gta_default".to_string())];
    let edits = [Edit::Remove("A".into())];
    let msg = error_of(apply_embedded(&res, kind, flags, Resource::ROOT, &in_use, &dict, &edits));
    assert_eq!(msg, "A is used by the shader gta_default; replace it instead");
    let edits = [Edit::Remove("b".into())];
    let r = apply_embedded(&res, kind, flags, Resource::ROOT, &in_use, &dict, &edits).unwrap();
    assert_eq!((r.replaced, r.added, r.removed), (0, 0, 1));
}

#[test]
fn a_rebuild_without_edits_keeps_every_texture() {
    let (res, kind, flags, dict) = open(&build(&[tex("a"), Tex { data: vec![0xCD; 8], ..tex("b") }], &OPEN));
    let (_, _, _, back) = open(&rebuild(&res, kind, flags, &dict).unwrap());
    assert_eq!(names(&back), ["a", "b"]);
    for t in &back.textures {
        let before = dict.textures.iter().find(|o| o.name == t.name).unwrap();
        assert_eq!((t.data.clone(), t.format, t.width), (before.data.clone(), before.format, before.width));
    }
}

#[test]
fn rebuilt_pixel_data_is_aligned_to_256_bytes() {
    let (res, kind, flags, dict) = open(&build(&[tex("a"), tex("b"), tex("c")], &OPEN));
    let (_, _, _, back) = open(&rebuild(&res, kind, flags, &dict).unwrap());
    let mut offsets: Vec<u64> = back.stored.iter().map(|s| s.data_ptr - 0x6000_0000).collect();
    offsets.sort_unstable();
    assert_eq!(offsets, [0, 256, 512]);
}

#[test]
fn replaced_textures_get_new_shape_fields_and_keep_their_name() {
    let (res, kind, flags, dict) = open(&build(&[tex("Stone")], &OPEN));
    let new = Texture { levels: 1, ..texture("STONE", 8, Format::B8G8R8A8_UNORM, 6) };
    let r = apply(&res, kind, flags, &dict, &[Edit::Set(new)]).unwrap();
    assert_eq!((r.replaced, r.added, r.removed, r.in_place), (1, 0, 0, false));
    let (res2, _, _, back) = open(&r.file);
    assert_eq!(back.textures[0].name, "Stone");
    let t = res2.u32(res2.u32(Resource::ROOT + 0x18).unwrap() as u64).unwrap() as u64;
    assert_eq!(res2.u32(t + 0x20).unwrap(), 21);
    assert_eq!(res2.u16(t + 0x24).unwrap(), 32);
    assert_eq!((res2.u16(t + 0x1C).unwrap(), res2.u16(t + 0x1E).unwrap(), res2.u8(t + 0x27).unwrap()), (8, 8, 1));
}

#[test]
fn an_added_texture_copies_the_template_with_its_own_name_and_clear_chain_pointers() {
    let (res, kind, flags, dict) = open(&build(&[tex("a")], &OPEN));
    let edits = [Edit::Set(texture("moss", 4, Format::BC1_UNORM, 9))];
    let r = apply(&res, kind, flags, &dict, &edits).unwrap();
    assert_eq!((r.replaced, r.added, r.removed), (0, 1, 0));
    let (res2, _, _, back) = open(&r.file);
    assert_eq!(names(&back), ["a", "moss"]);
    let i = back.textures.iter().position(|t| t.name == "moss").unwrap();
    let t = res2.u32(res2.u32(Resource::ROOT + 0x18).unwrap() as u64 + i as u64 * 4).unwrap() as u64;
    assert_eq!(res2.string(res2.u32(t + 0x14).unwrap() as u64).unwrap(), "pack:/moss.dds");
    assert_eq!(res2.u32(t + 0x40).unwrap(), 0);
    assert_eq!(res2.u32(t + 0x44).unwrap(), 0);
    let old = back.textures.iter().position(|t| t.name == "a").unwrap();
    let t = res2.u32(res2.u32(Resource::ROOT + 0x18).unwrap() as u64 + old as u64 * 4).unwrap() as u64;
    assert_eq!(res2.u32(t + 0x40).unwrap(), 0x1111_1111);
}

#[test]
fn dictionaries_with_the_data_pointer_at_0x44_keep_it_there() {
    let old = Layout4 { capacity: 8, data_field: 0x44 };
    let (res, kind, flags, dict) = open(&build(&[Tex { data: vec![0x77; 8], ..tex("a") }], &old));
    assert_eq!(dict.textures[0].data, vec![0x77; 8]);
    let edits = [Edit::Set(texture("a", 8, Format::BC1_UNORM, 5)), Edit::Set(texture("b", 4, Format::BC1_UNORM, 6))];
    let r = apply(&res, kind, flags, &dict, &edits).unwrap();
    let (_, _, _, back) = open(&r.file);
    let a = back.textures.iter().find(|t| t.name == "a").unwrap();
    let b = back.textures.iter().find(|t| t.name == "b").unwrap();
    assert_eq!((a.width, a.data[0], b.data[0]), (8, 5, 6));
}

#[test]
fn lists_that_fit_are_rewritten_where_they_are_and_larger_ones_move() {
    let tight = Layout4 { capacity: 1, data_field: 0x48 };
    let (res, kind, flags, dict) = open(&build(&[tex("a")], &tight));
    let list_before = res.u32(Resource::ROOT + 0x18).unwrap();
    let edits = [Edit::Set(texture("b", 4, Format::BC1_UNORM, 1)), Edit::Set(texture("c", 4, Format::BC1_UNORM, 1))];
    let r = apply(&res, kind, flags, &dict, &edits).unwrap();
    let (res2, kind2, flags2, back) = open(&r.file);
    assert_eq!(names(&back), ["a", "b", "c"]);
    assert_ne!(res2.u32(Resource::ROOT + 0x18).unwrap(), list_before);
    assert_eq!(res2.u16(Resource::ROOT + 0x1E).unwrap(), 3);
    assert_eq!(res2.u16(Resource::ROOT + 0x16).unwrap(), 3);

    let list_moved = res2.u32(Resource::ROOT + 0x18).unwrap();
    let r = apply(&res2, kind2, flags2, &back, &[Edit::Remove("b".into())]).unwrap();
    let (res3, _, _, back3) = open(&r.file);
    assert_eq!(names(&back3), ["a", "c"]);
    assert_eq!(res3.u32(Resource::ROOT + 0x18).unwrap(), list_moved);
    assert_eq!(res3.u16(Resource::ROOT + 0x1C).unwrap(), 2);
    assert_eq!(res3.u16(Resource::ROOT + 0x1E).unwrap(), 3);
}

#[test]
fn an_in_place_edit_keeps_the_flags_and_both_memories_the_same_size() {
    let (res, kind, flags, dict) = open(&build(&[tex("a")], &OPEN));
    let r = apply(&res, kind, flags, &dict, &[Edit::Set(texture("a", 4, Format::BC1_UNORM, 0x42))]).unwrap();
    assert_eq!((r.in_place, r.replaced), (true, 1));
    let (res2, kind2, flags2, back) = open(&r.file);
    assert_eq!((kind2, flags2), (kind, flags));
    assert_eq!(res2.system, res.system);
    assert_eq!(back.textures[0].data, vec![0x42; 8]);
}

/// Pixel data across two pages is torn apart when the game loads it (the pages go to places of their own).
#[test]
fn no_texture_crosses_a_page_after_an_edit() {
    let (res, kind, flags, dict) = open(&build(&[tex("a"), tex("b")], &OPEN));
    let sizes = [64, 128, 64, 256, 32, 128, 256, 16, 64, 128];
    let edits: Vec<Edit> = sizes
        .iter()
        .enumerate()
        .map(|(i, &size)| Edit::Set(texture(&format!("t{i}"), size, Format::BC1_UNORM, i as u8)))
        .collect();
    let in_pages = |file: &[u8]| {
        let (_, _, flags, back) = open(file);
        let pages = rage_resource::rsc5::Pages::graphics(flags);
        assert!(pages.number() > 1);
        for (t, s) in back.textures.iter().zip(&back.stored) {
            let at = (s.data_ptr - 0x6000_0000) as usize;
            assert!(pages.contain(at..at + t.data.len()), "{} crosses a page of {pages:?}", t.name);
        }
        assert_eq!(back.textures.len(), 12);
    };
    in_pages(&apply(&res, kind, flags, &dict, &edits).unwrap().file);
    in_pages(&apply_embedded(&res, kind, flags, Resource::ROOT, &[], &dict, &edits).unwrap().file);
}
