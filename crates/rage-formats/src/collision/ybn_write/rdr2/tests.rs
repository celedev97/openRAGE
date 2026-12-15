use super::*;
use crate::ybn;

use super::super::check_bvh_rdr2;

fn put(d: &mut [u8], at: usize, bytes: &[u8]) {
    d[at..at + bytes.len()].copy_from_slice(bytes);
}

fn ptr(d: &mut [u8], at: usize, to: usize) {
    put(d, at, &(SYS + to as u64).to_le_bytes());
}

/// A collision file of the Red Dead Redemption 2 layout: a composite (type 6) with one empty BVH bound
/// (type 5) whose first material has type `material`, or only that bound as the root.
fn template(material: u8, composite: bool) -> Resource {
    let mut d = vec![0u8; 0x500];
    let bound = if composite { 0x200 } else { 0 };
    if composite {
        d[0x10] = COMPOSITE;
        ptr(&mut d, 0x70, 0x100);
        ptr(&mut d, 0x78, 0x400);
        ptr(&mut d, 0x80, 0x400);
        ptr(&mut d, 0x88, 0x440);
        ptr(&mut d, 0x90, 0x440);
        put(&mut d, 0x98, &[1, 0, 1, 0]);
        ptr(&mut d, 0x100, bound);
        for (k, v) in
            [1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0].iter().enumerate()
        {
            put(&mut d, 0x400 + k * 4, &v.to_le_bytes());
        }
        put(&mut d, 0x440, &[0x3e, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0xbe, 0xf3, 0x07, 0, 0, 0, 0]);
    }
    d[bound + 0x10] = BVH_BOUND;
    ptr(&mut d, bound + 0xF0, 0x360);
    ptr(&mut d, bound + 0x130, 0x380);
    put(&mut d, 0x360, &[material, 0x7e, 0, 1, 2, 0, 0, 0]);
    put(&mut d, 0x388, &[0xAA; 8]);
    Resource { version: 43, system: d, graphics: Vec::new() }
}

