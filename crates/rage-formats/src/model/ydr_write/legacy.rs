//! What the drawables of GTA V Legacy (resource versions 165 and 162) keep
//! elsewhere than those of Enhanced. Measured on the game's files:
//!
//! * geometry (0x98), otherwise like Enhanced's;
//! * vertex buffer (0x80): `0x08` stride (u16), `0x10` and `0x20` data,
//!   `0x18` count, `0x30` declaration;
//! * index buffer (0x60): `0x08` count, `0x10` data (always 16 bit);
//! * declaration (16 bytes): which of 16 components there are (u32), stride
//!   (u16), their number (u8 at 7), then 4 bits of type per component. The
//!   components lie one after the other;
//! * shader (0x30): `0x00` parameters, `0x08` name hash, `0x10` number of
//!   parameters, `0x14` size of the parameters with their values (u16),
//!   `0x16` size of the whole block (u16);
//! * parameters: 16 bytes each (type at 0: 0 a texture, else the number of
//!   float4s; pointer at 8), then the values the pointers of the others lead
//!   to, then a name hash per parameter;
//! * a texture parameter points at the texture itself when it is embedded,
//!   not at a reference with its name as in Enhanced. A replaced texture
//!   therefore keeps its structure at its address.

use rage_resource::builder::{BlockId, Builder, Segment};
use rage_resource::{Resource, ResourceError};

use super::source::{Layout, format_size};
use super::{GFX, NewMaterial, NewMesh, SYS, TemplateGeometry, add_textures, bad, copy_struct, put_u16, put_u32};
use crate::drawable::{VERSION_YDR_LEGACY, VERSION_YFT_LEGACY, param};
use crate::texture::Texture;
use crate::ytd::Layout as DictLayout;
use crate::ytd_write::{name_hash, write_fields};

pub(super) const GEOMETRY_SIZE: usize = 0x98;
const VERTEX_BUFFER_SIZE: usize = 0x80;
const INDEX_BUFFER_SIZE: usize = 0x60;
const SHADER_SIZE: usize = 0x30;
const PARAMETER_SIZE: u64 = 16;
/// Where a texture keeps the pointer to its pixels.
pub(super) const TEXTURE_DATA: usize = 0x70;

/// Whether a resource is a drawable or fragment of GTA V Legacy.
pub(super) fn is_legacy(res: &Resource) -> bool {
    matches!(res.version, VERSION_YDR_LEGACY | VERSION_YFT_LEGACY)
}

/// The layout of the texture dictionaries that belong to a drawable.
pub(super) fn dictionary_layout(res: &Resource) -> DictLayout {
    if is_legacy(res) { DictLayout::Legacy } else { DictLayout::Enhanced }
}

/// The resource version of a `.ytd` of `layout`.
pub(super) fn dictionary_version(layout: DictLayout) -> u32 {
    if layout == DictLayout::Legacy { crate::ytd::VERSION_LEGACY } else { crate::ytd::VERSION_ENHANCED }
}

/// The slot (Enhanced's declaration has one of each kind) of a vertex
/// component as Legacy and openFormats number them: 0 position, 1 and 2
/// blend weights and indices, 3 normal, 4 and 5 colours, 6 to 13 texture
/// coordinates, 14 tangent, 15 binormal.
pub fn slot_of(component: usize) -> usize {
    match component {
        0 => 0,
        1 => 16,
        2 => 20,
        3 => 4,
        4 => 24,
        5 => 25,
        14 => 8,
        15 => 12,
        k => 28 + k - 6,
    }
}

/// The DXGI format of a Legacy component type.
fn format_of(component: usize, kind: u64) -> Option<u8> {
    // By type; 0: none.
    const FORMATS: [u8; 11] = [0, 34, 41, 10, 0, 16, 6, 2, 30, 28, 31];
    // Blend indices are typed like colours, but are bytes.
    if kind == 9 && component == 2 {
        return Some(30);
    }
    FORMATS.get(kind as usize).copied().filter(|&f| f != 0)
}

/// The stride and layout of the vertex buffer at `vb`.
pub(super) fn read_vertex_layout(res: &Resource, vb: u64) -> Result<(usize, Layout), ResourceError> {
    let stride = res.u16(vb + 0x08)? as usize;
    let decl = res.u64(vb + 0x30)?;
    let (flags, types) = (res.u32(decl)?, res.u64(decl + 8)?);
    let mut slots = Vec::new();
    let mut offset = 0;
    for component in (0..16).filter(|k| flags >> k & 1 != 0) {
        let kind = types >> (component * 4) & 0xF;
        let format = format_of(component, kind)
            .ok_or_else(|| bad(format!("vertex component {component} has type {kind}, which cannot be written")))?;
        slots.push((slot_of(component), offset, format));
        offset += format_size(format).expect("formats above have a size");
    }
    if offset != stride {
        return Err(bad(format!("the vertex components take {offset} bytes, the vertices {stride}")));
    }
    if !slots.contains(&(0, 0, 6)) {
        return Err(bad("the template's vertices have no float3 positions"));
    }
    Ok((stride, Layout { slots }))
}

