//! Writing drawables (`.ydr`, `.ydd`) and fragments (`.yft`) of GTA V Enhanced
//! and Legacy with new geometry, on top of an existing file as the template.
//!
//! Shaders are the hard part of a drawable: each one expects its own
//! parameter blocks and vertex layout. So nothing of that is invented here:
//! the template's system and graphics memory is kept as it is, at the same
//! addresses (the resource builder puts the first block of each segment at
//! offset 0, so every pointer inside stays valid). New geometries, vertex and
//! index buffers are added behind it, each copied from a template geometry
//! with the same shader (and so its vertex layout), and the drawable's high
//! detail model, level-of-detail lists and bounds are pointed at them. The
//! old geometry stays in the file unused.
//!
//! Enhanced layout used here (measured on the game's drawables; the module
//! `legacy` has what Legacy keeps elsewhere, `levels` the models and masks):
//! * drawable: `0x08` pages info, `0x20` bounding sphere (centre, radius),
//!   `0x30`/`0x40` bounding box (`w` kept), `0x50..0x70` model lists of the
//!   four detail levels, `0x70` their distances;
//! * model list: pointer to the model pointers, count and capacity (u16);
//! * model (0x30): `0x08` geometry pointers, `0x10` count and capacity,
//!   `0x18` bounding boxes (one per geometry, after one around all of them
//!   when there are several; `w` repeats `x`), `0x20` shader index per
//!   geometry (u16), `0x28` skeleton binding;
//! * geometry (0xA0): `0x18` vertex buffer, `0x38` index buffer, `0x58`
//!   index count, `0x5C` triangle count, `0x60` vertex count (u16), `0x70`
//!   stride, `0x78` vertex data;
//! * vertex buffer (0x40): `0x08` count, `0x0C` stride, `0x18` data, `0x30` a
//!   0x20-byte buffer object, `0x38` declaration; index buffer (0x40): `0x08`
//!   count, `0x0C` index size, `0x18` data, `0x30` buffer object;
//! * declaration: 52 offsets (u32), 52 bytes (the stride), 52 DXGI formats;
//!   slots 0 position, 4 normal, 8 tangent, 16/20 blend weights/indices,
//!   24/25 colours, 28–35 texture coordinates;
//! * shader group: `0x08` embedded texture dictionary, `0x10` shader
//!   pointers, `0x18` count and capacity (u16);
//! * shader (0x40): `0x08` constant buffers, `0x10` texture references (one
//!   pointer per texture slot), `0x20` parameter info: number of textures
//!   at 1, of parameters at 4, then (name hash, slot) pairs from 8 (slot kind
//!   in the low two bits, 0 = texture; the rest is the texture index);
//! * texture reference (0x50): a texture without data, `0x28` its name; the
//!   game finds it by name, first in the embedded dictionary;
//! * embedded dictionary: like a `.ytd`'s root (0x40): `0x20` name hashes
//!   (sorted), `0x30` texture pointers, counts at `0x28`/`0x2A`/`0x38`/`0x3A`.
//!
//! With [`NewMaterial`]s, every material gets its own copy of a template
//! shader (so several materials can use the same kind of shader), and
//! materials with a texture get it embedded and bound to the copy's colour
//! slot.

use rage_resource::builder::{BlockId, Builder, Segment};
use rage_resource::{Resource, ResourceError};

use crate::drawable::{
    VERSION_YDR_ENHANCED, VERSION_YDR_ENHANCED_OLD, VERSION_YFT_ENHANCED, VERSION_YFT_LEGACY, param,
};
use crate::texture::{Dimension, Format, Texture};
use crate::ytd::Layout as DictLayout;
use crate::ytd_write::{guess_usage, name_hash, write_fields};

mod fragment;
mod legacy;
mod levels;
mod rdr2;
mod source;

use fragment::{child_drawables, fragment_child_tags};
pub use legacy::slot_of as vertex_slot;
pub use levels::MeshModel;
use levels::{WrittenModel, bucket_bits, by_model, choose_geometry, put_model};
pub use rdr2::{VERSION_YDR_RDR2, is_skinned_rdr2, replace_lods_rdr2, replace_meshes_rdr2, usable_shaders_rdr2};
use source::{Layout, TemplateGeometry, all_geometries, skinned_by_default, template_geometries};
#[cfg(test)]
use source::{format_size, read_layout};

const SYS: u64 = 0x5000_0000;
const GFX: u64 = 0x6000_0000;

const MODEL_SIZE: usize = 0x30;
const GEOMETRY_SIZE: usize = 0xA0;
const BUFFER_SIZE: usize = 0x40;
const BUFFER_OBJECT_SIZE: usize = 0x20;
const SHADER_SIZE: usize = 0x40;
const TEXTURE_REF_SIZE: usize = 0x50;
const DICTIONARY_ROOT_SIZE: usize = 0x40;

/// Most vertices of one geometry (16-bit indices).
pub const MAX_VERTICES: usize = 0xFFFF;

/// A material of the new model: drawn with a copy of one of the template's
/// shaders, optionally with a colour texture of its own.
#[derive(Debug, Clone)]
pub struct NewMaterial {
    /// The template shader to copy.
    pub shader: u16,
    /// Embedded and bound to the copy's colour slot ([`texture_from_rgba`]).
    pub texture: Option<Texture>,
}

/// A colour texture from 8-bit RGBA pixels, block compressed like the
/// game's own: BC1 when every pixel is opaque, BC3 otherwise, with mip levels
/// down to 4 pixels on the short side. Sizes that are not multiples of 4
/// cannot be block compressed and stay uncompressed
/// ([`uncompressed_texture_from_rgba`]).
pub fn texture_from_rgba(name: &str, width: u32, height: u32, rgba: &[u8]) -> Result<Texture, ResourceError> {
    check_pixels(name, width, height, rgba)?;
    if !width.is_multiple_of(4) || !height.is_multiple_of(4) {
        return uncompressed_texture_from_rgba(name, width, height, rgba);
    }
    let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let (format, codec) =
        if opaque { (Format::BC1_UNORM, texpresso::Format::Bc1) } else { (Format::BC3_UNORM, texpresso::Format::Bc3) };
    // Levels while the short side is at least 4 (a whole block).
    let levels = 32 - (width.min(height) / 4).leading_zeros();
    let params = texpresso::Params { algorithm: texpresso::Algorithm::ClusterFit, ..Default::default() };
    let mut data = Vec::new();
    for (w, h, level) in mip_chain(width, height, rgba, levels) {
        let start = data.len();
        data.resize(start + codec.compressed_size(w, h), 0);
        codec.compress(&level, w, h, params, &mut data[start..]);
    }
    Ok(Texture {
        name: name.to_owned(),
        width,
        height,
        depth: 1,
        levels,
        format,
        dimension: Dimension::Texture2D,
        usage: guess_usage(name),
        data,
    })
}

/// A colour texture from 8-bit RGBA pixels, uncompressed: BGRA with all mip
/// levels down to 1 pixel. Exact, but four to eight times the size of
/// [`texture_from_rgba`].
pub fn uncompressed_texture_from_rgba(
    name: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<Texture, ResourceError> {
    check_pixels(name, width, height, rgba)?;
    let levels = 32 - width.min(height).leading_zeros();
    let mut data = Vec::new();
    for (_, _, level) in mip_chain(width, height, rgba, levels) {
        // RGBA → BGRA
        data.extend(level.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]));
    }
    Ok(Texture {
        name: name.to_owned(),
        width,
        height,
        depth: 1,
        levels,
        format: Format::B8G8R8A8_UNORM,
        dimension: Dimension::Texture2D,
        usage: guess_usage(name),
        data,
    })
}

fn check_pixels(name: &str, width: u32, height: u32, rgba: &[u8]) -> Result<(), ResourceError> {
    if width == 0 || height == 0 || width > 8192 || height > 8192 || rgba.len() != (width * height * 4) as usize {
        return Err(bad(format!("texture {name}: {width}×{height} with {} bytes of pixels", rgba.len())));
    }
    Ok(())
}

/// `levels` mip levels of RGBA pixels (width, height, pixels), each half the
/// size of the one before, box filtered.
fn mip_chain(width: u32, height: u32, rgba: &[u8], levels: u32) -> Vec<(usize, usize, Vec<u8>)> {
    let mut out = vec![(width as usize, height as usize, rgba.to_vec())];
    for _ in 1..levels {
        let (w, h, level) = out.last().expect("first level");
        let (w, h) = (*w, *h);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                        sum += u32::from(level[(sy * w + sx) * 4 + c]);
                    }
                    next[(y * nw + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out.push((nw, nh, next));
    }
    out
}

/// A mesh to write: triangles of one shader of the template.
#[derive(Debug, Clone, Default)]
pub struct NewMesh {
    /// Index into the template's shaders.
    pub shader: u16,
    pub positions: Vec<[f32; 3]>,
    /// One per vertex, or empty (then computed from the faces).
    pub normals: Vec<[f32; 3]>,
    /// One per vertex (DirectX convention: v down), or empty.
    pub uvs: Vec<[f32; 2]>,
    /// RGBA 0–1 per vertex, or empty (white).
    pub colors: Vec<[f32; 4]>,
    /// Three per triangle.
    pub indices: Vec<u32>,
    /// The skeleton bone each vertex moves with (index into the skeleton),
    /// for templates whose meshes are skinned (vehicles); empty: the first
    /// bone. Ignored for templates with fixed meshes.
    pub bones: Vec<u16>,
    /// Per vertex, up to four bones it is blended between (peds, clothing),
    /// or empty (then `bones`). Ignored for templates with fixed meshes.
    pub blend: Vec<Blend>,
    /// Values of vertex components by their slot ([`vertex_slot`]), one per
    /// vertex; they take the place of what is computed or given above
    /// (further texture coordinates, the second colour, tangents).
    pub components: Vec<(usize, Vec<[f32; 4]>)>,
    /// The model of its level the mesh belongs to; `None`: the level's one
    /// model, skinned and attached as the template's.
    pub model: Option<MeshModel>,
}

/// A vertex blended between up to four bones of the skeleton (indices into
/// it), with their weights (summing to 1; unused bones get 0).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Blend {
    pub bones: [u16; 4],
    pub weights: [f32; 4],
}

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

/// Whether a resource is a fragment (`.yft`).
pub fn is_fragment(res: &Resource) -> bool {
    matches!(res.version, VERSION_YFT_ENHANCED | VERSION_YFT_LEGACY)
}

/// Reads the drawable structure at `root` of a template.
fn read_drawable(res: &Resource, root: u64) -> Result<crate::drawable::Drawable, ResourceError> {
    crate::drawable::read_drawable(res, root, !legacy::is_legacy(res))
}

/// The drawable of a template: the root of a `.ydr`, the main drawable of
/// a `.yft` (at `0x30` of the fragment).
fn drawable_root(res: &Resource) -> Result<u64, ResourceError> {
    if !is_fragment(res) {
        return Ok(SYS);
    }
    let d = res.u64(SYS + 0x30)?;
    if !(SYS..GFX).contains(&d) {
        return Err(bad("the fragment has no drawable"));
    }
    Ok(d)
}

/// Where in the template meshes go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A `.ydr`'s drawable, a `.yft`'s main drawable (a vehicle's body).
    Main,
    /// The model of a fragment child ([`child_models`]): a vehicle's wheel.
    /// Its meshes are in the space of its bone and use the main drawable's
    /// shaders (material copies go there too).
    Child(usize),
    /// A drawable of a `.ydd` dictionary, by its index.
    Entry(usize),
}

