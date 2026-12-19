//! The shapes of things that move.

use super::*;

/// A box from `low` to `high`; its triangles have material `material`.
fn cuboid(low: [f32; 3], high: [f32; 3], material: Option<u8>) -> CollisionMesh {
    let corner = |i: usize| std::array::from_fn(|k| if i >> k & 1 == 0 { low[k] } else { high[k] });
    let sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    CollisionMesh {
        positions: (0..8).map(corner).collect(),
        indices: sides.iter().flat_map(|s| [s[0], s[1], s[2], s[0], s[2], s[3]]).collect(),
        materials: vec![material; 12],
    }
}

impl Maker {
    /// A shape with the material entries `entries` and the mass values `mass`.
    fn shape(&mut self, kind: u8, mesh: &CollisionMesh, entries: &[u32], mass: f32) -> Written {
        let g = build_geometry(mesh, 0).unwrap();
        let mut header = vec![0; 0xE0];
        header[0x04] = kind;
        let body = write_polyhedron(&mut self.0, &mut header, &g, entries, [0.041; 3]);
        (0x50..0x70).step_by(4).for_each(|at| put_u32(&mut header, at, mass.to_bits()));
        put_vec3(&mut header, 0x70, [0.04; 3]);
        let shrunk = self.0.add_system(vec![0; g.vertices.len() * 6]);
        let bound = self.0.add_system(header);
        body.point_from(&mut self.0, bound);
        if kind == kind::GEOMETRY {
            self.0.point(At::In(bound, 0x84), shrunk);
        }
        (bound, body.min, body.max)
    }

    fn dictionary(mut self, bounds: &[Block]) -> (Resource, u32) {
        let hashes = self.0.add_system(vec![0; bounds.len() * 4]);
        let list = self.0.add_system(vec![0; bounds.len() * 4]);
        bounds.iter().enumerate().for_each(|(i, b)| self.0.point(At::In(list, i * 4), *b));
        for (at, to) in [(0x10, hashes), (0x18, list)] {
            self.0.point(At::Kept(ROOT + at), to);
            self.word(ROOT + at + 4, bounds.len() as u32 * 0x1_0001);
        }
        self.build()
    }
}

/// A shape, a box, and a composite of both.
fn props() -> (Resource, u32) {
    let mut m = Maker::new();
    let cube = cuboid([0.0; 3], [1.0, 2.0, 3.0], Some(0));
    let shape = m.shape(kind::GEOMETRY, &cube, &[0x0010_0007], f32::MIN);
    let simple = m.shape(kind::BOX, &cube, &[0], f32::MIN);
    let composite = m.composite(&[shape, simple]);
    m.dictionary(&[shape.0, simple.0, composite])
}

/// A fragment with three parts: the body, a door a metre to the right and turned by a quarter, a wheel.
fn fragment() -> (Resource, u32) {
    let mut m = Maker::new();
    let body = m.shape(kind::GEOMETRY, &cuboid([-1.0; 3], [1.0; 3], Some(0)), &[0x3], 1.5);
    let door = m.shape(kind::GEOMETRY, &cuboid([0.0; 3], [0.5, 1.0, 1.0], Some(0)), &[0x5], 2.5);
    let wheel = m.shape(kind::CURVED, &cuboid([0.0; 3], [0.5; 3], Some(0)), &[0x6], 3.5);
    let bounds = [body, door, wheel];
    let composite = m.composite(&bounds);
    let mut turned: Vec<u8> = Vec::new();
    for row in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]]
        .into_iter()
        .chain([[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]])
        .chain([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0f32; 3]])
    {
        turned.extend(row.iter().flat_map(|v| v.to_le_bytes()).chain([0; 4]));
    }
    let matrices = m.0.add_system(turned);
    m.0.point(At::In(composite, 0x84), matrices);
    m.0.point(At::Kept(ROOT + 0xEC), composite);
    let list = m.0.add_system(vec![0; 12]);
    for (i, b) in bounds.iter().enumerate() {
        let drawable = m.0.add_system(vec![0; 0xD0]);
        m.0.point(At::In(drawable, 0xC0), b.0);
        let child = m.0.add_system(vec![0; 0xA0]);
        m.0.set_u32(child, 0x0C, (i as u32) << 16 | i as u32);
        m.0.point(At::In(child, 0x90), drawable);
        m.0.point(At::In(list, i * 4), child);
    }
    m.0.point(At::Kept(ROOT + 0xD4), list);
    m.word(ROOT + 0x1F0, 3 << 24 | 3 << 16);
    let (mut res, flags) = m.build();
    res.version = crate::wdr::TYPE_FRAGMENT;
    (res, flags)
}

