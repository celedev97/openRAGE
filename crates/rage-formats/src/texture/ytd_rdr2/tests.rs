use super::*;
use crate::texture::ytd::parse_rdr2;

fn texture(name: &str, (width, height): (u32, u32), levels: u32, format: Format) -> Texture {
    let dimension = Dimension::Texture2D;
    let name = name.into();
    filled(Texture { name, width, height, depth: 1, levels, format, dimension, usage: 0, data: Vec::new() })
}

/// The texture with pixel bytes that differ along it and between names.
fn filled(t: Texture) -> Texture {
    let seed = joaat(&t.name) as usize;
    let size = t.expected_size().unwrap();
    Texture { data: (0..size).map(|k| ((k * 31 + k / 256 + seed) % 255) as u8 + 1).collect(), ..t }
}

fn small(name: &str) -> Texture {
    texture(name, (64, 64), 5, Format::BC1_UNORM)
}

fn read(res: &Resource) -> TextureDictionary {
    let dict = parse_rdr2(res).unwrap();
    assert!(dict.errors.is_empty(), "{:?}", dict.errors);
    dict
}

/// The dictionary holds exactly these textures, in order of their names' hashes.
fn assert_textures(res: &Resource, want: &[&Texture]) {
    let dict = read(res);
    let mut want = want.to_vec();
    want.sort_by_key(|t| joaat(&t.name));
    assert_eq!(dict.textures.len(), want.len());
    for (got, want) in dict.textures.iter().zip(want) {
        let of = |t: &Texture| (t.name.clone(), t.width, t.height, t.depth, t.levels, t.format, t.dimension);
        assert_eq!(of(got), of(want));
        assert!(got.data == want.data, "{}: other pixels", want.name);
    }
}

fn error<T>(result: Result<T, ResourceError>) -> String {
    match result {
        Err(e) => e.to_string(),
        Ok(_) => panic!("expected an error"),
    }
}

#[test]
fn a_new_dictionary_is_laid_out_like_the_games_own() {
    let a = small("a");
    let b = texture("Bee", (256, 128), 1, Format::BC7_UNORM);
    let res = create(&[a.clone(), b.clone()]).unwrap();
    assert_textures(&res, &[&a, &b]);
    let root = Resource::ROOT;
    let u32 = |at: u64| res.u32(at).unwrap();
    let u64 = |at: u64| res.u64(at).unwrap();
    assert_eq!((u64(root), u64(root + 0x10), u64(root + 0x18)), (0, 0, 1));
    assert_eq!((u32(root + 0x28), u32(root + 0x38)), (0x2_0002, 0x2_0002));
    // Pages info: one page each, the rest zero.
    let pages = u64(root + 8);
    assert_eq!((u64(pages), u64(pages + 8)), (0, 0x101));
    // The game writes the address of each page after the 16 bytes, so the pointer list may not follow
    // sooner (16 + 8 for each of the two pages). Names and then hashes come after the list.
    let list = u64(root + 0x30);
    assert_eq!(list - pages, 32);
    assert!(u64(root + 0x20) > list);
    let hashes = u64(root + 0x20);
    let mut sorted = [joaat("a"), joaat("bee")];
    sorted.sort_unstable();
    assert_eq!([u32(hashes), u32(hashes + 4)], sorted);
    assert_eq!((res.version, res.system.len() % 16, res.graphics.len() % 16), (2, 0, 0));
    for (t, stored) in read(&res).textures.iter().zip(&read(&res).stored) {
        let s = &stored.template;
        let u32 = |at: usize| u32::from_le_bytes(s[at..at + 4].try_into().unwrap());
        assert_eq!((u32(0x00), u32(0x04), u32(0x10), u32(0x24)), (0x4091_00B0, 1, FLAGS, 0x1_0000));
        assert_eq!(u32(0x08) as usize, rdr2_reserved_blocks(t).unwrap());
        assert_eq!((u32(0x68), u32(0x6C), u32(0x78), s[0x80], s[0x20]), (0x4091_0080, 1, 0x401, 5, 0x0D));
        assert_eq!(stored.data_ptr % 256, 0);
    }
    // The larger texture's pixels come first.
    let largest = read(&res).stored.iter().map(|s| s.data_ptr).min().unwrap();
    let i = read(&res).stored.iter().position(|s| s.data_ptr == largest).unwrap();
    assert_eq!(read(&res).textures[i].name, "Bee");
}

#[test]
fn a_replacement_of_the_same_shape_only_changes_pixels() {
    let res = create(&[small("a"), small("b")]).unwrap();
    let new = Texture { data: small("other").data, ..small("A") };
    let out = apply(&res, &read(&res), &[Edit::Set(new.clone())]).unwrap();
    assert!(out.in_place);
    assert_eq!((out.replaced, out.added, out.removed), (1, 0, 0));
    assert_eq!(out.resource.system, res.system);
    assert_textures(&out.resource, &[&Texture { name: "a".into(), ..new }, &small("b")]);
}

