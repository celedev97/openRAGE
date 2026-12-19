use std::sync::Arc;

use openrage_app::models::LoadedModel;
use openrage_app::render::Materials;
use rage_formats::drawable::{Drawable, Mesh, Shader, param};

use super::super::*;
use super::support::*;
use super::terrain::plain;
use crate::ModelPreview;

const WALL: [u8; 4] = [200, 200, 200, 255];

/// A wall `away` metres in front of the camera with a decal just before it, which has `picture` and `colour`.
fn decal_on_a_wall(away: f32, decal: MaskDecal, picture: [u8; 4], colour: [f32; 4]) -> Arc<ModelPreview> {
    let square = |y: f32, shader: u16| Mesh {
        positions: vec![[-away, y, -away], [away, y, -away], [away, y, away], [-away, y, away]],
        normals: vec![[0.0, -1.0, 0.0]; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        colors: vec![colour; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
        shader,
        ..Mesh::default()
    };
    let shader = |name: &str, decal| Shader {
        name_hash: rage_core::hash::joaat(name),
        textures: vec![name.into()],
        samplers: vec![(param::DIFFUSE_TEX, name.into())],
        decal,
    };
    let drawable = Drawable {
        meshes: vec![square(away, 0), square(away * 0.99, 1)],
        shaders: vec![shader("wall", None), shader("mask", Some(decal))],
        ..Drawable::default()
    };
    let mut loaded = LoadedModel::from_drawables(vec![("wall".into(), drawable)]);
    loaded.set_shared(vec![plain("wall", WALL), plain("mask", picture)]);
    let look = std::sync::RwLock::new(loaded.default_look());
    let materials = Materials::new(&loaded);
    Arc::new(ModelPreview { loaded, look, materials, name: "wall".into() })
}

fn assert_near(preview: &Arc<ModelPreview>, wanted: [u8; 3], why: &str) {
    if let Some(got) = seen(preview) {
        assert!(got.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 3), "{why}: {got:?}, not {wanted:?}");
    }
}

#[test]
fn dirt_darkens_by_the_channel_its_mask_names() {
    let black = [0.0, 0.0, 0.0, 1.0];
    let red = |mask| decal_on_a_wall(3.0, MaskDecal::Dirt(mask), [128, 0, 255, 255], black);
    assert_near(&red([1.0, 0.0, 0.0]), [100; 3], "half as opaque as its red is bright");
    assert_near(&red([0.0, 1.0, 0.0]), [200; 3], "no green, no dirt");
    assert_near(&red([0.0, 0.0, 1.0]), [0; 3], "all of its blue");
    assert_near(&red([0.5, 0.0, 0.0]), [150; 3], "a fainter mask");
}

#[test]
fn dirt_has_the_colour_and_the_fading_of_its_vertices() {
    let dirt = |colour| decal_on_a_wall(3.0, MaskDecal::Dirt([1.0, 0.0, 0.0]), [255, 0, 0, 255], colour);
    assert_near(&dirt([0.4, 0.2, 0.0, 1.0]), [102, 51, 0], "brown mud");
    assert_near(&dirt([0.0, 0.0, 0.0, 0.5]), [100; 3], "half faded");
}

#[test]
fn a_shadow_for_afar_is_black_there_and_nowhere_else() {
    // Its picture's colour says nothing.
    let shadow = |away| decal_on_a_wall(away, MaskDecal::FarShadow, [255, 0, 0, 128], [1.0; 4]);
    assert_near(&shadow(10.0), [200; 3], "up close the light casts it");
    assert_near(&shadow(95.0), [100; 3], "its alpha");
}

#[test]
fn a_decal_that_only_shines_hides_nothing() {
    assert_near(&decal_on_a_wall(3.0, MaskDecal::Gloss, [255, 0, 0, 255], [1.0; 4]), [200; 3], "the wall alone");
}

#[test]
fn the_marks_of_decals_are_told_from_those_of_ground() {
    let mark = |m: u8| f32::from(m) / 255.0;
    // The bounds in `vs_main`, `decal_base` and `shade`.
    assert!(mark(DIRT) > 0.05 && mark(DIRT) < 0.12);
    assert!(mark(FAR_SHADOW) > 0.12 && mark(FAR_SHADOW) < 0.22);
    assert_eq!(packed([1.0, 0.5, 0.0]), (255 * 65536 + 128 * 256) as f32);
    assert_eq!(packed([2.0, -1.0, 1.0]), (255 * 65536 + 255) as f32, "kept from 0 to 1");
}
