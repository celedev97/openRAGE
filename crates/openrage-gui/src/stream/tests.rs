use std::sync::{Arc, Condvar, Mutex};

use openrage_app::models::LoadedModel;
use rage_formats::drawable::{Drawable, Mesh, Shader, param};
use rage_formats::math;
use rage_formats::texture::{Dimension, Format, Texture};

use super::*;

const WATER_SHADER: &str = "water_pond";
const DECAL_SHADER: &str = "decal_dirt";
const PLAIN_SHADER: &str = "concrete_flat";
const LAMP_SHADER: &str = "emissive_lamp";
const WALL_SHADER: &str = "building_wall";

fn hash(name: &str) -> u32 {
    rage_formats::names::register([name]);
    rage_core::hash::joaat(name)
}

fn texture(name: &str) -> Arc<Texture> {
    Arc::new(Texture {
        name: name.into(),
        width: 1,
        height: 1,
        depth: 1,
        levels: 1,
        format: Format::B8G8R8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: vec![255; 4],
    })
}

/// A model whose shaders have the given names; `textured` ones get a colour texture of their own.
fn preview(name: &str, shaders: &[(&str, bool)]) -> Arc<ModelPreview> {
    let shader = |(shader, textured): &(&str, bool)| {
        let texture_name = format!("{shader}_tex");
        Shader {
            name_hash: hash(shader),
            textures: if *textured { vec![texture_name.clone()] } else { Vec::new() },
            samplers: if *textured { vec![(param::DIFFUSE_TEX, texture_name)] } else { Vec::new() },
            ..Default::default()
        }
    };
    let drawable = Drawable {
        meshes: vec![Mesh { positions: vec![[0.0; 3]; 3], indices: vec![0, 1, 2], ..Mesh::default() }],
        shaders: shaders.iter().map(shader).collect(),
        ..Drawable::default()
    };
    let mut loaded = LoadedModel::from_drawables(vec![(name.to_owned(), drawable)]);
    let shared = shaders.iter().filter(|(_, textured)| *textured).map(|(s, _)| texture(&format!("{s}_tex"))).collect();
    loaded.set_shared(shared);
    let look = std::sync::RwLock::new(loaded.default_look());
    let materials = render::Materials::new(&loaded);
    Arc::new(ModelPreview { loaded, look, materials, name: name.to_owned() })
}

pub(super) fn plain_preview() -> Arc<ModelPreview> {
    preview("rock", &[(PLAIN_SHADER, false)])
}

pub(super) fn at(x: f32, y: f32, z: f32) -> Mat4 {
    math::from_trs([x, y, z], [0.0, 0.0, 0.0, 1.0], [1.0; 3])
}

fn kept_model(drawn: u64, far: bool, best: bool) -> Kept {
    Kept { drawn, best, ..kept(plain_preview(), far, true) }
}

#[test]
fn water_shaders_get_the_water_colour_and_mark() {
    let model = preview("pond", &[(WATER_SHADER, true)]);
    let look = scene_look(&model, true);
    assert_eq!(look.materials[0].tint, [0.16, 0.3, 0.36, crate::gpu::WATER]);
    assert!(look.materials[0].visible);
}

#[test]
fn an_untextured_material_of_a_model_named_water_is_water() {
    let model = preview("Harbour_WATER_01", &[(PLAIN_SHADER, false)]);
    let look = scene_look(&model, true);
    assert_eq!(look.materials[0].tint, [0.16, 0.3, 0.36, crate::gpu::WATER]);
}

#[test]
fn a_prop_named_after_water_is_no_water() {
    let look = scene_look(&preview("prop_am_crate_water_01a_batchlod", &[(PLAIN_SHADER, false)]), false);
    assert_ne!(look.materials[0].tint[3], crate::gpu::WATER);
    assert!(look.materials[0].visible);
}

