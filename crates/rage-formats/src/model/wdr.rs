//! GTA IV models: drawables (`.wdr`), drawable dictionaries (`.wdd`) and
//! fragments (`.wft`), RSC5 resources with 32-bit pointers.
//!
//! The structures are the 32-bit ancestors of GTA V Legacy's:
//! * drawable: `0x08` shader group, `0x0C` skeleton, `0x20`/`0x30` bounds,
//!   `0x40..0x50` model lists of the four LODs (pointer to {pointer, u16 count});
//! * shader group: `0x04` embedded texture dictionary, `0x08` shaders;
//! * shader: `0x14` parameter data pointers, `0x1C` count, `0x24` parameter
//!   types (0 = texture), `0x28` name hash, `0x34` parameter name hashes,
//!   `0x44` shader name; a texture reference keeps its name at `0x14`;
//! * model: `0x04` geometries, `0x10` shader index per geometry, `0x15`
//!   skinned flag, `0x17` the bone it sits on when it is not skinned (see
//!   [`pieces`]);
//! * geometry: `0x0C` vertex buffer, `0x1C` index buffer, `0x38` bone table
//!   (u16 skeleton indices) with its count at `0x3E`;
//! * vertex buffer: `0x04` count, `0x08` data, `0x0C` stride, `0x10`
//!   declaration (the same as GTA V Legacy's); index buffer: `0x04` count,
//!   `0x08` data (u16);
//! * skeleton: `0x00` bones (0xE0 bytes each: name at `0x00`, parent pointer at
//!   `0x10`, tag at `0x16`, translation at `0x20`, rotation quaternion at
//!   `0x40`), count at `0x14`;
//! * drawable dictionary: `0x10` name hashes, `0x18` drawables;
//! * fragment: `0xB0` name, `0xB4` main drawable, `0xD4` children (each with
//!   its skeleton bone index at `0x0E`, its drawable at `0x90` and the one it
//!   has once damaged at `0x94`), collision
//!   bound at `0xEC` (a composite of one part per child), count of the groups
//!   that break off as one at `0x1F2`, child count at `0x1F3`.

use rage_core::hash::joaat;
use rage_resource::{Resource, ResourceError};

use crate::drawable::{
    Bone, Drawable, Encoding, Mesh, Shader, Skeleton, VertexLayout, bad, floats, legacy_layout, push_attributes, vec3,
};
use crate::ytd;

mod fragment;
pub(in crate::model) mod pieces;

pub use fragment::{fragment_bound, fragment_name, parse_wft, parse_wft_damaged};
use pieces::{Pieces, is_skinned};

/// RSC5 resource types of GTA IV models.
pub const TYPE_DRAWABLE: u32 = 110;
pub const TYPE_FRAGMENT: u32 = 112;

const MAX_GEOMETRIES: u64 = 4096;

pub(super) fn ptr(res: &Resource, at: u64) -> Result<u64, ResourceError> {
    res.u32(at).map(u64::from)
}

/// A non-null pointer that lies inside the resource.
pub(super) fn valid(res: &Resource, p: u64) -> bool {
    p != 0 && res.bytes(p, 1).is_ok()
}

/// A pointer list header (`{pointer, u16 count}`) as addresses.
pub(super) fn pointer_list(res: &Resource, header: u64) -> Result<Vec<u64>, ResourceError> {
    let list = ptr(res, header)?;
    let count = res.u16(header + 4)? as u64;
    if count > MAX_GEOMETRIES {
        return Err(bad(format!("implausible list of {count} entries")));
    }
    if list == 0 {
        return Ok(Vec::new());
    }
    (0..count).map(|i| ptr(res, list + i * 4)).collect()
}

/// The vertex data of a geometry with its layout.
struct Vertices<'a> {
    layout: &'a VertexLayout,
    bytes: &'a [u8],
    stride: usize,
}

impl Vertices<'_> {
    /// Decodes the part of vertex `i` in `slot`, if the layout has it inside the vertex.
    fn attr(&self, slot: Option<(usize, Encoding)>, i: usize) -> Option<[f32; 4]> {
        slot.filter(|(o, e)| o + e.size() <= self.stride).map(|(o, e)| e.decode(&self.bytes[i * self.stride + o..]))
    }

    /// Appends vertex `i`, whose position is stored at `pos`, to `mesh`.
    fn push(&self, mesh: &mut Mesh, pos: (usize, Encoding), i: usize) {
        let layout = self.layout;
        let p = pos.1.decode(&self.bytes[i * self.stride + pos.0..]);
        mesh.positions.push([p[0], p[1], p[2]]);
        push_attributes(mesh, layout, |slot| self.attr(slot, i));
    }

    /// A mesh with the positions and the attributes of `count` vertices (no indices yet).
    fn mesh(&self, count: usize) -> Result<Mesh, ResourceError> {
        let pos = self.layout.position.ok_or_else(|| bad("vertices without positions"))?;
        if pos.0 + pos.1.size() > self.stride {
            return Err(bad("position outside vertex"));
        }
        let mut mesh = Mesh::default();
        for i in 0..count {
            self.push(&mut mesh, pos, i);
        }
        Ok(mesh)
    }
}

