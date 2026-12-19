//! The geometry of a new collision: quantized vertices shared between
//! polygons, the polygons with their neighbours and materials, and the
//! bounding volume hierarchy that orders them.

use std::collections::HashMap;

use rage_resource::ResourceError;

use super::{CollisionMesh, LEAF_ITEMS, MAX_TRIANGLES, SUBTREE_NODES, bad};

/// Vertices, polygons and hierarchy of a mesh, in the bound's order.
pub(in crate::collision) struct Built {
    pub(in crate::collision) min: [f32; 3],
    pub(in crate::collision) max: [f32; 3],
    pub(in crate::collision) quantum: [f32; 3],
    pub(in crate::collision) centre: [f32; 3],
    pub(in crate::collision) vertices: Vec<[i16; 3]>,
    /// (corners, area, neighbours, material index)
    pub(in crate::collision) polygons: Vec<Polygon>,
    pub(in crate::collision) materials: Vec<u8>,
    pub(in crate::collision) nodes: Vec<Node>,
    pub(in crate::collision) subtrees: Vec<(usize, usize)>,
    pub(in crate::collision) bvh_quantum: [f32; 3],
}

/// A polygon: corners, area, neighbours, material index.
type Polygon = ([u16; 3], f32, [i16; 3], u8);

#[derive(Debug, Clone, Copy)]
pub(in crate::collision) struct Node {
    pub(in crate::collision) min: [f32; 3],
    pub(in crate::collision) max: [f32; 3],
    /// Leaf: first polygon and count; inner: subtree size and 0.
    pub(in crate::collision) item: usize,
    pub(in crate::collision) count: usize,
}

pub(in crate::collision) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub(in crate::collision) fn build_geometry(mesh: &CollisionMesh, default_material: u8) -> Result<Built, ResourceError> {
    let tris: Vec<[usize; 3]> =
        mesh.indices.as_chunks::<3>().0.iter().map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
    if tris.len() > MAX_TRIANGLES {
        return Err(bad(format!("the collision has {} triangles; at most {MAX_TRIANGLES}", tris.len())));
    }
    let (min, max) = triangle_bounds(mesh, &tris);
    let grid = Grid::new(min, max);
    let (Corners { vertices, .. }, polys) = share_corners(mesh, &tris, grid)?;
    let (materials, poly_material) = material_indices(mesh, tris.len(), default_material);
    if materials.len() > 255 {
        return Err(bad("the collision uses more than 255 materials"));
    }
    // The hierarchy over polygon boxes; it gives the polygons' order.
    let boxes = polygon_boxes(&polys, &vertices, grid);
    let Hierarchy { order, nodes, subtrees } = hierarchy(&boxes)?;
    // Polygons in leaf order, with their neighbours.
    let polygons = polygons_in_order(&polys, &order, &vertices, grid, &poly_material);
    let (quantum, centre) = (grid.quantum, grid.centre);
    Ok(Built { min, max, quantum, centre, vertices, polygons, materials, nodes, subtrees, bvh_quantum: quantum })
}

/// The bounds of the corners of the triangles.
fn triangle_bounds(mesh: &CollisionMesh, tris: &[[usize; 3]]) -> ([f32; 3], [f32; 3]) {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for t in tris {
        for &i in t {
            for k in 0..3 {
                min[k] = min[k].min(mesh.positions[i][k]);
                max[k] = max[k].max(mesh.positions[i][k]);
            }
        }
    }
    (min, max)
}

/// The grid vertices are quantized to: 65534 steps across the bounds,
/// around their centre.
#[derive(Clone, Copy)]
struct Grid {
    centre: [f32; 3],
    quantum: [f32; 3],
}

impl Grid {
    fn new(min: [f32; 3], max: [f32; 3]) -> Grid {
        Grid {
            centre: std::array::from_fn(|k| (min[k] + max[k]) / 2.0),
            quantum: std::array::from_fn(|k| ((max[k] - min[k]) / 65534.0).max(1e-6)),
        }
    }