/// A fragment child with a model of its own ([`Place::Child`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ChildModel {
    /// The bone it is drawn on (`wheel_lf`).
    pub bone: String,
    /// The bone's place in model space (column-major); the child's meshes are
    /// in the bone's space.
    pub transform: crate::math::Mat4,
}

/// The children of a fragment that have a model of their own, each model
/// once (the four wheels of a car usually share one, on `wheel_lf`; the
/// game copies it to the other wheel bones). Empty for drawables.
pub fn child_models(template: &Resource) -> Vec<ChildModel> {
    let Ok(children) = child_drawables(template) else { return Vec::new() };
    let Ok(main) = drawable_root(template) else { return Vec::new() };
    let skeleton = read_drawable(template, main).ok().and_then(|d| d.skeleton);
    let world = skeleton.as_ref().map(|s| s.world_transforms()).unwrap_or_default();
    children
        .into_iter()
        .map(|(_, tag)| {
            let bone = skeleton.as_ref().and_then(|s| s.find_tag(tag));
            ChildModel {
                bone: bone
                    .and_then(|k| skeleton.as_ref().map(|s| s.bones[k].name.clone()))
                    .unwrap_or_else(|| format!("part_{tag:04x}")),
                transform: bone.and_then(|k| world.get(k).copied()).unwrap_or(crate::math::IDENTITY),
            }
        })
        .collect()
}

/// The drawables of a `.ydd`: (name hash, drawable).
fn entries(res: &Resource) -> Result<Vec<(u32, u64)>, ResourceError> {
    let hashes = res.u64(SYS + 0x20)?;
    let list = res.u64(SYS + 0x30)?;
    let count = res.u16(SYS + 0x38)? as u64;
    if list == 0 || count > 4096 {
        return Err(bad("not a drawable dictionary"));
    }
    (0..count)
        .map(|i| {
            let d = res.u64(list + i * 8)?;
            if !(SYS..GFX).contains(&d) {
                return Err(bad("the dictionary has a drawable outside system memory"));
            }
            Ok((if hashes != 0 { res.u32(hashes + i * 4)? } else { 0 }, d))
        })
        .collect()
}

/// The name hashes of a `.ydd`'s drawables, in order ([`Place::Entry`]).
pub fn entry_hashes(template: &Resource) -> Result<Vec<u32>, ResourceError> {
    check_template(template)?;
    Ok(entries(template)?.into_iter().map(|(h, _)| h).collect())
}

/// The drawable structure of a place.
fn drawable_at(res: &Resource, place: Place) -> Result<u64, ResourceError> {
    match place {
        Place::Main => drawable_root(res),
        Place::Child(i) => child_drawables(res)?
            .get(i)
            .map(|(d, _)| *d)
            .ok_or_else(|| bad(format!("the fragment has no child model {i}"))),
        Place::Entry(i) => {
            entries(res)?.get(i).map(|(_, d)| *d).ok_or_else(|| bad(format!("the dictionary has no drawable {i}")))
        }
    }
}

/// The shader group a place's meshes use: a fragment child's is the main
/// drawable's.
fn group_at(res: &Resource, place: Place) -> Result<u64, ResourceError> {
    res.u64(group_owner(res, place)? + 0x10)
}

/// The drawable whose shader group a place's meshes use.
fn group_owner(res: &Resource, place: Place) -> Result<u64, ResourceError> {
    if matches!(place, Place::Child(_)) { drawable_root(res) } else { drawable_at(res, place) }
}

/// The shader indices of the template that meshes can use.
pub fn usable_shaders(template: &Resource) -> Result<Vec<u16>, ResourceError> {
    usable_shaders_at(template, Place::Main)
}

/// The shader indices meshes at `place` can use (a fragment child's are
/// indices into the main drawable's shaders).
pub fn usable_shaders_at(template: &Resource, place: Place) -> Result<Vec<u16>, ResourceError> {
    check_template(template)?;
    let mut s: Vec<u16> =
        template_geometries(template, drawable_at(template, place)?)?.into_iter().map(|(s, _)| s).collect();
    s.sort_unstable();
    Ok(s)
}

/// A shader of the template that meshes can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShaderInfo {
    /// Its index among the template's shaders.
    pub index: u16,
    /// The name of its colour texture, if it has one.
    pub texture: Option<String>,
    /// Whether a copy can take a texture of its own (it has a colour slot).
    pub takes_texture: bool,
}

/// The shaders meshes can use ([`usable_shaders`]), with their colour
/// texture and whether a material's texture can be bound to a copy.
pub fn shader_infos(template: &Resource) -> Result<Vec<ShaderInfo>, ResourceError> {
    shader_infos_at(template, Place::Main)
}

/// Like [`shader_infos`], for the meshes at `place`.
pub fn shader_infos_at(template: &Resource, place: Place) -> Result<Vec<ShaderInfo>, ResourceError> {
    let usable = usable_shaders_at(template, place)?;
    let group = group_at(template, place)?;
    let shaders = group_shaders(template, place, group)?;
    let list = if group != 0 { template.u64(group + 0x10)? } else { 0 };
    let mut out = Vec::new();
    for index in usable {
        out.push(shader_info(template, list, &shaders, index)?);
    }
    Ok(out)
}

/// The shaders of the group a place's meshes use, as read (none without a
/// group).
fn group_shaders(template: &Resource, place: Place, group: u64) -> Result<Vec<crate::drawable::Shader>, ResourceError> {
    if group == 0 {
        return Ok(Vec::new());
    }
    Ok(read_drawable(template, group_owner(template, place)?)?.shaders)
}

/// Shader `index` of the shader list at `list` (0: none).
fn shader_info(
    template: &Resource,
    list: u64,
    shaders: &[crate::drawable::Shader],
    index: u16,
) -> Result<ShaderInfo, ResourceError> {
    let ptr = if list != 0 { template.u64(list + u64::from(index) * 8)? } else { 0 };
    let takes_texture = ptr != 0 && has_colour_texture(template, ptr);
    let texture = shaders.get(index as usize).and_then(|s| s.base_texture()).map(str::to_owned);
    Ok(ShaderInfo { index, texture, takes_texture })
}

/// Whether the shader at `ptr` has a colour slot with a texture bound to it.
fn has_colour_texture(template: &Resource, ptr: u64) -> bool {
    if legacy::is_legacy(template) {
        return legacy::colour_slot(template, ptr).is_ok();
    }
    colour_slot(template, ptr).is_ok_and(|slot| {
        template
            .u64(ptr + 0x10)
            .is_ok_and(|refs| refs != 0 && template.u64(refs + slot as u64 * 8).is_ok_and(|r| r != 0))
    })
}

/// The bone names of the template's skeleton when its meshes are skinned
/// (vehicles), so parts can be put on bones ([`NewMesh::bones`]); `None`
/// for templates with fixed meshes.
pub fn skinned_bones(template: &Resource) -> Result<Option<Vec<String>>, ResourceError> {
    check_template(template)?;
    let root = drawable_root(template)?;
    if !template_geometries(template, root)?.iter().any(|(_, t)| t.bones.is_some()) {
        return Ok(None);
    }
    let d = read_drawable(template, root)?;
    Ok(d.skeleton.map(|s| s.bones.into_iter().map(|b| b.name).collect()))
}

/// Whether the meshes at `place` are skinned: their vertices carry bones
/// ([`NewMesh::bones`], [`NewMesh::blend`]).
pub fn is_skinned_at(template: &Resource, place: Place) -> Result<bool, ResourceError> {
    check_template(template)?;
    Ok(template_geometries(template, drawable_at(template, place)?)?.iter().any(|(_, t)| t.bones.is_some()))
}

/// The bones of a fragment that have a model of their own (vehicle wheels,
/// drawn by the fragment's children); empty for drawables. Meshes put on
/// them would be drawn twice.
pub fn bones_with_own_models(template: &Resource) -> Vec<String> {
    if !is_fragment(template) {
        return Vec::new();
    }
    let Ok(d) = drawable_root(template) else { return Vec::new() };
    let Some(skeleton) = read_drawable(template, d).ok().and_then(|d| d.skeleton) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for tag in fragment_child_tags(template).unwrap_or_default() {
        if let Some(k) = skeleton.find_tag(tag) {
            let name = &skeleton.bones[k].name;
            if !name.is_empty() && !out.contains(name) {
                out.push(name.clone());
            }
        }
    }
    add_wheel_bones(&skeleton, &mut out);
    out
}

/// The game puts a vehicle's wheel model on every wheel bone, also those
/// without a child of their own (usually only `wheel_lf` has one).
fn add_wheel_bones(skeleton: &crate::drawable::Skeleton, out: &mut Vec<String>) {
    let is_wheel = |n: &str| {
        let n = n.to_ascii_lowercase();
        n.starts_with("wheel_") && !n.contains("mesh")
    };
    if out.iter().any(|n| is_wheel(n)) {
        for b in &skeleton.bones {
            if is_wheel(&b.name) && !out.contains(&b.name) {
                out.push(b.name.clone());
            }
        }
    }
}

/// The vertex components ([`vertex_slot`]) the template has for meshes at
/// `place`: (shader, skinned, slots), one per vertex layout. Others cannot be
/// written.
pub fn vertex_layouts_at(template: &Resource, place: Place) -> Result<Vec<(u16, bool, Vec<usize>)>, ResourceError> {
    check_template(template)?;
    Ok(all_geometries(template, drawable_at(template, place)?)?
        .into_iter()
        .map(|(s, t)| (s, t.bones.is_some(), t.layout.slots.iter().map(|x| x.0).collect()))
        .collect())
}

/// Reads the drawable at `place` of a drawable resource (a fragment
/// child's meshes in the space of its bone, without shaders of its own).
pub fn read_at(res: &Resource, place: Place) -> Result<crate::drawable::Drawable, ResourceError> {
    check_template(res)?;
    read_drawable(res, drawable_at(res, place)?)
}

/// Reads a written file back as the game would: a `.ydr`'s drawable or a
/// `.yft`'s main drawable.
pub fn read_back(file: &[u8]) -> Result<crate::drawable::Drawable, ResourceError> {
    let res = Resource::from_rsc7(file)?;
    if is_fragment(&res) { crate::drawable::parse_yft(&res) } else { crate::drawable::parse_ydr(&res) }
}

fn check_template(template: &Resource) -> Result<(), ResourceError> {
    const ENHANCED: [u32; 3] = [VERSION_YDR_ENHANCED, VERSION_YFT_ENHANCED, VERSION_YDR_ENHANCED_OLD];
    if !legacy::is_legacy(template) && !ENHANCED.contains(&template.version) {
        return Err(bad(format!(
            "the template is version {}; only GTA V drawables and fragments (Enhanced: versions {VERSION_YDR_ENHANCED} and {VERSION_YFT_ENHANCED}; Legacy: 165 and 162) can be written so far",
            template.version
        )));
    }
    Ok(())
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 1e-12 { [v[0] / l, v[1] / l, v[2] / l] } else { [0.0, 0.0, 1.0] }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Face normals averaged per vertex.
pub(super) fn smooth_normals(m: &NewMesh) -> Vec<[f32; 3]> {
    let mut n = vec![[0.0f32; 3]; m.positions.len()];
    for t in m.indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let f = cross(sub(m.positions[b], m.positions[a]), sub(m.positions[c], m.positions[a]));
        for i in [a, b, c] {
            for k in 0..3 {
                n[i][k] += f[k];
            }
        }
    }
    n.into_iter().map(normalize).collect()
}

