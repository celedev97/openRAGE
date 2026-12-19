use super::support::{
    ENHANCED_SLOTS, Mem, SYS, Sga, drawable_at, enhanced_geometry, enhanced_vertices, gen9_decl, legacy_decl, model,
    sga_geometry,
};
use super::*;

fn legacy_geometry(m: &mut Mem, count: u32, stride: u16, vdata: &[u8], decl: u64, indices: &[u16]) -> u64 {
    let vb = m.alloc(0x40);
    m.u16(vb + 0x08, stride);
    let data = m.bytes(vdata);
    m.ptr(vb + 0x10, data);
    m.u32(vb + 0x18, count);
    m.ptr(vb + 0x30, decl);
    let ib = m.alloc(0x20);
    m.u32(ib + 8, indices.len() as u32);
    let idata = m.bytes(&indices.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<u8>>());
    m.ptr(ib + 0x10, idata);
    let g = m.alloc(0x80);
    m.ptr(g + 0x18, vb);
    m.ptr(g + 0x38, ib);
    g
}

fn enhanced_drawable(indices: &[u32]) -> Resource {
    let mut m = Mem::new();
    let g = enhanced_geometry(&mut m, indices);
    let md = model(&mut m, &[g], Some(&[3]), 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    m.res(VERSION_YDR_ENHANCED)
}

#[test]
fn an_enhanced_drawable_gives_its_vertices_and_indices() {
    let res = enhanced_drawable(&[0, 1, 2]);
    let d = parse_ydr(&res).unwrap();
    assert_eq!(d.meshes.len(), 1);
    let mesh = &d.meshes[0];
    assert_eq!(mesh.positions, [[0.0, 1.0, 2.0], [1.0, 2.0, 3.0], [2.0, 3.0, 4.0]]);
    assert_eq!(mesh.normals, [[1.0, 0.0, 0.0]; 3]);
    assert_eq!(mesh.colors, [[1.0, 0.0, 0.0, 1.0]; 3]);
    assert_eq!(mesh.uvs, [[1.0, 2.0]; 3]);
    assert_eq!(mesh.uvs1, [[0.5, 0.25]; 3]);
    assert_eq!(mesh.indices, [0, 1, 2]);
    assert_eq!(mesh.shader, 3, "from the model's shader mapping");
    assert!(mesh.bone_indices.is_empty() && mesh.bone_weights.is_empty());
    assert_eq!((d.triangle_count(), d.vertex_count()), (1, 3));
    assert!(d.skeleton.is_none() && d.textures.is_none() && d.shaders.is_empty());
}

#[test]
fn the_bounds_of_a_drawable_are_read() {
    let mut m = Mem::new();
    m.f32s(SYS + 0x30, &[-1.0, -2.0, -3.0]);
    m.f32s(SYS + 0x40, &[4.0, 5.0, 6.0]);
    let d = parse_ydr(&m.res(VERSION_YDR_ENHANCED)).unwrap();
    assert_eq!((d.bounds_min, d.bounds_max), ([-1.0, -2.0, -3.0], [4.0, 5.0, 6.0]));
    assert!(d.meshes.is_empty());
}

#[test]
fn a_model_without_a_shader_mapping_uses_shader_zero() {
    let mut m = Mem::new();
    let g = enhanced_geometry(&mut m, &[0, 1, 2]);
    let md = model(&mut m, &[g, g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    let d = parse_ydr(&m.res(VERSION_YDR_ENHANCED)).unwrap();
    assert_eq!(d.meshes.iter().map(|m| m.shader).collect::<Vec<_>>(), [0, 0]);
}

#[test]
fn indices_of_four_bytes_are_read() {
    let mut m = Mem::new();
    let decl = gen9_decl(&mut m, &ENHANCED_SLOTS);
    let g = sga_geometry(
        &mut m,
        &Sga { vdata: &enhanced_vertices(), decl, indices: &[2, 1, 0], index_size: 4, ..Sga::default() },
    );
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    let d = parse_ydr(&m.res(VERSION_YDR_ENHANCED)).unwrap();
    assert_eq!(d.meshes[0].indices, [2, 1, 0]);
}

#[test]
fn leftover_indices_that_make_no_triangle_are_dropped() {
    let d = parse_ydr(&enhanced_drawable(&[0, 1, 2, 2, 1])).unwrap();
    assert_eq!(d.meshes[0].indices, [0, 1, 2]);
}

#[test]
fn an_index_beyond_the_vertices_is_an_error() {
    let err = parse_ydr(&enhanced_drawable(&[0, 1, 3])).unwrap_err();
    assert_eq!(err.to_string(), "index outside the vertex buffer");
}

#[test]
fn an_implausible_vertex_buffer_is_an_error() {
    let mut m = Mem::new();
    let decl = gen9_decl(&mut m, &ENHANCED_SLOTS);
    let g = sga_geometry(
        &mut m,
        &Sga { stride: 0, vdata: &enhanced_vertices(), decl, indices: &[0, 1, 2], ..Sga::default() },
    );
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    assert_eq!(parse_ydr(&m.res(159)).unwrap_err().to_string(), "implausible vertex buffer");
    let mut m = Mem::new();
    let decl = gen9_decl(&mut m, &ENHANCED_SLOTS);
    let g = sga_geometry(
        &mut m,
        &Sga { count: (1 << 22) + 1, vdata: &enhanced_vertices(), decl, indices: &[0, 1, 2], ..Sga::default() },
    );
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    assert_eq!(parse_ydr(&m.res(159)).unwrap_err().to_string(), "implausible vertex buffer");
}

#[test]
fn vertices_without_a_position_are_an_error() {
    let mut m = Mem::new();
    let decl = gen9_decl(&mut m, &[(4, 12, 24)]);
    let g = sga_geometry(&mut m, &Sga { vdata: &enhanced_vertices(), decl, indices: &[0, 1, 2], ..Sga::default() });
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    assert_eq!(parse_ydr(&m.res(159)).unwrap_err().to_string(), "vertices without positions");
}

#[test]
fn a_position_that_does_not_fit_in_the_stride_is_an_error() {
    let mut m = Mem::new();
    let decl = gen9_decl(&mut m, &[(0, 0, 6)]);
    let g = sga_geometry(
        &mut m,
        &Sga { stride: 8, vdata: &enhanced_vertices(), decl, indices: &[0, 1, 2], ..Sga::default() },
    );
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    assert_eq!(parse_ydr(&m.res(159)).unwrap_err().to_string(), "position outside vertex");
}

#[test]
fn attributes_that_do_not_fit_in_the_stride_are_left_out() {
    let mut m = Mem::new();
    let decl = gen9_decl(&mut m, &[(0, 0, 6), (28, 30, 34)]);
    let g = sga_geometry(&mut m, &Sga { vdata: &enhanced_vertices(), decl, indices: &[0, 1, 2], ..Sga::default() });
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    let d = parse_ydr(&m.res(159)).unwrap();
    assert_eq!(d.meshes[0].positions.len(), 3);
    assert!(d.meshes[0].uvs.is_empty());
}

#[test]
fn vertex_data_beyond_the_resource_is_an_error() {
    let mut m = Mem::new();
    let decl = gen9_decl(&mut m, &ENHANCED_SLOTS);
    let g = sga_geometry(
        &mut m,
        &Sga { count: 1000, vdata: &enhanced_vertices(), decl, indices: &[0, 1, 2], ..Sga::default() },
    );
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    assert!(matches!(parse_ydr(&m.res(159)), Err(ResourceError::OutOfBounds { .. })));
}

#[test]
fn the_first_detail_level_with_meshes_is_read() {
    let mut m = Mem::new();
    let g = enhanced_geometry(&mut m, &[0, 1, 2]);
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[]);
    drawable_at(&mut m, Some(SYS), 1, &[0, md]);
    drawable_at(&mut m, Some(SYS), 2, &[md, md]);
    let d = parse_ydr(&m.res(159)).unwrap();
    assert_eq!(d.meshes.len(), 1, "lod 0 is empty, lod 1 wins, a null model is skipped");
}

#[test]
fn unsupported_resource_versions_are_refused() {
    let m = Mem::new();
    assert_eq!(parse_ydr(&m.res(5)).unwrap_err().to_string(), "unsupported drawable resource version 5");
    let m = Mem::new();
    assert!(parse_yft(&m.res(7)).is_err());
    let m = Mem::new();
    assert!(parse_ydd(&m.res(7)).is_err());
}

#[test]
fn the_old_enhanced_version_is_read_like_enhanced() {
    let mut res = enhanced_drawable(&[0, 1, 2]);
    res.version = VERSION_YDR_ENHANCED_OLD;
    assert_eq!(parse_ydr(&res).unwrap().meshes.len(), 1);
}

fn legacy_skinned(table: Option<(&[u16], u16)>) -> Resource {
    let mut m = Mem::new();
    let types = 6u64 | 9 << 4 | 8 << 8;
    let decl = legacy_decl(&mut m, 0b111, types);
    let mut data = Vec::new();
    for (i, indices) in [[0u8, 1, 2, 3], [2, 2, 2, 2]].iter().enumerate() {
        for x in [i as f32, 0.0, 0.0] {
            data.extend(x.to_le_bytes());
        }
        data.extend([255, 0, 0, 0]);
        data.extend(*indices);
    }
    let g = legacy_geometry(&mut m, 2, 20, &data, decl, &[0, 1, 0]);
    if let Some((ids, count)) = table {
        let at = m.bytes(&ids.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        m.ptr(g + 0x68, at);
        m.u16(g + 0x72, count);
    }
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    m.res(VERSION_YDR_LEGACY)
}

#[test]
fn legacy_blend_indices_go_through_the_bone_table() {
    let d = parse_ydr(&legacy_skinned(Some((&[10, 11, 12], 3)))).unwrap();
    let mesh = &d.meshes[0];
    assert_eq!(mesh.positions, [[0.0; 3], [1.0, 0.0, 0.0]]);
    assert_eq!(mesh.bone_indices, [[10, 11, 12, 0], [12, 12, 12, 12]], "an index beyond the table gives 0");
    assert_eq!(mesh.bone_weights, [[1.0, 0.0, 0.0, 0.0]; 2]);
    assert_eq!(mesh.indices, [0, 1, 0]);
}

#[test]
fn legacy_blend_indices_stay_without_a_bone_table() {
    let d = parse_ydr(&legacy_skinned(None)).unwrap();
    assert_eq!(d.meshes[0].bone_indices, [[0, 1, 2, 3], [2, 2, 2, 2]]);
    let d = parse_ydr(&legacy_skinned(Some((&[10, 11, 12], 0)))).unwrap();
    assert_eq!(d.meshes[0].bone_indices[0], [0, 1, 2, 3], "a table of no entries");
    let d = parse_ydr(&legacy_skinned(Some((&[10, 11, 12], 2000)))).unwrap();
    assert_eq!(d.meshes[0].bone_indices[0], [0, 1, 2, 3], "a table too large to be real");
}

#[test]
fn a_legacy_drawable_gives_its_attributes() {
    let mut m = Mem::new();
    let types = 6u64 | 6 << 12 | 9 << 16 | 1 << 24 | 5 << 28;
    let decl = legacy_decl(&mut m, 0b1111_1001, types);
    let mut data = Vec::new();
    for i in 0..3 {
        for x in [i as f32, 1.0, 2.0, 0.0, 0.0, 1.0] {
            data.extend(x.to_le_bytes());
        }
        data.extend([0, 255, 0, 255]);
        data.extend([0x00, 0x3C, 0x00, 0x40]);
        data.extend(0.5f32.to_le_bytes());
        data.extend(0.75f32.to_le_bytes());
    }
    let g = legacy_geometry(&mut m, 3, 40, &data, decl, &[0, 1, 2]);
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    let d = parse_ydr(&m.res(VERSION_YDR_LEGACY)).unwrap();
    let mesh = &d.meshes[0];
    assert_eq!(mesh.positions[2], [2.0, 1.0, 2.0]);
    assert_eq!(mesh.normals, [[0.0, 0.0, 1.0]; 3]);
    assert_eq!(mesh.colors, [[0.0, 1.0, 0.0, 1.0]; 3]);
    assert_eq!(mesh.uvs, [[1.0, 2.0]; 3]);
    assert_eq!(mesh.uvs1, [[0.5, 0.75]; 3]);
}

#[test]
fn a_legacy_buffer_without_locked_data_uses_its_second_pointer() {
    let mut m = Mem::new();
    let decl = legacy_decl(&mut m, 1, 6);
    let vdata: Vec<u8> = [1.0f32, 2.0, 3.0].iter().flat_map(|f| f.to_le_bytes()).collect();
    let g = legacy_geometry(&mut m, 1, 12, &vdata, decl, &[0, 0, 0]);
    let md = model(&mut m, &[g], None, 0x28, 0);
    drawable_at(&mut m, Some(SYS), 0, &[md]);
    let mut res = m.res(VERSION_YDR_LEGACY);
    let vb = (res.u64(g + 0x18).unwrap() - SYS) as usize;
    res.system.copy_within(vb + 0x10..vb + 0x18, vb + 0x20);
    res.system[vb + 0x10..vb + 0x18].fill(0);
    let d = parse_ydr(&res).unwrap();
    assert_eq!(d.meshes[0].positions, [[1.0, 2.0, 3.0]]);
}
