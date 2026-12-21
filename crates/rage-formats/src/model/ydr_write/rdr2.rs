//! Writing drawables (`.ydr`) of Red Dead Redemption 2 (resource version 162)
//! with new geometry, on top of an existing drawable as the template.
//!
//! As for GTA V Enhanced, the shaders stay the template's: each new mesh is
//! drawn with one of its shaders and takes the vertex layout of a template
//! geometry that uses it. The template's memory is kept as it is, at the same
//! addresses, and the new structures are appended to the system segment (the
//! old geometry stays in the file, unused). The graphics segment is not
//! touched: vertex and index data of RDR2 drawables live in system memory.
//!
//! Layout used here (measured on the game's drawables):
//! * drawable: `0x08` pages info, `0x10` shader group, `0x18` skeleton,
//!   `0x20` bounding sphere (centre, radius), `0x30`/`0x40` bounding box,
//!   `0x50..0x70` the model lists of the four detail levels, `0x70` their
//!   distances (the distance at which a level gives way to the next one,
//!   10000.0 for the last and for a level that is not there) and `0x80` their
//!   render masks (u32 each, 0 for a level that is not there);
//! * model list (0x10): pointer to the model pointers, count and capacity
//!   (u16 each) at `0x08`;
//! * model (0x40): `0x08` geometry pointers, `0x10` count and capacity (u16),
//!   `0x18` bounding boxes (one per geometry, after one around all of them
//!   when there are several; `w` repeats `x`), `0x20` shader index per
//!   geometry (u16), `0x28` bone tags, `0x30` skeleton binding;
//! * geometry (0x40): `0x08` vertex buffer, `0x10` index buffer;
//! * vertex buffer (0x40): `0x08` vertex count, `0x0C` stride, `0x18` data,
//!   `0x30` a 0x20-byte buffer object, `0x38` declaration; index buffer
//!   (0x40): `0x08` count, `0x0C` index size, `0x18` data, `0x30` buffer
//!   object;
//! * declaration (0x140): 52 stream offsets (u32), 52 element sizes, 52
//!   DXGI formats, then a u64 `(count × 4) << 8 | stride / 4 << 4 | 1`;
//!   slots 0 position, 4 normal, 8/9 tangent of the first/second texture
//!   coordinates, 16/17 blend weights, 20/21 blend indices, 24/25 colours,
//!   28–30 texture coordinates;
//! * the vertex data is stored as one stream per slot, one after the other
//!   in slot order, without padding (stream `s` starts at `offset[s]`, vertex
//!   `i` of it at `offset[s] + i × size[s]`).
//!
//! The pages info holds the number of system and graphics pages (bytes `0x08`
//! and `0x09`). Measured on 150 game drawables, a segment of `n` bytes has no
//! page when empty, one page when `n` is at most 0x10000 or a multiple of it,
//! and two otherwise; the counts are set for the new size of the segments.
//!
//! Blend weights (slot 16, four unsigned bytes) and indices (slot 20, four
//! bytes: skeleton bones) of a skinned template come from [`NewMesh::blend`]
//! when the mesh has one per vertex, else from the template's vertex nearest
//! to each new vertex. The second set (slots 17, 21) is left at the template's
//! first vertex, as are the other slots a mesh has no data for (the second
//! colour, a third set of texture coordinates).

use rage_resource::{Resource, ResourceError};

use super::{NewMesh, bad, bounds, dot, put_f32, put_u16, put_u32, smooth_normals, sub, tangents};

const SYS: u64 = Resource::ROOT;
const GEOMETRY_SIZE: usize = 0x40;
const BUFFER_SIZE: usize = 0x40;
const BUFFER_OBJECT_SIZE: usize = 0x20;
const MODEL_SIZE: usize = 0x40;
const DECLARATION_SIZE: usize = 0x140;
const SLOTS: usize = 52;
/// Where a declaration holds the offsets, sizes and formats of its slots.
const SIZES_AT: usize = SLOTS * 4;
const FORMATS_AT: usize = SIZES_AT + SLOTS;
const SUMMARY_AT: usize = 0x138;

