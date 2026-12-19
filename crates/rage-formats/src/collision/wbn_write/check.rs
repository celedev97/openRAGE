//! Checking the writer against the game's files.

use std::collections::{HashMap, HashSet};

use rage_resource::{Resource, ResourceError};

use super::shapes::{OwnShape, own_shapes};
use super::*;
use crate::ybn_write::{LEAF_ITEMS, MAX_TRIANGLES, SUBTREE_NODES};

/// What [`check_bound`] compared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Checked {
    /// Bounds with a hierarchy in the original.
    pub bounds: usize,
    pub triangles: usize,
    /// Triangles of the original without a surface, which are not written.
    pub empty: usize,
    /// Triangles whose material came out with other flags.
    pub flags: usize,
}

impl std::ops::AddAssign for Checked {
    fn add_assign(&mut self, o: Self) {
        self.bounds += o.bounds;
        self.triangles += o.triangles;
        self.empty += o.empty;
        self.flags += o.flags;
    }
}

/// Writes one collision of the template anew with its own triangles and
/// compares what is read back: every triangle must be there once, its corners
/// in the same order and as exact as the file can store them, with the same
/// material type. The structure of the written bounds is checked as well
/// (neighbours, boxes, hierarchy). `None`: the four-sided polygons of the
/// original are too many triangles for a bound.
pub fn check_bound(template: &Resource, flags: u32, which: Which) -> Result<Option<Checked>, ResourceError> {
    let before = read(template, which)?;
    if before.bounds == 1 && before.triangles.len() > MAX_TRIANGLES {
        return Ok(None);
    }
    let mesh = mesh_of(&before.triangles);
    let file = replace_collision(template, flags, which, &mesh)?;
    let back = Resource::from_rsc5(&file)?;
    let after = read(&back, which)?;
    for at in pieces_of(&back, bound_at(&back, which)?)? {
        check_structure(&back, at)?;
    }
    let checked = compared(&before.triangles, &after.triangles, after.step)?;
    Ok(Some(Checked { bounds: before.bounds, ..checked }))
}

/// Like [`check_bound`] for the shapes of a thing that moves, an entry of a
/// `.wbd`. `None`: it cannot be replaced, or is round and has no triangles to
/// compare.
pub fn check_shapes(template: &Resource, flags: u32, entry: usize) -> Result<Option<Checked>, ResourceError> {
    let which = Which::Entry(entry);
    if !has_shapes(template, entry) {
        return Ok(None);
    }
    let Some(shapes) = own_shapes(template, which)? else { return Ok(None) };
    let meshes: Vec<CollisionMesh> = shapes.iter().map(|(_, t)| mesh_of(t)).collect();
    let back = Resource::from_rsc5(&replace_shapes(template, flags, entry, &meshes)?)?;
    let after = own_shapes(&back, which)?.ok_or_else(|| bad("the written shapes are gone"))?;
    if after.len() != shapes.len() {
        return Err(bad(format!("{} shapes became {}", shapes.len(), after.len())));
    }
    let mut checked = Checked::default();
    for (old, new) in shapes.iter().zip(&after) {
        checked += same_shape((template, old), (&back, new))?;
    }
    Ok(Some(checked))
}

/// Writes all parts of a fragment's collision that have triangles anew at
/// once and compares them. Also gives the number of parts left out (wheels, round ones).
pub fn check_fragment(template: &Resource, flags: u32) -> Result<(Checked, usize), ResourceError> {
    let parts = fragment_parts(template)?;
    let mut shapes = Vec::new();
    for i in 0..parts.len() {
        if let Some(mut own) = own_shapes(template, Which::Part(i))? {
            shapes.extend(own.pop().map(|s| (i, s)));
        }
    }
    let left_out = parts.len() - shapes.len();
    let meshes: Vec<(usize, CollisionMesh)> = shapes.iter().map(|(i, (_, t))| (*i, mesh_of(t))).collect();
    let back = Resource::from_rsc5(&replace_fragment_parts(template, flags, &meshes)?)?;
    let mut checked = Checked::default();
    for (i, old) in &shapes {
        let new = own_shapes(&back, Which::Part(*i))?.and_then(|mut s| s.pop());
        let new = new.ok_or_else(|| bad(format!("part {i} is gone")))?;
        checked += same_shape((template, old), (&back, &new)).map_err(|e| bad(format!("part {i}: {e}")))?;
        // Centre of gravity, inertia and volume.
        if template.bytes(old.0 + 0x50, 0x20)? != back.bytes(new.0 + 0x50, 0x20)? {
            return Err(bad(format!("the mass of part {i} changed")));
        }
    }
    let composite = |r: &Resource| {
        let at = crate::wdr::fragment_bound(r).ok_or_else(|| bad("the collision is gone"))?;
        Ok::<_, ResourceError>([vec3(r, at + 0x20)?, vec3(r, at + 0x10)?])
    };
    // A simple box has no room around its vertices; as a shape with polygons it gets 0.041
    // on every side, and up to √3 times that where it is turned.
    let simple = shapes.iter().any(|(_, (at, _))| template.u8(at + 0x04).is_ok_and(|k| k == kind::BOX));
    let grown = if simple { 0.08 } else { 5e-3 };
    let (old, new) = (composite(template)?, composite(&back)?);
    let fits = |less: f32, more: f32| less - more >= -5e-3 && less - more <= grown;
    if !(0..3).all(|k| fits(old[0][k], new[0][k]) && fits(new[1][k], old[1][k])) {
        return Err(bad(format!("the box of the collision changed from {old:?} to {new:?}")));
    }
    Ok((checked, left_out))
}

