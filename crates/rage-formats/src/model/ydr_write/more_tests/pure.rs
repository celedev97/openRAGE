use rage_resource::Resource;

use super::super::*;

fn mesh(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> NewMesh {
    NewMesh { positions, indices, ..Default::default() }
}

fn triangle() -> NewMesh {
    mesh(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![0, 1, 2])
}

fn message<T>(r: Result<T, ResourceError>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(_) => panic!("expected an error"),
    }
}

#[test]
fn half_floats_have_the_right_bits() {
    assert_eq!(f16_bits(1.0), 0x3C00);
    assert_eq!(f16_bits(-2.0), 0xC000);
    assert_eq!(f16_bits(0.5), 0x3800);
    assert_eq!(f16_bits(0.0), 0);
    assert_eq!(f16_bits(65504.0), 0x7BFF);
}

#[test]
fn half_floats_saturate_to_infinity_and_flush_tiny_values() {
    assert_eq!(f16_bits(1e9), 0x7C00);
    assert_eq!(f16_bits(-1e9), 0xFC00);
    assert_eq!(f16_bits(1e-9), 0);
    assert_eq!(f16_bits(-1e-9), 0x8000);
    assert_eq!(f16_bits(f32::NAN), 0x7E00);
}

#[test]
fn every_half_float_survives_a_float() {
    for bits in (0..0x7C00u16).chain(0x8000..0xFC00) {
        let v = crate::drawable::Encoding::Half2.decode(&bits.to_le_bytes())[0];
        assert_eq!(f16_bits(v), bits, "{v}");
        // Text keeps seven digits: the nearest half is still the same one.
        assert_eq!(f16_bits(v * (1.0 + 2e-7)), bits, "{v}");
        assert_eq!(f16_bits(v * (1.0 - 2e-7)), bits, "{v}");
    }
}

#[test]
fn signed_bytes_and_single_floats_are_written() {
    assert_eq!(encoded(31, [1.0, -1.0, 0.0, -3.0], 4), [127, 129, 0, 129]);
    assert_eq!(encoded(41, [1.0, 2.0, 0.0, 0.0], 4), 1.0f32.to_le_bytes());
}

fn encoded(format: u8, v: [f32; 4], len: usize) -> Vec<u8> {
    let mut out = vec![0xEE; len];
    encode(format, v, &mut out);
    out
}

#[test]
fn float_formats_are_written_as_floats() {
    let v = [1.0, -2.0, 0.5, 4.0];
    let le = |xs: &[f32]| xs.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    assert_eq!(encoded(2, v, 16), le(&v));
    assert_eq!(encoded(6, v, 16)[..12], le(&v[..3])[..]);
    assert_eq!(encoded(6, v, 16)[12..], [0xEE; 4]);
    assert_eq!(encoded(16, v, 8), le(&v[..2]));
}

#[test]
fn half_formats_write_four_or_two_halves() {
    let v = [1.0, -2.0, 0.5, 0.0];
    assert_eq!(encoded(10, v, 8), [0x00, 0x3C, 0x00, 0xC0, 0x00, 0x38, 0x00, 0x00]);
    assert_eq!(encoded(34, v, 4), [0x00, 0x3C, 0x00, 0xC0]);
}

#[test]
fn byte_formats_clamp_and_round() {
    assert_eq!(encoded(28, [0.0, 0.5, 1.0, 2.0], 4), [0, 128, 255, 255]);
    assert_eq!(encoded(28, [-1.0, 0.2, 0.999, 1.0], 4), [0, 51, 255, 255]);
    assert_eq!(encoded(30, [0.0, 3.0, 255.0, 1000.0], 4), [0, 3, 255, 255]);
    assert_eq!(encoded(30, [-5.0, 1.9, 0.0, 0.0], 4), [0, 1, 0, 0]);
}

#[test]
fn ten_bit_normals_are_signed_and_the_alpha_has_two_bits() {
    let packed = |v| u32::from_le_bytes(encoded(24, v, 4).try_into().unwrap());
    assert_eq!(packed([1.0, 0.0, 0.0, 0.0]), 511);
    assert_eq!(packed([0.0, -1.0, 0.0, 1.0]), (0x201 << 10) | (3 << 30));
    assert_eq!(packed([0.0, 0.0, 5.0, 0.5]), (511 << 20) | (2 << 30));
}

#[test]
fn an_unknown_format_leaves_the_bytes_alone() {
    assert_eq!(encoded(99, [1.0; 4], 4), [0xEE; 4]);
}

#[test]
fn vertex_formats_have_sizes_only_when_they_can_be_written() {
    let sizes: Vec<_> = [2u8, 6, 10, 16, 24, 28, 30, 34, 0, 1, 99].map(format_size).to_vec();
    assert_eq!(sizes, [Some(16), Some(12), Some(8), Some(8), Some(4), Some(4), Some(4), Some(4), None, None, None]);
}