/// The vertex buffer of a mesh, copied from its template geometry.
pub(super) fn write_vertex_buffer(
    b: &mut Builder,
    template: &Resource,
    t: &TemplateGeometry,
    m: &NewMesh,
    data: BlockId,
) -> Result<BlockId, ResourceError> {
    let mut vb = copy_struct(template, t.vertex_buffer, VERTEX_BUFFER_SIZE)?;
    put_u16(&mut vb, 0x08, t.stride as u16);
    put_u32(&mut vb, 0x18, m.positions.len() as u32);
    let vb = b.add(Segment::System, vb);
    b.pointer(vb, 0x10, data, 0);
    b.pointer(vb, 0x20, data, 0);
    Ok(vb)
}

/// The index buffer of a mesh, copied from its template geometry.
pub(super) fn write_index_buffer(
    b: &mut Builder,
    template: &Resource,
    t: &TemplateGeometry,
    m: &NewMesh,
    data: BlockId,
) -> Result<BlockId, ResourceError> {
    let mut ib = copy_struct(template, t.index_buffer, INDEX_BUFFER_SIZE)?;
    put_u32(&mut ib, 0x08, m.indices.len() as u32);
    let ib = b.add(Segment::System, ib);
    b.pointer(ib, 0x10, data, 0);
    Ok(ib)
}

/// The parameters of a shader: where they are, their types, and the size of
/// the block with their values and names.
struct Parameters {
    at: u64,
    types: Vec<u8>,
    size: usize,
}

impl Parameters {
    fn read(res: &Resource, shader: u64) -> Result<Self, ResourceError> {
        let at = res.u64(shader)?;
        let count = u64::from(res.u8(shader + 0x10)?);
        let types = (0..count).map(|k| res.u8(at + k * PARAMETER_SIZE)).collect::<Result<Vec<_>, _>>()?;
        let values: usize = types.iter().map(|&t| usize::from(t) * 16).sum();
        let used = types.len() * (PARAMETER_SIZE as usize + 4) + values;
        let size = res.u16(shader + 0x16)? as usize;
        if size < used {
            return Err(bad(format!("a shader's parameters take {used} bytes, its block has {size}")));
        }
        Ok(Self { at, types, size })
    }

    /// The name hash of parameter `k`.
    fn name(&self, res: &Resource, k: usize) -> Result<u32, ResourceError> {
        let values: u64 = self.types.iter().map(|&t| u64::from(t) * 16).sum();
        res.u32(self.at + self.types.len() as u64 * PARAMETER_SIZE + values + k as u64 * 4)
    }
}

/// The parameter of the shader at `shader` that holds its colour texture.
pub(super) fn colour_slot(res: &Resource, shader: u64) -> Result<usize, ResourceError> {
    let params = Parameters::read(res, shader)?;
    for k in (0..params.types.len()).filter(|&k| params.types[k] == 0) {
        if matches!(params.name(res, k)?, param::DIFFUSE_SAMPLER | param::DIFFUSE_TEX) {
            return Ok(k);
        }
    }
    Err(bad("the shader has no colour texture slot"))
}

/// A copy of the shader at `src` with parameters of its own; also returns
/// their block (parameter `k` has its pointer at `k * 16 + 8`).
fn copy_shader(b: &mut Builder, template: &Resource, src: u64) -> Result<(BlockId, BlockId), ResourceError> {
    let params = Parameters::read(template, src)?;
    let shader = b.add(Segment::System, copy_struct(template, src, SHADER_SIZE)?);
    let block = b.add(Segment::System, copy_struct(template, params.at, params.size)?);
    b.pointer(shader, 0, block, 0);
    for (k, _) in params.types.iter().enumerate().filter(|(_, t)| **t != 0) {
        let at = k as u64 * PARAMETER_SIZE + 8;
        let value = template.u64(params.at + at)?;
        // Values lie in the block and move with it.
        if (params.at..params.at + params.size as u64).contains(&value) {
            b.pointer(block, at as usize, block, value - params.at);
        }
    }
    Ok((shader, block))
}

/// Where the shaders of the materials come from and go to.
pub(super) struct ShaderLists {
    /// The template's shader group and its list of shaders.
    pub group: u64,
    pub old_list: u64,
    /// The new list of shaders, and the first place in it for the materials.
    pub list: BlockId,
    pub first: usize,
}

