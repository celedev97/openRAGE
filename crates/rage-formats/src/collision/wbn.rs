//! GTA IV collision bounds: `.wbn` (one bound) and `.wbd` (a dictionary of
//! bounds), RSC5 resources with 32-bit pointers, turned into meshes like
//! [`crate::ybn`].
//!
//! * `.wbn` root: `0x08` the bound. `.wbd` root: `0x10` name hashes, `0x18`
//!   bounds (pointer, u16 count).
//! * Every bound: type at `0x04`, radius `0x08`, box max `0x10`, box min
//!   `0x20`, centre `0x30`. Types: 0 sphere, 1 capsule, 3 box, 4 geometry,
//!   5 curved geometry (wheels, drawn as a cylinder filling the box along its
//!   shortest side; material from the list at `0xD0`), 10 geometry with BVH,
//!   12 composite.
//! * Sphere: centre `0x30`, radius `0x08`. Capsule (along Y): centre `0x30`,
//!   radius `0x80`, length of the straight part `0x90`.
//! * Box, geometry, BVH (polyhedra): polygons `0x8C` (32 bytes: normal,
//!   area — whose lowest byte is the polygon's material index — then four u16
//!   vertex indices and four neighbours; a fourth index of 0 makes it a
//!   triangle), quantum `0x90`, offset `0xA0`,
//!   vertices `0xB0` (3 × i16, × quantum + offset), vertex count `0xC8`,
//!   polygon count `0xCC`; geometry and BVH: materials `0xD0` (u32 each,
//!   type in the low byte), material count `0xD8`.
//! * Composite: children `0x80`, matrices `0x84` (4 × 4 floats: axes then
//!   translation, w components unused), child count `0x90` (u16).
//!
//! Written by [`crate::wbn_write`].

use rage_resource::{Resource, ResourceError};

use crate::drawable::Drawable;
use crate::geometry::{Builder, add, sub};
use crate::math::{self, Mat4};
use crate::ybn::{Stats, child_transform, f32_at, finish, quantized_vertices};

/// Bound types of GTA IV.
pub mod kind {
    pub const SPHERE: u8 = 0;
    pub const CAPSULE: u8 = 1;
    pub const BOX: u8 = 3;
    pub const GEOMETRY: u8 = 4;
    /// Curved geometry: vehicle wheels.
    pub const CURVED: u8 = 5;
    pub const BVH: u8 = 10;
    pub const COMPOSITE: u8 = 12;
}

/// Shader name hashes of GTA IV collision materials: this base + the material
/// type (an index into GTA IV's `materials.dat`, which differs from GTA V's).
pub const MATERIAL_BASE: u32 = 0xC014_0000;

fn bad(msg: impl Into<String>) -> ResourceError {
    ResourceError::Format(msg.into())
}

fn ptr(res: &Resource, at: u64) -> Result<u64, ResourceError> {
    res.u32(at).map(u64::from)
}

fn vec3(res: &Resource, at: u64) -> Result<[f32; 3], ResourceError> {
    Ok([f32_at(res, at)?, f32_at(res, at + 4)?, f32_at(res, at + 8)?])
}

/// The state of walking a tree of bounds: the file and what is built from it.
struct Walk<'a> {
    res: &'a Resource,
    b: &'a mut Builder,
    stats: &'a mut Stats,
}