/// Tangents from the texture coordinates (`w` is the handedness).
pub(super) fn tangents(m: &NewMesh, normals: &[[f32; 3]]) -> Vec<[f32; 4]> {
    let n = m.positions.len();
    if m.uvs.len() != n {
        return normals
            .iter()
            .map(|nv| {
                let t = normalize(cross(*nv, if nv[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] }));
                [t[0], t[1], t[2], 1.0]
            })
            .collect();
    }
    let (mut tan, mut bit) = (vec![[0.0f32; 3]; n], vec![[0.0f32; 3]; n]);
    for t in m.indices.as_chunks::<3>().0 {
        let [a, b, c] = [t[0] as usize, t[1] as usize, t[2] as usize];
        let (e1, e2) = (sub(m.positions[b], m.positions[a]), sub(m.positions[c], m.positions[a]));
        let (du1, dv1) = (m.uvs[b][0] - m.uvs[a][0], m.uvs[b][1] - m.uvs[a][1]);
        let (du2, dv2) = (m.uvs[c][0] - m.uvs[a][0], m.uvs[c][1] - m.uvs[a][1]);
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / det;
        let sd = [(e1[0] * dv2 - e2[0] * dv1) * r, (e1[1] * dv2 - e2[1] * dv1) * r, (e1[2] * dv2 - e2[2] * dv1) * r];
        let td = [(e2[0] * du1 - e1[0] * du2) * r, (e2[1] * du1 - e1[1] * du2) * r, (e2[2] * du1 - e1[2] * du2) * r];
        for i in [a, b, c] {
            for k in 0..3 {
                tan[i][k] += sd[k];
                bit[i][k] += td[k];
            }
        }
    }
    (0..n)
        .map(|i| {
            let nv = normals[i];
            // Gram-Schmidt against the normal.
            let t = tan[i];
            let d = dot(nv, t);
            let t = normalize([t[0] - nv[0] * d, t[1] - nv[1] * d, t[2] - nv[2] * d]);
            let w = if dot(cross(nv, t), bit[i]) < 0.0 { -1.0 } else { 1.0 };
            [t[0], t[1], t[2], w]
        })
        .collect()
}

/// The nearest 16-bit float (ties away from zero, like the values text
/// files round to).
fn f16_bits(v: f32) -> u16 {
    let sign = ((v.to_bits() >> 16) & 0x8000) as u16;
    let a = v.abs();
    if v.is_nan() {
        return sign | 0x7E00;
    }
    // Below the smallest normal number the steps are 2^-24.
    if a < 6.103_515_6e-5 {
        return sign | (a * 16_777_216.0).round() as u16;
    }
    let bits = a.to_bits() + 0x1000; // carries into the exponent when it must
    let exp = (bits >> 23) as i32 - 127 + 15;
    if exp >= 31 { sign | 0x7C00 } else { sign | ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16 }
}

fn encode(format: u8, v: [f32; 4], out: &mut [u8]) {
    let put_f32 = |out: &mut [u8], n: usize| {
        for (k, x) in v.iter().take(n).enumerate() {
            out[k * 4..k * 4 + 4].copy_from_slice(&x.to_le_bytes());
        }
    };
    match format {
        2 => put_f32(out, 4),
        6 => put_f32(out, 3),
        16 => put_f32(out, 2),
        41 => put_f32(out, 1),
        10 | 34 => {
            let n = if format == 10 { 4 } else { 2 };
            for (k, x) in v.iter().take(n).enumerate() {
                out[k * 2..k * 2 + 2].copy_from_slice(&f16_bits(*x).to_le_bytes());
            }
        }
        28 => {
            for k in 0..4 {
                out[k] = (v[k].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        31 => {
            for k in 0..4 {
                out[k] = (v[k].clamp(-1.0, 1.0) * 127.0).round() as i8 as u8;
            }
        }
        30 => {
            for k in 0..4 {
                out[k] = v[k].clamp(0.0, 255.0) as u8;
            }
        }
        24 => {
            let s10 = |x: f32| ((x.clamp(-1.0, 1.0) * 511.0).round() as i32 as u32) & 0x3FF;
            let a = (v[3].clamp(0.0, 1.0) * 3.0).round() as u32;
            let packed = s10(v[0]) | s10(v[1]) << 10 | s10(v[2]) << 20 | a << 30;
            out[..4].copy_from_slice(&packed.to_le_bytes());
        }
        _ => {}
    }
}

/// The vertices of a mesh in a template layout.
/// `blend`: per vertex, the blend weights and indices into the geometry's
/// bone table (skinned templates).
fn vertex_data(
    m: &NewMesh,
    layout: &Layout,
    stride: usize,
    blend: &[([f32; 4], [u8; 4])],
) -> Result<Vec<u8>, ResourceError> {
    let n = m.positions.len();
    let normals = if m.normals.len() == n { m.normals.clone() } else { smooth_normals(m) };
    let needs_tangents = layout.slots.iter().any(|&(s, _, _)| (8..16).contains(&s));
    let tangents = if needs_tangents { tangents(m, &normals) } else { Vec::new() };
    let source = VertexSource { m, normals: &normals, tangents: &tangents, blend };
    let mut data = vec![0u8; n * stride];
    for i in 0..n {
        let vertex = &mut data[i * stride..(i + 1) * stride];
        for &(slot, off, format) in &layout.slots {
            encode(format, source.value(i, slot)?, &mut vertex[off..]);
        }
    }
    Ok(data)
}

/// What the vertices of a mesh are written from.
struct VertexSource<'a> {
    m: &'a NewMesh,
    normals: &'a [[f32; 3]],
    tangents: &'a [[f32; 4]],
    blend: &'a [([f32; 4], [u8; 4])],
}

impl VertexSource<'_> {
    /// The value of declaration slot `slot` of vertex `i`.
    fn value(&self, i: usize, slot: usize) -> Result<[f32; 4], ResourceError> {
        if let Some((_, v)) = self.m.components.iter().find(|(s, _)| *s == slot) {
            return Ok(v[i]);
        }
        match slot {
            0..=15 => Ok(self.shape_value(i, slot)),
            16..=23 => match self.blend.get(i) {
                Some((w, _)) if slot < 20 => Ok(*w),
                Some((_, b)) => Ok(b.map(f32::from)),
                None => Err(bad("the template's vertices carry bone weights (skinned)")),
            },
            _ => Ok(self.surface_value(i, slot)),
        }
    }

    /// Position, normal, tangent and binormal.
    fn shape_value(&self, i: usize, slot: usize) -> [f32; 4] {
        let (p, nv) = (self.m.positions[i], self.normals[i]);
        match slot {
            0..=3 => [p[0], p[1], p[2], 1.0],
            4..=7 => [nv[0], nv[1], nv[2], 0.0],
            8..=11 => self.tangents[i],
            _ => {
                let t = self.tangents[i];
                let b = cross(nv, [t[0], t[1], t[2]]);
                [b[0] * t[3], b[1] * t[3], b[2] * t[3], 0.0]
            }
        }
    }

    /// Colours and texture coordinates; zeros for any other slot.
    fn surface_value(&self, i: usize, slot: usize) -> [f32; 4] {
        let uv = self.m.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
        match slot {
            24 => self.m.colors.get(i).copied().unwrap_or([1.0; 4]),
            25..=27 => [1.0; 4],
            28..=35 => [uv[0], uv[1], 0.0, 0.0],
            _ => [0.0; 4],
        }
    }
}

fn put_u16(d: &mut [u8], at: usize, v: u16) {
    d[at..at + 2].copy_from_slice(&v.to_le_bytes());
}
fn put_u32(d: &mut [u8], at: usize, v: u32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_f32(d: &mut [u8], at: usize, v: f32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Bounds of a set of points: (min, max).
pub(super) fn bounds<'a>(points: impl Iterator<Item = &'a [f32; 3]>) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for p in points {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    (min, max)
}

/// Writes a box as the game stores it: min, `w` = min x, max, `w` = max x.
fn put_box(d: &mut [u8], at: usize, (min, max): ([f32; 3], [f32; 3])) {
    for k in 0..3 {
        put_f32(d, at + k * 4, min[k]);
        put_f32(d, at + 16 + k * 4, max[k]);
    }
    put_f32(d, at + 12, min[0]);
    put_f32(d, at + 28, max[0]);
}

/// A drawable with `meshes` as its geometry, built on `template` (a `.ydr`,
/// read with [`Resource`]). Every mesh uses one of the template's
/// shaders ([`usable_shaders`]); the result has one detail level.
pub fn replace_meshes(template: &Resource, meshes: &[NewMesh]) -> Result<Vec<u8>, ResourceError> {
    build(template, &[Part { place: Place::Main, lods: &[meshes], materials: None, distances: None }], None)
}

/// Like [`replace_meshes`], but every mesh's `shader` is an index into
/// `materials`: each material gets its own copy of a template shader, with
/// its texture embedded. Textures need a texture structure to copy: from the
/// template's embedded dictionary, else from `donor` (a drawable with one, or
/// a `.ytd`, of the same game version).
pub fn replace_with_materials(
    template: &Resource,
    meshes: &[NewMesh],
    materials: &[NewMaterial],
    donor: Option<&Resource>,
) -> Result<Vec<u8>, ResourceError> {
    build(template, &[Part { place: Place::Main, lods: &[meshes], materials: Some(materials), distances: None }], donor)
}

/// Like [`replace_with_materials`] (or [`replace_meshes`] without
/// `materials`), with one to four detail levels: `lods[0]` is shown close
/// up, each further one from further away. Distances come from the
/// template's levels where it has them (else 50 m, doubling per level); the
/// last level is seen as far as the template's furthest.
pub fn replace_lods(
    template: &Resource,
    lods: &[&[NewMesh]],
    materials: Option<&[NewMaterial]>,
    donor: Option<&Resource>,
) -> Result<Vec<u8>, ResourceError> {
    build(template, &[Part { place: Place::Main, lods, materials, distances: None }], donor)
}

/// New meshes for one place of the template ([`replace_parts`]).
#[derive(Debug, Clone, Copy)]
pub struct Part<'a> {
    pub place: Place,
    /// One to four detail levels, as in [`replace_lods`]; those between the
    /// first and the last may be empty.
    pub lods: &'a [&'a [NewMesh]],
    /// With materials, every mesh's `shader` is an index into them (see
    /// [`replace_with_materials`]); without, a template shader index.
    pub materials: Option<&'a [NewMaterial]>,
    /// How far each level is seen; `None`: from the template, as in
    /// [`replace_lods`]. Fragments keep the template's.
    pub distances: Option<[f32; 4]>,
}

/// Like [`replace_lods`] for several places of one file at once: a vehicle's
/// body and its wheel ([`Place::Child`]), drawables of a `.ydd`
/// ([`Place::Entry`]). Places not given keep their meshes; each place at
/// most once.
pub fn replace_parts(template: &Resource, parts: &[Part], donor: Option<&Resource>) -> Result<Vec<u8>, ResourceError> {
    build(template, parts, donor)
}

/// The drawable (or fragment) `template` with embedded textures replaced
/// (same name, any size or format) or added; everything else stays as it is.
/// The textures are found by name, so shaders bound to a replaced texture
/// show the new one.
pub fn replace_embedded_textures(template: &Resource, textures: &[Texture]) -> Result<Vec<u8>, ResourceError> {
    replace_embedded_textures_at(template, &[(Place::Main, textures)])
}

/// Like [`replace_embedded_textures`], for several places (drawables of a
/// `.ydd`) at once.
pub fn replace_embedded_textures_at(
    template: &Resource,
    places: &[(Place, &[Texture])],
) -> Result<Vec<u8>, ResourceError> {
    check_template(template)?;
    let (mut b, sys) = template_builder(template);
    let mut seen = Vec::new();
    for (place, textures) in places {
        let group = group_at(template, *place)?;
        if group == 0 {
            return Err(bad(at_place(*place, "the model has no shader group".into())));
        }
        if seen.contains(&group) {
            return Err(bad(at_place(*place, "its shaders belong to a place given before".into())));
        }
        seen.push(group);
        set_group_textures(&mut b, sys, template, group, textures)?;
    }
    b.build(template.version)
}

