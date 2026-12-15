use super::*;

pub(super) const VERSION: u32 = 159;

pub(super) fn finish(b: Builder) -> Resource {
    Resource::from_rsc7(&b.build(VERSION).unwrap()).unwrap()
}

pub(super) fn read(file: &[u8]) -> Resource {
    Resource::from_rsc7(file).unwrap()
}

/// A BVH bound (type 8) with an empty hierarchy and one material of type `material`.
pub(super) fn bvh_bound(b: &mut Builder, material: u8) -> BlockId {
    let mut bound = vec![0u8; BVH_BOUND_SIZE];
    bound[0x10] = kind::BVH;
    let bound = b.add(Segment::System, bound);
    let materials = b.add(Segment::System, vec![material, 0, 0, 0, 0, 0, 0, 0]);
    let bvh = b.add(Segment::System, vec![0u8; BVH_SIZE]);
    b.pointer(bound, 0xF0, materials, 0);
    b.pointer(bound, 0x130, bvh, 0);
    bound
}

pub(super) fn plain_bound(b: &mut Builder, bound_kind: u8) -> BlockId {
    let mut bound = vec![0u8; BVH_BOUND_SIZE];
    bound[0x10] = bound_kind;
    b.add(Segment::System, bound)
}

pub(super) fn composite_root(b: &mut Builder) -> BlockId {
    let mut root = vec![0u8; 0xB0];
    root[0x10] = kind::COMPOSITE;
    b.add(Segment::System, root)
}

pub(super) fn link_children(b: &mut Builder, composite: BlockId, children: &[BlockId]) {
    let list = b.add(Segment::System, vec![0u8; children.len() * 8]);
    for (i, child) in children.iter().enumerate() {
        b.pointer(list, i * 8, *child, 0);
    }
    put_u16(b.data_mut(composite), 0xA0, children.len() as u16);
    b.pointer(composite, 0x70, list, 0);
}

/// A `.ybn` whose composite root holds one BVH bound whose first material is `material`.
pub(super) fn composite_with_bvh(material: u8) -> Resource {
    let mut b = Builder::new();
    let root = composite_root(&mut b);
    let child = bvh_bound(&mut b, material);
    link_children(&mut b, root, &[child]);
    finish(b)
}

/// A `.ybn` whose composite root holds only a box (type 3).
pub(super) fn composite_with_box() -> Resource {
    let mut b = Builder::new();
    let root = composite_root(&mut b);
    let child = plain_bound(&mut b, kind::BOX);
    link_children(&mut b, root, &[child]);
    finish(b)
}

/// A `.ydr` with `bound` as its collision, or without one.
pub(super) fn drawable_with(bound: Option<u8>) -> Resource {
    let mut b = Builder::new();
    let root = b.add(Segment::System, vec![0u8; 0xD0]);
    if let Some(material) = bound {
        let bound = bvh_bound(&mut b, material);
        b.pointer(root, 0xC8, bound, 0);
    }
    finish(b)
}

pub(super) fn triangle() -> CollisionMesh {
    CollisionMesh {
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
        indices: vec![0, 1, 2],
        ..Default::default()
    }
}

pub(super) fn quad() -> CollisionMesh {
    CollisionMesh {
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

/// `n` × `n` squares (two triangles each) on a slightly wavy plane.
pub(super) fn grid(n: usize) -> CollisionMesh {
    let mut mesh = CollisionMesh::default();
    for y in 0..=n {
        for x in 0..=n {
            mesh.positions.push([x as f32, y as f32, ((x * y) % 7) as f32 * 0.1]);
        }
    }
    let w = n as u32 + 1;
    for y in 0..n {
        for x in 0..n {
            let i = y as u32 * w + x as u32;
            mesh.indices.extend([i, i + 1, i + w + 1, i, i + w + 1, i + w]);
            mesh.materials.extend([Some((x % 3) as u8), Some(9)]);
        }
    }
    mesh
}

pub(super) fn err_text<T>(r: Result<T, ResourceError>) -> String {
    match r {
        Ok(_) => panic!("an error was expected"),
        Err(e) => e.to_string(),
    }
}

/// The new bound of a replaced `.ybn` (the composite's only child).
pub(super) fn first_child(res: &Resource) -> u64 {
    res.u64(res.u64(SYS + 0x70).unwrap()).unwrap()
}

pub(super) fn quad_pair() -> CollisionMesh {
    CollisionMesh {
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3, 1, 2, 3],
        ..Default::default()
    }
}

pub(super) fn raw_nodes(nodes: &[(u16, u16)]) -> Vec<u8> {
    nodes
        .iter()
        .flat_map(|&(item, count)| [[0u8; 12].as_slice(), &item.to_le_bytes(), &count.to_le_bytes()].concat())
        .collect()
}

pub(super) fn structure(nodes: &[(u16, u16)], polys: usize) -> Result<(), ResourceError> {
    let res = Resource { version: 0, system: Vec::new(), graphics: Vec::new() };
    let raw = raw_nodes(nodes);
    let view = BvhView {
        res: &res,
        at: 0,
        bvh: 0,
        raw: &raw,
        count: nodes.len(),
        centre: [0.0; 3],
        quantum: [1.0; 3],
        rdr2: false,
    };
    view.check_structure(polys)
}