impl Walk<'_> {
    fn bound(&mut self, at: u64, m: &Mat4, depth: usize) -> Result<(), ResourceError> {
        if depth > 8 {
            return Err(bad("bounds nested too deeply"));
        }
        self.stats.bounds += 1;
        match self.res.u8(at + 0x04)? {
            kind::COMPOSITE => self.composite(at, m, depth),
            kind::BOX | kind::GEOMETRY | kind::BVH => self.polyhedron(at, m),
            kind::CURVED => self.curved(at, m),
            kind::SPHERE => self.sphere(at, m),
            kind::CAPSULE => self.capsule(at, m),
            t => Err(bad(format!("unknown bound type {t}"))),
        }
    }

    fn composite(&mut self, at: u64, m: &Mat4, depth: usize) -> Result<(), ResourceError> {
        let res = self.res;
        let children = ptr(res, at + 0x80)?;
        let matrices = ptr(res, at + 0x84)?;
        let count = res.u16(at + 0x90)? as u64;
        for i in 0..count.min(4096) {
            let child = ptr(res, children + i * 4)?;
            if child == 0 {
                continue;
            }
            let t = child_transform(res, matrices, i)?;
            self.bound(child, &math::mul(m, &t), depth + 1)?;
        }
        Ok(())
    }

    /// A wheel: a cylinder filling the box along its shortest side.
    fn curved(&mut self, at: u64, m: &Mat4) -> Result<(), ResourceError> {
        let res = self.res;
        let (hi, lo) = (vec3(res, at + 0x10)?, vec3(res, at + 0x20)?);
        let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
        let half = [(hi[0] - lo[0]) / 2.0, (hi[1] - lo[1]) / 2.0, (hi[2] - lo[2]) / 2.0];
        let axis = (0..3).min_by(|&i, &j| half[i].total_cmp(&half[j])).unwrap_or(0);
        let radius = (0..3).filter(|&i| i != axis).map(|i| half[i]).fold(0.0, f32::max);
        let mut d = [0.0; 3];
        d[axis] = half[axis];
        let list = ptr(res, at + 0xD0)?;
        let material = if list != 0 { res.u8(list)? } else { 0 };
        self.b.round(material, m, sub(c, d), add(c, d), radius, false);
        Ok(())
    }

    fn sphere(&mut self, at: u64, m: &Mat4) -> Result<(), ResourceError> {
        let c = vec3(self.res, at + 0x30)?;
        self.b.round(0, m, c, c, f32_at(self.res, at + 0x08)?, true);
        Ok(())
    }

    fn capsule(&mut self, at: u64, m: &Mat4) -> Result<(), ResourceError> {
        let c = vec3(self.res, at + 0x30)?;
        let half = f32_at(self.res, at + 0x90)? / 2.0;
        self.b.round(0, m, sub(c, [0.0, half, 0.0]), add(c, [0.0, half, 0.0]), f32_at(self.res, at + 0x80)?, true);
        Ok(())
    }

    fn polyhedron(&mut self, at: u64, m: &Mat4) -> Result<(), ResourceError> {
        let res = self.res;
        let header = PolyHeader::read(res, at)?.checked()?;
        let types = header.material_types(res, at)?;
        self.stats.vertices += header.vert_count as usize;
        let verts = header.vertices(res)?;
        let data =
            if header.poly_count > 0 { res.bytes(header.polys, header.poly_count as usize * 32)? } else { &[][..] };
        let shape = Polys { verts: &verts, types: &types, m };
        for p in data.as_chunks::<32>().0 {
            self.polygon(&shape, p);
        }
        Ok(())
    }

    fn polygon(&mut self, shape: &Polys, p: &[u8; 32]) {
        let material = shape.types.get(p[12] as usize).copied().unwrap_or(shape.types[0]);
        let idx = [16, 18, 20, 22].map(|o| u16::from_le_bytes([p[o], p[o + 1]]) as usize);
        let v = |k: usize| shape.verts.get(idx[k]);
        let (Some(&a), Some(&c), Some(&d), Some(&e)) = (v(0), v(1), v(2), v(3)) else {
            return;
        };
        self.b.triangle(material, shape.m, [a, c, d]);
        self.stats.triangles += 1;
        // A fourth index of 0 marks a triangle (in all of the game's five million the area is that
        // of the first three corners); so does a fourth corner that repeats the first or third.
        if idx[3] != 0 && idx[3] != idx[0] && idx[3] != idx[2] {
            self.b.triangle(material, shape.m, [a, d, e]);
            self.stats.triangles += 1;
        }
    }
}