/// Checks a written shape against the one it was made from.
fn same_shape((a, old): (&Resource, &OwnShape), (b, new): (&Resource, &OwnShape)) -> Result<Checked, ResourceError> {
    check_neighbours(a, old.0)?;
    check_shape(b, new.0)?;
    let checked = compared(&old.1, &new.1, vec3(b, new.0 + 0x90)?)?;
    Ok(Checked { bounds: 1, ..checked })
}

/// Checks a written shape: its neighbours, and both lists of vertices inside its box.
fn check_shape(res: &Resource, at: u64) -> Result<(), ResourceError> {
    check_neighbours(res, at)?;
    let count = u64::from(res.u32(at + 0xC8)?);
    let (low, high) = (vec3(res, at + 0x20)?, vec3(res, at + 0x10)?);
    let grid = (vec3(res, at + 0x90)?, vec3(res, at + 0xA0)?);
    for list in [0xB0, 0x84] {
        let places = crate::ybn::quantized_vertices(res, (ptr(res, at + list)?, count), grid.0, grid.1)?;
        if !places.iter().all(|p| (0..3).all(|k| p[k] >= low[k] && p[k] <= high[k])) {
            return Err(bad("a vertex lies outside its box"));
        }
    }
    Ok(())
}

/// The triangles as a mesh, each with corners of its own.
fn mesh_of(triangles: &[Triangle]) -> CollisionMesh {
    let mut mesh = CollisionMesh::default();
    for t in triangles {
        let first = mesh.positions.len() as u32;
        mesh.positions.extend(t.corners);
        mesh.indices.extend([first, first + 1, first + 2]);
        mesh.materials.push(Some(t.entry as u8));
    }
    mesh
}

/// Compares the triangles of a collision before and after. `step`: that of
/// the written vertices' grid.
fn compared(before: &[Triangle], after: &[Triangle], step: [f32; 3]) -> Result<Checked, ResourceError> {
    let kept: Vec<&Triangle> =
        before.iter().filter(|t| normal_and_area(t.corners).is_some_and(|n| n.1 > 0.0)).collect();
    if kept.len() != after.len() {
        return Err(bad(format!("{} triangles became {}", kept.len(), after.len())));
    }
    let flags = compare(&kept, after, step)?;
    Ok(Checked { bounds: 0, triangles: kept.len(), empty: before.len() - kept.len(), flags })
}

/// Reads a written collision back and checks its structure.
pub fn check_written(res: &Resource, which: Which) -> Result<Checked, ResourceError> {
    if matches!(which, Which::Part(_)) || !can_replace(res, which) {
        let shapes = own_shapes(res, which)?.ok_or_else(|| bad("the written shapes are gone"))?;
        shapes.iter().try_for_each(|(at, _)| check_shape(res, *at))?;
        let triangles = shapes.iter().map(|(_, t)| t.len()).sum();
        return Ok(Checked { bounds: shapes.len(), triangles, ..Default::default() });
    }
    let back = read(res, which)?;
    pieces_of(res, bound_at(res, which)?)?.into_iter().try_for_each(|at| check_structure(res, at))?;
    Ok(Checked { bounds: back.bounds, triangles: back.triangles.len(), ..Default::default() })
}