/// Resource version of RDR2 drawables.
pub const VERSION_YDR_RDR2: u32 = 162;
/// What the game uses for the distance of a detail level that is not there.
const NO_LOD_DISTANCE: f32 = 10000.0;

const FORMAT_FLOAT3: u8 = 6;
const FORMAT_FLOAT2: u8 = 16;
const FORMAT_R10G10B10A2: u8 = 24;
const FORMAT_RGBA8: u8 = 28;
const FORMAT_RGBA8_UINT: u8 = 30;
/// Slots of the blend weights and indices (first set of four bones).
const SLOT_WEIGHTS: usize = 16;
const SLOT_INDICES: usize = 20;

/// A geometry of the template.
struct TemplateGeometry {
    model: u64,
    geometry: u64,
    shader: u16,
}

/// A stream of the vertices of a template geometry.
struct Slot {
    slot: usize,
    size: usize,
    format: u8,
    /// The value of the first vertex.
    first: Vec<u8>,
    /// The values of all the vertices.
    stream: Vec<u8>,
}

/// A geometry written: its address and bounding box.
struct Written {
    geometry: u64,
    bounds: ([f32; 3], [f32; 3]),
}

/// Appends blocks to the system segment of a resource.
struct Appender {
    system: Vec<u8>,
}

impl Appender {
    /// Appends `data` (16-byte aligned); gives its address.
    fn add(&mut self, data: &[u8]) -> u64 {
        while !self.system.len().is_multiple_of(16) {
            self.system.push(0);
        }
        let at = SYS + self.system.len() as u64;
        self.system.extend_from_slice(data);
        at
    }
}

fn check_template(template: &Resource) -> Result<(), ResourceError> {
    if template.version != VERSION_YDR_RDR2 {
        return Err(bad(format!(
            "the template is not a Red Dead Redemption 2 drawable (resource version {}, expected {VERSION_YDR_RDR2})",
            template.version
        )));
    }
    Ok(())
}

/// The geometries of the model at `model`, with their shaders.
fn model_geometries(template: &Resource, model: u64, out: &mut Vec<TemplateGeometry>) -> Result<(), ResourceError> {
    let (geometries, mapping) = (template.u64(model + 0x08)?, template.u64(model + 0x20)?);
    for g in 0..u64::from(template.u16(model + 0x10)?) {
        let shader = if mapping != 0 { template.u16(mapping + g * 2)? } else { 0 };
        out.push(TemplateGeometry { model, geometry: template.u64(geometries + g * 8)?, shader });
    }
    Ok(())
}

/// The geometries of the models in the list at `list`.
fn list_geometries(template: &Resource, list: u64, out: &mut Vec<TemplateGeometry>) -> Result<(), ResourceError> {
    let models = template.u64(list)?;
    for m in 0..u64::from(template.u16(list + 8)?) {
        model_geometries(template, template.u64(models + m * 8)?, out)?;
    }
    Ok(())
}

/// Every geometry of the template's detail levels, the most detailed first.
fn template_geometries(template: &Resource) -> Result<Vec<TemplateGeometry>, ResourceError> {
    let mut out = Vec::new();
    for lod in 0..4 {
        let list = template.u64(SYS + 0x50 + lod * 8)?;
        if list != 0 {
            list_geometries(template, list, &mut out)?;
        }
    }
    if out.is_empty() {
        return Err(bad("the template has no geometry"));
    }
    Ok(out)
}

/// The shaders (indices into the template's shader group) the template's geometries use.
pub fn usable_shaders_rdr2(template: &Resource) -> Result<Vec<u16>, ResourceError> {
    check_template(template)?;
    let mut shaders: Vec<u16> = template_geometries(template)?.iter().map(|g| g.shader).collect();
    shaders.sort_unstable();
    shaders.dedup();
    Ok(shaders)
}

