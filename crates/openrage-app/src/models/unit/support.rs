use rage_formats::drawable::{Bone, Drawable, Mesh, Shader, Skeleton};
use rage_formats::texture::{Dimension, Format, Texture};
use rage_formats::ytd::{Layout, TextureDictionary};

pub(super) fn bone(name: &str, tag: u16, parent: i16, translation: [f32; 3]) -> Bone {
    Bone { name: name.into(), tag, parent, translation, rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3] }
}

pub(super) fn skeleton(bones: Vec<Bone>) -> Skeleton {
    Skeleton { bones }
}

pub(super) fn shader(name_hash: u32, textures: &[&str]) -> Shader {
    Shader {
        name_hash,
        textures: textures.iter().map(|t| t.to_string()).collect(),
        samplers: textures.iter().map(|t| (rage_formats::drawable::param::DIFFUSE_TEX, t.to_string())).collect(),
        ..Default::default()
    }
}

pub(super) fn triangle(shader: u16) -> Mesh {
    Mesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        indices: vec![0, 1, 2],
        shader,
        ..Default::default()
    }
}

pub(super) fn drawable(shaders: Vec<Shader>, meshes: Vec<Mesh>) -> Drawable {
    Drawable { shaders, meshes, ..Default::default() }
}

pub(super) fn texture(name: &str, width: u32, height: u32, rgba: &[u8]) -> Texture {
    Texture {
        name: name.into(),
        width,
        height,
        depth: 1,
        levels: 1,
        format: Format::R8G8B8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data: rgba.to_vec(),
    }
}

pub(super) fn dictionary(textures: Vec<Texture>) -> TextureDictionary {
    TextureDictionary {
        textures,
        errors: Vec::new(),
        layout: Layout::Rdr2,
        version: 0,
        root: Vec::new(),
        stored: Vec::new(),
    }
}

pub(super) fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}
