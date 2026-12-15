//! Writing collisions of Red Dead Redemption 2: a triangle mesh as a bound
//! with a bounding volume hierarchy (type 5), in place of the collision of a
//! `.ybn`.
//!
//! The template's memory stays as it is, at the same addresses; the new bound
//! and its tables are appended to the system segment (the old bounds stay in
//! the file, unused). Like [`super`] for GTA V Enhanced, nothing of the
//! structures is invented: the new bound is a copy of a BVH bound of the
//! template (or of a donor). The bound is laid out as in GTA V, with these
//! differences (measured on the game's files):
//!
//! * the polygon's first word holds no area: bytes 0–2 are one value per
//!   edge (corner k to k + 1), the same on both sides of the edge: 255 where
//!   no polygon is across, else 0 for a concave or flat edge and for a convex
//!   one the angle between the two normals, 90° being 127; byte 3 is the
//!   polygon type (0 = triangle);
//! * hierarchy (0x70): `0x00` box min, `0x10` max, `0x20` centre, `0x30`
//!   1 / quantum, `0x40` quantum (box size / 65534), `0x50` nodes, `0x58`
//!   node count, `0x5C` capacity. The nodes are those of GTA V. There are no
//!   subtree headers;
//! * composite (type 6): `0x70` children, `0x78` and `0x80` transforms,
//!   `0x88` and `0x90` one 16-byte entry of flags per child, `0x98` capacity
//!   and `0x9A` count (u16).

use rage_resource::{Resource, ResourceError};

use super::geometry::{Built, build_geometry, sub};
use super::{CollisionMesh, bad, check_mesh, node_bytes, put_bound_box, put_u16, put_u32, put_vec3};

const SYS: u64 = Resource::ROOT;
const GFX: u64 = 0x6000_0000;
const BOUND_SIZE: usize = 0x150;
const BVH_SIZE: usize = 0x70;
/// Types of bounds.
const BVH_BOUND: u8 = 5;
const COMPOSITE: u8 = 6;
/// What an edge without a polygon across gets.
const NO_NEIGHBOUR: u8 = 255;
/// The value of a convex edge at a right angle.
const RIGHT_ANGLE: f32 = 127.0;

fn in_system(at: u64) -> bool {
    (SYS..GFX).contains(&at)
}

/// The first BVH bound below `at` (itself or a composite's child).
fn find_bvh(res: &Resource, at: u64, depth: usize) -> Option<u64> {
    match res.u8(at + 0x10).ok()? {
        BVH_BOUND => Some(at),
        COMPOSITE if depth < 4 => {
            let children = res.u64(at + 0x70).ok()?;
            (0..res.u16(at + 0x9A).ok()? as u64)
                .filter_map(|i| res.u64(children + i * 8).ok().filter(|&c| in_system(c)))
                .find_map(|c| find_bvh(res, c, depth + 1))
        }
        _ => None,
    }
}

/// Whether a collision file has a BVH bound to lend its structure.
pub fn can_donate_rdr2(res: &Resource) -> bool {
    find_bvh(res, SYS, 0).is_some()
}

/// Every BVH bound of a collision file, for [`super::check_bvh_rdr2`].
pub fn bvh_bounds_rdr2(res: &Resource) -> Vec<u64> {
    let mut out = Vec::new();
    let mut stack = vec![(SYS, 0)];
    while let Some((b, depth)) = stack.pop() {
        match res.u8(b + 0x10) {
            Ok(BVH_BOUND) => out.push(b),
            Ok(COMPOSITE) if depth < 4 => {
                let (Ok(children), Ok(n)) = (res.u64(b + 0x70), res.u16(b + 0x9A)) else { continue };
                stack.extend(
                    (0..n as u64)
                        .filter_map(|i| res.u64(children + i * 8).ok().filter(|&c| in_system(c)))
                        .map(|c| (c, depth + 1)),
                );
            }
            _ => {}
        }
    }
    out
}

/// The structures copied from a BVH bound: the bound, its hierarchy and its first material.
struct Structure {
    bound: Vec<u8>,
    bvh: Vec<u8>,
    material: Vec<u8>,
}

fn copy_structure(src: &Resource, at: u64) -> Result<Structure, ResourceError> {
    let bvh_at = src.u64(at + 0x130)?;
    let material_at = src.u64(at + 0xF0)?;
    let material = if material_at != 0 { src.bytes(material_at, 8)?.to_vec() } else { vec![0; 8] };
    Ok(Structure { bound: src.bytes(at, BOUND_SIZE)?.to_vec(), bvh: src.bytes(bvh_at, BVH_SIZE)?.to_vec(), material })
}

/// Appends blocks to the system segment of a resource.
struct Appender {
    system: Vec<u8>,
}

