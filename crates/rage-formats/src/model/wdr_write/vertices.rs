//! New meshes as vertices of the template's layout.

use rage_resource::ResourceError;

use super::nearest::Nearest;
use super::source::{COLOUR, INDICES, LAST_UV, Layout, NORMAL, Original, POSITION, TANGENT, UV, WEIGHTS};
use super::{MAX_BONES, bad};
use crate::ydr_write::{Blend, NewMesh, smooth_normals, tangents};

/// A geometry to write.
pub(super) struct Piece {
    pub(super) positions: Vec<[f32; 3]>,
    pub(super) vertices: Vec<u8>,
    pub(super) indices: Vec<u16>,
    /// Skinned: the bones its blend indices stand for.
    pub(super) bones: Option<Vec<u16>>,
    /// The original's sphere, when it is the same shape.
    pub(super) sphere: Option<[f32; 4]>,
}

/// The bones and weights of a vertex.
type Weighted = ([u16; 4], [u8; 4]);

/// The vertices of `m` in the layout of `originals` (the template's
/// geometries of its shader), in as many pieces as its bones need.
///
/// What the mesh does not say comes from the originals: from the same vertex
/// when the mesh has the same positions in the same order, else from the
/// nearest one ([`Nearest`]).
pub(super) fn pieces(m: &NewMesh, originals: &[&Original]) -> Result<Vec<Piece>, ResourceError> {
    let layout = &originals[0].layout;
    let originals: Vec<&Original> = originals.iter().copied().filter(|o| o.layout == *layout).collect();
    let same = originals.iter().find(|o| same_bits(&o.positions, &m.positions)).copied();
    let (bases, extent): (Vec<(&Original, usize)>, f32) = match same {
        Some(o) => ((0..m.positions.len()).map(|i| (o, i)).collect(), 0.0),
        None => {
            let nearest = Nearest::new(&originals);
            let bases = (0..m.positions.len())
                .map(|i| nearest.of(m, i).ok_or_else(|| bad("the template's meshes have no vertices")))
                .collect::<Result<_, _>>()?;
            (bases, nearest.extent)
        }
    };
    let vertices = write_vertices(m, layout, &bases, (same.is_some(), extent));
    let indices: Vec<u16> = m.indices.iter().map(|&i| i as u16).collect();
    let sphere = same.filter(|o| o.indices == indices).and_then(|o| o.sphere);
    if originals[0].bones.is_none() {
        return Ok(vec![Piece { positions: m.positions.clone(), vertices, indices, bones: None, sphere }]);
    }
    let weighted: Vec<Weighted> = (0..m.positions.len()).map(|i| weights(m, i, bases[i])).collect();
    skinned_pieces(m, layout, &vertices, &indices, &weighted, same, &originals)
}

fn same_bits(a: &[[f32; 3]], b: &[[f32; 3]]) -> bool {
    a.len() == b.len() && a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// Everything but bones and weights.
fn write_vertices(m: &NewMesh, layout: &Layout, bases: &[(&Original, usize)], (same, extent): (bool, f32)) -> Vec<u8> {
    let normals = if m.normals.len() == m.positions.len() { m.normals.clone() } else { smooth_normals(m) };
    let has_normals = !m.normals.is_empty();
    let tangents = if layout.at[TANGENT].is_some() { tangents(m, &normals) } else { Vec::new() };
    let mut out = Vec::with_capacity(bases.len() * layout.stride);
    for (i, &(original, k)) in bases.iter().enumerate() {
        let mut v = original.vertex(k).to_vec();
        let near = same || close(original.positions[k], m.positions[i], extent * 1e-4);
        let same_uv = match (m.uvs.get(i), layout.floats::<2>(&v, UV)) {
            (Some(new), Some(old)) => near && close(*new, old, 1e-3),
            _ => near,
        };
        let old_normal = layout.floats::<3>(&v, NORMAL);
        let keep_normal = !has_normals && same;
        let same_normal = keep_normal || old_normal.is_some_and(|n| near && close(n, normals[i], 2e-2));
        layout.put_floats(&mut v, POSITION, &m.positions[i]);
        if !keep_normal {
            layout.put_floats(&mut v, NORMAL, &normals[i]);
        }
        if let Some(c) = m.colors.get(i) {
            layout.put_bytes(&mut v, COLOUR, c.map(unit_byte));
        }
        put_uvs(&mut v, layout, m.uvs.get(i).copied(), near, same_uv);
        if let Some(t) = tangents.get(i).filter(|_| !same_uv || !same_normal) {
            // The game's tangents have the other hand than GTA V's.
            layout.put_floats(&mut v, TANGENT, &[t[0], t[1], t[2], -t[3]]);
        }
        out.extend_from_slice(&v);
    }
    out
}

/// The texture coordinates: the mesh's for the first set, and for the further
/// ones unless those of the original's vertex fit.
fn put_uvs(v: &mut [u8], layout: &Layout, uv: Option<[f32; 2]>, near: bool, same_uv: bool) {
    match uv {
        Some(uv) => {
            layout.put_floats(v, UV, &uv);
            if !same_uv {
                (UV + 1..=LAST_UV).for_each(|k| layout.put_floats(v, k, &uv));
            }
        }
        None if !near => (UV..=LAST_UV).for_each(|k| layout.put_floats(v, k, &[0.0; 2])),
        None => {}
    }
}

fn close<const N: usize>(a: [f32; N], b: [f32; N], by: f32) -> bool {
    (0..N).all(|k| (a[k] - b[k]).abs() <= by)
}

fn unit_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The bones and weights of vertex `i`: the mesh's, else the original's.
fn weights(m: &NewMesh, i: usize, (original, k): (&Original, usize)) -> Weighted {
    if let Some(b) = m.blend.get(i) {
        return (b.bones, weight_bytes(b));
    }
    // A single bone sits in the third place, as in the game's files.
    if let Some(&bone) = m.bones.get(i) {
        return ([bone; 4], [0, 0, 255, 0]);
    }
    original.blend(k).unwrap_or(([0; 4], [0, 0, 255, 0]))
}

/// Weights as bytes that add up to 255, as all of the game's do.
fn weight_bytes(b: &Blend) -> [u8; 4] {
    let mut out = b.weights.map(unit_byte);
    let largest = (0..4).max_by(|&a, &c| b.weights[a].total_cmp(&b.weights[c])).unwrap_or(2);
    let others: i32 = (0..4).filter(|&k| k != largest).map(|k| i32::from(out[k])).sum();
    out[largest] = (255 - others).clamp(0, 255) as u8;
    out
}

/// The bones a vertex moves with.
fn used((bones, weights): &Weighted) -> impl Iterator<Item = u16> + '_ {
    bones.iter().zip(weights).filter(|(_, w)| **w > 0).map(|(b, _)| *b)
}

