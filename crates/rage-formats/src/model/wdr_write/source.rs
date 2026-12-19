//! The meshes of a template as they are stored: what new ones are copied from.

use rage_resource::{Resource, ResourceError};

use super::bad;
use super::rigid::Site;
use crate::math;
use crate::model::wdr::pieces::Pieces;
use crate::model::wdr::{pointer_list, ptr};

/// The component types every vertex declaration of the game has (4 bits each).
const COMPONENT_TYPES: u64 = 0x6755_5555_5599_6996;
/// The bytes of each component with these types.
const COMPONENT_SIZES: [usize; 16] = [12, 4, 4, 12, 4, 4, 8, 8, 8, 8, 8, 8, 8, 8, 16, 12];

pub(super) const POSITION: usize = 0;
pub(super) const WEIGHTS: usize = 1;
pub(super) const INDICES: usize = 2;
pub(super) const NORMAL: usize = 3;
pub(super) const COLOUR: usize = 4;
pub(super) const UV: usize = 6;
pub(super) const LAST_UV: usize = 13;
pub(super) const TANGENT: usize = 14;
const BINORMAL: usize = 15;

/// Where the components of a vertex are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) stride: usize,
    pub(super) at: [Option<usize>; 16],
}

impl Layout {
    fn read(res: &Resource, declaration: u64, stride: usize) -> Result<Self, ResourceError> {
        let flags = res.u32(declaration)?;
        if res.u64(declaration + 8)? != COMPONENT_TYPES || flags >> BINORMAL != 0 {
            return Err(bad(format!("vertices of an unknown kind ({flags:#x}) cannot be written")));
        }
        let mut at = [None; 16];
        let mut offset = 0;
        for (k, size) in COMPONENT_SIZES.iter().enumerate() {
            if flags >> k & 1 != 0 {
                at[k] = Some(offset);
                offset += size;
            }
        }
        if offset != stride || at[POSITION].is_none() {
            return Err(bad(format!("vertices of {stride} bytes do not match their declaration ({flags:#x})")));
        }
        Ok(Self { stride, at })
    }

    /// The floats of component `k` of `vertex`.
    pub(super) fn floats<const N: usize>(&self, vertex: &[u8], k: usize) -> Option<[f32; N]> {
        let at = self.at[k]?;
        Some(std::array::from_fn(|i| f32::from_le_bytes(vertex[at + i * 4..][..4].try_into().unwrap())))
    }

    /// The four bytes of component `k` of `vertex`.
    pub(super) fn bytes(&self, vertex: &[u8], k: usize) -> Option<[u8; 4]> {
        let at = self.at[k]?;
        Some(vertex[at..at + 4].try_into().unwrap())
    }

    pub(super) fn put_floats(&self, vertex: &mut [u8], k: usize, v: &[f32]) {
        if let Some(at) = self.at[k] {
            for (i, x) in v.iter().enumerate() {
                vertex[at + i * 4..at + i * 4 + 4].copy_from_slice(&x.to_le_bytes());
            }
        }
    }

    pub(super) fn put_bytes(&self, vertex: &mut [u8], k: usize, v: [u8; 4]) {
        if let Some(at) = self.at[k] {
            vertex[at..at + 4].copy_from_slice(&v);
        }
    }
}

/// A geometry of the template.
#[derive(Debug, Clone)]
pub(super) struct Original {
    /// Its detail level, and its model in it.
    pub(super) level: usize,
    pub(super) model: u64,
    pub(super) shader: u16,
    pub(super) geometry: u64,
    pub(super) vertex_buffer: u64,
    pub(super) index_buffer: u64,
    pub(super) declaration: u64,
    pub(super) layout: Layout,
    /// Skinned: the skeleton bones its blend indices stand for.
    pub(super) bones: Option<Vec<u16>>,
    /// The piece it belongs to (models that are not skinned).
    pub(super) site: Site,
    /// Its bounding sphere (models that are not skinned).
    pub(super) sphere: Option<[f32; 4]>,
    pub(super) positions: Vec<[f32; 3]>,
    pub(super) vertices: Vec<u8>,
    pub(super) indices: Vec<u16>,
}

impl Original {
    fn read(
        res: &Resource,
        (level, model, site): (usize, u64, Site),
        shader: u16,
        geometry: u64,
    ) -> Result<Self, ResourceError> {
        let vertex_buffer = ptr(res, geometry + 0x0C)?;
        let index_buffer = ptr(res, geometry + 0x1C)?;
        let declaration = ptr(res, vertex_buffer + 0x10)?;
        let stride = res.u32(vertex_buffer + 0x0C)? as usize;
        let layout = Layout::read(res, declaration, stride)?;
        let count = res.u16(vertex_buffer + 0x04)? as usize;
        let vertices = res.bytes(ptr(res, vertex_buffer + 0x08)?, count * stride)?.to_vec();
        let positions = vertices.chunks_exact(stride).filter_map(|v| layout.floats(v, POSITION)).collect();
        let index_count = res.u32(index_buffer + 0x04)? as usize;
        let indices = res.bytes(ptr(res, index_buffer + 0x08)?, index_count * 2)?;
        let indices: Vec<u16> = indices.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        if indices.iter().any(|&i| i as usize >= count) {
            return Err(bad("index outside the vertex buffer"));
        }
        Ok(Self {
            level,
            model,
            shader,
            geometry,
            vertex_buffer,
            index_buffer,
            declaration,
            bones: read_bones(res, model, geometry, &layout)?,
            layout,
            site,
            sphere: None,
            positions,
            vertices,
            indices,
        })
    }