/// Replaces or adds the embedded textures of one shader group.
fn set_group_textures(
    b: &mut Builder,
    sys: BlockId,
    template: &Resource,
    group: u64,
    textures: &[Texture],
) -> Result<(), ResourceError> {
    if legacy::is_legacy(template) {
        return legacy::set_textures(b, sys, template, group, textures, None).map(drop);
    }
    let mut list = Vec::new();
    for t in textures {
        let mut name = t.name.clone().into_bytes();
        name.push(0);
        list.push((t.clone(), b.add(Segment::System, name)));
    }
    add_textures(b, sys, template, group, list, None).map(drop)
}

/// Whether `res` (a drawable, fragment or texture dictionary) has a texture
/// structure that [`replace_with_materials`] can copy (as the `donor`, for a
/// template of the same game version).
pub fn can_donate_textures(res: &Resource) -> bool {
    [DictLayout::Legacy, DictLayout::Enhanced].into_iter().any(|layout| texture_templates(res, layout).is_some())
}

/// The dictionary root and first texture structure of a resource of `layout`:
/// its embedded dictionary (drawable) or its root (texture dictionary).
fn texture_templates(res: &Resource, layout: DictLayout) -> Option<(Vec<u8>, Vec<u8>)> {
    let root = if check_template(res).is_ok() {
        if legacy::dictionary_layout(res) != layout {
            return None;
        }
        let group = res.u64(drawable_root(res).ok()? + 0x10).ok().filter(|&g| g != 0)?;
        res.u64(group + 0x08).ok().filter(|&t| t != 0)?
    } else if res.version == legacy::dictionary_version(layout) {
        SYS
    } else {
        return None;
    };
    texture_templates_in(res, root, layout)
}

/// The first texture structure and the root of the embedded dictionary at `root`.
fn texture_templates_in(res: &Resource, root: u64, layout: DictLayout) -> Option<(Vec<u8>, Vec<u8>)> {
    let count = res.u16(root + 0x38).ok()?;
    if count == 0 {
        return None;
    }
    // The first texture there is (some dictionaries list empty entries).
    let list = res.u64(root + 0x30).ok()?;
    let texture = (0..count as u64)
        .filter_map(|i| res.u64(list + i * 8).ok().filter(|&t| (SYS..GFX).contains(&t)))
        .find_map(|t| res.bytes(t, layout.texture_size()).ok())?
        .to_vec();
    let root = res.bytes(root, DICTIONARY_ROOT_SIZE).ok()?.to_vec();
    Some((root, texture))
}

/// A part, checked and with what writing it needs.
struct Prepared<'a> {
    part: &'a Part<'a>,
    root: u64,
    geometries: Vec<(u16, TemplateGeometry)>,
    /// The shader group its meshes use, and where its material copies start in it.
    group: u64,
    first_material: u16,
    /// Keeps its levels as a fragment does (main drawable of a `.yft`, a child).
    fragment: bool,
    /// Meshes without a model go to the skinned geometries.
    skinned: bool,
}

impl Prepared<'_> {
    /// The template shader a mesh is drawn with (its vertex layout).
    fn source(&self, m: &NewMesh) -> u16 {
        match self.part.materials {
            Some(mats) => mats[m.shader as usize].shader,
            None => m.shader,
        }
    }

    fn template_of(&self, m: &NewMesh) -> &TemplateGeometry {
        let skinned = m.model.map_or(self.skinned, |k| k.skinned);
        choose_geometry(&self.geometries, m, self.source(m), skinned).expect("checked")
    }

    /// The shader index the mesh gets in the file.
    fn output_shader(&self, m: &NewMesh) -> u16 {
        if self.part.materials.is_some() { self.first_material + m.shader } else { m.shader }
    }
}

/// Prefixes a complaint with the place it is about.
fn at_place(place: Place, what: String) -> String {
    match place {
        Place::Main => what,
        Place::Child(i) => format!("child model {i}: {what}"),
        Place::Entry(i) => format!("drawable {i}: {what}"),
    }
}

/// The materials of a part may only use shaders the template has.
fn check_materials(part: &Part, usable: &[u16]) -> Result<(), ResourceError> {
    let Some(mats) = part.materials else { return Ok(()) };
    for (k, mat) in mats.iter().enumerate() {
        if !usable.contains(&mat.shader) {
            return Err(bad(at_place(
                part.place,
                format!("material {k} uses shader {}, the template only has {usable:?}", mat.shader),
            )));
        }
    }
    Ok(())
}

/// A mesh must be drawn with a shader (its own, or its material's) the template has.
fn check_mesh_shader(part: &Part, usable: &[u16], m: &NewMesh, what: &str) -> Result<(), ResourceError> {
    let source = match part.materials {
        Some(mats) => mats.get(m.shader as usize).map(|mat| mat.shader),
        None => Some(m.shader),
    };
    match source {
        Some(s) if usable.contains(&s) => Ok(()),
        _ if part.materials.is_some() => Err(bad(format!("{what} uses material {}, which does not exist", m.shader))),
        _ => Err(bad(format!("{what} uses shader {}, the template only has {usable:?}", m.shader))),
    }
}

/// Whether a per-vertex list is given but not for every one of the `n` vertices.
fn wrong_length(len: usize, n: usize) -> bool {
    len != 0 && len != n
}

fn check_mesh_data(m: &NewMesh, what: &str) -> Result<(), ResourceError> {
    let n = m.positions.len();
    if n == 0 || m.indices.is_empty() || !m.indices.len().is_multiple_of(3) {
        return Err(bad(format!("{what} has no triangles")));
    }
    if n > MAX_VERTICES {
        return Err(bad(format!("{what} has {n} vertices; split it (at most {MAX_VERTICES} per mesh)")));
    }
    if m.indices.iter().any(|&k| k as usize >= n) {
        return Err(bad(format!("{what} has triangles pointing at missing vertices")));
    }
    let lengths = [m.normals.len(), m.uvs.len(), m.colors.len(), m.bones.len(), m.blend.len()];
    if lengths.iter().any(|&len| wrong_length(len, n)) || m.components.iter().any(|(_, v)| v.len() != n) {
        return Err(bad(format!("{what} has per-vertex data of the wrong length")));
    }
    if m.positions.iter().flatten().any(|v| !v.is_finite()) {
        return Err(bad(format!("{what} has positions that are not numbers")));
    }
    Ok(())
}

/// Checks every mesh of the detail levels of a part.
fn check_levels(part: &Part, geometries: &[(u16, TemplateGeometry)]) -> Result<(), ResourceError> {
    let usable = |skinned: bool| -> Vec<u16> {
        geometries.iter().filter(|(_, t)| t.bones.is_some() == skinned).map(|(s, _)| *s).collect()
    };
    let (by_default, usable) = (skinned_by_default(geometries), [usable(false), usable(true)]);
    for (level, meshes) in part.lods.iter().enumerate() {
        for (i, m) in meshes.iter().enumerate() {
            let what = at_place(part.place, format!("level {level}, mesh {i}"));
            let skinned = m.model.map_or(by_default, |k| k.skinned);
            check_mesh_shader(part, &usable[usize::from(skinned)], m, &what)?;
            check_mesh_data(m, &what)?;
        }
    }
    Ok(())
}

fn check_part(template: &Resource, part: &Part) -> Result<(u64, Vec<(u16, TemplateGeometry)>), ResourceError> {
    let lods = part.lods;
    // Levels in between may be empty, as in some of the game's peds.
    let ends_empty = lods.first().is_none_or(|l| l.is_empty()) || lods.last().is_none_or(|l| l.is_empty());
    if ends_empty || lods.len() > 4 {
        return Err(bad(at_place(part.place, "give one to four detail levels, each with meshes".into())));
    }
    let root = drawable_at(template, part.place)?;
    let geometries = all_geometries(template, root)?;
    let usable: Vec<u16> = geometries.iter().map(|(s, _)| *s).collect();
    check_materials(part, &usable)?;
    check_levels(part, &geometries)?;
    Ok((root, geometries))
}

fn build(template: &Resource, parts: &[Part], donor: Option<&Resource>) -> Result<Vec<u8>, ResourceError> {
    check_template(template)?;
    check_places(parts)?;
    // Material copies go to the end of each shader group, part after part.
    let mut groups: Vec<(u64, Vec<NewMaterial>)> = Vec::new();
    let prepared = parts.iter().map(|part| prepare(template, part, &mut groups)).collect::<Result<Vec<_>, _>>()?;

    let (mut b, sys) = template_builder(template);
    add_group_copies(&mut b, sys, template, &groups, donor)?;
    write_parts(&mut b, sys, template, &prepared)?;
    b.build(template.version)
}

/// Writes the meshes of every part.
fn write_parts(b: &mut Builder, sys: BlockId, template: &Resource, prepared: &[Prepared]) -> Result<(), ResourceError> {
    for p in prepared {
        debug_assert!(p.part.materials.is_none() || p.group != 0);
        write_part(b, sys, template, p)?;
    }
    Ok(())
}

/// Adds the material copies of every shader group.
fn add_group_copies(
    b: &mut Builder,
    sys: BlockId,
    template: &Resource,
    groups: &[(u64, Vec<NewMaterial>)],
    donor: Option<&Resource>,
) -> Result<(), ResourceError> {
    for (group, mats) in groups {
        add_materials(b, sys, template, *group, mats, donor)?;
    }
    Ok(())
}

/// There must be parts, each place at most once.
fn check_places(parts: &[Part]) -> Result<(), ResourceError> {
    if parts.is_empty() {
        return Err(bad("nothing to write"));
    }
    for (i, p) in parts.iter().enumerate() {
        if parts[..i].iter().any(|q| q.place == p.place) {
            return Err(bad(format!("{:?} is given twice", p.place)));
        }
    }
    Ok(())
}

/// Checks a part and finds what writing it needs; its materials are added
/// to those of its shader group in `groups`.
fn prepare<'a>(
    template: &Resource,
    part: &'a Part<'a>,
    groups: &mut Vec<(u64, Vec<NewMaterial>)>,
) -> Result<Prepared<'a>, ResourceError> {
    let (root, geometries) = check_part(template, part)?;
    let group = group_at(template, part.place)?;
    let mut first_material = 0;
    if let Some(mats) = part.materials {
        first_material = add_group_materials(template, group, mats, groups)?;
    }
    let fragment = is_fragment(template) && !matches!(part.place, Place::Entry(_));
    let skinned = skinned_by_default(&geometries);
    Ok(Prepared { part, root, geometries, group, first_material, fragment, skinned })
}

/// Adds materials to those copied into shader group `group`; the shader
/// index the first of them gets.
fn add_group_materials(
    template: &Resource,
    group: u64,
    mats: &[NewMaterial],
    groups: &mut Vec<(u64, Vec<NewMaterial>)>,
) -> Result<u16, ResourceError> {
    if group == 0 {
        return Err(bad("the template has no shader group"));
    }
    let k = match groups.iter().position(|(g, _)| *g == group) {
        Some(k) => k,
        None => {
            groups.push((group, Vec::new()));
            groups.len() - 1
        }
    };
    let first_material = template.u16(group + 0x18)? + groups[k].1.len() as u16;
    groups[k].1.extend_from_slice(mats);
    Ok(first_material)
}