/// Blend indices point into the geometry's bone table (skeleton indices).
fn map_bone_indices(res: &Resource, g: u64, mesh: &mut Mesh) -> Result<(), ResourceError> {
    if mesh.bone_indices.is_empty() {
        return Ok(());
    }
    let table = ptr(res, g + 0x38)?;
    let n = res.u16(g + 0x3E)? as u64;
    if valid(res, table) && n > 0 && n <= 1024 {
        let ids: Vec<u16> = (0..n).map(|i| res.u16(table + i * 2)).collect::<Result<_, _>>()?;
        for b in &mut mesh.bone_indices {
            *b = b.map(|i| ids.get(i as usize).copied().unwrap_or(0));
        }
    }
    Ok(())
}

/// The triangle indices of the index buffer at `ib`, none reaching `vertex_count`.
fn read_indices(res: &Resource, ib: u64, vertex_count: usize) -> Result<Vec<u32>, ResourceError> {
    let index_count = res.u32(ib + 0x04)? as usize;
    let ib_bytes = res.bytes(ptr(res, ib + 0x08)?, index_count * 2)?;
    let indices: Vec<u32> = ib_bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c) as u32).collect();
    if indices.iter().any(|&i| i as usize >= vertex_count) {
        return Err(bad("index outside the vertex buffer"));
    }
    Ok(indices)
}

/// The vertex declaration at `vb + 0x10`, for vertices of `stride` bytes.
fn read_layout(res: &Resource, vb: u64, stride: usize) -> Result<VertexLayout, ResourceError> {
    let mut layout = legacy_layout(res, ptr(res, vb + 0x10)?, stride)?;
    // No terrain in four layers: the second colour mixes nothing.
    layout.color1 = None;
    // Blend indices are stored as plain bytes.
    if let Some((o, Encoding::Unorm8x4)) = layout.indices {
        layout.indices = Some((o, Encoding::Uint8x4));
    }
    Ok(layout)
}

/// The vertices of the vertex buffer at `vb` as a mesh without indices, and their number.
fn read_vertices(res: &Resource, vb: u64) -> Result<(Mesh, usize), ResourceError> {
    let count = res.u16(vb + 0x04)? as usize;
    let data = ptr(res, vb + 0x08)?;
    let stride = res.u32(vb + 0x0C)? as usize;
    if stride == 0 || stride > 256 {
        return Err(bad("implausible vertex buffer"));
    }
    let layout = read_layout(res, vb, stride)?;
    let bytes = res.bytes(data, count * stride)?;
    Ok((Vertices { layout: &layout, bytes, stride }.mesh(count)?, count))
}

fn read_geometry(res: &Resource, g: u64) -> Result<Mesh, ResourceError> {
    let vb = ptr(res, g + 0x0C)?;
    let ib = ptr(res, g + 0x1C)?;
    let (mut mesh, count) = read_vertices(res, vb)?;
    map_bone_indices(res, g, &mut mesh)?;
    mesh.indices = read_indices(res, ib, count)?;
    mesh.indices.truncate(mesh.indices.len() / 3 * 3);
    Ok(mesh)
}

fn read_models(res: &Resource, header: u64, pieces: &Pieces, out: &mut Vec<Mesh>) -> Result<(), ResourceError> {
    for model in pointer_list(res, header)? {
        if model == 0 {
            continue;
        }
        let geometries = pointer_list(res, model + 0x04)?;
        let mapping = ptr(res, model + 0x10)?;
        let skinned = res.u8(model + 0x15)? != 0;
        let number = res.u8(model + 0x17)?;
        for (i, g) in geometries.into_iter().enumerate() {
            let mut mesh = read_geometry(res, g)?;
            mesh.shader = if mapping != 0 { res.u16(mapping + i as u64 * 2)? } else { 0 };
            if !skinned {
                mesh.bone_indices.clear();
                mesh.bone_weights.clear();
                pieces.put(&mut mesh, number);
            }
            out.push(mesh);
        }
    }
    Ok(())
}

