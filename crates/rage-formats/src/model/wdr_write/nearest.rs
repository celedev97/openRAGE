//! The vertex of the original meshes a new vertex is closest to: what an OBJ
//! file has no place for (vertex colours, further texture coordinates, bone
//! weights) comes from there.

use super::source::{NORMAL, Original, UV};
use crate::ydr_write::NewMesh;

/// Vertices of the originals, as a tree split along one axis after the other.
pub(super) struct Nearest<'a> {
    originals: &'a [&'a Original],
    points: Vec<Point>,
    /// The size of the originals.
    pub(super) extent: f32,
}

#[derive(Clone, Copy)]
struct Point {
    at: [f32; 3],
    original: u32,
    vertex: u32,
}

/// Squared distance.
fn apart<const N: usize>(a: [f32; N], b: [f32; N]) -> f32 {
    (0..N).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum()
}

fn split(points: &mut [Point], axis: usize) {
    if points.len() < 2 {
        return;
    }
    let middle = points.len() / 2;
    points.select_nth_unstable_by(middle, |a, b| a.at[axis].total_cmp(&b.at[axis]));
    let (low, high) = points.split_at_mut(middle);
    split(low, (axis + 1) % 3);
    split(&mut high[1..], (axis + 1) % 3);
}

impl<'a> Nearest<'a> {
    pub(super) fn new(originals: &'a [&'a Original]) -> Self {
        let mut points = Vec::new();
        for (original, o) in (0..).zip(originals) {
            points.extend((0..).zip(&o.positions).map(|(vertex, &at)| Point { at, original, vertex }));
        }
        split(&mut points, 0);
        let (min, max) = crate::ydr_write::bounds(points.iter().map(|p| &p.at));
        let extent = if points.is_empty() { 0.0 } else { apart(min, max).sqrt() };
        Self { originals, points, extent }
    }

    /// The original and its vertex closest to vertex `i` of `m`. Of several at
    /// the same place (seams), the one with the most similar normal and
    /// texture coordinates.
    pub(super) fn of(&self, m: &NewMesh, i: usize) -> Option<(&'a Original, usize)> {
        let wanted = Wanted { at: m.positions[i], normal: m.normals.get(i).copied(), uv: m.uvs.get(i).copied() };
        let mut best = (f32::MAX, None);
        self.search(&self.points, 0, &wanted, &mut best);
        best.1.map(|p: Point| (self.originals[p.original as usize], p.vertex as usize))
    }

    /// How far a point is from what is wanted; differing surfaces count as a
    /// thousandth of the originals' size at most.
    fn distance(&self, p: &Point, wanted: &Wanted) -> f32 {
        let o = self.originals[p.original as usize];
        let vertex = o.vertex(p.vertex as usize);
        let normal = wanted.normal.zip(o.layout.floats(vertex, NORMAL)).map_or(0.0, |(a, b)| apart(a, b));
        let uv = wanted.uv.zip(o.layout.floats(vertex, UV)).map_or(0.0, |(a, b)| apart(a, b));
        let weight = self.extent * 5e-4;
        apart(p.at, wanted.at) + weight * weight * (normal.min(2.0) + uv.min(2.0))
    }

    fn search(&self, points: &[Point], axis: usize, wanted: &Wanted, best: &mut (f32, Option<Point>)) {
        let middle = points.len() / 2;
        let Some(p) = points.get(middle) else { return };
        let d = self.distance(p, wanted);
        if d < best.0 {
            *best = (d, Some(*p));
        }
        let side = wanted.at[axis] - p.at[axis];
        let (low, high) = (&points[..middle], &points[middle + 1..]);
        let (near, far) = if side < 0.0 { (low, high) } else { (high, low) };
        self.search(near, (axis + 1) % 3, wanted, best);
        if side * side < best.0 {
            self.search(far, (axis + 1) % 3, wanted, best);
        }
    }
}

struct Wanted {
    at: [f32; 3],
    normal: Option<[f32; 3]>,
    uv: Option<[f32; 2]>,
}