#[test]
fn normals_of_a_triangle_follow_the_winding() {
    let up = smooth_normals(&triangle());
    assert_eq!(up, [[0.0, 0.0, 1.0]; 3]);
    let mut flipped = triangle();
    flipped.indices = vec![0, 2, 1];
    assert_eq!(smooth_normals(&flipped), [[0.0, 0.0, -1.0]; 3]);
}

#[test]
fn a_degenerate_triangle_gets_the_default_normal() {
    let line = mesh(vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]], vec![0, 1, 2]);
    assert_eq!(smooth_normals(&line), [[0.0, 0.0, 1.0]; 3]);
    assert_eq!(normalize([0.0; 3]), [0.0, 0.0, 1.0]);
    assert_eq!(normalize([0.0, 3.0, 4.0]), [0.0, 0.6, 0.8]);
}

#[test]
fn a_shared_vertex_averages_the_normals_of_its_faces() {
    let m = mesh(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], vec![0, 1, 2, 0, 3, 1]);
    let n = smooth_normals(&m);
    let expected = normalize([0.0, 1.0, 1.0]);
    for (got, want) in n[0].iter().zip(expected) {
        assert!((got - want).abs() < 1e-6, "{:?}", n[0]);
    }
    assert_eq!(n[2], [0.0, 0.0, 1.0]);
    assert_eq!(n[3], [0.0, 1.0, 0.0]);
}

#[test]
fn tangents_without_texture_coordinates_are_perpendicular_to_the_normal() {
    let normals = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
    let m = mesh(vec![[0.0; 3]; 2], Vec::new());
    let t = tangents(&m, &normals);
    for (n, t) in normals.iter().zip(&t) {
        assert!(dot(*n, [t[0], t[1], t[2]]).abs() < 1e-6, "{t:?}");
        assert_eq!(t[3], 1.0);
    }
}

#[test]
fn tangents_with_a_flat_uv_triangle_fall_back_to_a_unit_vector() {
    let mut m = triangle();
    m.uvs = vec![[0.0, 0.0]; 3];
    let n = smooth_normals(&m);
    let t = tangents(&m, &n);
    assert_eq!(t[0], [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn mirrored_texture_coordinates_flip_the_handedness() {
    let mut m = triangle();
    m.uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
    let n = smooth_normals(&m);
    assert_eq!(tangents(&m, &n)[0][3], 1.0);
    m.uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, -1.0]];
    assert_eq!(tangents(&m, &n)[0][3], -1.0);
}

#[test]
fn bounds_cover_all_points() {
    let points = [[1.0, -2.0, 3.0], [-1.0, 5.0, 0.0]];
    assert_eq!(bounds(points.iter()), ([-1.0, -2.0, 0.0], [1.0, 5.0, 3.0]));
}

#[test]
fn a_box_is_written_with_x_repeated_in_w() {
    let mut d = vec![0u8; 32];
    put_box(&mut d, 0, ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]));
    let f = |at: usize| f32::from_le_bytes(d[at..at + 4].try_into().unwrap());
    assert_eq!([f(0), f(4), f(8), f(12)], [1.0, 2.0, 3.0, 1.0]);
    assert_eq!([f(16), f(20), f(24), f(28)], [4.0, 5.0, 6.0, 4.0]);
}

#[test]
fn pixel_data_must_match_the_size() {
    let ok = vec![0u8; 4 * 2 * 4];
    assert!(check_pixels("t", 4, 2, &ok).is_ok());
    assert_eq!(message(check_pixels("t", 4, 2, &ok[..31])), "texture t: 4×2 with 31 bytes of pixels");
    assert!(check_pixels("t", 0, 2, &[]).is_err());
    assert!(check_pixels("t", 2, 0, &[]).is_err());
    assert!(check_pixels("t", 8193, 1, &vec![0; 8193 * 4]).is_err());
    assert!(check_pixels("t", 1, 8193, &vec![0; 8193 * 4]).is_err());
}

#[test]
fn mip_levels_are_box_filtered_down_to_one_pixel() {
    let rgba: Vec<u8> = [[0u8, 0, 0, 255], [100, 50, 20, 255], [100, 50, 20, 255], [200, 200, 100, 255]].concat();
    let chain = mip_chain(2, 2, &rgba, 3);
    assert_eq!(chain.len(), 3);
    assert_eq!((chain[1].0, chain[1].1), (1, 1));
    assert_eq!(chain[1].2, [100, 75, 35, 255]);
    assert_eq!((chain[2].0, chain[2].1), (1, 1));
    assert_eq!(chain[2].2, chain[1].2);
}