/// Whether the vertices of the buffer at `vb` are bound to more than one bone.
fn has_several_bones(template: &Resource, vb: u64) -> Result<bool, ResourceError> {
    let (count, data) = (template.u32(vb + 0x08)? as usize, template.u64(vb + 0x18)?);
    let offsets = template.bytes(template.u64(vb + 0x38)?, SIZES_AT)?;
    for s in read_slots(template, vb)?.iter().filter(|s| s.slot == SLOT_INDICES && s.format == FORMAT_RGBA8_UINT) {
        let offset = u32::from_le_bytes(offsets[s.slot * 4..s.slot * 4 + 4].try_into().unwrap_or_default());
        let stream = template.bytes(data + u64::from(offset), s.size * count)?;
        if stream.chunks_exact(s.size).any(|v| v != s.first.as_slice()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the template's vertices are bound to more than one bone. The new
/// vertices of such a template are all bound like the template's first vertex.
pub fn is_skinned_rdr2(template: &Resource) -> Result<bool, ResourceError> {
    check_template(template)?;
    for g in template_geometries(template)? {
        if has_several_bones(template, template.u64(g.geometry + 0x08)?)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The streams of the vertices of the buffer at `vb`.
fn read_slots(template: &Resource, vb: u64) -> Result<Vec<Slot>, ResourceError> {
    let count = template.u32(vb + 0x08)? as usize;
    let data = template.u64(vb + 0x18)?;
    let declaration = template.u64(vb + 0x38)?;
    let offsets = template.bytes(declaration, SIZES_AT)?;
    let sizes = template.bytes(declaration + SIZES_AT as u64, SLOTS)?;
    let formats = template.bytes(declaration + FORMATS_AT as u64, SLOTS)?;
    let mut slots = Vec::new();
    for slot in (0..SLOTS).filter(|&s| formats[s] != 0) {
        let offset = u32::from_le_bytes(offsets[slot * 4..slot * 4 + 4].try_into().unwrap_or_default());
        let size = usize::from(sizes[slot]);
        let stream = template.bytes(data + u64::from(offset), size * count)?.to_vec();
        let first = if count > 0 { stream[..size].to_vec() } else { vec![0; size] };
        slots.push(Slot { slot, size, format: formats[slot], first, stream });
    }
    Ok(slots)
}

/// `mesh` must be triangles of its vertices.
fn check_shape(what: &str, m: &NewMesh) -> Result<(), ResourceError> {
    let n = m.positions.len();
    if n == 0 || m.indices.is_empty() {
        return Err(bad(format!("{what} has no triangles")));
    }
    if n > super::MAX_VERTICES {
        return Err(bad(format!("{what} has {n} vertices, at most {} fit one geometry", super::MAX_VERTICES)));
    }
    if !m.indices.len().is_multiple_of(3) || m.indices.iter().any(|&k| k as usize >= n) {
        return Err(bad(format!("{what} has indices that are not triangles of its vertices")));
    }
    Ok(())
}

/// Normals, UVs and colours are there for every vertex or not at all.
fn check_attributes(what: &str, m: &NewMesh) -> Result<(), ResourceError> {
    let n = m.positions.len();
    for (name, len) in [("normals", m.normals.len()), ("uvs", m.uvs.len()), ("colours", m.colors.len())] {
        if len != 0 && len != n {
            return Err(bad(format!("{what} has {len} {name} for {n} vertices")));
        }
    }
    Ok(())
}

fn check_mesh(i: usize, m: &NewMesh, usable: &[u16]) -> Result<(), ResourceError> {
    let what = format!("mesh {i}");
    check_shape(&what, m)?;
    check_attributes(&what, m)?;
    if !usable.contains(&m.shader) {
        return Err(bad(format!("{what} uses shader {}; the template's geometries use {usable:?}", m.shader)));
    }
    Ok(())
}

fn check_meshes(meshes: &[NewMesh], usable: &[u16]) -> Result<(), ResourceError> {
    if meshes.is_empty() {
        return Err(bad("no meshes to write"));
    }
    for (i, m) in meshes.iter().enumerate() {
        check_mesh(i, m, usable)?;
    }
    Ok(())
}

fn check_levels(lods: &[&[NewMesh]], usable: &[u16]) -> Result<(), ResourceError> {
    if lods.is_empty() || lods.len() > 4 {
        return Err(bad(format!("{} detail levels; one to four are possible", lods.len())));
    }
    for (k, meshes) in lods.iter().enumerate() {
        let level = |e: ResourceError| bad(format!("detail level {k}: {e}"));
        check_meshes(meshes, usable).map_err(level)?;
    }
    Ok(())
}

/// A value 0–1 as an unsigned byte.
fn unorm8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Writes four values (−1..1, `a` 0..3) as unsigned 10:10:10:2.
fn pack_1010102(v: [f32; 3], a: u32) -> [u8; 4] {
    let c = |x: f32| ((x.clamp(-1.0, 1.0) * 0.5 + 0.5) * 1023.0).round() as u32;
    (c(v[0]) | c(v[1]) << 10 | c(v[2]) << 20 | (a & 3) << 30).to_le_bytes()
}

/// A tangent as the game stores it: the sign of the handedness in the two bits
/// at the top (3: negative).
fn pack_tangent(t: [f32; 4]) -> [u8; 4] {
    pack_1010102([t[0], t[1], t[2]], if t[3] < 0.0 { 3 } else { 0 })
}

/// What one vertex stream of `mesh` holds, for every vertex.
struct Sources<'a> {
    mesh: &'a NewMesh,
    normals: Vec<[f32; 3]>,
    tangents: Vec<[f32; 4]>,
    /// Per vertex the template vertex nearest to it, when the template is
    /// skinned and the mesh has no blends of its own.
    nearest: Vec<usize>,
}

/// The template's vertex positions, if its vertices are skinned.
fn skinned_positions(slots: &[Slot]) -> Option<Vec<[f32; 3]>> {
    let skinned = slots.iter().any(|s| s.slot == SLOT_INDICES && s.format == FORMAT_RGBA8_UINT);
    let position = slots.iter().find(|s| s.slot == 0 && s.format == FORMAT_FLOAT3)?;
    let at = |v: &[u8], k: usize| f32::from_le_bytes(v[k * 4..k * 4 + 4].try_into().unwrap_or_default());
    skinned.then(|| position.stream.as_chunks::<12>().0.iter().map(|v| [at(v, 0), at(v, 1), at(v, 2)]).collect())
}

impl<'a> Sources<'a> {
    fn new(mesh: &'a NewMesh, slots: &[Slot]) -> Self {
        let normals =
            if mesh.normals.len() == mesh.positions.len() { mesh.normals.clone() } else { smooth_normals(mesh) };
        let tangents = tangents(mesh, &normals);
        let nearest = match skinned_positions(slots) {
            Some(template) if mesh.blend.len() != mesh.positions.len() => nearest_points(&template, &mesh.positions),
            _ => Vec::new(),
        };
        Self { mesh, normals, tangents, nearest }
    }

    /// The bytes of vertex `i` in stream `slot`, if the mesh has them.
    fn value(&self, slot: &Slot, i: usize) -> Option<Vec<u8>> {
        let m = self.mesh;
        let bytes = match (slot.slot, slot.format) {
            (0, FORMAT_FLOAT3) => m.positions[i].iter().flat_map(|v| v.to_le_bytes()).collect(),
            (4, FORMAT_R10G10B10A2) => pack_1010102(self.normals[i], 0).to_vec(),
            (8 | 9, FORMAT_R10G10B10A2) => pack_tangent(self.tangents[i]).to_vec(),

            (24, FORMAT_RGBA8) => m.colors.get(i).copied().unwrap_or([1.0; 4]).map(unorm8).to_vec(),
            (28 | 29, FORMAT_FLOAT2) => {
                m.uvs.get(i).copied().unwrap_or([0.0; 2]).iter().flat_map(|v| v.to_le_bytes()).collect()
            }
            (SLOT_WEIGHTS | SLOT_INDICES, FORMAT_RGBA8 | FORMAT_RGBA8_UINT) => return self.blend_value(slot, i),
            _ => return None,
        };
        Some(bytes)
    }

    /// The blend weights or indices of vertex `i`: the mesh's, or those of
    /// the template's nearest vertex.
    fn blend_value(&self, slot: &Slot, i: usize) -> Option<Vec<u8>> {
        if let Some(blend) = self.mesh.blend.get(i).filter(|_| self.mesh.blend.len() == self.mesh.positions.len()) {
            return Some(if slot.slot == SLOT_WEIGHTS {
                pack_weights(blend.weights).to_vec()
            } else {
                blend_indices(blend)
            });
        }
        let at = *self.nearest.get(i)? * slot.size;
        slot.stream.get(at..at + slot.size).map(<[u8]>::to_vec)
    }
}

/// Weights as unsigned bytes that add up to 255 (the rest goes to the largest).
fn pack_weights(weights: [f32; 4]) -> [u8; 4] {
    let total: f32 = weights.iter().map(|w| w.max(0.0)).sum();
    if total <= 0.0 {
        return [255, 0, 0, 0];
    }
    let mut bytes = weights.map(|w| unorm8(w.max(0.0) / total));
    let sum: i32 = bytes.iter().map(|&b| i32::from(b)).sum();
    let largest = (0..4).max_by_key(|&k| bytes[k]).unwrap_or(0);
    bytes[largest] = (i32::from(bytes[largest]) + 255 - sum).clamp(0, 255) as u8;
    bytes
}

/// The bone indices of a blend, one byte each (bones past 255 are not possible here).
fn blend_indices(blend: &super::Blend) -> Vec<u8> {
    blend.bones.iter().map(|&b| b.min(255) as u8).collect()
}

/// For each of `points`, the index of the nearest of `candidates` (a grid
/// of cells keeps this fast for large meshes).
fn nearest_points(candidates: &[[f32; 3]], points: &[[f32; 3]]) -> Vec<usize> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let (min, max) = bounds(candidates.iter());
    let side = ((candidates.len() as f32 / 4.0).cbrt().ceil().max(1.0)) as usize;
    let size = (0..3).map(|k| (max[k] - min[k]) / side as f32).fold(0.0f32, f32::max).max(1e-6);
    let cell = |p: &[f32; 3]| [0, 1, 2].map(|k| (((p[k] - min[k]) / size).floor().max(0.0) as usize).min(side - 1));
    let mut grid = vec![Vec::new(); side * side * side];
    for (i, c) in candidates.iter().enumerate() {
        let [x, y, z] = cell(c);
        grid[(z * side + y) * side + x].push(i);
    }
    points.iter().map(|p| nearest_in_grid(candidates, &grid, side, size, (p, cell(p)))).collect()
}

/// The cells at `ring` cells (chessboard distance) from `c`, as indices into the grid.
fn ring_cells(c: [usize; 3], ring: usize, side: usize) -> Vec<usize> {
    let range = |k: usize| c[k].saturating_sub(ring)..=(c[k] + ring).min(side - 1);
    let mut cells = Vec::new();
    for z in range(2) {
        for y in range(1) {
            cells.extend(
                range(0)
                    .filter(|&x| x.abs_diff(c[0]).max(y.abs_diff(c[1])).max(z.abs_diff(c[2])) == ring)
                    .map(|x| (z * side + y) * side + x),
            );
        }
    }
    cells
}

fn nearest_in_grid(
    candidates: &[[f32; 3]],
    grid: &[Vec<usize>],
    side: usize,
    size: f32,
    (p, c): (&[f32; 3], [usize; 3]),
) -> usize {
    let (mut best, mut best_d) = (0, f32::MAX);
    for ring in 0..=side {
        // Nothing in this ring is nearer than (ring - 1) cells.
        if ((ring as f32 - 1.0) * size).powi(2) > best_d {
            break;
        }
        for &i in ring_cells(c, ring, side).iter().flat_map(|&cell| &grid[cell]) {
            let d = dot(sub(candidates[i], *p), sub(candidates[i], *p));
            if d < best_d {
                (best, best_d) = (i, d);
            }
        }
    }
    best
}

/// The vertex data of `mesh` in the streams of `slots`, and the declaration's
/// offsets for them.
fn vertex_streams(mesh: &NewMesh, slots: &[Slot]) -> (Vec<u8>, [u32; SLOTS]) {
    let n = mesh.positions.len();
    let sources = Sources::new(mesh, slots);
    let mut data = Vec::new();
    let mut offsets = [0u32; SLOTS];
    for slot in slots {
        offsets[slot.slot] = data.len() as u32;
        for i in 0..n {
            match sources.value(slot, i) {
                Some(v) if v.len() == slot.size => data.extend(v),
                _ => data.extend_from_slice(&slot.first),
            }
        }
    }
    (data, offsets)
}

fn copy(template: &Resource, at: u64, len: usize) -> Result<Vec<u8>, ResourceError> {
    Ok(template.bytes(at, len)?.to_vec())
}

fn put_u64(d: &mut [u8], at: usize, v: u64) {
    d[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// Appends a copy of the structure at `at` of the template, if there is one.
fn add_copy(out: &mut Appender, template: &Resource, at: u64, len: usize) -> Result<u64, ResourceError> {
    if at == 0 { Ok(0) } else { Ok(out.add(&copy(template, at, len)?)) }
}

/// The size of one vertex of the template's buffer at `vb`, which `slots` must add up to.
fn vertex_stride(template: &Resource, vb: u64, slots: &[Slot]) -> Result<usize, ResourceError> {
    let stride: usize = slots.iter().map(|s| s.size).sum();
    if stride == 0 || stride != template.u32(vb + 0x0C)? as usize {
        return Err(bad("the template's vertex buffer does not match its declaration"));
    }
    Ok(stride)
}

/// The declaration of the template's buffer at `vb`, with the offsets of the new streams.
fn write_declaration(
    out: &mut Appender,
    template: &Resource,
    vb: u64,
    offsets: &[u32; SLOTS],
    (vertices, stride): (usize, usize),
) -> Result<u64, ResourceError> {
    let mut declaration = copy(template, template.u64(vb + 0x38)?, DECLARATION_SIZE)?;
    for (slot, offset) in offsets.iter().enumerate() {
        put_u32(&mut declaration, slot * 4, *offset);
    }
    put_u64(&mut declaration, SUMMARY_AT, ((vertices as u64 * 4) << 8) | ((stride as u64 / 4) << 4) | 1);
    Ok(out.add(&declaration))
}

/// The bytes of the vertex buffer for `n` vertices at `data` (in the appended data), after the template's at `vb`.
fn write_vertex_buffer(
    out: &mut Appender,
    template: &Resource,
    vb: u64,
    (n, data, declaration): (usize, u64, u64),
) -> Result<Vec<u8>, ResourceError> {
    let mut buffer = copy(template, vb, BUFFER_SIZE)?;
    put_u32(&mut buffer, 0x08, n as u32);
    put_u64(&mut buffer, 0x18, data);
    put_u64(&mut buffer, 0x30, add_copy(out, template, template.u64(vb + 0x30)?, BUFFER_OBJECT_SIZE)?);
    put_u64(&mut buffer, 0x38, declaration);
    Ok(buffer)
}

/// The bytes of the index buffer for `count` indices at `data` (in the appended data), after the template's at `ib`.
fn write_index_buffer(
    out: &mut Appender,
    template: &Resource,
    ib: u64,
    (count, data): (usize, u64),
) -> Result<Vec<u8>, ResourceError> {
    let mut buffer = copy(template, ib, BUFFER_SIZE)?;
    put_u32(&mut buffer, 0x08, count as u32);
    put_u32(&mut buffer, 0x0C, 2);
    put_u64(&mut buffer, 0x18, data);
    put_u64(&mut buffer, 0x30, add_copy(out, template, template.u64(ib + 0x30)?, BUFFER_OBJECT_SIZE)?);
    Ok(buffer)
}

/// The geometry for `mesh`, made from the template's `source`.
fn write_geometry(
    out: &mut Appender,
    template: &Resource,
    source: &TemplateGeometry,
    mesh: &NewMesh,
) -> Result<Written, ResourceError> {
    let vb = template.u64(source.geometry + 0x08)?;
    let ib = template.u64(source.geometry + 0x10)?;
    let slots = read_slots(template, vb)?;
    let stride = vertex_stride(template, vb, &slots)?;
    let (data, offsets) = vertex_streams(mesh, &slots);
    let n = mesh.positions.len();
    let data = out.add(&data);
    let index_data: Vec<u8> = mesh.indices.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect();
    let index_data = out.add(&index_data);
    let declaration = write_declaration(out, template, vb, &offsets, (n, stride))?;
    let vertex_buffer = write_vertex_buffer(out, template, vb, (n, data, declaration))?;
    let index_buffer = write_index_buffer(out, template, ib, (mesh.indices.len(), index_data))?;
    let mut geometry = copy(template, source.geometry, GEOMETRY_SIZE)?;
    put_u64(&mut geometry, 0x08, out.add(&vertex_buffer));
    put_u64(&mut geometry, 0x10, out.add(&index_buffer));
    Ok(Written { geometry: out.add(&geometry), bounds: bounds(mesh.positions.iter()) })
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

/// The model holding `written`, from a copy of the template's `source`; gives
/// the address of the model list that holds it.
fn write_model(
    out: &mut Appender,
    template: &Resource,
    source: u64,
    meshes: &[NewMesh],
    written: &[Written],
) -> Result<u64, ResourceError> {
    let n = meshes.len();
    let mut pointers = vec![0u8; (8 * n).max(16)];
    for (i, w) in written.iter().enumerate() {
        put_u64(&mut pointers, i * 8, w.geometry);
    }
    let all = bounds(meshes.iter().flat_map(|m| &m.positions));
    let mut boxes = vec![0u8; 32 * if n > 1 { n + 1 } else { 1 }];
    if n > 1 {
        put_box(&mut boxes, 0, all);
    }
    for (i, w) in written.iter().enumerate() {
        put_box(&mut boxes, 32 * (i + usize::from(n > 1)), w.bounds);
    }
    let mut shaders = vec![0u8; (2 * n).div_ceil(16) * 16];
    for (i, m) in meshes.iter().enumerate() {
        put_u16(&mut shaders, i * 2, m.shader);
    }
    let mut model = copy(template, source, MODEL_SIZE)?;
    put_u64(&mut model, 0x08, out.add(&pointers));
    put_u16(&mut model, 0x10, n as u16);
    put_u16(&mut model, 0x12, n as u16);
    put_u64(&mut model, 0x18, out.add(&boxes));
    put_u64(&mut model, 0x20, out.add(&shaders));
    let mut models = vec![0u8; 16];
    put_u64(&mut models, 0, out.add(&model));
    let mut list = vec![0u8; 16];
    put_u64(&mut list, 0, out.add(&models));
    put_u16(&mut list, 8, 1);
    put_u16(&mut list, 10, 1);
    Ok(out.add(&list))
}

/// What the template's detail levels have: switch distance and render mask.
struct Levels {
    distances: [f32; 4],
    masks: [u32; 4],
    /// How many levels the template has.
    count: usize,
}

impl Levels {
    fn read(template: &Resource) -> Result<Levels, ResourceError> {
        let mut levels = Levels { distances: [NO_LOD_DISTANCE; 4], masks: [0; 4], count: 0 };
        for k in 0..4u64 {
            if template.u64(SYS + 0x50 + k * 8)? != 0 {
                levels.count = k as usize + 1;
            }
            levels.distances[k as usize] = f32::from_bits(template.u32(SYS + 0x70 + k * 4)?);
            levels.masks[k as usize] = template.u32(SYS + 0x80 + k * 4)?;
        }
        Ok(levels)
    }

    /// The distance at which level `k` of `count` gives way to the next one:
    /// the template's where it has a next level, 50 m doubling per level
    /// otherwise; none for the last level.
    fn distance(&self, k: usize, count: usize) -> f32 {
        if k + 1 >= count {
            NO_LOD_DISTANCE
        } else if k + 1 < self.count && self.distances[k] > 0.0 && self.distances[k] < NO_LOD_DISTANCE {
            self.distances[k]
        } else {
            50.0 * (1 << k) as f32
        }
    }

    /// The render mask of level `k`: the template's, or the first level's.
    fn mask(&self, k: usize) -> u32 {
        if k < self.count { self.masks[k] } else { self.masks[0] }
    }
}

/// Points the drawable at the new model lists (one per detail level) and sets
/// its bounds from the most detailed level.
fn set_root(system: &mut [u8], lists: &[u64], meshes: &[NewMesh], levels: &Levels) {
    let all = bounds(meshes.iter().flat_map(|m| &m.positions));
    let centre = [(all.0[0] + all.1[0]) / 2.0, (all.0[1] + all.1[1]) / 2.0, (all.0[2] + all.1[2]) / 2.0];
    let radius = meshes
        .iter()
        .flat_map(|m| &m.positions)
        .map(|p| dot(sub(*p, centre), sub(*p, centre)).sqrt())
        .fold(0.0f32, f32::max);
    for (k, c) in centre.iter().enumerate() {
        put_f32(system, 0x20 + k * 4, *c);
        put_f32(system, 0x30 + k * 4, all.0[k]);
        put_f32(system, 0x40 + k * 4, all.1[k]);
    }
    put_f32(system, 0x2C, radius);
    system[0x50..0x70].fill(0);
    for lod in 0..4 {
        let present = lod < lists.len();
        if let Some(list) = lists.get(lod) {
            put_u64(system, 0x50 + lod * 8, *list);
        }
        put_f32(system, 0x70 + lod * 4, if present { levels.distance(lod, lists.len()) } else { NO_LOD_DISTANCE });
        put_u32(system, 0x80 + lod * 4, if present { levels.mask(lod) } else { 0 });
    }
}

/// The template geometry that uses `shader`.
fn source_for(geometries: &[TemplateGeometry], shader: u16) -> Result<&TemplateGeometry, ResourceError> {
    geometries.iter().find(|g| g.shader == shader).ok_or_else(|| bad("shader not in the template"))
}

/// One geometry per mesh, each from a template geometry with the same shader.
fn write_geometries(
    out: &mut Appender,
    template: &Resource,
    geometries: &[TemplateGeometry],
    meshes: &[NewMesh],
) -> Result<Vec<Written>, ResourceError> {
    let mut written = Vec::new();
    for mesh in meshes {
        written.push(write_geometry(out, template, source_for(geometries, mesh.shader)?, mesh)?);
    }
    Ok(written)
}

/// The page count the game's drawables have for a segment of `len` bytes.
fn page_count(len: usize) -> u8 {
    match len {
        0 => 0,
        1..=0x10000 => 1,
        _ if len.is_multiple_of(0x10000) => 1,
        _ => 2,
    }
}

/// Sets the page counts in the drawable's pages info (if it has one) for the
/// size of its segments.
fn set_page_counts(system: &mut [u8], graphics_len: usize) {
    let info = u64::from_le_bytes(system[8..16].try_into().unwrap_or_default());
    let at = info.wrapping_sub(SYS) as usize;
    if info >= SYS && at + 16 <= system.len() {
        system[at + 8] = page_count(system.len());
        system[at + 9] = page_count(graphics_len);
    }
}

/// A drawable with `meshes` as its geometry, built on `template` (a Red Dead
/// Redemption 2 `.ydr`, read with [`Resource`]). Every mesh uses one of the
/// template's shaders ([`usable_shaders_rdr2`]) and takes its vertex layout;
/// the result has one detail level. Slots the template's vertices have and the
/// mesh has no data for repeat the template's first vertex (for the blend
/// weights and indices of a skinned template see the module documentation).
pub fn replace_meshes_rdr2(template: &Resource, meshes: &[NewMesh]) -> Result<Resource, ResourceError> {
    replace_lods_rdr2(template, &[meshes])
}

/// Like [`replace_meshes_rdr2`] with one to four detail levels: `lods[0]` is
/// shown close up, the following ones further away. The drawable's bounds
/// are those of the first level.
pub fn replace_lods_rdr2(template: &Resource, lods: &[&[NewMesh]]) -> Result<Resource, ResourceError> {
    let usable = usable_shaders_rdr2(template)?;
    let geometries = template_geometries(template)?;
    check_levels(lods, &usable)?;
    let levels = Levels::read(template)?;
    let mut out = Appender { system: template.system.clone() };
    let mut lists = Vec::new();
    for meshes in lods {
        let written = write_geometries(&mut out, template, &geometries, meshes)?;
        let first = source_for(&geometries, meshes[0].shader)?;
        lists.push(write_model(&mut out, template, first.model, meshes, &written)?);
    }
    set_root(&mut out.system, &lists, lods[0], &levels);
    let mut system = out.system;
    system.resize(system.len().next_multiple_of(16), 0);
    set_page_counts(&mut system, template.graphics.len());
    Ok(Resource { version: template.version, system, graphics: template.graphics.clone() })
}

#[cfg(test)]
mod tests;
