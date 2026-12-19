use super::super::*;
use rage_formats::texture::Dimension;

pub(super) fn texture(name: &str, w: u32, h: u32, data: Vec<u8>) -> Texture {
    Texture {
        name: name.into(),
        width: w,
        height: h,
        depth: 1,
        levels: 1,
        format: Format::R8G8B8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: 0,
        data,
    }
}

pub(super) fn shader(samplers: &[(u32, &str)]) -> Shader {
    Shader {
        name_hash: 1,
        textures: samplers.iter().map(|(_, n)| n.to_string()).collect(),
        samplers: samplers.iter().map(|(h, n)| (*h, n.to_string())).collect(),
        ..Default::default()
    }
}

/// A vehicle shader: shade `shade`, palette `vpal`.
pub(super) fn vehicle_shader() -> Shader {
    shader(&[(param::LYR0_DIFFUSE_TEX, "shade"), (param::VEH_TINT_PALETTE_TEX, "vpal")])
}

/// Two rows, 3 wide: row 0 ramps red, row 1 is blue.
pub(super) fn vehicle_palette() -> Vec<u8> {
    vec![0, 0, 0, 255, 100, 0, 0, 255, 200, 0, 0, 255, 0, 0, 90, 255, 0, 0, 90, 255, 0, 0, 90, 255]
}

/// Vertex colours whose blue channel holds `slot`.
pub(super) fn slot_colour(slot: u8) -> [f32; 4] {
    [1.0, 1.0, slot as f32 / 255.0, 1.0]
}

/// A mesh of one triangle per slot given.
pub(super) fn mesh_with_slots(slots: &[u8]) -> Mesh {
    Mesh {
        positions: (0..slots.len() * 3).map(|i| [i as f32, 0.0, 0.0]).collect(),
        colors: slots.iter().flat_map(|s| [slot_colour(*s); 3]).collect(),
        indices: (0..slots.len() as u32 * 3).collect(),
        ..Default::default()
    }
}

pub(super) fn drawable(meshes: Vec<Mesh>, shaders: Vec<Shader>, textures: Vec<Texture>) -> Drawable {
    Drawable { meshes, shaders, textures: Some(dictionary(textures)), ..Default::default() }
}