#[test]
fn mip_levels_of_odd_sizes_clamp_at_the_edge() {
    let rgba = vec![80u8; 3 * 4];
    let chain = mip_chain(3, 1, &rgba, 2);
    assert_eq!((chain[1].0, chain[1].1), (1, 1));
    assert_eq!(chain[1].2, [80, 80, 80, 80]);
}

#[test]
fn opaque_pixels_make_a_bc1_texture_with_levels_down_to_four_pixels() {
    let t = texture_from_rgba("grass", 16, 8, &vec![255u8; 16 * 8 * 4]).unwrap();
    assert_eq!((t.format, t.levels, t.usage), (Format::BC1_UNORM, 2, 20));
    assert_eq!(t.data.len(), 4 * 2 * 8 + 2 * 8);
}

#[test]
fn transparent_pixels_make_a_bc3_texture() {
    let mut rgba = vec![255u8; 8 * 8 * 4];
    rgba[3] = 10;
    let t = texture_from_rgba("leaf_n", 8, 8, &rgba).unwrap();
    assert_eq!((t.format, t.levels, t.usage), (Format::BC3_UNORM, 2, 22));
    assert_eq!(t.data.len(), 4 * 16 + 16);
}

#[test]
fn sizes_that_are_not_multiples_of_four_stay_uncompressed() {
    let t = texture_from_rgba("odd", 6, 2, &[7u8; 6 * 2 * 4]).unwrap();
    assert_eq!((t.format, t.levels), (Format::B8G8R8A8_UNORM, 2));
    assert_eq!(t.data.len(), (6 * 2 + 3) * 4);
}