#[test]
fn levels_of_detail_are_tinted_and_close_objects_keep_their_colours() {
    let (near, far) = (plain_preview(), plain_preview());
    let looks = [scene_look(&near, false), scene_look(&far, false)];
    let mut drawn: Drawn =
        vec![(Arc::clone(&near), looks[0].clone(), Vec::new()), (Arc::clone(&far), looks[1].clone(), Vec::new())];
    let levels = HashMap::from([(1, 0), (2, 2)]);
    colour_levels(&mut drawn, &levels, |p| Some(if Arc::ptr_eq(p, &near) { 1 } else { 2 }));
    assert_eq!(drawn[0].1.materials[0].tint, looks[0].materials[0].tint);
    let (was, now) = (looks[1].materials[0].tint, drawn[1].1.materials[0].tint);
    // Level 2 is yellow: less blue, and what the material is stays.
    assert_eq!(now, [was[0], was[1], was[2] * 0.35, was[3]]);
    assert_eq!([1, 2, 3, 4, 6].map(|l| level_colour(l).is_some()), [true; 5]);
}

#[test]
fn where_water_plants_grow_is_no_water_and_not_drawn() {
    let look = scene_look(&preview("n03_w04_01_waterveg_slod", &[(PLAIN_SHADER, false)]), true);
    assert!(!look.materials[0].visible);
    assert_ne!(look.materials[0].tint[3], crate::gpu::WATER);
}

#[test]
fn the_decal_of_wet_mud_is_wetness_only_where_the_game_means_that() {
    let mut model = preview("track", &[(DECAL_SHADER, true)]);
    Arc::get_mut(&mut model).unwrap().loaded.materials[0].name_hash = 0xec8e_6107;
    assert_eq!(scene_look(&model, true).materials[0].tint[3], crate::gpu::WET, "RDR2");
    assert_ne!(scene_look(&model, false).materials[0].tint[3], crate::gpu::WET, "GTA VI's coloured dirt");
}

#[test]
fn an_untextured_material_is_a_plain_grey() {
    let look = scene_look(&plain_preview(), true);
    assert_eq!(look.materials[0].tint, [0.45, 0.45, 0.44, 1.0]);
    assert!(look.materials[0].visible);
}

#[test]
fn an_untextured_decal_is_hidden() {
    let look = scene_look(&preview("sign", &[(DECAL_SHADER, false)]), true);
    assert!(!look.materials[0].visible);
    assert_eq!(look.materials[0].tint, [0.45, 0.45, 0.44, 1.0]);
}

#[test]
fn a_textured_emissive_material_is_marked_as_a_lamp() {
    let look = scene_look(&preview("lamp", &[(LAMP_SHADER, true), (WALL_SHADER, true)]), true);
    assert_eq!(look.materials[0].tint, [1.0, 1.0, 1.0, crate::gpu::LAMP]);
    assert_eq!(look.materials[1].tint, [1.0; 4]);
}

#[test]
fn only_places_closer_than_seventy_metres_are_near() {
    let eye = [10.0, 0.0, 0.0];
    assert!(near_to(&eye, &at(10.0, 0.0, 69.0)));
    assert!(near_to(&eye, &at(10.0, 40.0, 50.0)));
    assert!(!near_to(&eye, &at(10.0, 0.0, 70.0)));
    assert!(!near_to(&eye, &at(100.0, 0.0, 0.0)));
}

#[test]
fn a_kept_model_starts_unseen_and_without_its_best_textures() {
    let far = kept(plain_preview(), true, true);
    assert!(far.far && !far.best && far.drawn == 0);
    assert_eq!(far.look.materials[0].tint, [0.45, 0.45, 0.44, 1.0]);
    assert!(!kept(plain_preview(), false, true).far);
}

#[test]
fn drawn_models_are_marked_and_those_near_the_camera_could_be_better() {
    let mut models = HashMap::from([
        (1, kept_model(0, false, false)),
        (2, kept_model(0, false, false)),
        (4, kept_model(0, true, true)),
    ]);
    let draw = HashMap::from([
        (1, vec![at(5.0, 0.0, 0.0), at(500.0, 0.0, 0.0)]),
        (2, vec![at(500.0, 0.0, 0.0)]),
        (3, vec![at(1.0, 0.0, 0.0)]),
        (4, vec![at(1.0, 0.0, 0.0)]),
    ]);
    let (drawn, better) = drawn_models(&mut models, draw, &[0.0; 3], 7);
    assert_eq!(drawn.len(), 3, "model 3 is not kept");
    assert_eq!(better, vec![1]);
    assert_eq!([1, 2, 4].map(|m| models[&m].drawn), [7, 7, 7]);
    let places: usize = drawn.iter().map(|(.., places)| places.len()).sum();
    assert_eq!(places, 4);
}