/// A string at `p`, if it looks like a name.
fn name_at(res: &Resource, p: u64) -> Option<String> {
    let name = res.string(p).ok()?;
    (!name.is_empty() && name.len() < 128 && name.chars().all(|c| c.is_ascii_graphic())).then_some(name)
}

fn read_shaders(res: &Resource, group: u64) -> Result<Vec<Shader>, ResourceError> {
    let mut shaders = Vec::new();
    for s in pointer_list(res, group + 0x08)? {
        shaders.push(read_shader(res, s)?);
    }
    Ok(shaders)
}

fn read_shader(res: &Resource, s: u64) -> Result<Shader, ResourceError> {
    let mut shader = Shader { name_hash: res.u32(s + 0x28)?, ..Default::default() };
    let (params, count, types, hashes) = shader_params(res, s)?;
    for p in 0..count {
        if let Some(name) = texture_param(res, params + p * 4, types + p)? {
            shader.add_sampler(res.u32(hashes + p * 4).unwrap_or(0), name);
        }
        if res.u32(hashes + p * 4).ok() == Some(joaat("matDiffuseColor")) && is_paint(shader.name_hash) {
            shader.name_hash = paint_of(res, ptr(res, params + p * 4)?);
        }
    }
    Ok(shader)
}

/// Vehicle paint: `gta_vehicle_paint1` to `…paint3` (with other textures, not other colours).
fn is_paint(shader: u32) -> bool {
    ["gta_vehicle_paint1", "gta_vehicle_paint2", "gta_vehicle_paint3"].iter().any(|n| joaat(n) == shader)
}

/// The paint shader that stands for the colour a vehicle's paint takes: its
/// `matDiffuseColor` (at `colour`) says `2, n, n` for the vehicle's colour n.
/// So `gta_vehicle_paint1` is always the first colour and `…paint2` the
/// second, whichever of the three the file names; `…paint3` takes neither.
fn paint_of(res: &Resource, colour: u64) -> u32 {
    let value = |i: u64| res.u32(colour + i * 4).map(f32::from_bits).unwrap_or(0.0);
    joaat(match (value(0), value(1)) {
        (2.0, 1.0) => "gta_vehicle_paint1",
        (2.0, 2.0) => "gta_vehicle_paint2",
        _ => "gta_vehicle_paint3",
    })
}

/// Where a shader's parameters are: data pointers, count, types, name hashes.
fn shader_params(res: &Resource, s: u64) -> Result<(u64, u64, u64, u64), ResourceError> {
    Ok((ptr(res, s + 0x14)?, res.u32(s + 0x1C)?.min(128) as u64, ptr(res, s + 0x24)?, ptr(res, s + 0x34)?))
}

/// The texture of the parameter whose data pointer is at `param` and type at `kind`, if it is a set one.
fn texture_param(res: &Resource, param: u64, kind: u64) -> Result<Option<String>, ResourceError> {
    if res.u8(kind)? != 0 {
        return Ok(None);
    }
    let data = ptr(res, param)?;
    if !valid(res, data) {
        return Ok(None);
    }
    let name = ptr(res, data + 0x14).ok().filter(|&n| valid(res, n)).and_then(|n| name_at(res, n));
    Ok(name.map(|name| ytd::gta4_texture_name(&name).to_owned()))
}

/// Name of a shader (`gta_default`, `gta_spec`, …).
pub fn shader_name(res: &Resource, shader: u64) -> Option<String> {
    name_at(res, ptr(res, shader + 0x44).ok()?)
}

const BONE_SIZE: u64 = 0xE0;

/// The index of a bone's parent from its pointer: `-1` unless it is an earlier bone of the list at `bones`.
fn parent_index(parent: u64, bones: u64, i: u64) -> i16 {
    if parent >= bones && (parent - bones).is_multiple_of(BONE_SIZE) && (parent - bones) / BONE_SIZE < i {
        ((parent - bones) / BONE_SIZE) as i16
    } else {
        -1
    }
}

/// Bone `i` of the list at `bones`.
fn read_bone(res: &Resource, bones: u64, i: u64) -> Result<Bone, ResourceError> {
    let b = bones + i * BONE_SIZE;
    let parent = parent_index(ptr(res, b + 0x10)?, bones, i);
    let name_ptr = ptr(res, b)?;
    Ok(Bone {
        name: if valid(res, name_ptr) { res.string(name_ptr).unwrap_or_default() } else { String::new() },
        tag: res.u16(b + 0x16)?,
        parent,
        translation: floats(res, b + 0x20)?,
        rotation: floats(res, b + 0x40)?,
        scale: [1.0; 3],
    })
}