fn skinned_pieces(
    m: &NewMesh,
    layout: &Layout,
    vertices: &[u8],
    indices: &[u16],
    weighted: &[Weighted],
    same: Option<&Original>,
    originals: &[&Original],
) -> Result<Vec<Piece>, ResourceError> {
    let mut needed: Vec<u16> = weighted.iter().flat_map(used).collect();
    needed.sort_unstable();
    needed.dedup();
    let covers = |o: &&&Original| o.bones.as_ref().is_some_and(|t| needed.iter().all(|b| t.contains(b)));
    let table = same.iter().chain(originals).find(covers).and_then(|o| o.bones.clone());
    let table = table.or_else(|| (needed.len() <= MAX_BONES).then_some(needed));
    if let Some(table) = table {
        let mut vertices = vertices.to_vec();
        put_weights(&mut vertices, layout, weighted, &table);
        return Ok(vec![Piece {
            positions: m.positions.clone(),
            vertices,
            indices: indices.to_vec(),
            bones: Some(table),
            sphere: None,
        }]);
    }
    split_by_bones(m, layout, vertices, indices, weighted)
}

fn put_weights(vertices: &mut [u8], layout: &Layout, weighted: &[Weighted], table: &[u16]) {
    for (v, (bones, weights)) in vertices.chunks_exact_mut(layout.stride).zip(weighted) {
        let index = bones.map(|b| table.iter().position(|t| *t == b).unwrap_or(0) as u8);
        layout.put_bytes(v, WEIGHTS, *weights);
        layout.put_bytes(v, INDICES, index);
    }
}

/// Triangles after triangles, a new piece whenever one has no room for a further bone.
fn split_by_bones(
    m: &NewMesh,
    layout: &Layout,
    vertices: &[u8],
    indices: &[u16],
    weighted: &[Weighted],
) -> Result<Vec<Piece>, ResourceError> {
    let mut pieces: Vec<(Vec<u16>, Vec<[u16; 3]>)> = Vec::new();
    for t in indices.as_chunks::<3>().0 {
        let mut bones: Vec<u16> = t.iter().flat_map(|&i| used(&weighted[i as usize])).collect();
        bones.sort_unstable();
        bones.dedup();
        let new = |table: &Vec<u16>| bones.iter().filter(|b| !table.contains(b)).count();
        let k = pieces.iter().position(|(table, _)| table.len() + new(table) <= MAX_BONES).unwrap_or_else(|| {
            pieces.push((Vec::new(), Vec::new()));
            pieces.len() - 1
        });
        let (table, triangles) = &mut pieces[k];
        bones.retain(|b| !table.contains(b));
        table.extend(bones);
        triangles.push(*t);
    }
    Ok(pieces.into_iter().map(|(table, triangles)| pick(m, layout, vertices, weighted, table, &triangles)).collect())
}

/// The vertices of some of the triangles, as a piece.
fn pick(
    m: &NewMesh,
    layout: &Layout,
    vertices: &[u8],
    weighted: &[Weighted],
    table: Vec<u16>,
    triangles: &[[u16; 3]],
) -> Piece {
    let mut place = vec![None; m.positions.len()];
    let mut taken: Vec<usize> = Vec::new();
    let mut indices = Vec::with_capacity(triangles.len() * 3);
    for &i in triangles.iter().flatten() {
        let at = *place[i as usize].get_or_insert_with(|| {
            taken.push(i as usize);
            taken.len() as u16 - 1
        });
        indices.push(at);
    }
    let mut out: Vec<u8> =
        taken.iter().flat_map(|&i| &vertices[i * layout.stride..][..layout.stride]).copied().collect();
    let weighted: Vec<Weighted> = taken.iter().map(|&i| weighted[i]).collect();
    put_weights(&mut out, layout, &weighted, &table);
    let positions = taken.iter().map(|&i| m.positions[i]).collect();
    Piece { positions, vertices: out, indices, bones: Some(table), sphere: None }
}