#[test]
fn nothing_is_drawn_without_models() {
    let (drawn, better) =
        drawn_models(&mut HashMap::new(), HashMap::from([(1, vec![at(0.0, 0.0, 0.0)])]), &[0.0; 3], 1);
    assert!(drawn.is_empty() && better.is_empty());
}

#[test]
fn the_models_idle_for_longest_are_dropped_first() {
    let mut models: HashMap<u32, Kept> =
        (0..KEPT as u32 + 3).map(|m| (m, kept_model(u64::from(m) + 1, false, false))).collect();
    models.insert(9000, kept_model(0, true, false));
    models.insert(9001, kept_model(10_000, false, false));
    drop_idle(&mut models, 10_000, KEPT);
    assert_eq!(models.len(), KEPT + 2);
    assert!((0..3).all(|m| !models.contains_key(&m)));
    assert!(models.contains_key(&3));
    assert!(models.contains_key(&9000) && models.contains_key(&9001));
}

#[test]
fn few_idle_models_are_all_kept() {
    let mut models: HashMap<u32, Kept> = (0..KEPT as u32).map(|m| (m, kept_model(1, false, false))).collect();
    drop_idle(&mut models, 5, KEPT);
    assert_eq!(models.len(), KEPT);
}

fn wish() -> Arc<(Mutex<Wish>, Condvar)> {
    Arc::new((Mutex::new(Wish::default()), Condvar::new()))
}

#[test]
fn a_wish_to_stop_ends_the_wait_even_with_a_place_wished() {
    let w = wish();
    {
        let mut now = w.0.lock().unwrap();
        now.stop = true;
        now.from = Some(([1.0; 3], 1.0));
    }
    let mut from = None;
    assert!(!wait_for_wish(&w, &mut from, true));
    assert!(from.is_none());
}

#[test]
fn a_wished_place_is_taken_once() {
    let w = wish();
    w.0.lock().unwrap().from = Some(([1.0, 2.0, 3.0], 2.0));
    let mut from = None;
    assert!(wait_for_wish(&w, &mut from, false));
    assert_eq!(from, Some(([1.0, 2.0, 3.0], 2.0)));
    assert!(w.0.lock().unwrap().from.is_none());
}

#[test]
fn more_to_load_continues_without_a_new_wish() {
    let mut from = Some(([0.0; 3], 1.0));
    assert!(wait_for_wish(&wish(), &mut from, true));
    assert_eq!(from, Some(([0.0; 3], 1.0)));
}

fn stream() -> Stream {
    Stream { wish: wish(), last: None, step: 2.0 }
}

fn wished(s: &Stream) -> Option<From> {
    s.wish.0.lock().unwrap().from
}

#[test]
fn the_first_look_is_passed_on() {
    let mut s = stream();
    s.look_from([1.0, 2.0, 3.0], 1.0);
    assert_eq!(wished(&s), Some(([1.0, 2.0, 3.0], 1.0)));
    assert_eq!(s.last, Some(([1.0, 2.0, 3.0], 1.0)));
}

#[test]
fn small_steps_change_nothing_but_a_new_range_does() {
    let mut s = stream();
    s.look_from([0.0; 3], 1.0);
    s.wish.0.lock().unwrap().from = None;
    s.look_from([1.0, 1.0, 0.0], 1.0);
    assert_eq!(wished(&s), None);
    assert_eq!(s.last, Some(([0.0; 3], 1.0)));
    s.look_from([1.0, 1.0, 0.0], 2.0);
    assert_eq!(wished(&s), Some(([1.0, 1.0, 0.0], 2.0)));
}

#[test]
fn moving_further_than_two_metres_is_passed_on() {
    let mut s = stream();
    s.look_from([0.0; 3], 1.0);
    s.wish.0.lock().unwrap().from = None;
    s.look_from([0.0, 0.0, 2.0], 1.0);
    assert_eq!(wished(&s), None);
    s.look_from([0.0, 2.1, 0.0], 1.0);
    assert_eq!(wished(&s), Some(([0.0, 2.1, 0.0], 1.0)));
}

#[test]
fn dropping_the_stream_asks_the_worker_to_stop() {
    let s = stream();
    let w = Arc::clone(&s.wish);
    drop(s);
    assert!(w.0.lock().unwrap().stop);
}
