//! OBJ models into made-up GTA IV models.

mod common;

use std::collections::HashMap;

use common::{Scratch, write_img};
use openrage_app::obj::{self, ImportOptions, ObjMesh, gta4};
use rage_core::hash::joaat;
use rage_formats::texture::Texture;
use rage_formats::wdr_write as w;
use rage_formats::ydr_write::{Place, texture_from_rgba};
use rage_resource::Resource;
use rage_resource::rsc5::{At, Block, Pages, Rsc5Editor, flags};

const ROOT: u64 = Resource::ROOT;
const DRAWABLE: u32 = 110;

fn block(e: &mut Rsc5Editor, size: usize, fields: &[(usize, u32)]) -> Block {
    let mut data = vec![0u8; size];
    fields.iter().for_each(|(at, v)| data[*at..at + 4].copy_from_slice(&v.to_le_bytes()));
    e.add_system(data)
}

fn name(e: &mut Rsc5Editor, text: &str) -> Block {
    e.add_system(format!("{text}\0").into_bytes())
}

/// A list of one block, its pointer and counts at `at` of `owner`.
fn list_of_one(e: &mut Rsc5Editor, owner: Block, at: usize, item: Block) {
    let list = block(e, 4, &[]);
    e.point(At::In(list, 0), item);
    e.point(At::In(owner, at), list);
    e.set_u32(owner, at + 4, 0x1_0001);
}

