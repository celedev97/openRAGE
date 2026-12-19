//! Writing GTA IV collisions: a triangle mesh in place of a map area's
//! `.wbn`, or of one bound of a `.wbd` dictionary.
//!
//! The map's collisions are bounds with a bounding volume hierarchy
//! (`phBoundBVH`, type 10), in a `.wbn` mostly several in a composite (type
//! 12), each a piece of the area. Layout, checked on all 5,931 of the game
//! (see also [`crate::wbn`]):
//!
//! * bound (0xF0): `0x08` radius around `0x30` of every vertex, `0x10`/`0x20`
//!   the vertices' box grown by the margin at `0x70`, `0x50` centre of the
//!   surface, `0xE0` the hierarchy;
//! * polygon (32 bytes): normal, area with the index of its material in the
//!   lowest byte, four corners (the fourth 0: a triangle), and per edge
//!   (corners k, k + 1) the polygon on its other side (u16, 0xFFFF: none);
//! * material (u32): its type in the low byte, and flags;
//! * hierarchy (0x60): `0x00` nodes, count and capacity (u32), `0x10` box
//!   min, `0x20` max (the bound's), `0x30` 1 / quantum, `0x40` quantum (box
//!   size / 65535), `0x50` subtree headers, count and capacity (u16). Nodes
//!   and headers are GTA V's ([`crate::ybn_write`]), but the quantized boxes
//!   are u16 from the box's min, and a leaf's polygon count is a single byte;
//! * composite (0xA0): `0x08` radius around the middle of its box, `0x80`
//!   children, `0x84` and `0x88` matrices, `0x8C` box min and max per child,
//!   `0x90` count and capacity (u16).
//!
//! Like the model writer, nothing of the structures is invented: new bounds
//! are copies of one of the template's. The shapes of things that move are
//! written by [`replace_shapes`] and [`replace_fragment_parts`]; a wheel
//! (type 5) is refused.

use rage_resource::rsc5::{At, Block, Pages, Rsc5Editor, flags as page_flags};
use rage_resource::{Resource, ResourceError};

use crate::wbn::kind;
use crate::ybn_write::geometry::{Built, build_geometry, sub};
use crate::ybn_write::{CollisionMesh, check_mesh};

mod check;
mod shapes;
mod surface;

pub use check::{Checked, check_bound, check_fragment, check_shapes, check_written};
pub use shapes::{
    FragmentPart, MAX_SHAPE_TRIANGLES, fragment_parts, has_shapes, replace_fragment_parts, replace_shapes,
};
use surface::{Surfaces, Triangle, polygons};

const BVH_BOUND_SIZE: usize = 0xF0;
const BVH_SIZE: usize = 0x60;
const COMPOSITE_SIZE: usize = 0xA0;
/// What a file keeps of its first page when everything else is written anew:
/// the root, and the page list it points at.
const ROOT_SIZE: usize = 0x20;
const PAGE_LIST_SIZE: usize = 0x210;
/// Most triangles of one bound in a composite (the game's have up to 8,201 polygons).
const PIECE_TRIANGLES: usize = 8000;
/// No polygon on the other side of an edge.
const NO_NEIGHBOUR: u16 = 0xFFFF;

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

fn ptr(res: &Resource, at: u64) -> Result<u64, ResourceError> {
    res.u32(at).map(u64::from)
}

fn vec3(res: &Resource, at: u64) -> Result<[f32; 3], ResourceError> {
    let f = |k| res.u32(at + k).map(f32::from_bits);
    Ok([f(0)?, f(4)?, f(8)?])
}

