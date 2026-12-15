//! Red Dead Redemption 2 collisions: other type numbers, composite and polygon layouts.

use super::*;

const SYS: u64 = 0x5000_0000;

fn put(d: &mut [u8], at: usize, bytes: &[u8]) {
    d[at..at + bytes.len()].copy_from_slice(bytes);
}

fn put_ptr(d: &mut [u8], at: usize, to: usize) {
    put(d, at, &(SYS + to as u64).to_le_bytes());
}

fn put_f32(d: &mut [u8], at: usize, v: f32) {
    put(d, at, &v.to_le_bytes());
}

/// A geometry bound (type 5) at `at`: vertices (quantum 1, centre 0) and 16-byte polygons.
fn geometry(d: &mut [u8], at: usize, verts: &[[i16; 3]], polys: &[[u8; 16]]) {
    d[at + 0x10] = 5;
    put_ptr(d, at + 0x88, at + 0x200);
    for k in 0..3 {
        put_f32(d, at + 0x90 + k * 4, 1.0);
    }
    put_ptr(d, at + 0xB0, at + 0x400);
    put(d, at + 0xD0, &(verts.len() as u32).to_le_bytes());
    put(d, at + 0xD4, &(polys.len() as u32).to_le_bytes());
    for (i, v) in verts.iter().enumerate() {
        for (k, c) in v.iter().enumerate() {
            put(d, at + 0x400 + i * 6 + k * 2, &c.to_le_bytes());
        }
    }
    for (i, p) in polys.iter().enumerate() {
        put(d, at + 0x200 + i * 16, p);
    }
}

/// A triangle polygon: type 0 in the top byte of the first word.
fn triangle(a: u16, b: u16, c: u16) -> [u8; 16] {
    let mut p = [0u8; 16];
    for (k, v) in [a, b, c].iter().enumerate() {
        put(&mut p, 4 + k * 2, &v.to_le_bytes());
    }
    p
}

/// A capsule polygon: first vertex in the first word, type in the top byte of the second.
fn capsule(a: u16, b: u16, radius: f32) -> [u8; 16] {
    let mut p = [0u8; 16];
    put(&mut p, 0, &a.to_le_bytes());
    p[3] = 2;
    put_f32(&mut p, 4, radius);
    put(&mut p, 8, &b.to_le_bytes());
    p
}

fn resource(d: Vec<u8>) -> Resource {
    Resource { version: 43, system: d, graphics: Vec::new() }
}

#[test]
fn a_composite_of_geometries_gives_its_triangles() {
    let mut d = vec![0u8; 0x4000];
    d[0x10] = 6;
    put_ptr(&mut d, 0x70, 0x100);
    put_ptr(&mut d, 0x78, 0x200);
    put(&mut d, 0x98, &2u16.to_le_bytes());
    put(&mut d, 0x9A, &2u16.to_le_bytes());
    put_ptr(&mut d, 0x100, 0x1000);
    put_ptr(&mut d, 0x108, 0x2000);
    // Identity matrices; the second child is moved by (10, 0, 0).
    for i in 0..2 {
        for k in 0..3 {
            put_f32(&mut d, 0x200 + i * 64 + k * 20, 1.0);
        }
    }
    put_f32(&mut d, 0x200 + 64 + 48, 10.0);
    let verts = [[0, 0, 0], [1, 0, 0], [0, 1, 0]];
    geometry(&mut d, 0x1000, &verts, &[triangle(0, 1, 2), triangle(0, 2, 1)]);
    geometry(&mut d, 0x2000, &verts, &[triangle(0, 1, 2), capsule(0, 1, 0.1)]);
    let (dr, stats) = parse_rdr2(&resource(d)).unwrap();
    assert_eq!((stats.bounds, stats.triangles, stats.primitives), (3, 3, 1));
    assert_eq!(dr.bounds_max[0], 11.1);
}

#[test]
fn the_gta_reader_does_not_know_rdr2_types() {
    let mut d = vec![0u8; 0x4000];
    d[0x10] = 5;
    let (_, stats) = parse(&resource(d)).unwrap();
    assert_eq!(stats.triangles, 0);
}

#[test]
fn a_tapered_capsule_is_shown_as_a_capsule_and_unknown_types_are_skipped() {
    assert_eq!(kind_of(2, true), kind::CAPSULE);
    assert_eq!(kind_of(7, true), u8::MAX);
    assert_eq!(kind_of(10, true), u8::MAX);
    assert_eq!((kind_of(5, true), kind_of(6, true), kind_of(8, true), kind_of(9, true)), (8, 10, 12, 13));
    assert_eq!(kind_of(10, false), kind::COMPOSITE);
}
