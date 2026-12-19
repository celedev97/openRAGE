//! The surfaces of the template's collision: which material a new triangle gets.

use rage_resource::{Resource, ResourceError};

use super::{bad, middle, ptr, vec3};
use crate::wbn::kind;

/// A triangle of a bound (a polygon of four corners is two).
pub(super) struct Triangle {
    pub(super) corners: [[f32; 3]; 3],
    /// The material entry: type and flags.
    pub(super) entry: u32,
}

/// The triangles of the bound at `at`, in the order of its polygons.
pub(super) fn polygons(res: &Resource, at: u64) -> Result<Vec<Triangle>, ResourceError> {
    let (vertices, polys) = (u64::from(res.u32(at + 0xC8)?), u64::from(res.u32(at + 0xCC)?));
    if vertices > 1 << 16 || polys > 1 << 16 {
        return Err(bad("implausible collision"));
    }
    let places = crate::ybn::quantized_vertices(
        res,
        (ptr(res, at + 0xB0)?, vertices),
        vec3(res, at + 0x90)?,
        vec3(res, at + 0xA0)?,
    )?;
    let list = ptr(res, at + 0xD0)?;
    // A box has no list: it has the first material.
    let count = if res.u8(at + 0x04)? == kind::BOX { 0 } else { res.u32(at + 0xD8)?.min(256) };
    let materials: Vec<u32> = (0..u64::from(count)).map(|i| res.u32(list + i * 4)).collect::<Result<_, _>>()?;
    let first = ptr(res, at + 0x8C)?;
    let mut out = Vec::new();
    for i in 0..polys {
        let p = res.bytes(first + i * 32, 32)?;
        let entry = match materials.get(p[12] as usize) {
            Some(entry) => *entry,
            None if count == 0 => 0,
            None => return Err(bad("a polygon has no material")),
        };
        let index = [16, 18, 20, 22].map(|o| u16::from_le_bytes([p[o], p[o + 1]]));
        let corner = |k: usize| {
            places.get(index[k] as usize).copied().ok_or_else(|| bad("a polygon points at a missing vertex"))
        };
        out.push(Triangle { corners: [corner(0)?, corner(1)?, corner(2)?], entry });
        if index[3] != 0 {
            out.push(Triangle { corners: [corner(0)?, corner(2)?, corner(3)?], entry });
        }
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct Point {
    at: [f32; 3],
    entry: u32,
}

/// The middles of the triangles, as trees split along one axis after the
/// other: all of them, and those of each material type.
pub(super) struct Surfaces {
    all: Vec<Point>,
    by_type: Vec<(u8, Vec<Point>)>,
}

fn arrange(points: &mut [Point], axis: usize) {
    if points.len() < 2 {
        return;
    }
    let half = points.len() / 2;
    points.select_nth_unstable_by(half, |a, b| a.at[axis].total_cmp(&b.at[axis]));
    let (low, high) = points.split_at_mut(half);
    arrange(low, (axis + 1) % 3);
    arrange(&mut high[1..], (axis + 1) % 3);
}

fn nearest(points: &[Point], axis: usize, to: [f32; 3], best: &mut (f32, Option<u32>)) {
    let half = points.len() / 2;
    let Some(p) = points.get(half) else { return };
    let d: f32 = (0..3).map(|k| (p.at[k] - to[k]) * (p.at[k] - to[k])).sum();
    if d < best.0 || best.1.is_none() {
        *best = (d, Some(p.entry));
    }
    let side = to[axis] - p.at[axis];
    let (low, high) = (&points[..half], &points[half + 1..]);
    let (near, far) = if side < 0.0 { (low, high) } else { (high, low) };
    nearest(near, (axis + 1) % 3, to, best);
    if side * side < best.0 {
        nearest(far, (axis + 1) % 3, to, best);
    }
}

impl Surfaces {
    pub(super) fn new(triangles: &[Triangle]) -> Self {
        let mut all: Vec<Point> = triangles.iter().map(|t| Point { at: middle(t.corners), entry: t.entry }).collect();
        let mut by_type: Vec<(u8, Vec<Point>)> = Vec::new();
        for p in &all {
            let kind = p.entry as u8;
            match by_type.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, points)) => points.push(*p),
                None => by_type.push((kind, vec![*p])),
            }
        }
        arrange(&mut all, 0);
        by_type.iter_mut().for_each(|(_, points)| arrange(points, 0));
        Self { all, by_type }
    }

    /// The material entry for a triangle around `at`: of type `wanted`, with
    /// the flags of the nearest surface of that type (none: no flags).
    pub(super) fn entry(&self, at: [f32; 3], wanted: Option<u8>) -> u32 {
        let points = match wanted {
            None => &self.all,
            Some(kind) => match self.by_type.iter().find(|(k, _)| *k == kind) {
                Some((_, points)) => points,
                None => return u32::from(kind),
            },
        };
        let mut best = (f32::MAX, None);
        nearest(points, 0, at, &mut best);
        best.1.unwrap_or(0)
    }
}