    pub(super) fn vertex(&self, i: usize) -> &[u8] {
        &self.vertices[i * self.layout.stride..][..self.layout.stride]
    }

    /// The positions in the drawable's space.
    pub(super) fn placed(&self) -> Vec<[f32; 3]> {
        match &self.site.place {
            Some(to) => self.positions.iter().map(|p| math::transform_point(to, *p)).collect(),
            None => self.positions.clone(),
        }
    }

    /// The normals in the drawable's space (none, if the vertices have none).
    pub(super) fn placed_normals(&self) -> Vec<[f32; 3]> {
        let normals = (0..self.positions.len()).filter_map(|i| self.layout.floats(self.vertex(i), NORMAL));
        match &self.site.place {
            Some(to) => normals.map(|n| math::transform_dir(to, n)).collect(),
            None => normals.collect(),
        }
    }

    /// The bones and weights of vertex `i`.
    pub(super) fn blend(&self, i: usize) -> Option<([u16; 4], [u8; 4])> {
        let bones = self.bones.as_ref()?;
        let v = self.vertex(i);
        let indices = self.layout.bytes(v, INDICES)?;
        let weights = self.layout.bytes(v, WEIGHTS)?;
        Some((indices.map(|k| bones.get(k as usize).copied().unwrap_or(0)), weights))
    }
}

/// The bone table of a geometry of a skinned model.
fn read_bones(res: &Resource, model: u64, geometry: u64, layout: &Layout) -> Result<Option<Vec<u16>>, ResourceError> {
    if res.u8(model + 0x15)? == 0 {
        return Ok(None);
    }
    let table = ptr(res, geometry + 0x38)?;
    let count = res.u16(geometry + 0x3E)? as u64;
    if table == 0 || count == 0 || layout.at[WEIGHTS].is_none() || layout.at[INDICES].is_none() {
        return Err(bad("a skinned mesh without bones"));
    }
    (0..count).map(|i| res.u16(table + i * 2)).collect::<Result<_, _>>().map(Some)
}

/// The number of detail levels of the drawable at `root` (they come first, without gaps).
pub(super) fn level_count(res: &Resource, root: u64) -> Result<usize, ResourceError> {
    let mut count = 0;
    for k in 0..4 {
        if ptr(res, root + 0x40 + k * 4)? != 0 {
            if count != k as usize {
                return Err(bad("the model's detail levels have a gap"));
            }
            count += 1;
        }
    }
    Ok(count)
}

/// Every geometry of the drawable at `root`, level after level.
pub(super) fn originals(res: &Resource, root: u64, pieces: &Pieces) -> Result<Vec<Original>, ResourceError> {
    let mut out = Vec::new();
    for level in 0..level_count(res, root)? {
        let models = pointer_list(res, ptr(res, root + 0x40 + level as u64 * 4)?)?;
        for (nth, model) in models.into_iter().enumerate() {
            if model == 0 {
                return Err(bad("the model has an empty entry"));
            }
            let number = res.u8(model + 0x17)?;
            let site = Site { number, bone: pieces.bone(number, nth), place: pieces.place(number) };
            read_model(res, (level, model, site), &mut out)?;
        }
    }
    if out.iter().any(|o| o.bones.is_some() != out[0].bones.is_some()) {
        return Err(bad("the model mixes skinned and fixed meshes"));
    }
    Ok(out)
}

fn read_model(
    res: &Resource,
    (level, model, site): (usize, u64, Site),
    out: &mut Vec<Original>,
) -> Result<(), ResourceError> {
    let geometries = pointer_list(res, model + 0x04)?;
    let mapping = ptr(res, model + 0x10)?;
    let spheres = ptr(res, model + 0x0C)?;
    // With several geometries, the first sphere is around all of them.
    let first = u64::from(geometries.len() > 1);
    for (i, &geometry) in geometries.iter().enumerate() {
        let shader = if mapping != 0 { res.u16(mapping + i as u64 * 2)? } else { 0 };
        let mut o = Original::read(res, (level, model, site), shader, geometry)?;
        if spheres != 0 {
            o.sphere = Some(crate::drawable::floats(res, spheres + (first + i as u64) * 16)?);
        }
        out.push(o);
    }
    Ok(())
}