pub(in crate::model) fn read_skeleton(res: &Resource, s: u64) -> Result<Skeleton, ResourceError> {
    let bones = ptr(res, s)?;
    let count = res.u16(s + 0x14)? as u64;
    if !valid(res, bones) || count > 2048 {
        return Err(bad("invalid skeleton"));
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        out.push(read_bone(res, bones, i)?);
    }
    Ok(Skeleton { bones: out })
}

/// Reads the drawable structure at `p`. Pieces on bones of their own come in
/// the drawable's space, bound to their bone.
pub fn read_drawable(res: &Resource, p: u64) -> Result<Drawable, ResourceError> {
    read_drawable_on(res, p, None, !is_skinned(res, p)?)
}

/// Reads the drawable at `p`, of the fragment child on bone `child` if given
/// (in that bone's space); `named`: see [`Pieces`].
pub(in crate::model) fn read_drawable_on(
    res: &Resource,
    p: u64,
    child: Option<usize>,
    named: bool,
) -> Result<Drawable, ResourceError> {
    let mut d = Drawable { bounds_min: vec3(res, p + 0x20)?, bounds_max: vec3(res, p + 0x30)?, ..Default::default() };
    let skel = ptr(res, p + 0x0C)?;
    if valid(res, skel) {
        d.skeleton = read_skeleton(res, skel).ok();
    }
    let pieces = Pieces::new(d.skeleton.as_ref(), child, named);
    let start = super::drawable::first_lod();
    for lod in (start..4).chain(0..start) {
        let header = ptr(res, p + 0x40 + lod * 4)?;
        if valid(res, header) {
            read_models(res, header, &pieces, &mut d.meshes)?;
            if !d.meshes.is_empty() {
                super::drawable::note_lod(lod);
                break;
            }
        }
    }
    let group = ptr(res, p + 0x08)?;
    if valid(res, group) {
        d.shaders = read_shaders(res, group).unwrap_or_default();
        let txd = ptr(res, group + 0x04)?;
        if valid(res, txd) {
            d.textures = ytd::parse_gta4_at(res, txd).ok();
        }
    }
    Ok(d)
}

/// The texture dictionary embedded in a drawable and the texture structures
/// its shaders point at.
#[derive(Debug, Clone)]
pub struct EmbeddedTextures {
    /// Address of the dictionary.
    pub root: u64,
    /// Texture structures in use, with the name of the shader using them.
    pub in_use: Vec<(u64, String)>,
}

/// The textures embedded in the drawable at `p` (a `.wdr` file's root), if any.
pub fn embedded_textures(res: &Resource, p: u64) -> Option<EmbeddedTextures> {
    let group = ptr(res, p + 0x08).ok().filter(|&g| valid(res, g))?;
    let root = ptr(res, group + 0x04).ok().filter(|&t| valid(res, t))?;
    let mut in_use = Vec::new();
    for s in pointer_list(res, group + 0x08).unwrap_or_default() {
        let (Ok(params), Ok(count), Ok(types)) = (ptr(res, s + 0x14), res.u32(s + 0x1C), ptr(res, s + 0x24)) else {
            continue;
        };
        let name = shader_name(res, s).unwrap_or_else(|| format!("{:08X}", res.u32(s + 0x28).unwrap_or(0)));
        for i in 0..count.min(128) as u64 {
            if res.u8(types + i).ok() == Some(0)
                && let Ok(data) = ptr(res, params + i * 4)
                && valid(res, data)
            {
                in_use.push((data, name.clone()));
            }
        }
    }
    Some(EmbeddedTextures { root, in_use })
}

/// A `.wdr` file.
pub fn parse_wdr(res: &Resource) -> Result<Drawable, ResourceError> {
    read_drawable(res, Resource::ROOT)
}