impl Appender {
    /// Appends `data` (16-byte aligned); gives its address.
    fn add(&mut self, data: &[u8]) -> u64 {
        self.system.resize(self.system.len().next_multiple_of(16), 0);
        let at = SYS + self.system.len() as u64;
        self.system.extend_from_slice(data);
        at
    }

    fn put_u64(&mut self, at: u64, v: u64) {
        let at = (at - SYS) as usize;
        self.system[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The unit normal of a triangle, `None` if it has no area.
fn normal(t: &[[f32; 3]; 3]) -> Option<[f32; 3]> {
    let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    let len = dot(n, n).sqrt();
    (len > 1e-12).then(|| n.map(|x| x / len))
}

/// The triangles of the polygons, in the bound's units.
fn triangles(g: &Built) -> Vec<[[f32; 3]; 3]> {
    let at = |v: u16| -> [f32; 3] {
        let q = g.vertices[v as usize];
        std::array::from_fn(|k| q[k] as f32 * g.quantum[k] + g.centre[k])
    };
    g.polygons.iter().map(|p| p.0.map(at)).collect()
}

/// The value of edge `e` (corner `e` to `e + 1`) of polygon `i`: see the module.
fn edge_value(g: &Built, tris: &[[[f32; 3]; 3]], i: usize, e: usize) -> u8 {
    let Ok(j) = usize::try_from(g.polygons[i].2[e]) else { return NO_NEIGHBOUR };
    let (corners, across) = (g.polygons[i].0, g.polygons[j].0);
    let shared = [corners[e], corners[(e + 1) % 3]];
    let (Some(n1), Some(n2), Some(far)) =
        (normal(&tris[i]), normal(&tris[j]), (0..3).find(|&k| !shared.contains(&across[k])))
    else {
        return 0;
    };
    // Convex when the corner of the other polygon lies behind this one.
    if dot(sub(tris[j][far], tris[i][e]), n1) >= 0.0 {
        return 0;
    }
    let angle = dot(n1, n2).clamp(-1.0, 1.0).acos();
    (angle * RIGHT_ANGLE / std::f32::consts::FRAC_PI_2).round().min(254.0) as u8
}

/// The polygons, 16 bytes each.
fn polygon_bytes(g: &Built) -> Vec<u8> {
    let tris = triangles(g);
    let mut out = Vec::with_capacity(g.polygons.len() * 16);
    for (i, (corners, _, neighbours, _)) in g.polygons.iter().enumerate() {
        let mut p = [0u8; 16];
        for e in 0..3 {
            p[e] = edge_value(g, &tris, i, e);
            p[4 + e * 2..6 + e * 2].copy_from_slice(&corners[e].to_le_bytes());
            p[10 + e * 2..12 + e * 2].copy_from_slice(&neighbours[e].to_le_bytes());
        }
        out.extend_from_slice(&p);
    }
    out
}

fn padded(mut v: Vec<u8>) -> Vec<u8> {
    v.resize(v.len().next_multiple_of(16).max(16), 0);
    v
}

/// The hierarchy: its box, quantum and nodes (written at `nodes`).
fn write_hierarchy(mut bvh: Vec<u8>, g: &Built, nodes: u64) -> Vec<u8> {
    let centre: [f32; 3] = std::array::from_fn(|k| (g.min[k] + g.max[k]) / 2.0);
    let quantum = g.bvh_quantum;
    put_vec3(&mut bvh, 0x00, g.min);
    put_vec3(&mut bvh, 0x10, g.max);
    put_vec3(&mut bvh, 0x20, centre);
    put_vec3(&mut bvh, 0x30, quantum.map(|q| 1.0 / q));
    put_vec3(&mut bvh, 0x40, quantum);
    bvh[0x50..0x58].copy_from_slice(&nodes.to_le_bytes());
    put_u32(&mut bvh, 0x58, g.nodes.len() as u32);
    put_u32(&mut bvh, 0x5C, g.nodes.len() as u32);
    bvh
}

/// Appends the new bound with its tables; gives its address.
fn write_bound(out: &mut Appender, g: &Built, s: Structure) -> u64 {
    let verts: Vec<u8> = g.vertices.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let materials: Vec<u8> = g
        .materials
        .iter()
        .flat_map(|&m| {
            let mut x = s.material.clone();
            x[0] = m;
            x
        })
        .collect();
    let (verts, polys) = (out.add(&padded(verts)), out.add(&padded(polygon_bytes(g))));
    let (materials, poly_materials) =
        (out.add(&padded(materials)), out.add(&padded(g.polygons.iter().map(|p| p.3).collect())));
    let nodes = out.add(&padded(node_bytes(g)));
    let bvh = out.add(&write_hierarchy(s.bvh, g, nodes));

    let mut bound = s.bound;
    put_bound_box(&mut bound, 0, g);
    bound[0x70..0x80].fill(0); // no shrunk vertices
    put_u32(&mut bound, 0x84, g.vertices.len() as u32);
    put_vec3(&mut bound, 0x90, g.quantum);
    put_vec3(&mut bound, 0xA0, g.centre);
    bound[0xB8..0xD0].fill(0); // no vertex colours, octants
    put_u32(&mut bound, 0xD0, g.vertices.len() as u32);
    put_u32(&mut bound, 0xD4, g.polygons.len() as u32);
    bound[0xF8..0x100].fill(0); // no material colours
    bound[0x120] = g.materials.len() as u8;
    bound[0x121] = 0;
    for (at, to) in [(0x88, polys), (0xB0, verts), (0xF0, materials), (0x118, poly_materials), (0x130, bvh)] {
        bound[at..at + 8].copy_from_slice(&to.to_le_bytes());
    }
    out.add(&bound)
}

/// `n` bytes of the table the pointer at `at` leads to (zeroes where it is null).
fn first_of(res: &Resource, at: u64, n: usize) -> Result<Vec<u8>, ResourceError> {
    let p = res.u64(at)?;
    Ok(if p != 0 { res.bytes(p, n)?.to_vec() } else { vec![0; n] })
}

/// Makes `bound` the one child of the composite at `root`, without moving it.
fn attach_to_composite(
    out: &mut Appender,
    template: &Resource,
    root: u64,
    bound: u64,
    g: &Built,
) -> Result<(), ResourceError> {
    let mut transform = first_of(template, root + 0x78, 64)?;
    for (k, v) in [1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0].iter().enumerate() {
        // Rows of three; the w of each holds other data.
        let at = (k / 3) * 16 + (k % 3) * 4;
        transform[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    let flags = first_of(template, root + 0x90, 16)?;
    let children = out.add(&bound.to_le_bytes().iter().copied().chain([0; 8]).collect::<Vec<u8>>());
    let (transform, flags) = (out.add(&transform), out.add(&flags));
    for (at, to) in [(0x70, children), (0x78, transform), (0x80, transform), (0x88, flags), (0x90, flags)] {
        out.put_u64(root + at, to);
    }
    let d = &mut out.system;
    put_u16(d, 0x98, 1);
    put_u16(d, 0x9A, 1);
    put_bound_box(d, 0, g);
    Ok(())
}

/// Replaces the bound at the root by the new one (for a file whose root is a BVH bound).
fn replace_root(out: &mut Appender, new: u64) {
    let start = (new - SYS) as usize;
    let bound = out.system[start..start + BOUND_SIZE].to_vec();
    // The first 16 bytes (the pages-info pointer) stay the file's.
    out.system[16..BOUND_SIZE].copy_from_slice(&bound[16..]);
}

/// The resource and the BVH bound in it to copy the structure from: the template's, else the donor's.
fn structure_source<'a>(
    template: &'a Resource,
    donor: Option<&'a Resource>,
) -> Result<(&'a Resource, u64), ResourceError> {
    if let Some(at) = find_bvh(template, SYS, 0) {
        return Ok((template, at));
    }
    let d = donor
        .ok_or_else(|| bad("the original collision has no triangle mesh to copy the structure from (give a donor)"))?;
    let at = find_bvh(d, SYS, 0).ok_or_else(|| bad("the donor has no triangle mesh collision"))?;
    Ok((d, at))
}

/// The template (a Red Dead Redemption 2 `.ybn`) with its collision replaced by `mesh`. The structures are
/// copied from a BVH bound of the template, else of `donor`.
pub fn replace_collision_rdr2(
    template: &Resource,
    mesh: &CollisionMesh,
    donor: Option<&Resource>,
) -> Result<Resource, ResourceError> {
    check_mesh(mesh)?;
    let root_kind = template.u8(SYS + 0x10)?;
    if root_kind != COMPOSITE && root_kind != BVH_BOUND {
        return Err(bad("the collision file's root is neither a composite nor a triangle mesh bound"));
    }
    let (src, src_at) = structure_source(template, donor)?;
    let structure = copy_structure(src, src_at)?;
    let built = build_geometry(mesh, structure.material[0])?;
    let mut out = Appender { system: template.system.clone() };
    let bound = write_bound(&mut out, &built, structure);
    if root_kind == COMPOSITE {
        attach_to_composite(&mut out, template, SYS, bound, &built)?;
    } else {
        replace_root(&mut out, bound);
    }
    out.system.resize(out.system.len().next_multiple_of(16), 0);
    Ok(Resource { version: template.version, system: out.system, graphics: template.graphics.clone() })
}

#[cfg(test)]
mod tests;