/// Finds a triangle of its own in `b` for every one of `a`; gives how many
/// have other material flags.
fn compare(a: &[&Triangle], b: &[Triangle], step: [f32; 3]) -> Result<usize, ResourceError> {
    // Half a step, and what a float is off by a few kilometres out.
    let slack = step.map(|s| s * 0.5 + 5e-4);
    // Cells much larger than the slack: a partner is in the same cell or in one next to it.
    let size = slack.into_iter().fold(0.05, |size: f32, s| size.max(s * 4.0));
    let cell = |p: [f32; 3]| p.map(|v| (v / size).floor() as i32);
    let mut cells: HashMap<[i32; 3], Vec<usize>> = HashMap::new();
    for (i, t) in b.iter().enumerate() {
        cells.entry(cell(t.corners[0])).or_default().push(i);
    }
    // The triangles of `b` that can be `t`, the nearest first; of several at the same place the
    // one with the same flags.
    let candidates = |t: &Triangle| -> Vec<usize> {
        let home = cell(t.corners[0]);
        let around = (0..27).map(|n| [home[0] + n % 3 - 1, home[1] + n / 3 % 3 - 1, home[2] + n / 9 - 1]);
        let mut found: Vec<(f32, bool, usize)> = Vec::new();
        for &i in around.filter_map(|c| cells.get(&c)).flatten() {
            let o = &b[i];
            let corners = || o.corners.iter().zip(&t.corners);
            let near = corners().all(|(x, y)| (0..3).all(|k| (x[k] - y[k]).abs() <= slack[k]));
            if near && o.entry as u8 == t.entry as u8 {
                let far = corners().map(|(x, y)| length(sub(*x, *y))).fold(0.0, f32::max);
                found.push((far, o.entry != t.entry, i));
            }
        }
        found.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        found.into_iter().map(|f| f.2).collect()
    };
    let candidates: Vec<Vec<usize>> = a.iter().map(|t| candidates(t)).collect();
    let mut owner: Vec<Option<usize>> = vec![None; b.len()];
    for (i, t) in a.iter().enumerate() {
        if !give_partner(i, &candidates, &mut owner, &mut HashSet::new()) {
            return Err(bad(format!("the triangle at {:?} is gone", t.corners[0])));
        }
    }
    Ok(owner.iter().zip(b).filter(|(o, t)| o.is_some_and(|o| a[o].entry != t.entry)).count())
}

/// Gives triangle `i` one of its candidates. Tiny ones that lie almost on each
/// other can take each other's: their owners then move on to another, if they can.
fn give_partner(i: usize, candidates: &[Vec<usize>], owner: &mut [Option<usize>], tried: &mut HashSet<usize>) -> bool {
    if let Some(&free) = candidates[i].iter().find(|&&c| owner[c].is_none()) {
        owner[free] = Some(i);
        return true;
    }
    for &c in &candidates[i] {
        let Some(other) = owner[c] else { continue };
        if tried.insert(c) && give_partner(other, candidates, owner, tried) {
            owner[c] = Some(i);
            return true;
        }
    }
    false
}

struct ReadBack {
    bounds: usize,
    triangles: Vec<Triangle>,
    /// The largest steps of the vertices' grids.
    step: [f32; 3],
}

/// Reads a collision and checks its neighbours.
fn read(res: &Resource, which: Which) -> Result<ReadBack, ResourceError> {
    let pieces = pieces_of(res, bound_at(res, which)?)?;
    let mut out = ReadBack { bounds: pieces.len(), triangles: Vec::new(), step: [0.0; 3] };
    for at in pieces {
        check_neighbours(res, at)?;
        out.triangles.extend(polygons(res, at)?);
        let step = vec3(res, at + 0x90)?;
        out.step = std::array::from_fn(|k| out.step[k].max(step[k]));
    }
    Ok(out)
}

/// A node: its box, its item (first polygon or size of its subtree), polygon count.
fn node(res: &Resource, nodes: u64, i: usize) -> Result<([u16; 6], usize, usize), ResourceError> {
    let b = res.bytes(nodes + i as u64 * 16, 16)?;
    let s = |k: usize| u16::from_le_bytes([b[k], b[k + 1]]);
    Ok(([s(0), s(2), s(4), s(6), s(8), s(10)], s(12) as usize, b[14] as usize))
}

/// The vertices of polygon `p` in the list at `first`.
fn corners(res: &Resource, first: u64, p: usize) -> Result<Vec<u16>, ResourceError> {
    let b = res.bytes(first + p as u64 * 32, 32)?;
    let c = [16, 18, 20, 22].map(|o| u16::from_le_bytes([b[o], b[o + 1]]));
    Ok(if c[3] == 0 { c[..3].to_vec() } else { c.to_vec() })
}

/// Checks that the polygons a bound names as neighbours share the edge.
fn check_neighbours(res: &Resource, at: u64) -> Result<(), ResourceError> {
    let polys = res.u32(at + 0xCC)? as usize;
    let first = ptr(res, at + 0x8C)?;
    let corners = |p: usize| corners(res, first, p);
    for p in 0..polys {
        let c = corners(p)?;
        for k in 0..c.len() {
            let other = res.u16(first + p as u64 * 32 + 24 + k as u64 * 2)?;
            if other == NO_NEIGHBOUR {
                continue;
            }
            let edge = [c[k], c[(k + 1) % c.len()]];
            if other as usize >= polys || !edge.iter().all(|v| corners(other as usize).is_ok_and(|o| o.contains(v))) {
                return Err(bad(format!("polygon {p} has a wrong neighbour")));
            }
        }
    }
    Ok(())
}