/// A copy of a template shader per material, put into the new list from its
/// first place on, with the materials' textures embedded and bound to them.
pub(super) fn add_material_shaders(
    b: &mut Builder,
    sys: BlockId,
    template: &Resource,
    lists: ShaderLists,
    materials: &[NewMaterial],
    donor: Option<&Resource>,
) -> Result<(), ResourceError> {
    let ShaderLists { group, old_list, list, first } = lists;
    // Materials sharing a texture (same name) share its one embedded copy.
    let mut textures: Vec<Texture> = Vec::new();
    // (parameter block, where its pointer is, texture)
    let mut bindings: Vec<(BlockId, usize, usize)> = Vec::new();
    for (k, mat) in materials.iter().enumerate() {
        let src = template.u64(old_list + u64::from(mat.shader) * 8)?;
        let (shader, params) = copy_shader(b, template, src)?;
        b.pointer(list, (first + k) * 8, shader, 0);
        let Some(tex) = &mat.texture else { continue };
        let slot = colour_slot(template, src).map_err(|e| bad(format!("material {k}: {e}")))?;
        let t = textures.iter().position(|t| t.name.eq_ignore_ascii_case(&tex.name)).unwrap_or_else(|| {
            textures.push(tex.clone());
            textures.len() - 1
        });
        bindings.push((params, slot * PARAMETER_SIZE as usize + 8, t));
    }
    if textures.is_empty() {
        return Ok(());
    }
    let places = set_textures(b, sys, template, group, &textures, donor)?;
    for (params, at, t) in bindings {
        match places[t] {
            TexturePlace::Template(address) => {
                b.data_mut(params)[at..at + 8].copy_from_slice(&address.to_le_bytes());
            }
            TexturePlace::New(block) => b.pointer(params, at, block, 0),
        }
    }
    Ok(())
}

/// Where an embedded texture's structure is.
#[derive(Clone, Copy)]
pub(super) enum TexturePlace {
    /// In the template's memory, replaced there.
    Template(u64),
    New(BlockId),
}

/// Replaces (same name) or adds embedded textures; where each one is.
pub(super) fn set_textures(
    b: &mut Builder,
    sys: BlockId,
    template: &Resource,
    group: u64,
    textures: &[Texture],
    donor: Option<&Resource>,
) -> Result<Vec<TexturePlace>, ResourceError> {
    let dictionary = template.u64(group + 0x08)?;
    let mut places = vec![None; textures.len()];
    let mut added = Vec::new();
    for (i, tex) in textures.iter().enumerate() {
        match embedded_texture(template, dictionary, name_hash(&tex.name))? {
            Some(address) => {
                replace_texture(b, sys, address, tex)?;
                places[i] = Some(TexturePlace::Template(address));
            }
            None => {
                let mut name = tex.name.clone().into_bytes();
                name.push(0);
                added.push((tex.clone(), b.add(Segment::System, name)));
            }
        }
    }
    let blocks = if added.is_empty() { Vec::new() } else { add_textures(b, sys, template, group, added, donor)? };
    let mut blocks = blocks.into_iter().map(TexturePlace::New);
    Ok(places.into_iter().map(|p| p.or_else(|| blocks.next()).expect("one block per added texture")).collect())
}

/// The structure of the texture named by `hash` in the dictionary at `dictionary` (0: none).
fn embedded_texture(res: &Resource, dictionary: u64, hash: u32) -> Result<Option<u64>, ResourceError> {
    if dictionary == 0 {
        return Ok(None);
    }
    let (hashes, list) = (res.u64(dictionary + 0x20)?, res.u64(dictionary + 0x30)?);
    for i in 0..u64::from(res.u16(dictionary + 0x38)?) {
        if res.u32(hashes + i * 4)? == hash {
            return Ok(Some(res.u64(list + i * 8)?).filter(|&t| t != 0));
        }
    }
    Ok(None)
}

/// Gives the embedded texture at `address` new pixels and a new shape. Its
/// structure and name stay where they are: shaders point at it.
fn replace_texture(b: &mut Builder, sys: BlockId, address: u64, tex: &Texture) -> Result<(), ResourceError> {
    if !(SYS..GFX).contains(&address) {
        return Err(bad(format!("texture {} lies outside system memory", tex.name)));
    }
    let size = tex.expected_size().ok_or_else(|| bad(format!("{}: unsupported format", tex.name)))?;
    let at = (address - SYS) as usize;
    let structure = b
        .data_mut(sys)
        .get_mut(at..at + DictLayout::Legacy.texture_size())
        .ok_or_else(|| bad(format!("texture {} lies outside system memory", tex.name)))?;
    write_fields(DictLayout::Legacy, structure, tex, false)?;
    let data = b.add(Segment::Graphics, tex.data[..size].to_vec());
    b.pointer(sys, at + TEXTURE_DATA, data, 0);
    Ok(())
}