#[test]
fn shapes_with_their_own_triangles_read_back_the_same() {
    let (res, flags) = props();
    let checked = |i| check_shapes(&res, flags, i).unwrap();
    assert_eq!(checked(0), Some(Checked { bounds: 1, triangles: 12, empty: 0, flags: 0 }));
    assert_eq!(checked(1).unwrap().triangles, 12);
    assert_eq!(checked(2).unwrap().bounds, 2);
    // Not one of a thing that moves.
    let (areas, flags) = wbd();
    assert_eq!(check_shapes(&areas, flags, 0).unwrap(), None);
}

#[test]
fn the_second_list_of_vertices_lies_the_margin_deeper() {
    let (res, flags) = props();
    let file = replace_shapes(&res, flags, 0, &[cuboid([0.0; 3], [1.0, 1.0, 2.0], Some(7))]).unwrap();
    let back = Resource::from_rsc5(&file).unwrap();
    let at = bound_at(&back, Which::Entry(0)).unwrap();
    let places = |at: u64, list: u64| {
        let grid = (vec3(&back, at + 0x90).unwrap(), vec3(&back, at + 0xA0).unwrap());
        let count = u64::from(back.u32(at + 0xC8).unwrap());
        crate::ybn::quantized_vertices(&back, (ptr(&back, at + list).unwrap(), count), grid.0, grid.1).unwrap()
    };
    assert_eq!(vec3(&back, at + 0x70).unwrap(), [0.04; 3]);
    for (outer, inner) in places(at, 0xB0).iter().zip(places(at, 0x84)) {
        for k in 0..3 {
            let want = if outer[k] < 0.5 { 0.04 } else { outer[k] - 0.04 };
            assert!((inner[k] - want).abs() < 1e-3, "{outer:?} {inner:?}");
        }
    }
    assert_eq!(back.u32(ptr(&back, at + 0xD0).unwrap()).unwrap(), 0x0010_0007, "type and flags");
    assert!((vec3(&back, at + 0x10).unwrap()[2] - 2.041).abs() < 1e-4);
    assert!((vec3(&back, at + 0x50).unwrap()[2] - 1.0).abs() < 1e-3, "centre of gravity");

    // Too thin for the margin: it is halved until it fits.
    let file = replace_shapes(&res, flags, 0, &[cuboid([0.0; 3], [1.0, 1.0, 0.05], None)]).unwrap();
    let back = Resource::from_rsc5(&file).unwrap();
    let margin = vec3(&back, bound_at(&back, Which::Entry(0)).unwrap() + 0x70).unwrap()[0];
    assert_eq!(margin, 0.02);
}

#[test]
fn several_shapes_become_a_composite() {
    let (res, flags) = props();
    let shapes = [cuboid([0.0; 3], [1.0; 3], Some(7)), cuboid([4.0, 0.0, 0.0], [5.0, 1.0, 1.0], None)];
    let file = replace_shapes(&res, flags, 1, &shapes).unwrap();
    let back = Resource::from_rsc5(&file).unwrap();
    let written = check_written(&back, Which::Entry(1)).unwrap();
    assert_eq!((written.bounds, written.triangles), (2, 24));
    let at = bound_at(&back, Which::Entry(1)).unwrap();
    assert!((vec3(&back, at + 0x10).unwrap()[0] - 5.041).abs() < 1e-3);
    assert!((vec3(&back, at + 0x50).unwrap()[0] - 2.5).abs() < 1e-3, "between the two");
    // The others are still there.
    assert_eq!(parse_wbd(&back).unwrap().len(), 3);
    assert_eq!(check_written(&back, Which::Entry(0)).unwrap().triangles, 12);
}