/// Checks the hierarchy of a bound as the game builds them: leaves of at most
/// four polygons that cover all of them in order, boxes around them, sizes
/// that add up, subtree headers.
fn check_structure(res: &Resource, at: u64) -> Result<(), ResourceError> {
    check_neighbours(res, at)?;
    let polys = res.u32(at + 0xCC)? as usize;
    let first = ptr(res, at + 0x8C)?;
    let corners = |p: usize| corners(res, first, p);

    let bvh = ptr(res, at + 0xE0)?;
    let (nodes, count) = (ptr(res, bvh)?, res.u32(bvh + 0x04)? as usize);
    let (low, step) = (vec3(res, bvh + 0x10)?, vec3(res, bvh + 0x40)?);
    let places = crate::ybn::quantized_vertices(
        res,
        (ptr(res, at + 0xB0)?, u64::from(res.u32(at + 0xC8)?)),
        vec3(res, at + 0x90)?,
        vec3(res, at + 0xA0)?,
    )?;
    let mut want = Vec::new();
    let mut next = 0;
    let mut stack = vec![(0, count)];
    while let Some((i, end)) = stack.pop() {
        if i >= end {
            return Err(bad(format!("node {i} lies outside its parent")));
        }
        let (around, item, n) = node(res, nodes, i)?;
        if n > 0 {
            if n > LEAF_ITEMS || item != next || end != i + 1 {
                return Err(bad(format!("leaf {i} is out of order")));
            }
            next += n;
            for p in item..item + n {
                for v in corners(p)? {
                    let v = places.get(v as usize).ok_or_else(|| bad("a polygon points at a missing vertex"))?;
                    let inside = (0..3).all(|k| {
                        let slack = step[k] * 2.0 + 2e-3;
                        let side = |q: u16| f32::from(q) * step[k] + low[k];
                        v[k] >= side(around[k]) - slack && v[k] <= side(around[k + 3]) + slack
                    });
                    if !inside {
                        return Err(bad(format!("polygon {p} lies outside leaf {i}")));
                    }
                }
            }
            continue;
        }
        if i + item != end || item < 3 {
            return Err(bad(format!("node {i}: wrong subtree size")));
        }
        let (_, size, leaf) = node(res, nodes, i + 1)?;
        let left = if leaf > 0 { 1 } else { size };
        if item > SUBTREE_NODES {
            let halves = [(i + 1, i + 1 + left), (i + 1 + left, end)];
            want.extend(halves.into_iter().filter(|(a, b)| b.saturating_sub(*a) <= SUBTREE_NODES));
        }
        stack.push((i + 1 + left, end));
        stack.push((i + 1, i + 1 + left));
    }
    if next != polys {
        return Err(bad(format!("the hierarchy has {next} of {polys} polygons")));
    }
    if count <= SUBTREE_NODES {
        want = vec![(0, count)];
    }
    let trees = ptr(res, bvh + 0x50)?;
    let mut got: Vec<(usize, usize)> = (0..u64::from(res.u16(bvh + 0x54)?))
        .map(|t| Ok((res.u16(trees + t * 16 + 12)? as usize, res.u16(trees + t * 16 + 14)? as usize)))
        .collect::<Result<_, ResourceError>>()?;
    // The order they are finished in is the writer's business; here only which there are.
    got.sort_unstable();
    want.sort_unstable();
    if got != want {
        return Err(bad(format!("{} subtree headers instead of {}", got.len(), want.len())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sliver(x: f32, entry: u32) -> Triangle {
        Triangle { corners: [[x, 0.0, 0.0], [x, 1.0, 0.0], [x, 0.0, 1.0]], entry }
    }

    #[test]
    fn triangles_almost_on_each_other_each_find_their_own() {
        // The first one's nearest is the only one the second can have.
        let (a, b) = ([sliver(0.0, 1), sliver(0.009, 1)], [sliver(0.004, 1), sliver(-0.0045, 1)]);
        let a: Vec<&Triangle> = a.iter().collect();
        assert_eq!(compare(&a, &b, [0.01; 3]).unwrap(), 0);
        // One is missing: the second of `b` is too far from both.
        assert!(compare(&a, &[sliver(0.004, 1), sliver(0.1, 1)], [0.01; 3]).is_err());
        // Another type is another triangle; other flags are counted.
        assert!(compare(&a[..1], &[sliver(0.0, 2)], [0.01; 3]).is_err());
        assert_eq!(compare(&a[..1], &[sliver(0.0, 0x101)], [0.01; 3]).unwrap(), 1);
    }
}