/// A `.wdd` file: (name hash, drawable) pairs.
pub fn parse_wdd(res: &Resource) -> Result<Vec<(u32, Drawable)>, ResourceError> {
    let root = Resource::ROOT;
    let hashes = ptr(res, root + 0x10)?;
    let drawables = pointer_list(res, root + 0x18)?;
    let mut out = Vec::with_capacity(drawables.len());
    for (i, p) in drawables.into_iter().enumerate() {
        let hash = if hashes != 0 { res.u32(hashes + i as u64 * 4)? } else { 0 };
        out.push((hash, read_drawable(res, p)?));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(Vec<u8>);

    impl Mem {
        fn put(&mut self, at: usize, v: u32) {
            self.0[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        fn put16(&mut self, at: usize, v: u16) {
            self.0[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        fn putf(&mut self, at: usize, v: f32) {
            self.put(at, v.to_bits());
        }
    }

    const S: u32 = 0x5000_0000;
    const G: u32 = 0x6000_0000;

    /// A drawable with one triangle (position + uv) and one textured shader.
    fn drawable() -> Resource {
        let mut m = Mem(vec![0; 0x400]);
        m.put(0x08, S + 0x100); // shader group
        m.put(0x40, S + 0x200); // high LOD list header
        // shader group: shaders {ptr, count}
        m.put(0x100 + 0x08, S + 0x120);
        m.put16(0x100 + 0x0C, 1);
        m.put(0x120, S + 0x140);
        // shader
        let sh = 0x140;
        m.put(sh + 0x14, S + 0x1A0); // param data pointers
        m.put(sh + 0x1C, 1);
        m.put(sh + 0x24, S + 0x1A8); // types (0 = texture)
        m.put(sh + 0x28, 0x1234);
        m.put(sh + 0x34, S + 0x1B0); // name hashes
        m.put(0x1A0, S + 0x1C0); // texture reference
        m.put(0x1B0, crate::drawable::param::TEXTURE_SAMPLER);
        m.put(0x1C0 + 0x14, S + 0x1E0);
        m.0[0x1E0..0x1E0 + 6].copy_from_slice(b"brick\0");
        // model list header → model
        m.put(0x200, S + 0x210);
        m.put16(0x204, 1);
        m.put(0x210, S + 0x220);
        let model = 0x220;
        m.put(model + 0x04, S + 0x250); // geometries
        m.put16(model + 0x08, 1);
        m.put(model + 0x10, S + 0x258); // shader mapping (0)
        m.put(0x250, S + 0x260);
        let g = 0x260;
        m.put(g + 0x0C, S + 0x2B0); // vertex buffer
        m.put(g + 0x1C, S + 0x2D0); // index buffer
        let vb = 0x2B0;
        m.put16(vb + 0x04, 3);
        m.put(vb + 0x08, G);
        m.put(vb + 0x0C, 20);
        m.put(vb + 0x10, S + 0x2F0);
        // declaration: position (float3) and uv0 (float2)
        m.put(0x2F0, 1 | 1 << 6);
        m.put(0x2F0 + 8, 6 | 5 << 24);
        let ib = 0x2D0;
        m.put(ib + 0x04, 3);
        m.put(ib + 0x08, G + 60);
        let mut gfx = Mem(vec![0; 66]);
        for (i, p) in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].iter().enumerate() {
            for (k, v) in p.iter().enumerate() {
                gfx.putf(i * 20 + k * 4, *v);
            }
            gfx.putf(i * 20 + 12, i as f32);
        }
        for i in 0..3 {
            gfx.put16(60 + i * 2, i as u16);
        }
        Resource { version: TYPE_DRAWABLE, system: m.0, graphics: gfx.0 }
    }

    #[test]
    fn a_vehicles_paint_is_named_after_the_colour_it_takes() {
        let named = |shader: &str, colour: [f32; 2]| {
            let mut res = drawable();
            let mut m = Mem(std::mem::take(&mut res.system));
            m.put(0x140 + 0x28, joaat(shader));
            m.0[0x1A8] = 1; // a vector
            m.put(0x1B0, joaat("matDiffuseColor"));
            m.putf(0x1C0, colour[0]);
            m.putf(0x1C4, colour[1]);
            res.system = m.0;
            parse_wdr(&res).unwrap().shaders[0].name_hash
        };
        assert_eq!(named("gta_vehicle_paint3", [2.0, 1.0]), joaat("gta_vehicle_paint1"), "the taxi's body");
        assert_eq!(named("gta_vehicle_paint1", [2.0, 2.0]), joaat("gta_vehicle_paint2"));
        assert_eq!(named("gta_vehicle_paint1", [1.0, 1.0]), joaat("gta_vehicle_paint3"), "no colour of the vehicle");
        assert_eq!(named("gta_vehicle_mesh", [2.0, 1.0]), joaat("gta_vehicle_mesh"));
    }

    #[test]
    fn reads_a_drawable() {
        let d = parse_wdr(&drawable()).unwrap();
        assert_eq!(d.meshes.len(), 1);
        let mesh = &d.meshes[0];
        assert_eq!(mesh.positions, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
        assert_eq!(mesh.uvs[2], [2.0, 0.0]);
        assert_eq!(mesh.indices, [0, 1, 2]);
        assert_eq!(d.shaders.len(), 1);
        assert_eq!(d.shaders[0].base_texture(), Some("brick"));
        assert_eq!(d.triangle_count(), 1);
    }
}

#[cfg(test)]
mod more_tests;
