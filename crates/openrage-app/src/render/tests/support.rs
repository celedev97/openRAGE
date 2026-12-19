use super::super::*;
use rage_formats::drawable::{Drawable, Mesh, Shader};
use rage_formats::texture::{Dimension, Format};
use rage_formats::ytd::{Layout, TextureDictionary};

pub(super) const W: usize = 32;
pub(super) const LIT: u8 = 229;

pub(super) fn texture(name: &str, w: u32, h: u32, texels: &[[u8; 4]]) -> Texture {
    Texture {
        name: name.into(),
        width: w,
        height: h,
        depth: 1,
        levels: 1,
        format: Format::R8G8B8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: texels.concat(),
    }
}

pub(super) fn dictionary(textures: Vec<Texture>) -> TextureDictionary {
    TextureDictionary {
        textures,
        errors: Vec::new(),
        layout: Layout::Legacy,
        version: 13,
        root: Vec::new(),
        stored: Vec::new(),
    }
}

pub(super) fn shader(hash: u32, samplers: &[(u32, &str)]) -> Shader {
    Shader {
        name_hash: hash,
        textures: samplers.iter().map(|(_, n)| n.to_string()).collect(),
        samplers: samplers.iter().map(|(h, n)| (*h, n.to_string())).collect(),
        ..Default::default()
    }
}

/// A triangle facing the camera of [`view`], around the origin, 4 wide and 4 high.
pub(super) fn triangle(shader: u16, y: f32) -> Mesh {
    Mesh {
        positions: vec![[-2.0, y, -2.0], [2.0, y, -2.0], [0.0, y, 2.0]],
        indices: vec![0, 1, 2],
        shader,
        ..Mesh::default()
    }
}

/// A square of two triangles, 4 wide, with the corners of the texture on its corners.
pub(super) fn quad() -> Mesh {
    Mesh {
        positions: vec![[-2.0, 0.0, 2.0], [2.0, 0.0, 2.0], [-2.0, 0.0, -2.0], [2.0, 0.0, -2.0]],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
        indices: vec![0, 1, 2, 1, 3, 2],
        ..Mesh::default()
    }
}

pub(super) fn model(meshes: Vec<Mesh>, shaders: Vec<Shader>, textures: Vec<Texture>) -> LoadedModel {
    let drawable = Drawable {
        meshes,
        shaders,
        textures: (!textures.is_empty()).then(|| dictionary(textures)),
        ..Drawable::default()
    };
    LoadedModel::from_drawables(vec![("part".into(), drawable)])
}

/// The camera 5 units in front of the origin (along -y), looking at it.
pub(super) fn view() -> Camera {
    fly_camera([0.0, -5.0, 0.0], std::f32::consts::FRAC_PI_2, 0.0, 3.0)
}

pub(super) fn draw(model: &LoadedModel, look: &Look, camera: &Camera) -> Vec<u8> {
    draw_sized(model, look, camera, W)
}

pub(super) fn draw_sized(model: &LoadedModel, look: &Look, camera: &Camera, size: usize) -> Vec<u8> {
    let materials = Materials::new(model);
    render_camera(model, look, &materials, camera, None, size, size)
}

pub(super) fn pixel(image: &[u8], size: usize, x: usize, y: usize) -> [u8; 4] {
    let i = (y * size + x) * 4;
    [image[i], image[i + 1], image[i + 2], image[i + 3]]
}

pub(super) fn covered(image: &[u8]) -> usize {
    image.chunks(4).filter(|p| p[3] != 0).count()
}

pub(super) fn translation(x: f32, y: f32, z: f32) -> math::Mat4 {
    let mut m = math::IDENTITY;
    m[12..15].copy_from_slice(&[x, y, z]);
    m
}
