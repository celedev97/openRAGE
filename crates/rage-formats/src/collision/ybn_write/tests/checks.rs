use super::support::{composite_with_bvh, err_text, first_child, grid, raw_nodes, read, structure, triangle};
use super::*;

fn written(mesh: &CollisionMesh) -> (Resource, u64) {
    let res = read(&replace_collision(&composite_with_bvh(0), false, mesh, None).unwrap());
    let at = first_child(&res);
    (res, at)
}

fn nodes_at(res: &Resource, at: u64) -> u64 {
    res.u64(res.u64(at + 0x130).unwrap()).unwrap()
}

fn node_count(res: &Resource, at: u64) -> usize {
    res.u32(res.u64(at + 0x130).unwrap() + 8).unwrap() as usize
}

/// The index of the first leaf and its first polygon.
fn first_leaf(res: &Resource, at: u64) -> (usize, usize) {
    let nodes = nodes_at(res, at);
    let i = (0..node_count(res, at)).find(|&i| res.u16(nodes + i as u64 * 16 + 14).unwrap() > 0).unwrap();
    (i, res.u16(nodes + i as u64 * 16 + 12).unwrap() as usize)
}

fn patch(res: &mut Resource, at: u64, bytes: &[u8]) {
    res.bytes_mut(at, bytes.len()).unwrap().copy_from_slice(bytes);
}

#[test]
fn written_hierarchies_check_out() {
    for n in [1, 2, 3, 6] {
        let (res, at) = written(&grid(n));
        check_bvh(&res, at).unwrap_or_else(|e| panic!("grid {n}: {e}"));
    }
    let (res, at) = written(&triangle());
    check_bvh(&res, at).unwrap();
    assert_eq!(node_count(&res, at), 1);
}

#[test]
fn a_large_written_hierarchy_has_subtree_headers() {
    let (res, at) = written(&grid(40));
    check_bvh(&res, at).unwrap();
    let bvh = res.u64(at + 0x130).unwrap();
    assert!(res.u16(bvh + 0x78).unwrap() > 1);
    assert_eq!(res.u16(bvh + 0x7A).unwrap(), res.u16(bvh + 0x78).unwrap());
}

#[test]
fn a_changed_subtree_header_is_found() {
    let (mut res, at) = written(&grid(40));
    let bvh = res.u64(at + 0x130).unwrap();
    let trees = res.u64(bvh + 0x70).unwrap();
    let end = res.u16(trees + 14).unwrap();
    patch(&mut res, trees + 14, &(end + 1).to_le_bytes());
    let count = res.u16(bvh + 0x78).unwrap();
    assert_eq!(err_text(check_bvh(&res, at)), format!("{count} subtree headers, expected {count}"));
}

#[test]
fn a_missing_subtree_header_is_found() {
    let (mut res, at) = written(&grid(3));
    let bvh = res.u64(at + 0x130).unwrap();
    patch(&mut res, bvh + 0x78, &0u16.to_le_bytes());
    assert_eq!(err_text(check_bvh(&res, at)), "0 subtree headers, expected 1");
}

#[test]
fn a_polygon_count_that_leaves_do_not_cover_is_found() {
    let (mut res, at) = written(&grid(3));
    patch(&mut res, at + 0xD4, &17u32.to_le_bytes());
    assert_eq!(err_text(check_bvh(&res, at)), "leaves cover 18 of 17 polygons");
}

#[test]
fn a_root_of_the_wrong_size_is_found() {
    let (mut res, at) = written(&grid(3));
    let nodes = nodes_at(&res, at);
    let count = node_count(&res, at);
    patch(&mut res, nodes + 12, &5u16.to_le_bytes());
    assert_eq!(err_text(check_bvh(&res, at)), format!("node 0: subtree of 5 nodes, its place ends at {count}"));
}

#[test]
fn a_leaf_of_more_than_four_polygons_is_found() {
    let (mut res, at) = written(&grid(3));
    let (leaf, first) = first_leaf(&res, at);
    let nodes = nodes_at(&res, at);
    patch(&mut res, nodes + leaf as u64 * 16 + 14, &5u16.to_le_bytes());
    let message = format!("leaf {leaf}: polygons {first}+5, expected 0, in a subtree to {}", leaf + 1);
    assert_eq!(err_text(check_bvh(&res, at)), message);
}