fn put_u16(d: &mut [u8], at: usize, v: u16) {
    d[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn put_u32(d: &mut [u8], at: usize, v: u32) {
    d[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_vec3(d: &mut [u8], at: usize, v: [f32; 3]) {
    v.iter().enumerate().for_each(|(k, x)| put_u32(d, at + k * 4, x.to_bits()));
}

/// Which collision of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// The one of a `.wbn`.
    File,
    /// An entry of a `.wbd`.
    Entry(usize),
    /// A part of a fragment (`.wft`).
    Part(usize),
}

/// The name hashes of a `.wbd`'s bounds, in order.
pub fn entry_hashes(res: &Resource) -> Result<Vec<u32>, ResourceError> {
    let root = Resource::ROOT;
    let hashes = ptr(res, root + 0x10)?;
    (0..u64::from(res.u16(root + 0x1C)?)).map(|i| res.u32(hashes + i * 4)).collect()
}

/// Where the pointer to a bound is.
fn slot(res: &Resource, which: Which) -> Result<u64, ResourceError> {
    let root = Resource::ROOT;
    match which {
        Which::File => Ok(root + 0x08),
        Which::Entry(i) if i < res.u16(root + 0x1C)? as usize => Ok(ptr(res, root + 0x18)? + i as u64 * 4),
        Which::Entry(i) => Err(bad(format!("the dictionary has no bound {i}"))),
        Which::Part(_) => Err(unsupported()),
    }
}

fn bound_at(res: &Resource, which: Which) -> Result<u64, ResourceError> {
    match ptr(res, slot(res, which)?)? {
        0 => Err(bad("there is no bound to replace")),
        at => Ok(at),
    }
}

/// The bounds with a hierarchy that make up the collision at `at`.
fn pieces_of(res: &Resource, at: u64) -> Result<Vec<u64>, ResourceError> {
    match res.u8(at + 0x04)? {
        kind::BVH => Ok(vec![at]),
        kind::COMPOSITE => {
            let children = ptr(res, at + 0x80)?;
            let all: Vec<u64> =
                (0..u64::from(res.u16(at + 0x90)?)).map(|i| ptr(res, children + i * 4)).collect::<Result<_, _>>()?;
            if all.is_empty() || all.iter().any(|&c| c == 0 || !matches!(res.u8(c + 0x04), Ok(kind::BVH))) {
                return Err(unsupported());
            }
            Ok(all)
        }
        _ => Err(unsupported()),
    }
}

fn unsupported() -> ResourceError {
    bad("this collision is none of a map area: it has no hierarchy")
}

/// Whether the collision can be replaced.
pub fn can_replace(res: &Resource, which: Which) -> bool {
    bound_at(res, which).and_then(|at| pieces_of(res, at)).is_ok()
}

/// The template's file (`flags`: those of its RSC5 header) with one of its
/// collisions replaced by `mesh`. A triangle's material gets the flags of the
/// nearest surface of the original with the same type; one without a material
/// the material of the nearest surface.
pub fn replace_collision(
    template: &Resource,
    flags: u32,
    which: Which,
    mesh: &CollisionMesh,
) -> Result<Vec<u8>, ResourceError> {
    check_mesh(mesh)?;
    let at = bound_at(template, which)?;
    let pieces = pieces_of(template, at)?;
    let composite = template.u8(at + 0x04)? == kind::COMPOSITE;
    let mut originals = Vec::new();
    for &p in &pieces {
        originals.extend(polygons(template, p)?);
    }
    let (mesh, entries) = with_materials(&originals, mesh)?;
    let parts = if composite { split(mesh, PIECE_TRIANGLES) } else { vec![mesh] };
    let built: Vec<Built> = parts.iter().map(|m| build_geometry(m, 0)).collect::<Result<_, _>>()?;

    let slot = slot(template, which)?;
    let mut e = match which {
        Which::File => only_root(template)?,
        Which::Entry(_) | Which::Part(_) => Rsc5Editor::new(template, flags)?,
    };
    let slot = At::Kept(slot);
    let structure = Structure::read(template, pieces[0])?;
    let mut bounds = Vec::new();
    for b in &built {
        bounds.push(write_bound(&mut e, &structure, b, &entries));
    }
    match bounds.as_slice() {
        [(one, ..)] => e.point(slot, *one),
        _ => {
            let composite = template.bytes(at, COMPOSITE_SIZE)?.to_vec();
            let composite = write_composite(&mut e, composite, &bounds, box_of(&bounds).2);
            e.point(slot, composite);
        }
    }
    e.build()
}

/// A `.wbn` without its collision.
fn only_root(template: &Resource) -> Result<Rsc5Editor, ResourceError> {
    let pages = Pages { count: 4, shift: 0 };
    let mut system = vec![0; pages.size()];
    system[..ROOT_SIZE].copy_from_slice(template.bytes(Resource::ROOT, ROOT_SIZE)?);
    let list = ptr(template, Resource::ROOT + 0x04)?;
    if list != 0 {
        system[ROOT_SIZE..ROOT_SIZE + PAGE_LIST_SIZE].copy_from_slice(template.bytes(list, PAGE_LIST_SIZE)?);
        put_u32(&mut system, 0x04, (Resource::ROOT as usize + ROOT_SIZE) as u32);
    }
    let res = Resource { version: template.version, system, graphics: Vec::new() };
    Rsc5Editor::new(&res, page_flags(pages, Pages::default(), 0))
}

/// The mesh without triangles that have no surface, its materials as indices
/// into the list of material entries given back.
fn with_materials(originals: &[Triangle], mesh: &CollisionMesh) -> Result<(CollisionMesh, Vec<u32>), ResourceError> {
    let surfaces = Surfaces::new(originals);
    let mut entries: Vec<u32> = Vec::new();
    let mut out = CollisionMesh { positions: mesh.positions.clone(), ..Default::default() };
    for (i, t) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let corners = t.map(|k| mesh.positions[k as usize]);
        let Some((_, area)) = normal_and_area(corners) else { continue };
        if area <= 0.0 {
            continue;
        }
        let wanted = mesh.materials.get(i).copied().flatten();
        let entry = surfaces.entry(middle(corners), wanted);
        let index = entries.iter().position(|e| *e == entry).unwrap_or_else(|| {
            entries.push(entry);
            entries.len() - 1
        });
        let index = u8::try_from(index).map_err(|_| bad("the collision has more than 256 materials"))?;
        out.indices.extend(t);
        out.materials.push(Some(index));
    }
    if out.indices.is_empty() {
        return Err(bad("the collision has no triangle with a surface"));
    }
    Ok((out, entries))
}

fn middle(c: [[f32; 3]; 3]) -> [f32; 3] {
    std::array::from_fn(|k| (c[0][k] + c[1][k] + c[2][k]) / 3.0)
}

/// The normal and area of a triangle; `None` when its corners lie on a line.
fn normal_and_area(c: [[f32; 3]; 3]) -> Option<([f32; 3], f32)> {
    let (a, b) = (sub(c[1], c[0]), sub(c[2], c[0]));
    let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
    (length > 0.0 && length.is_finite()).then(|| (n.map(|v| v / length), length / 2.0))
}

/// Halves the mesh at the middle of its longest side until no part has more
/// than `most` triangles.
fn split(mesh: CollisionMesh, most: usize) -> Vec<CollisionMesh> {
    let count = mesh.indices.len() / 3;
    if count <= most {
        return vec![mesh];
    }
    let triangles = mesh.indices.as_chunks::<3>().0;
    let middles: Vec<[f32; 3]> = triangles.iter().map(|t| middle(t.map(|k| mesh.positions[k as usize]))).collect();
    let side = |k: usize| {
        let (low, high) = middles.iter().fold((f32::MAX, f32::MIN), |(l, h), m| (l.min(m[k]), h.max(m[k])));
        high - low
    };
    let axis = (0..3).max_by(|&a, &b| side(a).total_cmp(&side(b))).unwrap_or(0);
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&a, &b| middles[a][axis].total_cmp(&middles[b][axis]));
    let part = |which: &[usize]| CollisionMesh {
        positions: mesh.positions.clone(),
        indices: which.iter().flat_map(|&i| triangles[i]).collect(),
        materials: which.iter().map(|&i| mesh.materials[i]).collect(),
    };
    let (low, high) = order.split_at(count / 2);
    let mut parts = split(part(low), most);
    parts.extend(split(part(high), most));
    parts
}

/// What is copied from a bound of the template.
struct Structure {
    bound: Vec<u8>,
    bvh: Vec<u8>,
    margin: [f32; 3],
}

impl Structure {
    fn read(res: &Resource, at: u64) -> Result<Self, ResourceError> {
        let bound = res.bytes(at, BVH_BOUND_SIZE)?.to_vec();
        // Pointers this writer does not know: none in the game's files.
        if [0x80, 0x84, 0x88, 0xB4, 0xC0, 0xC4].iter().any(|&o| bound[o..o + 4] != [0; 4]) {
            return Err(bad("the collision has parts that are not known"));
        }
        Ok(Self { bound, bvh: res.bytes(ptr(res, at + 0xE0)?, BVH_SIZE)?.to_vec(), margin: vec3(res, at + 0x70)? })
    }
}

/// A written bound, its box.
type Written = (Block, [f32; 3], [f32; 3]);

fn length(v: [f32; 3]) -> f32 {
    v.iter().map(|x| x * x).sum::<f32>().sqrt()
}

/// What bounds with polygons have in common, written.
struct Body {
    min: [f32; 3],
    max: [f32; 3],
    /// The centre of the surface.
    gravity: [f32; 3],
    /// Offsets of pointers in the bound, and what they point at.
    lists: [(usize, Block); 3],
}

impl Body {
    fn point_from(&self, e: &mut Rsc5Editor, bound: Block) {
        self.lists.iter().for_each(|&(at, to)| e.point(At::In(bound, at), to));
    }
}

/// Writes vertices, polygons and materials, and fills in the bound's bytes.
/// Its box is that of the vertices and `grown` more on every side.
fn write_polyhedron(e: &mut Rsc5Editor, bound: &mut [u8], g: &Built, entries: &[u32], grown: [f32; 3]) -> Body {
    let min: [f32; 3] = std::array::from_fn(|k| g.min[k] - grown[k]);
    let max: [f32; 3] = std::array::from_fn(|k| g.max[k] + grown[k]);
    let centre: [f32; 3] = std::array::from_fn(|k| (min[k] + max[k]) / 2.0);
    let place = |i: u16| -> [f32; 3] {
        std::array::from_fn(|k| f32::from(g.vertices[i as usize][k]) * g.quantum[k] + g.centre[k])
    };
    let radius = (0..g.vertices.len()).map(|i| length(sub(place(i as u16), centre))).fold(0.0, f32::max);

    let mut polys = vec![0u8; g.polygons.len() * 32];
    let (mut surface, mut weighted) = (0f64, [0f64; 3]);
    for (p, (corners, area, neighbours, material)) in polys.as_chunks_mut::<32>().0.iter_mut().zip(&g.polygons) {
        let c = corners.map(place);
        // A sliver can lose its surface to the vertices' grid.
        put_vec3(p, 0, normal_and_area(c).map_or([0.0, 0.0, 1.0], |n| n.0));
        put_u32(p, 12, area.to_bits());
        p[12] = *material;
        corners.iter().enumerate().for_each(|(k, v)| put_u16(p, 16 + k * 2, *v));
        neighbours
            .iter()
            .enumerate()
            .for_each(|(k, n)| put_u16(p, 24 + k * 2, u16::try_from(*n).unwrap_or(NO_NEIGHBOUR)));
        put_u16(p, 30, NO_NEIGHBOUR);
        surface += f64::from(*area);
        (0..3).for_each(|k| weighted[k] += f64::from(*area) * f64::from(middle(c)[k]));
    }
    let gravity: [f32; 3] = if surface > 0.0 { weighted.map(|w| (w / surface) as f32) } else { centre };

    put_u32(bound, 0x08, radius.to_bits());
    put_vec3(bound, 0x10, max);
    put_vec3(bound, 0x20, min);
    put_vec3(bound, 0x30, centre);
    put_vec3(bound, 0x50, gravity);
    put_vec3(bound, 0x90, g.quantum);
    put_vec3(bound, 0xA0, g.centre);
    put_u32(bound, 0xC8, g.vertices.len() as u32);
    put_u32(bound, 0xCC, g.polygons.len() as u32);
    put_u32(bound, 0xD8, g.materials.len() as u32);
    let materials = g.materials.iter().flat_map(|&m| entries[m as usize].to_le_bytes()).collect();

    let vertices = e.add_system(g.vertices.iter().flatten().flat_map(|v| v.to_le_bytes()).collect());
    let polys = e.add_system(polys);
    let materials = e.add_system(materials);
    Body { min, max, gravity, lists: [(0x8C, polys), (0xB0, vertices), (0xD0, materials)] }
}

fn write_bound(e: &mut Rsc5Editor, structure: &Structure, g: &Built, entries: &[u32]) -> Written {
    let mut bound = structure.bound.clone();
    let body = write_polyhedron(e, &mut bound, g, entries, structure.margin);
    let bvh = write_hierarchy(e, structure.bvh.clone(), g, (body.min, body.max));
    let bound = e.add_system(bound);
    body.point_from(e, bound);
    e.point(At::In(bound, 0xE0), bvh);
    (bound, body.min, body.max)
}

fn write_hierarchy(e: &mut Rsc5Editor, mut bvh: Vec<u8>, g: &Built, (min, max): ([f32; 3], [f32; 3])) -> Block {
    let quantum: [f32; 3] = std::array::from_fn(|k| ((max[k] - min[k]) / 65535.0).max(1e-9));
    let quantized = |i: usize| {
        let n = g.nodes[i];
        let low: [u16; 3] = std::array::from_fn(|k| ((n.min[k] - min[k]) / quantum[k]).floor() as u16);
        let high: [u16; 3] = std::array::from_fn(|k| ((n.max[k] - min[k]) / quantum[k]).ceil() as u16);
        low.into_iter().chain(high).flat_map(u16::to_le_bytes)
    };
    let mut nodes = Vec::with_capacity(g.nodes.len() * 16);
    for (i, n) in g.nodes.iter().enumerate() {
        nodes.extend(quantized(i));
        nodes.extend((n.item as u16).to_le_bytes());
        // The last byte is padding; the game's files have 0xCD there.
        nodes.extend([n.count as u8, 0xCD]);
    }
    let mut trees = Vec::with_capacity(g.subtrees.len() * 16);
    for &(start, end) in &g.subtrees {
        trees.extend(quantized(start));
        trees.extend((start as u16).to_le_bytes());
        trees.extend((end as u16).to_le_bytes());
    }
    put_u32(&mut bvh, 0x04, g.nodes.len() as u32);
    put_u32(&mut bvh, 0x08, g.nodes.len() as u32);
    put_vec3(&mut bvh, 0x10, min);
    put_vec3(&mut bvh, 0x20, max);
    put_vec3(&mut bvh, 0x30, quantum.map(|q| 1.0 / q));
    put_vec3(&mut bvh, 0x40, quantum);
    put_u16(&mut bvh, 0x54, g.subtrees.len() as u16);
    put_u16(&mut bvh, 0x56, g.subtrees.len() as u16);
    let nodes = e.add_system(nodes);
    let trees = e.add_system(trees);
    let bvh = e.add_system(bvh);
    e.point(At::In(bvh, 0x00), nodes);
    e.point(At::In(bvh, 0x50), trees);
    bvh
}

/// The box around all bounds, and its middle.
fn box_of(bounds: &[Written]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let min: [f32; 3] = std::array::from_fn(|k| bounds.iter().map(|b| b.1[k]).fold(f32::MAX, f32::min));
    let max: [f32; 3] = std::array::from_fn(|k| bounds.iter().map(|b| b.2[k]).fold(f32::MIN, f32::max));
    (min, max, std::array::from_fn(|k| (min[k] + max[k]) / 2.0))
}

/// A composite of `bounds`, all in place, from the bytes of one.
fn write_composite(e: &mut Rsc5Editor, mut composite: Vec<u8>, bounds: &[Written], gravity: [f32; 3]) -> Block {
    let (min, max, centre) = box_of(bounds);
    let mut children = Vec::new();
    let (mut matrices, mut boxes) = (Vec::new(), Vec::new());
    for (_, low, high) in bounds {
        children.extend([0; 4]);
        for row in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0f32; 3]] {
            matrices.extend(row.iter().flat_map(|v| v.to_le_bytes()).chain(UNUSED_MATRIX.to_le_bytes()));
        }
        for corner in [low, high] {
            boxes.extend(corner.iter().flat_map(|v| v.to_le_bytes()).chain(UNUSED_BOX.to_le_bytes()));
        }
    }
    put_u32(&mut composite, 0x08, length(sub(max, centre)).to_bits());
    put_vec3(&mut composite, 0x10, max);
    put_vec3(&mut composite, 0x20, min);
    put_vec3(&mut composite, 0x30, centre);
    put_vec3(&mut composite, 0x50, gravity);
    put_u16(&mut composite, 0x90, bounds.len() as u16);
    put_u16(&mut composite, 0x92, bounds.len() as u16);
    let children = e.add_system(children);
    bounds.iter().enumerate().for_each(|(i, b)| e.point(At::In(children, i * 4), b.0));
    let matrices = e.add_system(matrices);
    let boxes = e.add_system(boxes);
    let composite = e.add_system(composite);
    for (at, to) in [(0x80, children), (0x84, matrices), (0x88, matrices), (0x8C, boxes)] {
        e.point(At::In(composite, at), to);
    }
    composite
}

/// What the game's files have in the fourth place of a matrix row and of a box corner.
const UNUSED_MATRIX: u32 = 0x7F80_0001;
const UNUSED_BOX: u32 = 0x7FC0_0001;

#[cfg(test)]
mod tests;