    fn quantize(&self, p: [f32; 3]) -> [i16; 3] {
        std::array::from_fn(|k| ((p[k] - self.centre[k]) / self.quantum[k]).round().clamp(-32767.0, 32767.0) as i16)
    }

    fn dequantize(&self, v: [i16; 3]) -> [f32; 3] {
        std::array::from_fn(|k| v[k] as f32 * self.quantum[k] + self.centre[k])
    }
}

/// Vertices once per quantized place, so neighbours share them.
struct Corners {
    grid: Grid,
    vertices: Vec<[i16; 3]>,
    seen: HashMap<[i16; 3], u16>,
}

impl Corners {
    /// The vertex of the place `p` is quantized to, added if it is new.
    fn corner(&mut self, p: [f32; 3]) -> Result<u16, ResourceError> {
        let q = self.grid.quantize(p);
        if let Some(&i) = self.seen.get(&q) {
            return Ok(i);
        }
        if self.vertices.len() >= MAX_TRIANGLES {
            return Err(bad(format!("the collision has more than {MAX_TRIANGLES} vertices")));
        }
        self.vertices.push(q);
        self.seen.insert(q, self.vertices.len() as u16 - 1);
        Ok(self.vertices.len() as u16 - 1)
    }
}

/// The quantized vertices and the triangles as polygons of them.
fn share_corners(
    mesh: &CollisionMesh,
    tris: &[[usize; 3]],
    grid: Grid,
) -> Result<(Corners, Vec<[u16; 3]>), ResourceError> {
    let mut corners = Corners { grid, vertices: Vec::new(), seen: HashMap::new() };
    let mut polys: Vec<[u16; 3]> = Vec::with_capacity(tris.len());
    for t in tris {
        let p = &mesh.positions;
        polys.push([corners.corner(p[t[0]])?, corners.corner(p[t[1]])?, corners.corner(p[t[2]])?]);
    }
    Ok((corners, polys))
}

/// The material types in use, each once, and each polygon's index among
/// them.
fn material_indices(mesh: &CollisionMesh, polygons: usize, default_material: u8) -> (Vec<u8>, Vec<u8>) {
    let mut materials: Vec<u8> = Vec::new();
    let poly_material: Vec<u8> = (0..polygons)
        .map(|i| {
            let m = mesh.materials.get(i).copied().flatten().unwrap_or(default_material);
            match materials.iter().position(|&x| x == m) {
                Some(k) => k as u8,
                None => {
                    materials.push(m);
                    (materials.len() - 1) as u8
                }
            }
        })
        .collect();
    (materials, poly_material)
}

/// The box around each polygon.
fn polygon_boxes(polys: &[[u16; 3]], vertices: &[[i16; 3]], grid: Grid) -> Vec<([f32; 3], [f32; 3])> {
    polys
        .iter()
        .map(|p| {
            let c = p.map(|i| grid.dequantize(vertices[i as usize]));
            (
                std::array::from_fn(|k| c[0][k].min(c[1][k]).min(c[2][k])),
                std::array::from_fn(|k| c[0][k].max(c[1][k]).max(c[2][k])),
            )
        })
        .collect()
}

/// A bounding volume hierarchy.
struct Hierarchy {
    /// The polygons in leaf order.
    order: Vec<usize>,
    nodes: Vec<Node>,
    subtrees: Vec<(usize, usize)>,
}

/// The hierarchy over the polygon boxes.
fn hierarchy(boxes: &[([f32; 3], [f32; 3])]) -> Result<Hierarchy, ResourceError> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    let mut nodes = Vec::new();
    let mut subtrees = Vec::new();
    build_nodes(boxes, &mut order, 0, &mut nodes, &mut subtrees);
    if nodes.len() <= SUBTREE_NODES {
        subtrees = vec![(0, nodes.len())];
    }
    if nodes.len() > 0x7FFF {
        return Err(bad("the collision's hierarchy is too large"));
    }
    Ok(Hierarchy { order, nodes, subtrees })
}