#[test]
fn textures_are_resized_added_and_removed_at_once() {
    let res = create(&[small("a"), small("b"), small("c")]).unwrap();
    let a = texture("A", (512, 1024), 9, Format::BC7_UNORM_SRGB);
    let d = texture("d", (30, 17), 1, Format::R8G8B8A8_UNORM);
    let edits = [Edit::Set(a.clone()), Edit::Remove("B".into()), Edit::Set(d.clone())];
    let out = apply(&res, &read(&res), &edits).unwrap();
    assert_eq!((out.in_place, out.replaced, out.added, out.removed), (false, 1, 1, 1));
    // The name stays as it was spelled.
    assert_textures(&out.resource, &[&Texture { name: "a".into(), ..a }, &small("c"), &d]);
}

#[test]
fn segments_from_64_kb_are_one_page_of_a_multiple_of_it() {
    let large = texture("large", (256, 256), 1, Format::R8G8B8A8_UNORM);
    let res = create(&[large.clone(), small("a")]).unwrap();
    assert_eq!(res.graphics.len(), 0x5_0000);
    let pages = res.u64(Resource::ROOT + 8).unwrap();
    assert_eq!((res.u8(pages + 8).unwrap(), res.u8(pages + 9).unwrap()), (1, 1));
    // Small ones keep their size.
    assert!(create(&[small("a")]).unwrap().graphics.len() < PAGE);
    // Many structures: the system segment too.
    let many: Vec<Texture> = (0..400).map(|i| texture(&format!("t{i}"), (4, 4), 1, Format::BC1_UNORM)).collect();
    let res = create(&many).unwrap();
    assert_eq!(res.system.len() % PAGE, 0);
    assert_textures(&res, &many.iter().collect::<Vec<_>>());
}

#[test]
fn the_space_after_the_pixels_is_zero() {
    let t = texture("t", (20, 12), 1, Format::BC1_UNORM);
    let res = create(std::slice::from_ref(&t)).unwrap();
    assert_eq!(res.graphics.len(), 64 * 8);
    assert_eq!(res.graphics[..120], t.data[..]);
    assert!(res.graphics[120..].iter().all(|&b| b == 0));
}

#[test]
fn a_dictionary_can_lose_its_last_texture_and_get_one_again() {
    let res = create(&[small("a")]).unwrap();
    let empty = apply(&res, &read(&res), &[Edit::Remove("a".into())]).unwrap().resource;
    assert_textures(&empty, &[]);
    // As the game's empty ones: no lists, no graphics memory.
    let root = Resource::ROOT;
    for at in [0x20, 0x28, 0x30, 0x38] {
        assert_eq!(empty.u64(root + at).unwrap(), 0);
    }
    assert!(empty.graphics.is_empty());
    assert_eq!(empty.u64(empty.u64(root + 8).unwrap() + 8).unwrap(), 1);
    let again = apply(&empty, &read(&empty), &[Edit::Set(small("b"))]).unwrap();
    assert_textures(&again.resource, &[&small("b")]);
}

#[test]
fn cubes_arrays_and_volumes_keep_their_kind() {
    let kind = |name: &str, dimension, depth, levels| {
        let t = texture(name, (32, 32), levels, Format::BC1_UNORM);
        filled(Texture { dimension, depth, ..t })
    };
    let cube = kind("cube", Dimension::Cube, 6, 4);
    let array = kind("array", Dimension::Texture2D, 5, 3);
    let volume = kind("volume", Dimension::Texture3D, 9, 1);
    let res = create(&[cube.clone(), array.clone(), volume.clone()]).unwrap();
    assert_textures(&res, &[&cube, &array, &volume]);
    let dict = read(&res);
    for (name, code, view) in [("cube", 2, 0x802), ("array", 1, 0x601), ("volume", 3, 0xA03)] {
        let s = &dict.stored[find_texture(&dict, name).unwrap()].template;
        assert_eq!((s[0x1E], u16::from_le_bytes([s[0x78], s[0x79]])), (code, view), "{name}");
    }
}

#[test]
fn pixels_in_the_system_segment_stay_there() {
    // As a few of the game's: marked by flags, their address below graphics memory.
    let mut res = create(&[small("a"), small("b")]).unwrap();
    let dict = read(&res);
    let i = find_texture(&dict, "a").unwrap();
    let at = res.u64(res.u64(Resource::ROOT + 0x30).unwrap() + i as u64 * 8).unwrap();
    let pixels = res.system.len().next_multiple_of(256);
    res.system.resize(pixels, 0);
    res.system.extend(&dict.textures[i].data);
    res.system.resize(pixels + 0x1000, 0);
    let mut put = |offset: u64, bytes: &[u8]| {
        res.bytes_mut(at + offset, bytes.len()).unwrap().copy_from_slice(bytes);
    };
    put(0x10, &FLAGS_IN_SYSTEM.to_le_bytes());
    put(0x44, &IN_SYSTEM.to_le_bytes());
    put(0x38, &(Resource::ROOT + pixels as u64).to_le_bytes());
    let out = apply(&res, &read(&res), &[Edit::Set(small("c"))]).unwrap().resource;
    assert_textures(&out, &[&small("a"), &small("b"), &small("c")]);
    let dict = read(&out);
    let stored = &dict.stored[find_texture(&dict, "a").unwrap()];
    assert!((Resource::ROOT..GRAPHICS).contains(&stored.data_ptr) && stored.data_ptr.is_multiple_of(256));
    assert_eq!(stored.template[0x10..0x14], FLAGS_IN_SYSTEM.to_le_bytes());
    assert_eq!(stored.template[0x44..0x48], IN_SYSTEM.to_le_bytes());
}