fn quad() -> CollisionMesh {
    CollisionMesh {
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

/// A cube (12 triangles, outward faces).
fn cube() -> CollisionMesh {
    let positions: Vec<[f32; 3]> = (0..8).map(|i| [(i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2 & 1) as f32]).collect();
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    let indices = quads.iter().flat_map(|q| [q[0], q[1], q[2], q[0], q[2], q[3]]).collect();
    CollisionMesh { positions, indices, ..Default::default() }
}

fn grid(n: usize) -> CollisionMesh {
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

fn first_child(res: &Resource) -> u64 {
    res.u64(res.u64(SYS + 0x70).unwrap()).unwrap()
}

#[test]
fn a_quad_reads_back_as_two_triangles() {
    let out = replace_collision_rdr2(&template(5, true), &quad(), None).unwrap();
    let (_, stats) = ybn::parse_rdr2(&out).unwrap();
    assert_eq!((stats.bounds, stats.triangles, stats.vertices), (2, 2, 4));
    assert_eq!(stats.materials, vec![5]);
    assert_eq!(out.u16(SYS + 0x9A).unwrap(), 1);
}

#[test]
fn the_hierarchy_checks_out() {
    let out = replace_collision_rdr2(&template(0, true), &grid(40), None).unwrap();
    let bounds = bvh_bounds_rdr2(&out);
    assert_eq!(bounds, vec![first_child(&out)]);
    check_bvh_rdr2(&out, bounds[0]).unwrap();
    let (_, stats) = ybn::parse_rdr2(&out).unwrap();
    assert_eq!(stats.triangles, 3200);
}

#[test]
fn materials_are_kept_per_triangle() {
    let out = replace_collision_rdr2(&template(7, true), &grid(4), None).unwrap();
    let (_, stats) = ybn::parse_rdr2(&out).unwrap();
    assert_eq!(stats.materials, vec![0, 1, 2, 9]);
    let at = first_child(&out);
    let materials = out.u64(at + 0xF0).unwrap();
    // The template's other bytes are kept.
    assert_eq!(out.bytes(materials + 1, 3).unwrap(), [0x7e, 0, 1]);
    assert_eq!(out.u8(at + 0x120).unwrap(), 4);
}

#[test]
fn edges_hold_the_angle_between_the_polygons() {
    let out = replace_collision_rdr2(&template(0, true), &cube(), None).unwrap();
    let at = first_child(&out);
    let polys = out.bytes(out.u64(at + 0x88).unwrap(), 12 * 16).unwrap();
    let mut counts = std::collections::BTreeMap::new();
    for p in polys.chunks(16) {
        assert_eq!(p[3], 0, "triangle type");
        for &edge in &p[..3] {
            *counts.entry(edge).or_insert(0) += 1;
        }
    }
    // 12 diagonals and the 12 cube edges: the diagonals are flat, a cube's edges are right angles.
    assert_eq!(counts.get(&0), Some(&12));
    assert_eq!(counts.get(&127), Some(&24));
    assert_eq!(counts.len(), 2);
}

#[test]
fn an_open_edge_has_no_neighbour() {
    let out = replace_collision_rdr2(&template(0, true), &quad(), None).unwrap();
    let at = first_child(&out);
    let polys = out.bytes(out.u64(at + 0x88).unwrap(), 32).unwrap();
    let open = polys.chunks(16).flat_map(|p| p[..3].to_vec()).filter(|&v| v == 255).count();
    assert_eq!(open, 4);
}

#[test]
fn the_root_can_be_the_bound() {
    let out = replace_collision_rdr2(&template(3, false), &quad(), None).unwrap();
    let (_, stats) = ybn::parse_rdr2(&out).unwrap();
    assert_eq!((stats.bounds, stats.triangles), (1, 2));
    check_bvh_rdr2(&out, SYS).unwrap();
}

#[test]
fn the_old_memory_stays_and_the_file_grows() {
    let t = template(0, true);
    let out = replace_collision_rdr2(&t, &quad(), None).unwrap();
    assert_eq!(out.system[0x100..0x500], t.system[0x100..0x500]);
    assert!(out.system.len() > t.system.len() && out.system.len().is_multiple_of(16));
    assert_eq!(out.version, t.version);
}

#[test]
fn the_bound_box_is_the_mesh_box() {
    let out = replace_collision_rdr2(&template(0, true), &quad(), None).unwrap();
    let at = first_child(&out);
    let v = |o: u64| [0, 4, 8].map(|k| f32::from_bits(out.u32(at + o + k).unwrap()));
    assert_eq!((v(0x30), v(0x20)), ([0.0, 0.0, 0.0], [2.0, 2.0, 0.0]));
    let root = |o: u64| [0, 4, 8].map(|k| f32::from_bits(out.u32(SYS + o + k).unwrap()));
    assert_eq!((root(0x30), root(0x20)), ([0.0, 0.0, 0.0], [2.0, 2.0, 0.0]));
}

#[test]
fn a_donor_lends_its_structure() {
    let mut bare = template(0, true);
    bare.system[0x210] = 4; // no BVH bound any more
    assert!(!can_donate_rdr2(&bare));
    assert!(can_donate_rdr2(&template(8, true)));
    let err = replace_collision_rdr2(&bare, &quad(), None).err().unwrap().to_string();
    assert!(err.contains("donor"), "{err}");
    let out = replace_collision_rdr2(&bare, &quad(), Some(&template(8, true))).unwrap();
    let (_, stats) = ybn::parse_rdr2(&out).unwrap();
    assert_eq!((stats.triangles, stats.materials), (2, vec![8]));
}

#[test]
fn unusable_input_is_refused() {
    let t = template(0, true);
    let mut bad_index = quad();
    bad_index.indices[0] = 9;
    assert!(replace_collision_rdr2(&t, &bad_index, None).is_err());
    assert!(replace_collision_rdr2(&t, &CollisionMesh::default(), None).is_err());
    let mut odd_root = template(0, true);
    odd_root.system[0x10] = 3;
    assert!(replace_collision_rdr2(&odd_root, &quad(), None).is_err());
}