/// A drawable at `at`: a triangle with one shader that shows `texture`.
fn drawable(e: &mut Rsc5Editor, at: u64, texture: &str) {
    let shader = block(e, 0x60, &[(0x08, 1 | 1 << 16), (0x1C, 1), (0x20, 0x20)]);
    let params = block(e, 0x20, &[(0x10, joaat("TextureSampler"))]);
    let texture_name = name(e, texture);
    let reference = block(e, 0x20, &[(0x08, 0x0001_0002)]);
    e.point(At::In(reference, 0x14), texture_name);
    e.point(At::In(params, 0), reference);
    for (field, offset) in [(0x14, 0), (0x24, 8), (0x34, 0x10)] {
        e.point_into(At::In(shader, field), params, offset);
    }
    let shader_name = name(e, "gta_default");
    e.point(At::In(shader, 0x44), shader_name);
    let group = block(e, 0x50, &[]);
    list_of_one(e, group, 0x08, shader);
    for field in [0x40, 0x48] {
        let number = block(e, 4, &[]);
        e.point(At::In(group, field), number);
        e.set_u32(group, field + 4, 0x1_0001);
    }
    e.point(At::Kept(at + 0x08), group);

    // Position and texture coordinates.
    let corners = [[0.0f32, 0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 0.0, 1.0]];
    let vertices = e.add_graphics(corners.iter().flatten().flat_map(|v| v.to_le_bytes()).collect());
    let indices = e.add_graphics([0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect());
    let declaration = block(e, 16, &[(0, 0x41), (4, 20 | 2 << 24), (8, 0x5599_6996), (12, 0x6755_5555)]);
    let vertex_buffer = block(e, 0x40, &[(0x04, 3), (0x0C, 20)]);
    e.point(At::In(vertex_buffer, 0x08), vertices);
    e.point(At::In(vertex_buffer, 0x18), vertices);
    e.point(At::In(vertex_buffer, 0x10), declaration);
    let index_buffer = block(e, 0x30, &[(0x04, 3)]);
    e.point(At::In(index_buffer, 0x08), indices);
    let geometry = block(e, 0x50, &[(0x2C, 3), (0x30, 1), (0x34, 3 | 3 << 16), (0x3C, 20)]);
    e.point(At::In(geometry, 0x0C), vertex_buffer);
    e.point(At::In(geometry, 0x1C), index_buffer);
    let model = block(e, 0x1C, &[(0x18, 1 << 16)]);
    list_of_one(e, model, 0x04, geometry);
    let mapping = block(e, 4, &[]);
    e.point(At::In(model, 0x10), mapping);
    let sphere = block(e, 16, &[(12, 2.0f32.to_bits())]);
    e.point(At::In(model, 0x0C), sphere);
    let level = block(e, 8, &[]);
    list_of_one(e, level, 0, model);
    e.point(At::Kept(at + 0x40), level);
}

/// A drawable dictionary of two drawables, or a single drawable.
fn model(dictionary: Option<[&str; 2]>) -> (Resource, u32) {
    let pages = Pages { count: 4, shift: 0 };
    let mut system = vec![0u8; pages.size()];
    let mut put = |at: u64, v: u32| system[at as usize..][..4].copy_from_slice(&v.to_le_bytes());
    let mut places = vec![0];
    if let Some(names) = dictionary {
        places = vec![0x200, 0x300];
        for (i, n) in names.iter().enumerate() {
            put(0x100 + i as u64 * 4, joaat(n));
            put(0x110 + i as u64 * 4, (ROOT + places[i]) as u32);
        }
        for (at, list) in [(0x10, 0x100), (0x18, 0x110)] {
            put(at, (ROOT + list) as u32);
            put(at + 4, 0x2_0002);
        }
    }
    for at in &places {
        // Only the closest level has a distance and a render mask.
        for level in 0..4 {
            put(at + 0x50 + level * 4, 9999f32.to_bits());
            put(at + 0x60 + level * 4, if level == 0 { 1 } else { u32::MAX });
        }
    }
    let res = Resource { version: DRAWABLE, system, graphics: Vec::new() };
    let mut e = Rsc5Editor::new(&res, flags(pages, Pages::default(), 0)).unwrap();
    for at in places {
        drawable(&mut e, ROOT + at, "wood");
    }
    let file = e.build().unwrap();
    (Resource::from_rsc5(&file).unwrap(), rage_resource::rsc5_header(&file).unwrap().1)
}

/// A square per part, each with a material of its own.
fn parts(names: &[&str]) -> Vec<ObjMesh> {
    let mut text = String::from("v 0 0 0\nv 2 0 0\nv 2 2 0\nv 0 2 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\n");
    for n in names {
        text += &format!("o {n}\nusemtl m_{n}\nf 1/1 2/2 3/3 4/4\n");
    }
    obj::read(&text).unwrap()
}

fn sign(material: &str) -> HashMap<String, Texture> {
    HashMap::from([(material.to_owned(), texture_from_rgba("sign", 8, 8, &[200; 256]).unwrap())])
}

const OPTIONS: ImportOptions = ImportOptions { shader: None, drawable: None };

#[test]
fn parts_named_after_a_drawable_replace_it() {
    let (res, flags) = model(Some(["Lamp_A", "lamp_b"]));
    let textures = sign("m_lamp_b");
    let levels = vec![parts(&["lamp_b", "nothing"])];
    let done = gta4::import((&res, flags), "pc/x.img/lamps.wdd", levels, &textures, OPTIONS).unwrap();
    assert_eq!(done.unplaced, ["nothing"]);
    assert_eq!(done.outside.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["sign"]);
    let back = Resource::from_rsc5(&done.file).unwrap();
    let changed = w::read_at(&back, Place::Entry(1)).unwrap();
    assert_eq!((changed.triangle_count(), changed.vertex_count()), (2, 4));
    assert_eq!(changed.shaders.last().unwrap().base_texture(), Some("sign"));
    assert_eq!(changed.bounds_max, [2.0, 0.0, 2.0], "an OBJ's y is up");
    let kept = w::read_at(&back, Place::Entry(0)).unwrap();
    assert_eq!((kept.triangle_count(), kept.shaders.len()), (1, 1));

    // `--drawable` takes what is named after none.
    let options = ImportOptions { shader: None, drawable: Some("lamp_a") };
    let levels = vec![parts(&["anything"])];
    let done = gta4::import((&res, flags), "pc/x.img/lamps.wdd", levels, &HashMap::new(), options).unwrap();
    let back = Resource::from_rsc5(&done.file).unwrap();
    assert_eq!(w::read_at(&back, Place::Entry(0)).unwrap().triangle_count(), 2);
    assert!(done.unplaced.is_empty() && done.outside.is_empty());
}

#[test]
fn a_drawable_takes_every_part_and_its_textures() {
    let (res, flags) = model(None);
    let import = |levels, options| gta4::import((&res, flags), "pc/x.img/lamp.wdr", levels, &sign("m_b"), options);
    let done = import(vec![parts(&["a", "b"])], OPTIONS).unwrap();
    assert!(done.outside.is_empty(), "a drawable has its textures itself");
    let back = w::read_at(&Resource::from_rsc5(&done.file).unwrap(), Place::Main).unwrap();
    assert_eq!(back.triangle_count(), 4);
    assert_eq!(back.textures.unwrap().textures[0].name, "sign");

    let error = |r: anyhow::Result<gta4::Imported>| format!("{:#}", r.err().unwrap());
    assert!(error(import(vec![parts(&["a"]), parts(&["a"])], OPTIONS)).contains("the model has 1"));
    let options = ImportOptions { shader: None, drawable: Some("a") };
    assert!(error(import(vec![parts(&["a"])], options)).contains("--drawable"));
}

#[test]
fn the_dictionary_is_beside_the_model_or_named_by_the_games_lists() {
    let g = Scratch::new("gta4-model-textures");
    g.write("GTAIV.exe", b"");
    g.write("common/data/default.ide", b"objs\nLamp, lamps, 100, 0\nbench, missing, 100, 0\nend\n");
    let files: [(&str, &[u8]); 3] = [("car.wft", b"x"), ("car.wtd", b"x"), ("lamp.wdd", b"x")];
    write_img(&g, "pc/models/cars.img", &files);
    write_img(&g, "pc/data/maps/props.img", &[("lamps.wtd", b"x")]);
    let found = |p: &str| gta4::texture_dictionary(g.path(), p, &[]);
    assert_eq!(found("pc/models/cars.img/car.wft").as_deref(), Some("pc/models/cars.img/car.wtd"));
    assert_eq!(found("pc/models/cars.img/lamp.wdd").as_deref(), Some("pc/data/maps/props.img/lamps.wtd"));
    assert_eq!(found("pc/models/cars.img/bench.wdd"), None);
    // A file that is in no list: the drawables in it are.
    let of = |names: &[&str]| {
        let hashes: Vec<u32> = names.iter().map(|n| joaat(n)).collect();
        gta4::texture_dictionary(g.path(), "pc/models/cars.img/far.wdd", &hashes)
    };
    assert_eq!(of(&["lamp"]).as_deref(), Some("pc/data/maps/props.img/lamps.wtd"));
    assert_eq!(of(&["lamp", "bench"]), None, "two dictionaries");
}

#[test]
fn a_collision_dictionary_needs_to_be_told_which_one() {
    // Hashes only: what is asked for is looked up before any bound is read.
    let pages = Pages { count: 2, shift: 0 };
    let mut system = vec![0u8; pages.size()];
    let mut put = |at: usize, v: u32| system[at..at + 4].copy_from_slice(&v.to_le_bytes());
    for (at, v) in [(0x10, 0x5000_0040), (0x14, 0x2_0002), (0x18, 0x5000_0050), (0x1C, 0x2_0002)] {
        put(at, v);
    }
    put(0x40, joaat("bench"));
    put(0x44, joaat("lamp"));
    let res = Resource { version: 32, system, graphics: Vec::new() };
    let import = |bound| {
        let template = (&res, flags(pages, Pages::default(), 0));
        let done = gta4::import_collision(template, "pc/x.img/props.wbd", &parts(&["a"]), &[], bound);
        format!("{:#}", done.err().unwrap())
    };
    assert!(import(None).contains("--drawable"));
    assert!(import(Some("table")).contains("no collision \"table\""));
    // Found, but these have no bound.
    for name in ["lamp", "1", &format!("{:#x}", joaat("bench"))] {
        assert!(import(Some(name)).contains("no bound to replace"), "{name}");
    }
    assert!(gta4::is_collision("a/b.WBN") && !gta4::is_collision("a/b.wdr"));
}