/// A builder that starts with the template's memory, which stays where it
/// was: first block of each segment, offset 0. Its system block.
fn template_builder(template: &Resource) -> (Builder, BlockId) {
    let mut b = Builder::new();
    let sys = b.add(Segment::System, template.system.clone());
    if !template.graphics.is_empty() {
        b.add(Segment::Graphics, template.graphics.clone());
    }
    b.add_pages_info(sys, 0x08);
    (b, sys)
}

/// A copy of a template structure; it must lie in system memory.
fn copy_struct(template: &Resource, addr: u64, len: usize) -> Result<Vec<u8>, ResourceError> {
    if !(SYS..GFX).contains(&addr) {
        return Err(bad("template structure outside system memory"));
    }
    Ok(template.bytes(addr, len)?.to_vec())
}

/// The models of a model list (none for no list).
fn models_of(template: &Resource, list: u64) -> Result<Vec<u64>, ResourceError> {
    if list == 0 {
        return Ok(Vec::new());
    }
    let models = template.u64(list)?;
    (0..u64::from(template.u16(list + 8)?)).map(|i| template.u64(models + i * 8)).collect()
}

/// The template's detail levels: models, distance.
struct Levels {
    /// (models, distance) per level.
    list: Vec<(Vec<u64>, f32)>,
    template_levels: usize,
    far: f32,
}

impl Levels {
    fn read(template: &Resource, root_addr: u64) -> Result<Levels, ResourceError> {
        let mut list = Vec::new();
        for k in 0..4u64 {
            let models = models_of(template, template.u64(root_addr + 0x50 + k * 8)?)?;
            let distance = f32::from_le_bytes(template.bytes(root_addr + 0x70 + k * 4, 4)?.try_into().unwrap());
            list.push((models, distance));
        }
        let template_levels = list.iter().take_while(|l| !l.0.is_empty()).count();
        let far = list.iter().map(|l| l.1).fold(0.0f32, f32::max);
        let far = if far > 0.0 { far } else { 9998.0 };
        Ok(Levels { list, template_levels, far })
    }

    /// Distances: the template's where it has a level that is not its last;
    /// 50 m doubling per level otherwise; the last level as far as the
    /// template's furthest.
    fn distances(&self, level_count: usize) -> [f32; 4] {
        let mut distances = [self.far; 4];
        for (level, d) in distances.iter_mut().enumerate().take(level_count - 1) {
            let fallback = 50.0 * (1 << level) as f32;
            *d = if level + 1 < self.template_levels && self.list[level].1 > 0.0 {
                self.list[level].1
            } else {
                fallback.min(self.far)
            };
        }
        distances
    }
}

/// A block of a written geometry and the bounds of its mesh.
type WrittenGeometry = (BlockId, ([f32; 3], [f32; 3]));

/// The vertex buffer of a mesh, copied from its template geometry.
fn write_vertex_buffer(
    b: &mut Builder,
    template: &Resource,
    t: &TemplateGeometry,
    m: &NewMesh,
    vdata: BlockId,
) -> Result<BlockId, ResourceError> {
    if legacy::is_legacy(template) {
        return legacy::write_vertex_buffer(b, template, t, m, vdata);
    }
    let mut vb = copy_struct(template, t.vertex_buffer, BUFFER_SIZE)?;
    put_u32(&mut vb, 0x08, m.positions.len() as u32);
    put_u32(&mut vb, 0x0C, t.stride as u32);
    let vb_obj =
        b.add(Segment::System, copy_struct(template, template.u64(t.vertex_buffer + 0x30)?, BUFFER_OBJECT_SIZE)?);
    let vb = b.add(Segment::System, vb);
    b.pointer(vb, 0x18, vdata, 0);
    b.pointer(vb, 0x30, vb_obj, 0);
    Ok(vb)
}

/// The index buffer of a mesh, copied from its template geometry.
fn write_index_buffer(
    b: &mut Builder,
    template: &Resource,
    t: &TemplateGeometry,
    m: &NewMesh,
    idata: BlockId,
) -> Result<BlockId, ResourceError> {
    if legacy::is_legacy(template) {
        return legacy::write_index_buffer(b, template, t, m, idata);
    }
    let mut ib = copy_struct(template, t.index_buffer, BUFFER_SIZE)?;
    put_u32(&mut ib, 0x08, m.indices.len() as u32);
    put_u32(&mut ib, 0x0C, 2);
    let ib_obj =
        b.add(Segment::System, copy_struct(template, template.u64(t.index_buffer + 0x30)?, BUFFER_OBJECT_SIZE)?);
    let ib = b.add(Segment::System, ib);
    b.pointer(ib, 0x18, idata, 0);
    b.pointer(ib, 0x30, ib_obj, 0);
    Ok(ib)
}

/// Writes one mesh as a geometry of its template geometry.
fn write_mesh(
    b: &mut Builder,
    template: &Resource,
    p: &Prepared,
    m: &NewMesh,
) -> Result<WrittenGeometry, ResourceError> {
    let t = p.template_of(m);
    let (blend, table) = match &t.bones {
        Some(table) => blend_of(m, table)?,
        None => (Vec::new(), None),
    };
    let data = vertex_data(m, &t.layout, t.stride, &blend)?;
    let vdata = b.add(Segment::System, data);
    let mut idx = Vec::with_capacity(m.indices.len() * 2);
    for &k in &m.indices {
        idx.extend_from_slice(&(k as u16).to_le_bytes());
    }
    let idata = b.add(Segment::System, idx);

    let vb = write_vertex_buffer(b, template, t, m, vdata)?;
    let ib = write_index_buffer(b, template, t, m, idata)?;

    let size = if legacy::is_legacy(template) { legacy::GEOMETRY_SIZE } else { GEOMETRY_SIZE };
    let mut g = copy_struct(template, t.geometry, size)?;
    put_u32(&mut g, 0x58, m.indices.len() as u32);
    put_u32(&mut g, 0x5C, (m.indices.len() / 3) as u32);
    put_u16(&mut g, 0x60, m.positions.len() as u16);
    put_u16(&mut g, 0x70, t.stride as u16);
    if let Some(table) = &table {
        put_u16(&mut g, 0x72, table.len() as u16);
    }
    let g = b.add(Segment::System, g);
    b.pointer(g, 0x18, vb, 0);
    b.pointer(g, 0x38, ib, 0);
    b.pointer(g, 0x78, vdata, 0);
    if let Some(table) = table {
        let mut bytes: Vec<u8> = table.iter().flat_map(|k| k.to_le_bytes()).collect();
        bytes.resize(bytes.len().div_ceil(16) * 16, 0);
        let table = b.add(Segment::System, bytes);
        b.pointer(g, 0x68, table, 0);
    }
    Ok((g, bounds(m.positions.iter())))
}

/// The bounding boxes of a model: the total (if more than one mesh), then each mesh's.
fn write_aabbs(b: &mut Builder, meshes: &[&NewMesh], written: &[WrittenGeometry]) -> BlockId {
    let n = meshes.len();
    let all = bounds(meshes.iter().flat_map(|m| &m.positions));
    let box_count = if n > 1 { n + 1 } else { 1 };
    let mut aabbs = vec![0u8; 32 * box_count];
    if n > 1 {
        put_box(&mut aabbs, 0, all);
    }
    for (i, (_, bx)) in written.iter().enumerate() {
        put_box(&mut aabbs, 32 * (i + usize::from(n > 1)), *bx);
    }
    b.add(Segment::System, aabbs)
}

/// One model of a level.
fn write_model(
    b: &mut Builder,
    template: &Resource,
    p: &Prepared,
    levels: &Levels,
    (level, meshes, written): (usize, &[&NewMesh], &[WrittenGeometry]),
) -> Result<WrittenModel, ResourceError> {
    let n = meshes.len();
    // The model: the template's at this level (its flags), else the one
    // the first mesh's template geometry belongs to.
    let first = p.template_of(meshes[0]);
    let of_level = levels.list.get(level).map_or(&[][..], |l| l.0.as_slice());
    let index = meshes[0].model.map_or(0, |k| k.index as usize);
    let source_model = of_level.get(index).or(of_level.first()).copied().filter(|&m| m != 0).unwrap_or(first.model);
    let mut model = copy_struct(template, source_model, MODEL_SIZE)?;
    // A model whose skinning differs from the geometries' (a skinned
    // level model with fixed geometries): the geometries' own model.
    if (template.u32(source_model + 0x28)? >> 8 & 0xFF != 0) != first.bones.is_some() {
        model = copy_struct(template, first.model, MODEL_SIZE)?;
    }
    put_model(&mut model, n, meshes[0].model);
    let sources = meshes.iter().map(|m| p.source(m));
    let buckets = if p.group != 0 { bucket_bits(template, template.u64(p.group + 0x10)?, sources)? } else { 0 };
    let mask = buckets | u32::from(model[0x2C]) << 8;
    let bone = if model[0x29] != 0 { 0 } else { model[0x2B] };
    let pointers = b.add(Segment::System, vec![0u8; 8 * n]);
    for (i, (g, _)) in written.iter().enumerate() {
        b.pointer(pointers, i * 8, *g, 0);
    }
    let aabbs = write_aabbs(b, meshes, written);
    let mut shader_indices = vec![0u8; (2 * n).div_ceil(16) * 16];
    for (i, m) in meshes.iter().enumerate() {
        put_u16(&mut shader_indices, i * 2, p.output_shader(m));
    }
    let shader_indices = b.add(Segment::System, shader_indices);
    let model = b.add(Segment::System, model);
    b.pointer(model, 0x08, pointers, 0);
    b.pointer(model, 0x18, aabbs, 0);
    b.pointer(model, 0x20, shader_indices, 0);
    Ok(WrittenModel { block: model, mask, bone })
}

/// The list of a level's models.
fn write_model_list(b: &mut Builder, models: &[WrittenModel]) -> BlockId {
    let pointers = b.add(Segment::System, vec![0u8; (8 * models.len()).div_ceil(16) * 16]);
    for (i, m) in models.iter().enumerate() {
        b.pointer(pointers, i * 8, m.block, 0);
    }
    let mut list = vec![0u8; 16];
    put_u16(&mut list, 8, models.len() as u16);
    put_u16(&mut list, 10, models.len() as u16);
    let list = b.add(Segment::System, list);
    b.pointer(list, 0, pointers, 0);
    list
}