#[test]
fn uncompressed_textures_swap_to_bgra_and_keep_every_level() {
    let t = uncompressed_texture_from_rgba("t", 2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
    assert_eq!(t.levels, 1);
    assert_eq!(t.data, [3, 2, 1, 4, 7, 6, 5, 8]);
    assert!(message(uncompressed_texture_from_rgba("t", 2, 1, &[0; 4])).contains("2×1 with 4 bytes"));
}

fn decl_resource(edit: impl Fn(&mut Vec<u8>)) -> Resource {
    let mut system = vec![0u8; 400];
    for (slot, off, fmt) in [(0usize, 0u32, 6u8), (28, 12, 16)] {
        system[slot * 4..slot * 4 + 4].copy_from_slice(&off.to_le_bytes());
        system[52 * 4 + 52 + slot] = fmt;
    }
    edit(&mut system);
    Resource { version: 159, system, graphics: Vec::new() }
}

#[test]
fn a_declaration_lists_its_slots() {
    let res = decl_resource(|_| {});
    let layout = read_layout(&res, SYS, 20).unwrap();
    assert_eq!(layout.slots, [(0, 0, 6), (28, 12, 16)]);
}

#[test]
fn a_declaration_slot_that_cannot_be_written_is_named() {
    let res = decl_resource(|s| s[52 * 4 + 52 + 4] = 99);
    assert_eq!(message(read_layout(&res, SYS, 20)), "vertex slot 4 has format 99, which cannot be written");
}

#[test]
fn a_slot_outside_the_vertex_is_refused() {
    let res = decl_resource(|_| {});
    assert_eq!(message(read_layout(&res, SYS, 16)), "vertex slot 28 lies outside the vertex");
}

#[test]
fn vertices_need_float3_positions() {
    let res = decl_resource(|s| s[52 * 4 + 52] = 2);
    assert_eq!(message(read_layout(&res, SYS, 20)), "the template's vertices have no float3 positions");
    let res = decl_resource(|s| s[52 * 4 + 52] = 0);
    assert_eq!(message(read_layout(&res, SYS, 20)), "the template's vertices have no float3 positions");
}

#[test]
fn a_declaration_beyond_the_resource_is_an_error() {
    let res = decl_resource(|_| {});
    assert!(read_layout(&res, SYS + 300, 20).is_err());
}

#[test]
fn vertex_data_follows_the_layout_slots() {
    let layout = Layout { slots: vec![(0, 0, 6), (4, 12, 6), (24, 24, 28), (25, 28, 28), (28, 32, 16), (40, 40, 28)] };
    let mut m = triangle();
    m.uvs = vec![[0.25, 0.75], [0.0, 0.0], [1.0, 1.0]];
    m.colors = vec![[1.0, 0.0, 0.0, 1.0], [0.0; 4], [0.0; 4]];
    let data = vertex_data(&m, &layout, 44, &[]).unwrap();
    assert_eq!(data.len(), 3 * 44);
    let f = |v: usize, at: usize| f32::from_le_bytes(data[v * 44 + at..v * 44 + at + 4].try_into().unwrap());
    assert_eq!([f(1, 0), f(1, 4), f(1, 8)], [1.0, 0.0, 0.0]);
    assert_eq!([f(0, 12), f(0, 16), f(0, 20)], [0.0, 0.0, 1.0]);
    assert_eq!(data[24..28], [255, 0, 0, 255]);
    assert_eq!(data[28..32], [255; 4]);
    assert_eq!([f(0, 32), f(0, 36)], [0.25, 0.75]);
    assert_eq!(data[40..44], [0; 4]);
}

#[test]
fn vertex_data_uses_given_normals_and_white_when_colours_are_missing() {
    let layout = Layout { slots: vec![(4, 0, 6), (24, 12, 28), (28, 16, 16)] };
    let mut m = triangle();
    m.normals = vec![[0.0, 1.0, 0.0]; 3];
    let data = vertex_data(&m, &layout, 24, &[]).unwrap();
    assert_eq!(data[4..8], 1.0f32.to_le_bytes());
    assert_eq!(data[12..16], [255; 4]);
    assert_eq!(data[16..24], [0; 8]);
}

#[test]
fn skinned_layouts_need_blend_data() {
    let layout = Layout { slots: vec![(0, 0, 6), (16, 12, 28), (20, 16, 30)] };
    let m = triangle();
    assert_eq!(message(vertex_data(&m, &layout, 20, &[])), "the template's vertices carry bone weights (skinned)");
    let blend = vec![([0.5, 0.5, 0.0, 0.0], [1u8, 2, 0, 0]); 3];
    let data = vertex_data(&m, &layout, 20, &blend).unwrap();
    assert_eq!(data[12..16], [128, 128, 0, 0]);
    assert_eq!(data[16..20], [1, 2, 0, 0]);
}

#[test]
fn tangent_slots_are_filled_when_the_layout_has_them() {
    let layout = Layout { slots: vec![(0, 0, 6), (8, 12, 2)] };
    let mut m = triangle();
    m.uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
    let data = vertex_data(&m, &layout, 28, &[]).unwrap();
    assert_eq!(data[12..16], 1.0f32.to_le_bytes());
    assert_eq!(data[24..28], 1.0f32.to_le_bytes());
}

type Blends = (Vec<([f32; 4], [u8; 4])>, Option<Vec<u16>>);

fn bones_of(mesh: &NewMesh, table: &[u16]) -> Blends {
    blend_of(mesh, table).unwrap()
}

#[test]
fn a_mesh_on_one_bone_of_the_table_uses_the_templates_table() {
    let m = NewMesh { bones: vec![1, 3, 1], ..triangle() };
    let (blend, table) = bones_of(&m, &[3, 1]);
    assert_eq!(table, None);
    assert_eq!(blend[0], ([0.0, 0.0, 1.0, 0.0], [0, 0, 1, 0]));
    assert_eq!(blend[1], ([0.0, 0.0, 1.0, 0.0], [0, 0, 0, 0]));
}

#[test]
fn a_mesh_without_bones_uses_the_first_bone_of_the_table() {
    let (blend, table) = bones_of(&triangle(), &[5, 6]);
    assert_eq!(table, None);
    assert!(blend.iter().all(|b| *b == ([0.0, 0.0, 1.0, 0.0], [0, 0, 0, 0])));
    let (_, table) = bones_of(&triangle(), &[]);
    assert_eq!(table, Some(vec![0]), "an empty template table gives the mesh its own");
}

#[test]
fn a_bone_the_table_lacks_makes_a_table_of_its_own() {
    let m = NewMesh { bones: vec![7, 9, 7], ..triangle() };
    let (blend, table) = bones_of(&m, &[3, 1]);
    assert_eq!(table, Some(vec![7, 9]));
    assert_eq!(blend[1].1, [0, 0, 1, 0]);
}

#[test]
fn explicit_blends_count_every_bone_even_with_no_weight() {
    let b = Blend { bones: [1, 3, 1, 1], weights: [0.5, 0.5, 0.0, 0.0] };
    let m = NewMesh { blend: vec![b; 3], ..triangle() };
    let (blend, table) = bones_of(&m, &[3, 1]);
    assert_eq!(table, None);
    assert_eq!(blend[0], ([0.5, 0.5, 0.0, 0.0], [1, 0, 1, 1]));
    let outside = Blend { bones: [4, 3, 1, 1], weights: [0.5, 0.5, 0.0, 0.0] };
    let m = NewMesh { blend: vec![outside; 3], ..triangle() };
    assert_eq!(bones_of(&m, &[3, 1]).1, Some(vec![4, 3, 1]));
}

#[test]
fn more_than_255_bones_are_refused() {
    let blend: Vec<Blend> = (0..64u16)
        .map(|i| Blend { bones: [i * 4 + 10, i * 4 + 11, i * 4 + 12, i * 4 + 13], weights: [0.25; 4] })
        .collect();
    let m = NewMesh { positions: vec![[0.0; 3]; 64], blend, ..Default::default() };
    assert_eq!(message(blend_of(&m, &[0])), "a mesh moves with 256 bones; at most 255");
}