#[test]
fn a_leaf_out_of_polygon_order_is_found() {
    let (mut res, at) = written(&grid(3));
    let (leaf, _) = first_leaf(&res, at);
    let nodes = nodes_at(&res, at);
    let n = res.u16(nodes + leaf as u64 * 16 + 14).unwrap();
    patch(&mut res, nodes + leaf as u64 * 16 + 12, &1u16.to_le_bytes());
    let message = format!("leaf {leaf}: polygons 1+{n}, expected 0, in a subtree to {}", leaf + 1);
    assert_eq!(err_text(check_bvh(&res, at)), message);
}

#[test]
fn a_leaf_box_away_from_its_polygons_is_found() {
    let (mut res, at) = written(&grid(3));
    let (leaf, first) = first_leaf(&res, at);
    let corner: Vec<u8> = [-32767i16; 6].iter().flat_map(|v| v.to_le_bytes()).collect();
    let nodes = nodes_at(&res, at);
    patch(&mut res, nodes + leaf as u64 * 16, &corner);
    assert_eq!(err_text(check_bvh(&res, at)), format!("polygon {first} lies outside leaf {leaf}"));
}

#[test]
fn boxes_and_spheres_may_reach_out_of_their_leaf() {
    let (mut res, at) = written(&triangle());
    let corner: Vec<u8> = [-32767i16; 6].iter().flat_map(|v| v.to_le_bytes()).collect();
    let nodes = nodes_at(&res, at);
    patch(&mut res, nodes, &corner);
    assert!(check_bvh(&res, at).is_err());
    let polys = res.u64(at + 0x88).unwrap();
    let first = res.u8(polys).unwrap();
    patch(&mut res, polys, &[first | 3]);
    check_bvh(&res, at).unwrap();
}

#[test]
fn a_bound_without_a_hierarchy_is_unreadable() {
    let res = composite_with_bvh(0);
    let at = first_child(&res);
    assert!(check_bvh(&res, at).is_err());
}

#[test]
fn a_consistent_tree_passes_the_structure_check() {
    structure(&[(3, 0), (0, 2), (2, 3)], 5).unwrap();
    structure(&[(0, 4)], 4).unwrap();
}

#[test]
fn leaves_that_miss_polygons_are_found() {
    assert_eq!(err_text(structure(&[(3, 0), (0, 2), (2, 3)], 6)), "leaves cover 5 of 6 polygons");
}

#[test]
fn an_inner_node_of_fewer_than_three_nodes_is_found() {
    assert_eq!(err_text(structure(&[(2, 0), (0, 1)], 1)), "node 0: subtree of 2 nodes, its place ends at 2");
}

#[test]
fn a_leaf_of_five_polygons_is_found() {
    assert_eq!(err_text(structure(&[(0, 5)], 5)), "leaf 0: polygons 0+5, expected 0, in a subtree to 1");
}

#[test]
fn a_leaf_that_skips_polygons_is_found() {
    assert_eq!(
        err_text(structure(&[(3, 0), (0, 2), (3, 3)], 6)),
        "leaf 2: polygons 3+3, expected 2, in a subtree to 3"
    );
}

#[test]
fn a_leaf_in_a_larger_subtree_is_found() {
    assert_eq!(
        err_text(structure(&[(4, 0), (0, 2), (2, 3), (0, 0)], 5)),
        "leaf 2: polygons 2+3, expected 2, in a subtree to 4"
    );
}

#[test]
fn a_node_outside_its_parent_is_found() {
    let res = Resource { version: 0, system: Vec::new(), graphics: Vec::new() };
    let raw = raw_nodes(&[(3, 0), (0, 2), (2, 3)]);
    let view =
        BvhView { res: &res, at: 0, bvh: 0, raw: &raw, count: 3, centre: [0.0; 3], quantum: [1.0; 3], rdr2: false };
    let mut next = 0;
    assert_eq!(err_text(view.visit(3, 10, &mut next)), "node 3 lies outside its parent");
    assert_eq!(err_text(view.visit(2, 2, &mut next)), "node 2 lies outside its parent");
}

#[test]
fn visiting_gives_the_size_of_the_left_subtree() {
    let res = Resource { version: 0, system: Vec::new(), graphics: Vec::new() };
    let raw = raw_nodes(&[(5, 0), (3, 0), (0, 1), (1, 1), (0, 1)]);
    let view =
        BvhView { res: &res, at: 0, bvh: 0, raw: &raw, count: 5, centre: [0.0; 3], quantum: [1.0; 3], rdr2: false };
    let mut next = 0;
    assert_eq!(view.visit(0, 5, &mut next).unwrap(), Some(3), "the left child is an inner node of three");
    assert_eq!(view.visit(1, 4, &mut next).unwrap(), Some(1), "the left child is a leaf");
    assert_eq!(view.visit(2, 3, &mut next).unwrap(), None);
    assert_eq!(next, 1);
}
