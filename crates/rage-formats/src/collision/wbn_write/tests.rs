//! Collisions made up for these tests; nothing comes from the game's files.

use super::*;
use crate::wbn::{parse_wbd, parse_wbn};

mod moving;

const ROOT: u64 = Resource::ROOT;
const COLLISIONS: u32 = 32;

struct Maker(Rsc5Editor);

impl Maker {
    fn new() -> Self {
        let pages = Pages { count: 8, shift: 0 };
        let mut system = vec![0; pages.size()];
        put_u32(&mut system, 0x04, ROOT as u32 + 0x100);
        let res = Resource { version: COLLISIONS, system, graphics: Vec::new() };
        Self(Rsc5Editor::new(&res, page_flags(pages, Pages::default(), 0)).unwrap())
    }

    fn word(&mut self, at: u64, v: u32) {
        put_u32(self.0.resource.bytes_mut(at, 4).unwrap(), 0, v);
    }

    /// A bound of `mesh`, its materials being indices into `entries`.
    fn bound(&mut self, mesh: &CollisionMesh, entries: &[u32]) -> Written {
        let mut bound = vec![0; BVH_BOUND_SIZE];
        bound[0x04..0x08].copy_from_slice(&[kind::BVH, 1, 1, 0]);
        put_vec3(&mut bound, 0x70, [0.005; 3]);
        let structure = Structure { bound, bvh: vec![0; BVH_SIZE], margin: [0.005; 3] };
        write_bound(&mut self.0, &structure, &build_geometry(mesh, 0).unwrap(), entries)
    }

    fn composite(&mut self, bounds: &[Written]) -> Block {
        let mut composite = vec![0; COMPOSITE_SIZE];
        composite[0x04] = kind::COMPOSITE;
        write_composite(&mut self.0, composite, bounds, box_of(bounds).2)
    }

    fn build(self) -> (Resource, u32) {
        let file = self.0.build().unwrap();
        (Resource::from_rsc5(&file).unwrap(), rage_resource::rsc5_header(&file).unwrap().1)
    }
}

/// A floor of `n` × `n` squares of one metre from `(x, 0, 0)`.
fn floor(x: f32, n: usize, material: impl Fn(usize) -> Option<u8>) -> CollisionMesh {
    let mut m = CollisionMesh::default();
    for i in 0..=n {
        // Slightly hilly, so that nothing is flat by accident.
        m.positions.extend((0..=n).map(|j| [x + i as f32, j as f32, (i * j % 3) as f32 * 0.1]));
    }
    for i in 0..n * n {
        let a = (i / n * (n + 1) + i % n) as u32;
        let (b, c, d) = (a + n as u32 + 1, a + n as u32 + 2, a + 1);
        m.indices.extend([a, b, c, a, c, d]);
        m.materials.extend([material(i); 2]);
    }
    m
}

/// An area of two pieces: type 3 with flags to the left, types 5 and 3 to the right.
fn wbn() -> (Resource, u32) {
    let mut m = Maker::new();
    let left = m.bound(&floor(0.0, 4, |_| Some(0)), &[0x10003]);
    let right = m.bound(&floor(4.0, 4, |i| Some((i % 2) as u8)), &[0x5, 0x3]);
    let composite = m.composite(&[left, right]);
    m.0.point(At::Kept(ROOT + 0x08), composite);
    m.build()
}

/// A dictionary: a bound with a hierarchy and a box.
fn wbd() -> (Resource, u32) {
    let mut m = Maker::new();
    let floor = m.bound(&floor(0.0, 3, |_| Some(0)), &[0x107]);
    let cube = m.0.add_system([0, 0, 0, 0, kind::BOX, 0, 0, 0].into_iter().chain([0; 0xE8]).collect());
    let hashes = m.0.add_system([0xAAu32, 0xBB].iter().flat_map(|h| h.to_le_bytes()).collect());
    let list = m.0.add_system(vec![0; 8]);
    m.0.point(At::In(list, 0), floor.0);
    m.0.point(At::In(list, 4), cube);
    for (at, to) in [(0x10, hashes), (0x18, list)] {
        m.0.point(At::Kept(ROOT + at), to);
        m.word(ROOT + at + 4, 0x2_0002);
    }
    m.build()
}

fn triangle(material: Option<u8>) -> CollisionMesh {
    CollisionMesh {
        positions: vec![[1.0, 1.0, 1.0], [3.0, 1.0, 1.0], [1.0, 5.0, 1.0]],
        indices: vec![0, 1, 2],
        materials: vec![material],
    }
}

#[test]
fn collisions_with_their_own_triangles_read_back_the_same() {
    let (res, flags) = wbn();
    let checked = check_bound(&res, flags, Which::File).unwrap().unwrap();
    assert_eq!(checked, Checked { bounds: 2, triangles: 64, empty: 0, flags: 0 });
    let (res, flags) = wbd();
    let checked = check_bound(&res, flags, Which::Entry(0)).unwrap().unwrap();
    assert_eq!(checked, Checked { bounds: 1, triangles: 18, empty: 0, flags: 0 });
}