/// The polygons in leaf order, with their areas, neighbours and materials.
fn polygons_in_order(
    polys: &[[u16; 3]],
    order: &[usize],
    vertices: &[[i16; 3]],
    grid: Grid,
    poly_material: &[u8],
) -> Vec<Polygon> {
    let ordered: Vec<[u16; 3]> = order.iter().map(|&i| polys[i]).collect();
    let edges = edge_map(&ordered);
    ordered
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (area, neighbours) = area_and_neighbours(i, p, &edges, vertices, grid);
            (*p, area, neighbours, poly_material[order[i]])
        })
        .collect()
}

/// The polygons at each edge (by its lower and higher vertex).
fn edge_map(ordered: &[[u16; 3]]) -> HashMap<(u16, u16), Vec<usize>> {
    let mut edges: HashMap<(u16, u16), Vec<usize>> = HashMap::new();
    for (i, p) in ordered.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    edges
}

/// The area of polygon `i` and the polygon across each of its edges (-1:
/// none).
fn area_and_neighbours(
    i: usize,
    p: &[u16; 3],
    edges: &HashMap<(u16, u16), Vec<usize>>,
    vertices: &[[i16; 3]],
    grid: Grid,
) -> (f32, [i16; 3]) {
    let c = p.map(|v| grid.dequantize(vertices[v as usize]));
    let n = cross(sub(c[1], c[0]), sub(c[2], c[0]));
    let area = 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    let neighbours: [i16; 3] = std::array::from_fn(|k| {
        let (a, b) = (p[k], p[(k + 1) % 3]);
        edges[&(a.min(b), a.max(b))].iter().find(|&&j| j != i).map_or(-1, |&j| j as i16)
    });
    (area, neighbours)
}

/// Builds the nodes of `order` (polygon indices, reordered in place to leaf
/// order; `first` is where they start among all polygons), depth first.
/// Returns the index of the subtree's root.
fn build_nodes(
    boxes: &[([f32; 3], [f32; 3])],
    order: &mut [usize],
    first: usize,
    nodes: &mut Vec<Node>,
    subtrees: &mut Vec<(usize, usize)>,
) -> usize {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for &i in order.iter() {
        for k in 0..3 {
            min[k] = min[k].min(boxes[i].0[k]);
            max[k] = max[k].max(boxes[i].1[k]);
        }
    }
    let at = nodes.len();
    if order.len() <= LEAF_ITEMS {
        nodes.push(Node { min, max, item: first, count: order.len() });
        return at;
    }
    nodes.push(Node { min, max, item: 0, count: 0 });
    // Split at the middle along the longest axis of the centres.
    let centre = |i: usize, k: usize| (boxes[i].0[k] + boxes[i].1[k]) / 2.0;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for &i in order.iter() {
        for k in 0..3 {
            lo[k] = lo[k].min(centre(i, k));
            hi[k] = hi[k].max(centre(i, k));
        }
    }
    let axis = (0..3).max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b]))).unwrap_or(0);
    order.sort_by(|&a, &b| centre(a, axis).total_cmp(&centre(b, axis)));
    let half = order.len() / 2;
    let (left, right) = order.split_at_mut(half);
    let l = build_nodes(boxes, left, first, nodes, subtrees);
    let r = build_nodes(boxes, right, first + half, nodes, subtrees);
    let size = nodes.len() - at;
    nodes[at].item = size;
    // Subtrees small enough under a node too large get headers.
    if size > SUBTREE_NODES {
        for child in [l, r] {
            let child_size = if nodes[child].count > 0 { 1 } else { nodes[child].item };
            if child_size <= SUBTREE_NODES {
                subtrees.push((child, child + child_size));
            }
        }
    }
    at
}
