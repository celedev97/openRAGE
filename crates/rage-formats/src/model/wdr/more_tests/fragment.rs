use super::super::*;
use super::support::*;

/// A fragment whose main drawable is the base drawable, named `pack:/admiral`, with children at 0x1300.
fn fragment() -> (Vec<u8>, Vec<u8>) {
    let (mut m, g) = base();
    put(&mut m, 0xB0, S + 0xF00);
    text(&mut m, 0xF00, "pack:/admiral");
    put(&mut m, 0xB4, S);
    put(&mut m, 0xD4, S + 0x1300);
    // One group of two children.
    m[0x1F2] = 1;
    m[0x1F3] = 2;
    // child 0: a copy of the drawable header without its own shaders, bone 1; child 1: no meshes.
    let header: Vec<u8> = m[..0x50].to_vec();
    m[0x1000..0x1050].copy_from_slice(&header);
    put(&mut m, 0x1008, 0);
    put(&mut m, 0x1300, S + 0x1200);
    put(&mut m, 0x1304, S + 0x1280);
    put16(&mut m, 0x1200 + 0x0E, 1);
    put(&mut m, 0x1200 + 0x90, S + 0x1000);
    put(&mut m, 0x1280 + 0x90, S + 0x1100);
    // the main skeleton: two bones
    put(&mut m, 0x0C, S + 0x400);
    put(&mut m, 0x400, S + 0x480);
    put16(&mut m, 0x414, 2);
    for i in 0..2usize {
        put16(&mut m, 0x480 + i * 0xE0 + 0x16, 50 + i as u16);
    }
    (m, g)
}

#[test]
fn a_dictionary_of_drawables_pairs_each_with_its_name_hash() {
    let (mut m, g) = base();
    put(&mut m, 0x10, S + 0x600);
    put(&mut m, 0x600, 0x1111);
    put(&mut m, 0x604, 0x2222);
    put(&mut m, 0x18, S + 0x620);
    put16(&mut m, 0x1C, 2);
    put(&mut m, 0x620, S);
    put(&mut m, 0x624, S);
    let pairs = parse_wdd(&resource(m, g)).unwrap();
    assert_eq!(pairs.iter().map(|p| p.0).collect::<Vec<_>>(), [0x1111, 0x2222]);
    assert_eq!(pairs[1].1.meshes.len(), 1);
}

#[test]
fn a_dictionary_without_hashes_numbers_them_zero() {
    let (mut m, g) = base();
    put(&mut m, 0x18, S + 0x620);
    put16(&mut m, 0x1C, 1);
    put(&mut m, 0x620, S);
    assert_eq!(parse_wdd(&resource(m, g)).unwrap()[0].0, 0);
}

#[test]
fn a_fragment_has_its_name_and_a_child_on_a_bone() {
    let (m, g) = fragment();
    let res = Resource { version: TYPE_FRAGMENT, system: m, graphics: g };
    assert_eq!(fragment_name(&res).as_deref(), Some("admiral"));
    let f = parse_wft(&res).unwrap();
    assert_eq!(f.drawable.name, "admiral");
    assert_eq!(f.children.len(), 1);
    assert_eq!(f.children[0].bone_tag, 51);
    assert_eq!(f.children[0].drawable.meshes.len(), 1);
    assert_eq!(f.children[0].drawable.shaders.len(), 1);
}

#[test]
fn a_child_with_shaders_of_its_own_keeps_them() {
    let (mut m, g) = fragment();
    put(&mut m, 0x1008, S + 0x100);
    put(&mut m, 0x140 + 0x28, 0x777);
    let f = parse_wft(&Resource { version: TYPE_FRAGMENT, system: m, graphics: g }).unwrap();
    assert_eq!(f.children[0].drawable.shaders[0].name_hash, 0x777);
}

#[test]
fn a_child_on_a_bone_the_skeleton_lacks_has_tag_zero() {
    let (mut m, g) = fragment();
    put16(&mut m, 0x1200 + 0x0E, 9);
    let f = parse_wft(&Resource { version: TYPE_FRAGMENT, system: m, graphics: g }).unwrap();
    assert_eq!(f.children[0].bone_tag, 0);
}

#[test]
fn a_fragment_without_a_drawable_is_an_error() {
    let (mut m, g) = fragment();
    put(&mut m, 0xB4, 0);
    let err = parse_wft(&Resource { version: TYPE_FRAGMENT, system: m, graphics: g }).err().unwrap();
    assert_eq!(err.to_string(), "fragment without a drawable");
}

#[test]
fn a_fragment_without_a_child_list_has_only_its_drawable() {
    let (mut m, g) = fragment();
    put(&mut m, 0xD4, 0);
    let f = parse_wft(&Resource { version: TYPE_FRAGMENT, system: m, graphics: g }).unwrap();
    assert!(f.children.is_empty());
    assert_eq!(f.drawable.meshes.len(), 1);
}

#[test]
fn children_that_are_null_are_skipped() {
    let (mut m, g) = fragment();
    put(&mut m, 0x1300, 0);
    put(&mut m, 0x1280 + 0x90, 0);
    let f = parse_wft(&Resource { version: TYPE_FRAGMENT, system: m, graphics: g }).unwrap();
    assert!(f.children.is_empty());
}

#[test]
fn a_fragment_name_must_look_like_one() {
    let (mut m, g) = fragment();
    put(&mut m, 0xB0, 0);
    let res = Resource { version: TYPE_FRAGMENT, system: m.clone(), graphics: g.clone() };
    assert_eq!(fragment_name(&res), None);
    assert_eq!(parse_wft(&res).unwrap().drawable.name, "");
    text(&mut m, 0xF00, "plain");
    put(&mut m, 0xB0, S + 0xF00);
    let res = Resource { version: TYPE_FRAGMENT, system: m, graphics: g };
    assert_eq!(fragment_name(&res).as_deref(), Some("plain"));
}

#[test]
fn a_fragments_collision_bound_is_found_by_its_type() {
    let (mut m, g) = fragment();
    put(&mut m, 0xEC, S + 0xF80);
    for kind in [0u8, 1, 3, 4, 10, 12] {
        m[0xF84] = kind;
        let res = Resource { version: TYPE_FRAGMENT, system: m.clone(), graphics: g.clone() };
        assert_eq!(fragment_bound(&res), Some(0x5000_0F80), "type {kind}");
    }
    m[0xF84] = 7;
    let res = Resource { version: TYPE_FRAGMENT, system: m.clone(), graphics: g.clone() };
    assert_eq!(fragment_bound(&res), None);
    put(&mut m, 0xEC, 0);
    assert_eq!(fragment_bound(&Resource { version: TYPE_FRAGMENT, system: m, graphics: g }), None);
}