#[test]
fn a_new_collision_replaces_all_pieces_of_an_area() {
    let (res, flags) = wbn();
    let file = replace_collision(&res, flags, Which::File, &triangle(Some(5))).unwrap();
    let back = Resource::from_rsc5(&file).unwrap();
    let (d, stats) = parse_wbn(&back).unwrap();
    assert_eq!((stats.triangles, stats.bounds, stats.materials), (1, 1, vec![5]));
    assert!((d.bounds_max[1] - 5.0).abs() < 1e-3);

    let at = bound_at(&back, Which::File).unwrap();
    let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3);
    assert!(near(vec3(&back, at + 0x10).unwrap(), [3.005, 5.005, 1.005]), "the box has a margin");
    assert!(near(vec3(&back, at + 0x20).unwrap(), [0.995, 0.995, 0.995]));
    assert!(near(vec3(&back, at + 0x50).unwrap(), [5.0 / 3.0, 7.0 / 3.0, 1.0]), "the middle of the surface");
    let radius = f32::from_bits(back.u32(at + 0x08).unwrap());
    assert!((radius - 5f32.sqrt()).abs() < 1e-3, "{radius}");
    let polygon = ptr(&back, at + 0x8C).unwrap();
    assert!(near(vec3(&back, polygon).unwrap(), [0.0, 0.0, 1.0]));
    assert!((f32::from_bits(back.u32(polygon + 12).unwrap()) - 4.0).abs() < 1e-3, "its area");
    let tail: Vec<u16> = (0..5).map(|k| back.u16(polygon + 22 + k * 2).unwrap()).collect();
    assert_eq!(tail, [0, NO_NEIGHBOUR, NO_NEIGHBOUR, NO_NEIGHBOUR, NO_NEIGHBOUR]);
    assert!(file.len() < 2000, "nothing of the old collision is left");
    assert_ne!(back.u32(ROOT + 0x04).unwrap(), 0);
}

#[test]
fn materials_come_from_the_nearest_surface() {
    let (res, flags) = wbn();
    let entry = |x: f32, material| {
        let mut m = triangle(material);
        m.positions.iter_mut().for_each(|p| p[0] += x);
        let back = Resource::from_rsc5(&replace_collision(&res, flags, Which::File, &m).unwrap()).unwrap();
        let at = bound_at(&back, Which::File).unwrap();
        back.u32(ptr(&back, at + 0xD0).unwrap()).unwrap()
    };
    assert_eq!(entry(0.0, None), 0x10003, "left: type and flags");
    assert_eq!(entry(0.0, Some(3)), 0x10003);
    assert_eq!(entry(5.0, Some(3)), 0x3, "right: the same type without flags");
    assert_eq!(entry(0.0, Some(5)), 0x5);
    assert_eq!(entry(0.0, Some(9)), 0x9, "a type the original does not have");
}

#[test]
fn a_large_area_is_split_into_pieces() {
    let (res, flags) = wbn();
    let mesh = floor(0.0, 100, |i| Some((i % 3) as u8));
    let file = replace_collision(&res, flags, Which::File, &mesh).unwrap();
    let written = check_written(&Resource::from_rsc5(&file).unwrap(), Which::File).unwrap();
    assert_eq!((written.bounds, written.triangles), (4, 20_000));
}

#[test]
fn one_collision_of_a_dictionary_is_replaced() {
    let (res, flags) = wbd();
    assert_eq!(entry_hashes(&res).unwrap(), [0xAA, 0xBB]);
    let file = replace_collision(&res, flags, Which::Entry(0), &triangle(None)).unwrap();
    let back = Resource::from_rsc5(&file).unwrap();
    assert_eq!(check_written(&back, Which::Entry(0)).unwrap().triangles, 1);
    assert_eq!(bound_at(&back, Which::Entry(1)).unwrap(), bound_at(&res, Which::Entry(1)).unwrap());
    let all = parse_wbd(&back).unwrap();
    assert_eq!(all[0].2.materials, [7]);
}

#[test]
fn what_cannot_be_written_is_refused() {
    let (res, flags) = wbd();
    let error = |which, mesh: &CollisionMesh| replace_collision(&res, flags, which, mesh).unwrap_err().to_string();
    assert!(error(Which::Entry(1), &triangle(None)).contains("no hierarchy"));
    assert!(error(Which::Entry(2), &triangle(None)).contains("no bound 2"));
    assert!(can_replace(&res, Which::Entry(0)) && !can_replace(&res, Which::Entry(1)));
    let line = CollisionMesh { positions: vec![[0.0; 3], [1.0; 3], [2.0; 3]], ..triangle(None) };
    assert!(error(Which::Entry(0), &line).contains("no triangle with a surface"));
    let missing = CollisionMesh { indices: vec![0, 1, 7], ..triangle(None) };
    assert!(error(Which::Entry(0), &missing).contains("missing vertices"));
}