/// The points of a level's meshes in model space: those of a model attached
/// to a bone are moved by it.
fn points_in_model_space(
    template: &Resource,
    root: u64,
    level: &[NewMesh],
    bones: &[u8],
) -> Result<Vec<[f32; 3]>, ResourceError> {
    let world = if bones.iter().any(|&k| k != 0) {
        read_drawable(template, root)?.skeleton.map(|s| s.world_transforms()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut points = Vec::new();
    for (m, &bone) in level.iter().zip(bones) {
        match world.get(bone as usize).filter(|_| bone != 0) {
            Some(t) => points.extend(m.positions.iter().map(|p| crate::math::transform_point(t, *p))),
            None => points.extend_from_slice(&m.positions),
        }
    }
    Ok(points)
}

/// Writes the bounding sphere and box of the part's first level into its drawable.
fn write_root_bounds(b: &mut Builder, sys: BlockId, root: usize, points: &[[f32; 3]]) {
    let all = bounds(points.iter());
    let centre = [(all.0[0] + all.1[0]) / 2.0, (all.0[1] + all.1[1]) / 2.0, (all.0[2] + all.1[2]) / 2.0];
    let radius = points.iter().map(|p| dot(sub(*p, centre), sub(*p, centre)).sqrt()).fold(0.0f32, f32::max);
    let d = b.data_mut(sys);
    for (k, c) in centre.iter().enumerate() {
        put_f32(d, root + 0x20 + k * 4, *c);
        put_f32(d, root + 0x30 + k * 4, all.0[k]);
        put_f32(d, root + 0x40 + k * 4, all.1[k]);
    }
    put_f32(d, root + 0x2C, radius);
    d[root + 0x50..root + 0x70].fill(0);
}

/// Writes the levels of one part and points its drawable at them.
fn write_part(b: &mut Builder, sys: BlockId, template: &Resource, p: &Prepared) -> Result<(), ResourceError> {
    let lods = p.part.lods;
    let root_addr = p.root;
    let levels = Levels::read(template, root_addr)?;

    // Per level: its model list and mask.
    let mut lists = Vec::new();
    let mut first_bones = vec![0u8; lods[0].len()];
    for (level, meshes) in lods.iter().enumerate() {
        let mut models = Vec::new();
        for group in by_model(meshes) {
            let group_meshes: Vec<&NewMesh> = group.iter().map(|&i| &meshes[i]).collect();
            let mut written = Vec::with_capacity(group.len());
            for m in &group_meshes {
                written.push(write_mesh(b, template, p, m)?);
            }
            let model = write_model(b, template, p, &levels, (level, &group_meshes, &written))?;
            if level == 0 {
                group.iter().for_each(|&i| first_bones[i] = model.bone);
            }
            models.push(model);
        }
        let mask = models.iter().fold(0, |m, x| m | x.mask);
        lists.push(((!models.is_empty()).then(|| write_model_list(b, &models)), mask));
    }

    let root = (root_addr - SYS) as usize;
    write_root_bounds(b, sys, root, &points_in_model_space(template, root_addr, lods[0], &first_bones)?);
    if p.fragment {
        keep_levels(b, sys, root, &levels, &lists);
    } else {
        let distances = p.part.distances.unwrap_or_else(|| levels.distances(lods.len()));
        write_levels(b, sys, root, distances, &lists);
    }
    if legacy::is_legacy(template) {
        // Legacy keeps the first level's list a second time.
        if let (Some(first), _) = lists[0] {
            b.pointer(sys, root + 0xA0, first, 0);
        }
    }
    Ok(())
}

/// The model list of a written level (`None`: a level without models) and its mask.
type LevelList = (Option<BlockId>, u32);

/// A fragment keeps its levels: vehicles choose them by distance
/// themselves (vehicles.meta), so every level the template has gets the
/// furthest one given, and the distances stay.
fn keep_levels(b: &mut Builder, sys: BlockId, root: usize, levels: &Levels, lists: &[LevelList]) {
    for k in 0..lists.len().max(levels.template_levels) {
        let (list, mask) = lists[k.min(lists.len() - 1)];
        point_at_level(b, sys, root, k, list);
        put_u32(b.data_mut(sys), root + 0x80 + k * 4, mask);
    }
}

/// Writes the levels' distances, masks and lists.
fn write_levels(b: &mut Builder, sys: BlockId, root: usize, distances: [f32; 4], lists: &[LevelList]) {
    let d = b.data_mut(sys);
    for (k, distance) in distances.iter().enumerate() {
        put_f32(d, root + 0x70 + k * 4, *distance);
        put_u32(d, root + 0x80 + k * 4, lists.get(k).map_or(0, |l| l.1));
    }
    for (k, (list, _)) in lists.iter().enumerate() {
        point_at_level(b, sys, root, k, *list);
    }
}

/// Points level `k` of the drawable at its models, or at nothing.
fn point_at_level(b: &mut Builder, sys: BlockId, root: usize, k: usize, list: Option<BlockId>) {
    let at = root + 0x50 + k * 8;
    match list {
        Some(list) => b.pointer(sys, at, list, 0),
        None => b.data_mut(sys)[at..at + 8].fill(0),
    }
}

/// Per vertex of a mesh at a skinned template geometry, its blend weights and
/// blend indices (into the geometry's bone table), and the bone table to
/// write when the template's lacks some of the bones (`None`: keep it).
/// Without [`NewMesh::blend`], every vertex has all its weight on its one
/// bone ([`NewMesh::bones`], else the table's first), in the third byte as
/// the game keeps it.
#[allow(clippy::type_complexity)]
fn blend_of(
    m: &NewMesh,
    template_table: &[u16],
) -> Result<(Vec<([f32; 4], [u8; 4])>, Option<Vec<u16>>), ResourceError> {
    let first = template_table.first().copied().unwrap_or(0);
    let blends: Vec<Blend> = if m.blend.is_empty() {
        (0..m.positions.len())
            .map(|i| Blend {
                bones: [0, 0, m.bones.get(i).copied().unwrap_or(first), 0],
                weights: [0.0, 0.0, 1.0, 0.0],
            })
            .collect()
    } else {
        m.blend.clone()
    };
    // Bones the vertices need; the template's table when it has them all.
    // Unused slots (no weight) of a single-bone vertex point at a bone of the table.
    let mut needed: Vec<u16> = Vec::new();
    for bl in &blends {
        for (k, &bone) in bl.bones.iter().enumerate() {
            if (bl.weights[k] > 0.0 || !m.blend.is_empty()) && !needed.contains(&bone) {
                needed.push(bone);
            }
        }
    }
    let table: Option<Vec<u16>> = if needed.iter().all(|b| template_table.contains(b)) {
        None
    } else {
        if needed.len() > 255 {
            return Err(bad(format!("a mesh moves with {} bones; at most 255", needed.len())));
        }
        Some(needed)
    };
    let in_table: &[u16] = table.as_deref().unwrap_or(template_table);
    let mut cache: Vec<(u16, u8)> = Vec::new();
    let mut index = |bone: u16| -> u8 {
        if let Some(&(_, k)) = cache.iter().find(|(b, _)| *b == bone) {
            return k;
        }
        let k = in_table.iter().position(|&b| b == bone).unwrap_or(0) as u8;
        cache.push((bone, k));
        k
    };
    let out =
        blends
            .iter()
            .map(|bl| {
                let idx: [u8; 4] = std::array::from_fn(|k| {
                    if bl.weights[k] > 0.0 || !m.blend.is_empty() { index(bl.bones[k]) } else { 0 }
                });
                (bl.weights, idx)
            })
            .collect();
    Ok((out, table))
}

/// The colour texture slot of a template shader: its index into the texture
/// references.
fn colour_slot(res: &Resource, shader: u64) -> Result<usize, ResourceError> {
    let infos = res.u64(shader + 0x20)?;
    if infos == 0 {
        return Err(bad("the shader has no parameter information"));
    }
    let total = res.u8(infos + 4)? as u64;
    for k in 0..total {
        let (hash, slot) = (res.u32(infos + 8 + k * 8)?, res.u32(infos + 12 + k * 8)?);
        if slot & 3 == 0 && (hash == param::DIFFUSE_TEX || hash == param::DIFFUSE_SAMPLER) {
            return Ok((slot >> 2) as usize);
        }
    }
    Err(bad("the shader has no colour texture slot"))
}

/// Adds one copy of a template shader per material, the materials'
/// textures to the embedded dictionary and binds them to the copies.
fn add_materials(
    b: &mut Builder,
    sys: BlockId,
    template: &Resource,
    group: u64,
    materials: &[NewMaterial],
    donor: Option<&Resource>,
) -> Result<(), ResourceError> {
    let old_list = template.u64(group + 0x10)?;
    let old_count = template.u16(group + 0x18)? as usize;
    let list = b.add(Segment::System, vec![0u8; 8 * (old_count + materials.len())]);
    for i in 0..old_count {
        let p = template.u64(old_list + i as u64 * 8)?;
        b.data_mut(list)[i * 8..i * 8 + 8].copy_from_slice(&p.to_le_bytes());
    }
    if legacy::is_legacy(template) {
        let lists = legacy::ShaderLists { group, old_list, list, first: old_count };
        legacy::add_material_shaders(b, sys, template, lists, materials, donor)?;
        return finish_shader_list(b, sys, group, list, old_count + materials.len());
    }
    // Materials sharing a texture (same name) share its one embedded copy.
    let mut new_textures: Vec<(Texture, BlockId)> = Vec::new();
    for (k, mat) in materials.iter().enumerate() {
        let shader = add_material_shader(b, template, old_list, k, mat, &mut new_textures)?;
        b.pointer(list, (old_count + k) * 8, shader, 0);
    }
    if !new_textures.is_empty() {
        add_textures(b, sys, template, group, new_textures, donor)?;
    }
    finish_shader_list(b, sys, group, list, old_count + materials.len())
}

/// Points a shader group at its new list of `count` shaders.
fn finish_shader_list(
    b: &mut Builder,
    sys: BlockId,
    group: u64,
    list: BlockId,
    count: usize,
) -> Result<(), ResourceError> {
    let count = u16::try_from(count).map_err(|_| bad(format!("{count} shaders are too many")))?;
    let group_at = (group - SYS) as usize;
    put_u16(b.data_mut(sys), group_at + 0x18, count);
    put_u16(b.data_mut(sys), group_at + 0x1A, count);
    b.pointer(sys, group_at + 0x10, list, 0);
    Ok(())
}

/// A copy of a template shader in the builder, with where its texture references are in the template.
struct ShaderCopy {
    shader: BlockId,
    /// The template shader.
    src: u64,
    /// The template's texture references and how many there are.
    refs_at: u64,
    slots: usize,
}

impl ShaderCopy {
    fn new(b: &mut Builder, template: &Resource, src: u64) -> Result<Self, ResourceError> {
        let shader = b.add(Segment::System, template.bytes(src, SHADER_SIZE)?.to_vec());
        let infos = template.u64(src + 0x20)?;
        let slots = if infos != 0 { template.u8(infos + 1)? as usize } else { 0 };
        let refs_at = template.u64(src + 0x10)?;
        Ok(Self { shader, src, refs_at, slots })
    }
}

/// The copy of a template shader for material `k`, with its texture references and, when the material has
/// a texture, the reference bound to it (added to `new_textures` unless one of that name is).
fn add_material_shader(
    b: &mut Builder,
    template: &Resource,
    old_list: u64,
    k: usize,
    mat: &NewMaterial,
    new_textures: &mut Vec<(Texture, BlockId)>,
) -> Result<BlockId, ResourceError> {
    let src = template.u64(old_list + u64::from(mat.shader) * 8)?;
    let copy = ShaderCopy::new(b, template, src)?;
    if copy.slots > 0 && copy.refs_at != 0 {
        add_texture_refs(b, template, &copy, (k, mat), new_textures)?;
    } else if mat.texture.is_some() {
        return Err(bad(format!("material {k}: the shader takes no textures")));
    }
    Ok(copy.shader)
}

fn add_texture_refs(
    b: &mut Builder,
    template: &Resource,
    copy: &ShaderCopy,
    (k, mat): (usize, &NewMaterial),
    new_textures: &mut Vec<(Texture, BlockId)>,
) -> Result<(), ResourceError> {
    let refs = b.add(Segment::System, template.bytes(copy.refs_at, copy.slots * 8)?.to_vec());
    b.pointer(copy.shader, 0x10, refs, 0);
    if let Some(tex) = &mat.texture {
        let name = bind_material_texture(b, template, copy, refs, k, tex)?;
        if !new_textures.iter().any(|(t, _)| t.name.eq_ignore_ascii_case(&tex.name)) {
            new_textures.push((tex.clone(), name));
        }
    }
    Ok(())
}

/// Gives the colour slot of a shader copy, whose references are copied to `refs`, a reference named
/// after `tex`; the block of that name.
fn bind_material_texture(
    b: &mut Builder,
    template: &Resource,
    copy: &ShaderCopy,
    refs: BlockId,
    k: usize,
    tex: &Texture,
) -> Result<BlockId, ResourceError> {
    let slot = colour_slot(template, copy.src).map_err(|e| bad(format!("material {k}: {e}")))?;
    let old_ref = template.u64(copy.refs_at + slot as u64 * 8)?;
    if old_ref == 0 {
        return Err(bad(format!("material {k}: the shader's colour slot is empty")));
    }
    let reference = b.add(Segment::System, template.bytes(old_ref, TEXTURE_REF_SIZE)?.to_vec());
    let mut name = tex.name.clone().into_bytes();
    name.push(0);
    let name = b.add(Segment::System, name);
    b.pointer(reference, 0x28, name, 0);
    b.pointer(refs, slot * 8, reference, 0);
    Ok(name)
}

/// An entry of an embedded dictionary: an existing texture pointer or a new block.
enum Entry {
    Old(u64),
    New(BlockId),
}

/// A new embedded dictionary: the template's textures (kept where they are)
/// and the new ones, sorted by name hash as the game expects. The structures
/// of the new ones, in their order.
fn add_textures(
    b: &mut Builder,
    sys: BlockId,
    template: &Resource,
    group: u64,
    textures: Vec<(Texture, BlockId)>,
    donor: Option<&Resource>,
) -> Result<Vec<BlockId>, ResourceError> {
    let layout = legacy::dictionary_layout(template);
    let own = template.u64(group + 0x08)?;
    let (root_template, texture_template) = (own != 0)
        .then(|| texture_templates_in(template, own, layout))
        .flatten()
        .or_else(|| texture_templates(template, layout))
        .or_else(|| donor.and_then(|d| texture_templates(d, layout)))
        .ok_or_else(|| bad("no texture structure to copy: the model has no embedded textures (give a donor)"))?;
    let new_hashes: Vec<u32> = textures.iter().map(|(t, _)| name_hash(&t.name)).collect();
    let mut entries = if own != 0 { old_entries(template, own, &new_hashes)? } else { Vec::new() };
    let mut blocks = Vec::new();
    for ((tex, name), hash) in textures.into_iter().zip(new_hashes) {
        let block = add_texture_block(b, layout, &texture_template, &tex, name)?;
        blocks.push(block);
        entries.push((hash, Entry::New(block)));
    }
    entries.sort_by_key(|(h, _)| *h);
    let mut root = if own != 0 { template.bytes(own, DICTIONARY_ROOT_SIZE)?.to_vec() } else { root_template };
    root[0x08..0x10].fill(0); // no pages info inside a drawable
    let count = entries.len() as u16;
    for at in [0x28, 0x2A, 0x38, 0x3A] {
        put_u16(&mut root, at, count);
    }
    write_dictionary(b, sys, (group - SYS) as usize + 0x08, root, &entries);
    Ok(blocks)
}

/// The textures of the dictionary at `old` that no new texture replaces (same name hash).
fn old_entries(template: &Resource, old: u64, new_hashes: &[u32]) -> Result<Vec<(u32, Entry)>, ResourceError> {
    let mut entries = Vec::new();
    let list = template.u64(old + 0x30)?;
    let hashes = template.u64(old + 0x20)?;
    for i in 0..template.u16(old + 0x38)? as u64 {
        let hash = template.u32(hashes + i * 4)?;
        // A new texture of the same name replaces the old one.
        if !new_hashes.contains(&hash) {
            entries.push((hash, Entry::Old(template.u64(list + i * 8)?)));
        }
    }
    Ok(entries)
}

/// The texture structure of `tex` (a copy of `texture_template` with its fields, name and data).
fn add_texture_block(
    b: &mut Builder,
    layout: DictLayout,
    texture_template: &[u8],
    tex: &Texture,
    name: BlockId,
) -> Result<BlockId, ResourceError> {
    let size = tex.expected_size().ok_or_else(|| bad(format!("{}: unsupported format", tex.name)))?;
    let mut t = texture_template.to_vec();
    write_fields(layout, &mut t, tex, true)?;
    let block = b.add(Segment::System, t);
    let data = b.add(Segment::Graphics, tex.data[..size].to_vec());
    b.pointer(block, 0x28, name, 0);
    if layout == DictLayout::Legacy {
        b.pointer(block, legacy::TEXTURE_DATA, data, 0);
        return Ok(block);
    }
    b.pointer(block, 0x30, block, 0x58);
    b.pointer(block, 0x38, data, 0);
    Ok(block)
}

/// Adds the dictionary root with its hash and pointer arrays and points the
/// shader group (its field at `at` in `sys`) at it.
fn write_dictionary(b: &mut Builder, sys: BlockId, at: usize, root: Vec<u8>, entries: &[(u32, Entry)]) {
    let hashes: Vec<u8> = entries.iter().flat_map(|(h, _)| h.to_le_bytes()).collect();
    let mut pointers = vec![0u8; 8 * entries.len()];
    for (i, (_, e)) in entries.iter().enumerate() {
        if let Entry::Old(p) = e {
            pointers[i * 8..i * 8 + 8].copy_from_slice(&p.to_le_bytes());
        }
    }
    let hashes = b.add(Segment::System, hashes);
    let pointers = b.add(Segment::System, pointers);
    for (i, (_, e)) in entries.iter().enumerate() {
        if let Entry::New(block) = e {
            b.pointer(pointers, i * 8, *block, 0);
        }
    }
    let root = b.add(Segment::System, root);
    b.pointer(root, 0x20, hashes, 0);
    b.pointer(root, 0x30, pointers, 0);
    b.pointer(sys, at, root, 0);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drawable;

    /// A minimal Enhanced drawable: one model, one geometry (a triangle) with
    /// position, normal, tangent, colour and uv, shader group with `shaders`
    /// shaders (no parameters). Enough for the writer and the reader.
    pub(crate) fn template(shaders: u16) -> Resource {
        template_with(shaders, false)
    }

    /// With `embedded`, the shader group has an embedded dictionary with one
    /// 2×2 texture (`old_tex`).
    pub(crate) fn template_with(shaders: u16, embedded: bool) -> Resource {
        let mut b = Builder::new();
        let root = b.add(Segment::System, vec![0u8; 0xC0]);
        b.add_pages_info(root, 0x08);
        // Shader group: shaders with one texture slot (colour) referencing `orig_tex`.
        let mut list = Vec::new();
        let mut shader_blocks = Vec::new();
        let orig_name = b.add(Segment::System, b"orig_tex\0".to_vec());
        for s in 0..shaders {
            let mut sh = vec![0u8; SHADER_SIZE];
            put_u32(&mut sh, 0, 0x1000 + u32::from(s));
            let sh = b.add(Segment::System, sh);
            let mut infos = vec![0u8; 16];
            infos[1] = 1;
            infos[4] = 1;
            put_u32(&mut infos, 8, param::DIFFUSE_TEX);
            put_u32(&mut infos, 12, 0);
            let infos = b.add(Segment::System, infos);
            let reference = b.add(Segment::System, vec![0u8; TEXTURE_REF_SIZE]);
            b.pointer(reference, 0x28, orig_name, 0);
            let refs = b.add(Segment::System, vec![0u8; 8]);
            b.pointer(refs, 0, reference, 0);
            b.pointer(sh, 0x10, refs, 0);
            b.pointer(sh, 0x20, infos, 0);
            shader_blocks.push(sh);
            list.extend_from_slice(&[0u8; 8]);
        }
        let list = b.add(Segment::System, list);
        for (i, s) in shader_blocks.iter().enumerate() {
            b.pointer(list, i * 8, *s, 0);
        }
        let mut group = vec![0u8; 0x40];
        put_u16(&mut group, 0x18, shaders);
        put_u16(&mut group, 0x1A, shaders);
        let group = b.add(Segment::System, group);
        b.pointer(group, 0x10, list, 0);
        b.pointer(root, 0x10, group, 0);
        if embedded {
            let old = texture_from_rgba("old_tex", 2, 2, &[9u8; 16]).unwrap();
            let mut t = vec![0u8; DictLayout::Enhanced.texture_size()];
            write_fields(DictLayout::Enhanced, &mut t, &old, true).unwrap();
            let t = b.add(Segment::System, t);
            let name = b.add(Segment::System, b"old_tex\0".to_vec());
            let data = b.add(Segment::Graphics, old.data.clone());
            b.pointer(t, 0x28, name, 0);
            b.pointer(t, 0x30, t, 0x58);
            b.pointer(t, 0x38, data, 0);
            let mut dict = vec![0u8; DICTIONARY_ROOT_SIZE];
            for at in [0x28, 0x2A, 0x38, 0x3A] {
                put_u16(&mut dict, at, 1);
            }
            let hashes = b.add(Segment::System, name_hash("old_tex").to_le_bytes().to_vec());
            let ptrs = b.add(Segment::System, vec![0u8; 8]);
            b.pointer(ptrs, 0, t, 0);
            let dict = b.add(Segment::System, dict);
            b.pointer(dict, 0x20, hashes, 0);
            b.pointer(dict, 0x30, ptrs, 0);
            b.pointer(group, 0x08, dict, 0);
        }
        // Declaration: position (0), normal (4), tangent (8), colour (24), uv (28).
        let stride = 12 + 12 + 16 + 4 + 8;
        let mut decl = vec![0u8; 52 * 4 + 52 + 52 + 12];
        for (slot, off, fmt) in [(0usize, 0u32, 6u8), (4, 12, 6), (8, 24, 2), (24, 40, 28), (28, 44, 16)] {
            decl[slot * 4..slot * 4 + 4].copy_from_slice(&off.to_le_bytes());
            decl[52 * 4 + 52 + slot] = fmt;
        }
        decl[52 * 4..52 * 4 + 52].fill(stride as u8);
        let decl = b.add(Segment::System, decl);
        let mut verts = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            let mut v = vec![0u8; stride];
            for (k, x) in p.iter().enumerate() {
                put_f32(&mut v, k * 4, *x);
            }
            verts.extend(v);
        }
        let vdata = b.add(Segment::System, verts);
        let idata = b.add(Segment::System, [0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()).collect());
        let obj = || vec![7u8; BUFFER_OBJECT_SIZE];
        let (vobj, iobj) = (b.add(Segment::System, obj()), b.add(Segment::System, obj()));
        let mut vb = vec![0u8; BUFFER_SIZE];
        put_u32(&mut vb, 0x08, 3);
        put_u32(&mut vb, 0x0C, stride as u32);
        let vb = b.add(Segment::System, vb);
        b.pointer(vb, 0x18, vdata, 0);
        b.pointer(vb, 0x30, vobj, 0);
        b.pointer(vb, 0x38, decl, 0);
        let mut ib = vec![0u8; BUFFER_SIZE];
        put_u32(&mut ib, 0x08, 3);
        put_u32(&mut ib, 0x0C, 2);
        let ib = b.add(Segment::System, ib);
        b.pointer(ib, 0x18, idata, 0);
        b.pointer(ib, 0x30, iobj, 0);
        let mut geos = Vec::new();
        for _ in 0..shaders {
            let g = b.add(Segment::System, vec![0u8; GEOMETRY_SIZE]);
            b.pointer(g, 0x18, vb, 0);
            b.pointer(g, 0x38, ib, 0);
            geos.push(g);
        }
        let gptrs = b.add(Segment::System, vec![0u8; 8 * geos.len()]);
        for (i, g) in geos.iter().enumerate() {
            b.pointer(gptrs, i * 8, *g, 0);
        }
        let mut mapping = vec![0u8; 16.max(2 * shaders as usize)];
        for s in 0..shaders {
            put_u16(&mut mapping, s as usize * 2, s);
        }
        let mapping = b.add(Segment::System, mapping);
        let aabbs = b.add(Segment::System, vec![0u8; 32 * (shaders as usize + 1)]);
        let mut model = vec![0u8; MODEL_SIZE];
        put_u16(&mut model, 0x10, shaders);
        put_u16(&mut model, 0x12, shaders);
        let model = b.add(Segment::System, model);
        b.pointer(model, 0x08, gptrs, 0);
        b.pointer(model, 0x18, aabbs, 0);
        b.pointer(model, 0x20, mapping, 0);
        let models = b.add(Segment::System, vec![0u8; 16]);
        b.pointer(models, 0, model, 0);
        let mut lod = vec![0u8; 16];
        put_u16(&mut lod, 8, 1);
        put_u16(&mut lod, 10, 1);
        let lod = b.add(Segment::System, lod);
        b.pointer(lod, 0, models, 0);
        b.pointer(root, 0x50, lod, 0);
        // A second detail level using the same model, to see it removed.
        b.pointer(root, 0x58, lod, 0);
        b.data_mut(root)[0x70..0x80].copy_from_slice(&[50.0f32, 300.0, 0.0, 0.0].map(f32::to_le_bytes).concat());
        let file = b.build(VERSION_YDR_ENHANCED).unwrap();
        Resource::from_rsc7(&file).unwrap()
    }

    fn quad(shader: u16, z: f32) -> NewMesh {
        NewMesh {
            shader,
            positions: vec![[0.0, 0.0, z], [2.0, 0.0, z], [2.0, 3.0, z], [0.0, 3.0, z]],
            normals: Vec::new(),
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            colors: Vec::new(),
            indices: vec![0, 1, 2, 0, 2, 3],
            ..Default::default()
        }
    }

    #[test]
    fn writes_meshes_the_reader_reads_back() {
        let t = template(2);
        assert_eq!(usable_shaders(&t).unwrap(), [0, 1]);
        let meshes = [quad(0, 0.0), quad(1, 5.0)];
        let file = replace_meshes(&t, &meshes).unwrap();
        let res = Resource::from_rsc7(&file).unwrap();
        let d = drawable::parse_ydr(&res).unwrap();
        assert_eq!(d.meshes.len(), 2);
        assert_eq!(d.shaders.len(), 2, "the shader group is kept");
        for (got, want) in d.meshes.iter().zip(&meshes) {
            assert_eq!(got.positions, want.positions);
            assert_eq!(got.uvs, want.uvs);
            assert_eq!(got.indices, want.indices);
            assert_eq!(got.shader, want.shader);
            assert!(got.normals.iter().all(|n| (n[2] - 1.0).abs() < 1e-6), "computed normals face +z");
            assert_eq!(got.colors[0], [1.0; 4]);
        }
        assert_eq!(d.bounds_min, [0.0, 0.0, 0.0]);
        assert_eq!(d.bounds_max, [2.0, 3.0, 5.0]);
        // One detail level, as far as the template's furthest.
        assert_eq!(res.u64(SYS + 0x58).unwrap(), 0);
        assert_eq!(res.bytes(SYS + 0x70, 4).unwrap(), 300.0f32.to_le_bytes());
        // Several geometries: one box around all, then one each.
        let model = res.u64(res.u64(res.u64(SYS + 0x50).unwrap()).unwrap()).unwrap();
        let boxes = res.u64(model + 0x18).unwrap();
        assert_eq!(res.bytes(boxes + 0x18, 4).unwrap(), 5.0f32.to_le_bytes(), "overall max z");
        assert_eq!(res.bytes(boxes + 0x38, 4).unwrap(), 0.0f32.to_le_bytes(), "first mesh max z");
        // Writing again on the result works too.
        let again = replace_meshes(&res, &[quad(1, 1.0)]).unwrap();
        let d2 = drawable::parse_ydr(&Resource::from_rsc7(&again).unwrap()).unwrap();
        assert_eq!(d2.meshes.len(), 1);
        assert_eq!(d2.meshes[0].positions[1], [2.0, 0.0, 1.0]);
    }

    #[test]
    fn textures_are_block_compressed() {
        let (w, h) = (64u32, 32u32);
        let gradient = |alpha: fn(usize) -> u8| -> Vec<u8> {
            (0..(w * h) as usize).flat_map(|i| [(i % 64 * 4) as u8, (i / 64 * 8) as u8, 128, alpha(i)]).collect()
        };
        let opaque = gradient(|_| 255);
        let t = texture_from_rgba("grad", w, h, &opaque).unwrap();
        assert_eq!(t.format, Format::BC1_UNORM);
        assert_eq!(t.levels, 4, "64×32 down to 8×4");
        assert_eq!(t.data.len(), (16 * 8 + 8 * 4 + 4 * 2 + 2) * 8);
        assert_eq!(Some(t.data.len()), t.expected_size());
        let back = t.to_rgba().unwrap();
        let worst = back.iter().zip(&opaque).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(worst <= 12, "BC1 stays close to the pixels (off by {worst})");

        let see_through = gradient(|i| (i % 2 * 255) as u8);
        let t = texture_from_rgba("glass", w, h, &see_through).unwrap();
        assert_eq!(t.format, Format::BC3_UNORM);
        assert_eq!(t.data.len(), (16 * 8 + 8 * 4 + 4 * 2 + 2) * 16);
        let back = t.to_rgba().unwrap();
        assert!(back.as_chunks::<4>().0.iter().zip(see_through.as_chunks::<4>().0).all(|(a, b)| a[3] == b[3]));

        // Not a multiple of 4: uncompressed.
        let odd = texture_from_rgba("odd", 6, 6, &[7u8; 6 * 6 * 4]).unwrap();
        assert_eq!((odd.format, odd.levels), (Format::B8G8R8A8_UNORM, 3));
    }

    #[test]
    fn compressed_textures_are_embedded_too() {
        let t = template_with(2, true);
        let rgba: Vec<u8> = (0..16 * 16).flat_map(|i| [i as u8, 0, 255 - i as u8, 255]).collect();
        let tex = texture_from_rgba("bc", 16, 16, &rgba).unwrap();
        let file =
            replace_with_materials(&t, &[quad(0, 0.0)], &[NewMaterial { shader: 1, texture: Some(tex.clone()) }], None)
                .unwrap();
        let d = drawable::parse_ydr(&Resource::from_rsc7(&file).unwrap()).unwrap();
        let dict = d.textures.expect("embedded dictionary");
        let got = dict.textures.iter().find(|t| t.name == "bc").unwrap();
        assert_eq!((got.format, got.width, got.levels), (Format::BC1_UNORM, 16, 3));
        assert_eq!(got.data, tex.data);
    }

    #[test]
    fn materials_get_their_own_shaders_and_textures() {
        let t = template_with(2, true);
        let rgba: Vec<u8> = (0..4 * 4 * 4).map(|i| i as u8).collect();
        let brick = uncompressed_texture_from_rgba("brick", 4, 4, &rgba).unwrap();
        assert_eq!(brick.levels, 3);
        assert_eq!(brick.data.len(), (16 + 4 + 1) * 4);
        let materials = [NewMaterial { shader: 1, texture: Some(brick) }, NewMaterial { shader: 1, texture: None }];
        let meshes = [quad(0, 0.0), quad(1, 1.0)];
        let file = replace_with_materials(&t, &meshes, &materials, None).unwrap();
        let d = drawable::parse_ydr(&Resource::from_rsc7(&file).unwrap()).unwrap();
        assert_eq!(d.shaders.len(), 4, "two template shaders, two copies");
        assert_eq!(d.shaders[2].textures, ["brick"]);
        assert_eq!(d.shaders[3].textures, ["orig_tex"], "no texture: the copy keeps the template's");
        assert_eq!(d.shaders[0].textures, ["orig_tex"], "the template's shaders stay");
        assert_eq!(d.meshes.iter().map(|m| m.shader).collect::<Vec<_>>(), [2, 3]);
        let dict = d.textures.expect("embedded dictionary");
        let names: Vec<&str> = dict.textures.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"old_tex") && names.contains(&"brick"));
        let got = dict.textures.iter().find(|t| t.name == "brick").unwrap();
        assert_eq!((got.width, got.height, got.levels), (4, 4, 3));
        assert_eq!(got.to_rgba().unwrap(), rgba, "pixels come back as given");

        // No embedded dictionary in the template: needs a donor.
        let plain = template_with(1, false);
        let tex = || Some(texture_from_rgba("x", 2, 2, &[1u8; 16]).unwrap());
        let mats = [NewMaterial { shader: 0, texture: tex() }];
        assert!(replace_with_materials(&plain, &[quad(0, 0.0)], &mats, None).is_err());
        let file = replace_with_materials(&plain, &[quad(0, 0.0)], &mats, Some(&t)).unwrap();
        let d = drawable::parse_ydr(&Resource::from_rsc7(&file).unwrap()).unwrap();
        assert_eq!(d.textures.unwrap().textures[0].name, "x");
        // Materials must name existing shaders, meshes existing materials.
        assert!(
            replace_with_materials(&t, &[quad(0, 0.0)], &[NewMaterial { shader: 7, texture: None }], None).is_err()
        );
        assert!(replace_with_materials(&t, &[quad(3, 0.0)], &materials, None).is_err());
    }

    #[test]
    fn writes_detail_levels() {
        // The template has two levels: 50 m and 300 m.
        let t = template(1);
        let (hi, med, low) = (vec![quad(0, 0.0), quad(0, 1.0)], vec![quad(0, 0.0)], vec![quad(0, 2.0)]);
        let file = replace_lods(&t, &[&hi, &med, &low], None, None).unwrap();
        let res = Resource::from_rsc7(&file).unwrap();
        let geometries = |level: u64| {
            let list = res.u64(SYS + 0x50 + level * 8).unwrap();
            (list != 0).then(|| res.u16(res.u64(res.u64(list).unwrap()).unwrap() + 0x10).unwrap())
        };
        assert_eq!([0, 1, 2, 3].map(geometries), [Some(2), Some(1), Some(1), None]);
        let distance = |k: u64| f32::from_le_bytes(res.bytes(SYS + 0x70 + k * 4, 4).unwrap().try_into().unwrap());
        assert_eq!([0, 1, 2].map(distance), [50.0, 100.0, 300.0]);
        // The reader shows the closest level.
        assert_eq!(drawable::parse_ydr(&res).unwrap().meshes.len(), 2);
        assert!(replace_lods(&t, &[&hi, &med, &low, &low, &low], None, None).is_err());
        assert!(replace_lods(&t, &[&hi, &[]], None, None).is_err());
    }

    #[test]
    fn tangents_follow_the_texture() {
        let m = quad(0, 0.0);
        let n = smooth_normals(&m);
        let t = tangents(&m, &n);
        // u grows along +x.
        assert!((t[0][0] - 1.0).abs() < 1e-5 && t[0][1].abs() < 1e-5, "{:?}", t[0]);
    }

    #[test]
    fn refuses_what_it_cannot_write() {
        let t = template(1);
        let mut bad_shader = quad(3, 0.0);
        assert!(replace_meshes(&t, &[bad_shader.clone()]).is_err());
        bad_shader.shader = 0;
        bad_shader.indices.push(9);
        bad_shader.indices.extend([0, 1]);
        assert!(replace_meshes(&t, &[bad_shader]).is_err());
        assert!(replace_meshes(&t, &[]).is_err());
        let mut legacy = t.clone();
        legacy.version = 164;
        assert!(replace_meshes(&legacy, &[quad(0, 0.0)]).is_err());
    }
}

#[cfg(test)]
mod more_tests;
