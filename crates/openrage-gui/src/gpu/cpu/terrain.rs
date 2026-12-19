use std::sync::Arc;

use openrage_app::models::LoadedModel;
use openrage_app::render::Materials;
use rage_formats::drawable::{Drawable, Mesh, Shader, param, terrain_atlas_name};
use rage_formats::texture::{Dimension, Format, Texture};

use super::support::*;
use crate::ModelPreview;

pub(super) fn plain(name: &str, pixel: [u8; 4]) -> Arc<Texture> {
    Arc::new(Texture {
        name: name.into(),
        width: 4,
        height: 4,
        depth: 1,
        levels: 1,
        format: Format::R8G8B8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: pixel.repeat(16),
    })
}

/// A wall of GTA V's terrain in front of the camera: four layers, mixed by a mask.
fn masked_terrain(layer: [u8; 4]) -> Arc<ModelPreview> {
    let samplers = vec![
        (param::DIFFUSE_TEX, "snow".to_owned()),
        (param::TERRAIN_ATLAS, terrain_atlas_name(["snow"; 4])),
        (param::LOOKUP_SAMPLER, "lookup".to_owned()),
    ];
    let shader =
        Shader { name_hash: 0, textures: vec!["snow".into(), "lookup".into()], samplers, ..Default::default() };
    let mesh = Mesh {
        positions: vec![[-9.0, 3.0, -9.0], [9.0, 3.0, -9.0], [9.0, 3.0, 9.0], [-9.0, 3.0, 9.0]],
        normals: vec![[0.0, -1.0, 0.0]; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        uvs1: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        layer_blend: vec![[0.5, 0.5, 0.5]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Mesh::default()
    };
    let drawable = Drawable { meshes: vec![mesh], shaders: vec![shader], ..Drawable::default() };
    let mut loaded = LoadedModel::from_drawables(vec![("ground".into(), drawable)]);
    loaded.set_shared(vec![plain("snow", layer), plain("lookup", [0, 128, 128, 255])]);
    let look = std::sync::RwLock::new(loaded.default_look());
    let materials = Materials::new(&loaded);
    Arc::new(ModelPreview { loaded, look, materials, name: "ground".into() })
}

/// Machines without a graphics adapter (CI) have nothing to check.
#[test]
fn gta5_terrain_with_a_mask_keeps_the_colour_of_its_layers() {
    let grey = [200, 200, 200, 255];
    let preview = masked_terrain(grey);
    assert!(preview.materials.terrain(0, 0) && !preview.materials.far(0, 0));
    let Some([r, g, b]) = seen(&preview) else {
        return;
    };
    // Once tinted by GTA VI's picture from afar, which it has not: the stand-in of a normal map, violet.
    assert!(r.abs_diff(b) <= 2 && g.abs_diff(b) <= 2 && b.abs_diff(grey[2]) <= 3, "{:?}", [r, g, b]);
}