/// The header of a polyhedron bound: where its polygons and vertices are.
struct PolyHeader {
    kind: u8,
    polys: u64,
    quantum: [f32; 3],
    offset: [f32; 3],
    verts_at: u64,
    vert_count: u64,
    poly_count: u64,
}

impl PolyHeader {
    fn read(res: &Resource, at: u64) -> Result<Self, ResourceError> {
        Ok(Self {
            kind: res.u8(at + 0x04)?,
            polys: ptr(res, at + 0x8C)?,
            quantum: vec3(res, at + 0x90)?,
            offset: vec3(res, at + 0xA0)?,
            verts_at: ptr(res, at + 0xB0)?,
            vert_count: res.u32(at + 0xC8)? as u64,
            poly_count: res.u32(at + 0xCC)? as u64,
        })
    }

    fn checked(self) -> Result<Self, ResourceError> {
        let (vert_count, poly_count) = (self.vert_count, self.poly_count);
        if vert_count > 1 << 20 || poly_count > 1 << 21 {
            return Err(bad(format!("implausible geometry: {vert_count} vertices, {poly_count} polygons")));
        }
        Ok(self)
    }

    /// The material type of each entry of the material list of the bound at `at`.
    fn material_types(&self, res: &Resource, at: u64) -> Result<Vec<u8>, ResourceError> {
        // Boxes keep no material list.
        if self.kind == kind::BOX {
            return Ok(vec![0]);
        }
        let at_list = ptr(res, at + 0xD0)?;
        let count = res.u32(at + 0xD8)?.clamp(1, 256) as u64;
        Ok((0..count).map(|i| if at_list != 0 { res.u8(at_list + i * 4).unwrap_or(0) } else { 0 }).collect())
    }

    /// The vertices: 3 × i16, × quantum + offset.
    fn vertices(&self, res: &Resource) -> Result<Vec<[f32; 3]>, ResourceError> {
        quantized_vertices(res, (self.verts_at, self.vert_count), self.quantum, self.offset)
    }
}

/// The vertices and material types of a polyhedron and the transform it is drawn with.
struct Polys<'a> {
    verts: &'a [[f32; 3]],
    types: &'a [u8],
    m: &'a Mat4,
}

/// Reads the bound at `at`.
pub fn parse_bound(res: &Resource, at: u64) -> Result<(Drawable, Stats), ResourceError> {
    let mut b = Builder::default();
    let mut stats = Stats::default();
    Walk { res, b: &mut b, stats: &mut stats }.bound(at, &math::IDENTITY, 0)?;
    let (mut d, stats) = finish(b, stats);
    for s in &mut d.shaders {
        s.name_hash = s.name_hash - crate::ybn::MATERIAL_BASE + MATERIAL_BASE;
    }
    Ok((d, stats))
}

/// A `.wbn` file.
pub fn parse_wbn(res: &Resource) -> Result<(Drawable, Stats), ResourceError> {
    let at = ptr(res, Resource::ROOT + 0x08)?;
    if at == 0 {
        return Err(bad("collision file without a bound"));
    }
    parse_bound(res, at)
}

/// A `.wbd` file: (name hash, bound) pairs.
pub fn parse_wbd(res: &Resource) -> Result<Vec<(u32, Drawable, Stats)>, ResourceError> {
    let root = Resource::ROOT;
    let hashes = ptr(res, root + 0x10)?;
    let list = ptr(res, root + 0x18)?;
    let count = res.u16(root + 0x1C)? as u64;
    if count > 1 << 14 {
        return Err(bad(format!("implausible dictionary of {count} bounds")));
    }
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let at = ptr(res, list + i * 4)?;
        if at == 0 {
            continue;
        }
        let hash = if hashes != 0 { res.u32(hashes + i * 4)? } else { 0 };
        let (d, s) = parse_bound(res, at)?;
        out.push((hash, d, s));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