#[test]
fn a_box_lends_its_structure_where_there_is_no_other_shape() {
    let mut m = Maker::new();
    let simple = m.shape(kind::BOX, &cuboid([0.0; 3], [1.0; 3], Some(0)), &[0], f32::MIN);
    let (res, flags) = m.dictionary(&[simple.0]);
    let file = replace_shapes(&res, flags, 0, &[triangle_prism()]).unwrap();
    let back = Resource::from_rsc5(&file).unwrap();
    assert_eq!(back.u8(bound_at(&back, Which::Entry(0)).unwrap() + 4).unwrap(), kind::GEOMETRY);
    assert_eq!(check_written(&back, Which::Entry(0)).unwrap().triangles, 8);
    // Nothing tells how a composite looks.
    let two = replace_shapes(&res, flags, 0, &[triangle_prism(), triangle_prism()]).unwrap_err();
    assert!(two.to_string().contains("single part"));
}

fn triangle_prism() -> CollisionMesh {
    CollisionMesh {
        positions: (0..6)
            .map(|i| [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]][i % 3])
            .zip([0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0])
            .map(|([x, y], z)| [x, y, z])
            .collect(),
        indices: vec![0, 2, 1, 3, 4, 5, 0, 1, 4, 0, 4, 3, 1, 2, 5, 1, 5, 4, 2, 0, 3, 2, 3, 5],
        materials: vec![None; 8],
    }
}

#[test]
fn parts_of_a_fragment_are_replaced_where_they_are() {
    let (res, flags) = fragment();
    let parts = fragment_parts(&res).unwrap();
    assert_eq!(parts.iter().map(|p| (p.bone, p.replaceable)).collect::<Vec<_>>(), [(0, true), (1, true), (2, false)]);
    let (checked, left_out) = check_fragment(&res, flags).unwrap();
    assert_eq!((checked.bounds, checked.triangles, left_out), (2, 24, 1));

    // In the model's space: far out on the right.
    let door = cuboid([8.0, 0.0, 0.0], [9.0, 1.0, 1.0], None);
    let back = Resource::from_rsc5(&replace_fragment_parts(&res, flags, &[(1, door)]).unwrap()).unwrap();
    let own = shapes::own_shapes(&back, Which::Part(1)).unwrap().unwrap();
    let x: Vec<f32> = own[0].1.iter().flat_map(|t| t.corners).map(|c| c[0]).collect();
    assert!(x.iter().all(|x| (7.99..9.01).contains(x)), "{x:?}");
    let composite = crate::wdr::fragment_bound(&back).unwrap();
    assert!((vec3(&back, composite + 0x10).unwrap()[0] - 9.041).abs() < 1e-3, "the box around all parts grows");
    let bound = own[0].0;
    assert_eq!(vec3(&back, bound + 0x60).unwrap(), [2.5; 3], "its inertia stays");
    let child = ptr(&back, ptr(&back, ROOT + 0xD4).unwrap() + 4).unwrap();
    assert_eq!(ptr(&back, ptr(&back, child + 0x90).unwrap() + 0xC0).unwrap(), bound);
}

#[test]
fn shapes_that_cannot_be_written_are_refused() {
    let (res, flags) = fragment();
    let cube = cuboid([0.0; 3], [1.0; 3], None);
    let error = |i| replace_fragment_parts(&res, flags, &[(i, cube.clone())]).unwrap_err().to_string();
    assert!(error(2).contains("wheel"));
    assert!(error(3).contains("no part 3"));
    let (res, flags) = props();
    let error = |m: &[CollisionMesh]| replace_shapes(&res, flags, 0, m).unwrap_err().to_string();
    assert!(error(&[floor(0.0, 30, |_| None)]).contains("1800 triangles"));
    assert!(error(&[]).contains("no triangle"));
    let (areas, flags) = wbd();
    assert!(replace_shapes(&areas, flags, 0, &[cube]).is_err());
    assert!(!has_shapes(&areas, 0));
}

#[test]
fn a_fragment_whose_collision_has_no_parts_stays_as_it_is() {
    let mut m = Maker::new();
    let composite = m.0.add_system([0, 0, 0, 0, kind::COMPOSITE].into_iter().chain([0; COMPOSITE_SIZE - 5]).collect());
    m.0.point(At::Kept(ROOT + 0xEC), composite);
    let (mut res, flags) = m.build();
    res.version = crate::wdr::TYPE_FRAGMENT;
    assert_eq!(check_fragment(&res, flags).unwrap(), (Checked::default(), 0));
}