#[test]
fn unknown_fields_and_extra_space_of_kept_textures_survive() {
    let res = create(&[small("a"), small("b")]).unwrap();
    let mut dict = read(&res);
    let i = find_texture(&dict, "a").unwrap();
    dict.stored[i].template[0xA8] = 0x77;
    let blocks = rdr2_reserved_blocks(&dict.textures[i]).unwrap() as u32 + 512;
    dict.stored[i].template[0x08..0x0C].copy_from_slice(&blocks.to_le_bytes());
    let back = read(&rebuild(&dict).unwrap());
    let s = &back.stored[i].template;
    assert_eq!((s[0xA8], &s[0x08..0x0C]), (0x77, &blocks.to_le_bytes()[..]));
    // A texture with other pixels gets the space it needs.
    let new = texture("a", (32, 32), 1, Format::BC1_UNORM);
    let out = read(&apply(&res, &dict, &[Edit::Set(new.clone())]).unwrap().resource);
    let s = &out.stored[i].template;
    assert_eq!(s[0x08..0x0C], (rdr2_reserved_blocks(&new).unwrap() as u32).to_le_bytes());
}

#[test]
fn textures_the_game_could_not_take_are_refused() {
    let base = || texture("t", (64, 64), 1, Format::BC1_UNORM);
    let refused = |t: Texture| error(create(&[t]));
    assert_eq!(refused(Texture { name: String::new(), ..base() }), "\"\" is no name for a texture");
    let err = refused(Texture { format: Format::B5G6R5_UNORM, ..base() });
    assert!(err.starts_with("t: no texture of Red Dead Redemption 2 has the format"), "{err}");
    assert!(err.contains("BC7"), "{err}");
    let err = refused(Texture { width: 0, ..base() });
    assert!(err.contains("is no size for a texture"), "{err}");
    let err = refused(Texture { width: 20_000, ..base() });
    assert!(err.contains("is no size for a texture"), "{err}");
    let err = refused(Texture { width: 62, ..base() });
    assert!(err.contains("multiples of 4"), "{err}");
    assert_eq!(refused(Texture { levels: 8, ..base() }), "t: 8 mip levels; a 64×64 texture has 1 to 7");
    assert_eq!(refused(Texture { levels: 0, ..base() }), "t: 0 mip levels; a 64×64 texture has 1 to 7");
    let err = refused(Texture { dimension: Dimension::Cube, depth: 5, ..base() });
    assert_eq!(err, "t: a cube map of 5 sides instead of 6");
    let err = refused(Texture { dimension: Dimension::Texture3D, depth: 4, levels: 2, ..base() });
    assert!(err.contains("volume textures with mip levels"), "{err}");
    assert_eq!(refused(Texture { depth: 3000, ..base() }), "t: 3000 slices");
    let err = refused(Texture { data: vec![0; 10], ..base() });
    assert!(err.contains("pixel data is shorter"), "{err}");
}

#[test]
fn edits_that_make_no_sense_are_refused() {
    let res = create(&[small("a")]).unwrap();
    let dict = read(&res);
    assert_eq!(error(apply(&res, &dict, &[Edit::Remove("x".into())])), "x: no such texture");
    assert_eq!(error(create(&[small("a"), small("A")])), "a and A are the same name for the game");
    let many: Vec<Texture> = (0..4097).map(|i| texture(&format!("t{i}"), (4, 4), 1, Format::BC1_UNORM)).collect();
    assert_eq!(error(create(&many)), "4097 textures; a dictionary holds at most 4096");
    let broken = TextureDictionary { errors: vec!["texture #0: broken".into()], ..dict.clone() };
    assert!(error(apply(&res, &broken, &[])).starts_with("dictionary has unreadable textures (texture #0"));
    assert!(error(rebuild(&broken)).starts_with("dictionary has unreadable textures"));
    let other = TextureDictionary { layout: Layout::Legacy, ..dict };
    assert_eq!(error(apply(&res, &other, &[])), "not a Red Dead Redemption 2 dictionary (version 2)");
}

#[test]
fn extra_bytes_after_the_pixels_are_left_out() {
    let mut long = small("a");
    long.data.extend([0xEE; 1000]);
    let res = create(&[long]).unwrap();
    assert_textures(&res, &[&small("a")]);
    assert!(!res.graphics.contains(&0xEE) || small("a").data.contains(&0xEE));
}
