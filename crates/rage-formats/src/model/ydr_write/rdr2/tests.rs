use super::*;
use crate::drawable::parse_ydr_rdr2;

fn put64(d: &mut [u8], at: usize, v: u64) {
    d[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// A drawable of RDR2's layout with one geometry of three vertices (a
/// triangle), one shader index (`shader`), and streams for position, normal,
/// tangent, colour and one set of texture coordinates.
fn template(shader: u16) -> Resource {
    let mut s = vec![0u8; 0x800];
    let base = SYS;
    let a = |off: usize| base + off as u64;
    put64(&mut s, 0x50, a(0x100)); // model list
    put64(&mut s, 0x100, a(0x110)); // models
    put_u16(&mut s, 0x108, 1);
    put_u16(&mut s, 0x10A, 1);
    put64(&mut s, 0x110, a(0x120)); // model
    put64(&mut s, 0x128, a(0x180)); // geometry pointers
    put_u16(&mut s, 0x130, 1);
    put_u16(&mut s, 0x132, 1);
    put64(&mut s, 0x138, a(0x1C0)); // boxes
    put64(&mut s, 0x140, a(0x200)); // shader indices
    put_u16(&mut s, 0x200, shader);
    put64(&mut s, 0x180, a(0x220)); // geometry
    put64(&mut s, 0x228, a(0x260)); // vertex buffer
    put64(&mut s, 0x230, a(0x2A0)); // index buffer
    // Vertex buffer: 3 vertices, stride 12 + 4 + 4 + 4 + 8 = 32.
    put_u32(&mut s[0x260..], 0x08, 3);
    put_u32(&mut s[0x260..], 0x0C, 32);
    put64(&mut s, 0x260 + 0x18, a(0x500));
    put64(&mut s, 0x260 + 0x30, a(0x2E0));
    put64(&mut s, 0x260 + 0x38, a(0x300));
    // Declaration.
    let slots = [
        (0usize, 12u8, FORMAT_FLOAT3),
        (4, 4, FORMAT_R10G10B10A2),
        (8, 4, FORMAT_R10G10B10A2),
        (24, 4, FORMAT_RGBA8),
        (28, 8, FORMAT_FLOAT2),
    ];
    let mut offset = 0u32;
    for (slot, size, format) in slots {
        put_u32(&mut s[0x300..], slot * 4, offset);
        s[0x300 + SIZES_AT + slot] = size;
        s[0x300 + FORMATS_AT + slot] = format;
        offset += u32::from(size) * 3;
    }
    // Index buffer: 3 indices.
    put_u32(&mut s[0x2A0..], 0x08, 3);
    put_u32(&mut s[0x2A0..], 0x0C, 2);
    put64(&mut s, 0x2A0 + 0x18, a(0x600));
    put64(&mut s, 0x2A0 + 0x30, a(0x2E0));
    s[0x500..0x500 + 36].copy_from_slice(&[0u8; 36]);
    for (i, v) in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].iter().enumerate() {
        put_f32(&mut s[0x500..], i * 4, *v);
    }
    for i in 0..3 {
        // Normals up, tangents along x, white colour, a first vertex of 0,0.
        s[0x500 + 36 + i * 4..0x500 + 40 + i * 4].copy_from_slice(&pack_1010102([0.0, 0.0, 1.0], 0));
        s[0x500 + 48 + i * 4..0x500 + 52 + i * 4].copy_from_slice(&pack_1010102([1.0, 0.0, 0.0], 0));
        s[0x500 + 60 + i * 4..0x500 + 64 + i * 4].copy_from_slice(&[255; 4]);
    }
    put_u16(&mut s[0x600..], 0, 0);
    put_u16(&mut s[0x600..], 2, 1);
    put_u16(&mut s[0x600..], 4, 2);
    Resource { version: VERSION_YDR_RDR2, system: s, graphics: vec![0; 0x100] }
}

fn quad(shader: u16) -> NewMesh {
    NewMesh {
        shader,
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 3.0, 0.0], [0.0, 3.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        colors: vec![[1.0, 0.5, 0.0, 1.0]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

#[test]
fn the_template_reads_as_a_drawable() {
    let d = parse_ydr_rdr2(&template(0)).unwrap();
    assert_eq!(d.meshes.len(), 1);
    assert_eq!(d.meshes[0].positions.len(), 3);
}

#[test]
fn a_written_mesh_reads_back() {
    let out = replace_meshes_rdr2(&template(0), &[quad(0)]).unwrap();
    let d = parse_ydr_rdr2(&out).unwrap();
    assert_eq!(d.meshes.len(), 1);
    let m = &d.meshes[0];
    assert_eq!(m.positions, quad(0).positions);
    assert_eq!(m.indices, vec![0, 1, 2, 0, 2, 3]);
    assert_eq!(m.shader, 0);
    for (got, want) in m.uvs.iter().zip(&quad(0).uvs) {
        assert_eq!(got, want);
    }
    for n in &m.normals {
        assert!((n[2] - 1.0).abs() < 0.01 && n[0].abs() < 0.01, "normal {n:?}");
    }
    for c in &m.colors {
        assert!((c[0] - 1.0).abs() < 0.01 && (c[1] - 0.5).abs() < 0.01 && c[2] < 0.01, "colour {c:?}");
    }
    assert_eq!((d.bounds_min, d.bounds_max), ([0.0, 0.0, 0.0], [2.0, 3.0, 0.0]));
}

#[test]
fn the_declaration_follows_the_vertex_count() {
    let out = replace_meshes_rdr2(&template(0), &[quad(0)]).unwrap();
    let list = out.u64(SYS + 0x50).unwrap();
    let model = out.u64(out.u64(list).unwrap()).unwrap();
    let geometry = out.u64(out.u64(model + 0x08).unwrap()).unwrap();
    let vb = out.u64(geometry + 0x08).unwrap();
    assert_eq!((out.u32(vb + 0x08).unwrap(), out.u32(vb + 0x0C).unwrap()), (4, 32));
    let decl = out.u64(vb + 0x38).unwrap();
    // Streams one after another: position 12 × 4, then the normals, and so on.
    let offsets: Vec<u32> = [0, 4, 8, 24, 28].iter().map(|s| out.u32(decl + s * 4).unwrap()).collect();
    assert_eq!(offsets, vec![0, 48, 64, 80, 96]);
    assert_eq!(out.u64(decl + SUMMARY_AT as u64).unwrap(), (4 * 4) << 8 | (32 / 4) << 4 | 1);
}

#[test]
fn the_old_data_stays_and_the_root_points_at_the_new_model() {
    let t = template(0);
    let out = replace_meshes_rdr2(&t, &[quad(0)]).unwrap();
    assert_eq!(&out.system[0x90..0x300], &t.system[0x90..0x300]);
    assert_eq!(&out.system[0x500..0x700], &t.system[0x500..0x700]);
    assert!(out.system.len() > t.system.len());
    assert_eq!(out.system.len() % 16, 0);
    assert_eq!(out.graphics, t.graphics);
    assert!(out.u64(SYS + 0x50).unwrap() >= SYS + t.system.len() as u64);
    assert_eq!(out.u64(SYS + 0x58).unwrap(), 0);
}

#[test]
fn several_meshes_get_their_own_geometry_and_boxes() {
    let mut second = quad(0);
    second.positions.iter_mut().for_each(|p| p[0] += 10.0);
    let out = replace_meshes_rdr2(&template(0), &[quad(0), second]).unwrap();
    let d = parse_ydr_rdr2(&out).unwrap();
    assert_eq!(d.meshes.len(), 2);
    assert_eq!(d.meshes[1].positions[0], [10.0, 0.0, 0.0]);
    let list = out.u64(SYS + 0x50).unwrap();
    let model = out.u64(out.u64(list).unwrap()).unwrap();
    assert_eq!(out.u16(model + 0x10).unwrap(), 2);
    // One box around both, then one per geometry (max x of the first one is 2, of the all-box 12).
    let boxes = model_boxes(&out, model);
    assert_eq!(boxes[0].1[0], 12.0);
    assert_eq!(boxes[1].1[0], 2.0);
    assert_eq!(boxes[2].1[0], 12.0);
}

fn model_boxes(res: &Resource, model: u64) -> Vec<([f32; 3], [f32; 3])> {
    let at = res.u64(model + 0x18).unwrap();
    (0..3)
        .map(|i| {
            let f = |o: u64| f32::from_bits(res.u32(at + i * 32 + o).unwrap());
            ([f(0), f(4), f(8)], [f(16), f(20), f(24)])
        })
        .collect()
}

#[test]
fn a_shader_the_template_does_not_use_is_refused() {
    let err = replace_meshes_rdr2(&template(0), &[quad(3)]).err().expect("refused").to_string();
    assert!(err.contains("shader 3") && err.contains("[0]"), "{err}");
}

#[test]
fn a_mesh_is_checked() {
    let t = template(0);
    let mut m = quad(0);
    m.indices.push(7);
    assert!(replace_meshes_rdr2(&t, &[m]).is_err());
    let mut m = quad(0);
    m.uvs.pop();
    assert!(replace_meshes_rdr2(&t, &[m]).is_err());
    assert!(replace_meshes_rdr2(&t, &[]).is_err());
    let mut m = quad(0);
    m.positions = vec![[0.0; 3]; 70_000];
    m.normals.clear();
    m.uvs.clear();
    m.colors.clear();
    assert!(replace_meshes_rdr2(&t, &[m]).is_err());
}

#[test]
fn only_rdr2_drawables_are_templates() {
    let mut t = template(0);
    t.version = 159;
    assert!(replace_meshes_rdr2(&t, &[quad(0)]).is_err());
    assert_eq!(usable_shaders_rdr2(&template(2)).unwrap(), vec![2]);
}

#[test]
fn tangents_carry_the_handedness_in_the_top_bits() {
    let right = pack_tangent([1.0, 0.0, 0.0, 1.0]);
    let left = pack_tangent([1.0, 0.0, 0.0, -1.0]);
    assert_eq!(u32::from_le_bytes(right) >> 30, 0);
    assert_eq!(u32::from_le_bytes(left) >> 30, 3);
}

#[test]
fn page_counts_follow_the_segment_sizes() {
    let counts: Vec<u8> = [0, 1, 0x10000, 0x10010, 0x20000, 0x20200, 0xA0000, 0xC81B0].map(page_count).to_vec();
    assert_eq!(counts, [0, 1, 1, 2, 1, 2, 1, 2]);
    // The barrel: its own segment, and what it becomes with 16 and 10,000 vertices.
    assert_eq!([131_072, 133_072, 969_424].map(page_count), [1, 2, 2]);
}

#[test]
fn a_template_with_several_bones_is_skinned() {
    let mut t = template(0);
    assert!(!is_skinned_rdr2(&t).unwrap());
    t.system[0x300 + SIZES_AT + SLOT_INDICES] = 4;
    t.system[0x300 + FORMATS_AT + SLOT_INDICES] = FORMAT_RGBA8_UINT;
    put_u32(&mut t.system[0x300..], SLOT_INDICES * 4, 0x180);
    // Every vertex bound to the same bone: nothing to warn about.
    assert!(!is_skinned_rdr2(&t).unwrap());
    t.system[0x500 + 0x180 + 4] = 1;
    assert!(is_skinned_rdr2(&t).unwrap());
}

#[test]
fn the_pages_info_gets_the_new_page_counts() {
    let mut t = template(0);
    put64(&mut t.system, 0x08, SYS + 0x700);
    t.system[0x708] = 1;
    t.system[0x709] = 1;
    t.graphics = vec![0; 0x20200];
    let out = replace_meshes_rdr2(&t, &[quad(0)]).unwrap();
    assert_eq!(out.system[0x708], page_count(out.system.len()));
    assert_eq!(out.system[0x709], 2);
    // Without a pages info nothing is written.
    let none = replace_meshes_rdr2(&template(0), &[quad(0)]).unwrap();
    assert_eq!(none.u64(SYS + 0x08).unwrap(), 0);
}

/// The vertex count of the first model of the level `k` of `res`.
fn level_vertices(res: &Resource, k: u64) -> Option<u32> {
    let list = res.u64(SYS + 0x50 + k * 8).unwrap();
    if list == 0 {
        return None;
    }
    let model = res.u64(res.u64(list).unwrap()).unwrap();
    let geometry = res.u64(res.u64(model + 0x08).unwrap()).unwrap();
    Some(res.u32(res.u64(geometry + 0x08).unwrap() + 0x08).unwrap())
}

#[test]
fn several_detail_levels_get_their_own_model_lists() {
    let mut low = quad(0);
    low.indices = vec![0, 1, 2];
    low.positions.truncate(3);
    low.uvs.truncate(3);
    low.normals.truncate(3);
    low.colors.truncate(3);
    let (high, mid) = (quad(0), quad(0));
    let mut t = template(0);
    put_u32(&mut t.system, 0x80, 0xFF01);
    let out = replace_lods_rdr2(&t, &[&[high], &[mid], &[low]]).unwrap();
    assert_eq!(level_vertices(&out, 0), Some(4));
    assert_eq!(level_vertices(&out, 1), Some(4));
    assert_eq!(level_vertices(&out, 2), Some(3));
    assert_eq!(level_vertices(&out, 3), None);
    let distance = |k: u64| f32::from_bits(out.u32(SYS + 0x70 + k * 4).unwrap());
    assert_eq!([distance(0), distance(1), distance(2), distance(3)], [50.0, 100.0, NO_LOD_DISTANCE, NO_LOD_DISTANCE]);
    let masks: Vec<u32> = (0..4).map(|k| out.u32(SYS + 0x80 + k * 4).unwrap()).collect();
    assert_eq!(masks, [0xFF01, 0xFF01, 0xFF01, 0]);
    // The drawable reads back as its first level.
    assert_eq!(parse_ydr_rdr2(&out).unwrap().meshes[0].positions.len(), 4);
}

#[test]
fn detail_levels_are_checked() {
    let t = template(0);
    let none: &[NewMesh] = &[];
    assert!(replace_lods_rdr2(&t, &[]).is_err());
    let five = [quad(0), quad(0), quad(0), quad(0), quad(0)];
    let lods: Vec<&[NewMesh]> = five.iter().map(std::slice::from_ref).collect();
    assert!(replace_lods_rdr2(&t, &lods).is_err());
    let Err(err) = replace_lods_rdr2(&t, &[&[quad(0)], none]) else { panic!("an empty level is refused") };
    let err = err.to_string();
    assert!(err.contains("detail level 1"), "{err}");
}

/// The template with a second stream pair for blend weights (slot 16) and
/// indices (slot 20), the vertices tied to bones 1, 2 and 3.
fn skinned_template() -> Resource {
    let mut t = template(0);
    let s = &mut t.system;
    for (slot, format) in [(SLOT_WEIGHTS, FORMAT_RGBA8), (SLOT_INDICES, FORMAT_RGBA8_UINT)] {
        s[0x300 + SIZES_AT + slot] = 4;
        s[0x300 + FORMATS_AT + slot] = format;
    }
    // Streams after the texture coordinates (offset 60 + 12 + ... = 96 + 24): weights, then indices.
    put_u32(&mut s[0x300..], SLOT_WEIGHTS * 4, 120);
    put_u32(&mut s[0x300..], SLOT_INDICES * 4, 132);
    put_u32(&mut s[0x260..], 0x0C, 40);
    for i in 0..3 {
        s[0x500 + 120 + i * 4..0x500 + 124 + i * 4].copy_from_slice(&[255, 0, 0, 0]);
        s[0x500 + 132 + i * 4..0x500 + 136 + i * 4].copy_from_slice(&[i as u8 + 1, 0, 0, 0]);
    }
    t
}

fn stream(res: &Resource, slot: usize, n: usize) -> Vec<[u8; 4]> {
    let list = res.u64(SYS + 0x50).unwrap();
    let model = res.u64(res.u64(list).unwrap()).unwrap();
    let vb = res.u64(res.u64(res.u64(model + 8).unwrap()).unwrap() + 8).unwrap();
    let data = res.u64(vb + 0x18).unwrap();
    let at = res.u64(vb + 0x38).unwrap();
    let offset = u64::from(res.u32(at + slot as u64 * 4).unwrap());
    (0..n).map(|i| res.bytes(data + offset + i as u64 * 4, 4).unwrap().try_into().unwrap()).collect()
}

#[test]
fn new_vertices_of_a_skinned_template_take_the_bones_of_their_nearest_template_vertex() {
    let t = skinned_template();
    let mut mesh = quad(0);
    // The template's triangle is (0,0,0), (1,0,0), (0,1,0): put the quad's corners next to them.
    mesh.positions = vec![[0.1, 0.0, 0.0], [0.9, 0.0, 0.0], [0.0, 0.9, 0.0], [0.0, 0.8, 0.1]];
    let out = replace_meshes_rdr2(&t, &[mesh]).unwrap();
    let bones: Vec<u8> = stream(&out, SLOT_INDICES, 4).iter().map(|b| b[0]).collect();
    assert_eq!(bones, [1, 2, 3, 3]);
    assert!(stream(&out, SLOT_WEIGHTS, 4).iter().all(|w| *w == [255, 0, 0, 0]));
}

#[test]
fn a_meshs_own_blends_are_written() {
    let t = skinned_template();
    let mut mesh = quad(0);
    mesh.blend = vec![crate::model::ydr_write::Blend { bones: [5, 6, 0, 0], weights: [0.25, 0.75, 0.0, 0.0] }; 4];
    let out = replace_meshes_rdr2(&t, &[mesh]).unwrap();
    assert_eq!(stream(&out, SLOT_INDICES, 4)[2], [5, 6, 0, 0]);
    let w = stream(&out, SLOT_WEIGHTS, 4)[1];
    assert_eq!(w.iter().map(|&b| u32::from(b)).sum::<u32>(), 255);
    assert!(w[1] > w[0] && w[2] == 0);
}

#[test]
fn weights_add_up_to_255() {
    assert_eq!(pack_weights([0.0; 4]), [255, 0, 0, 0]);
    for w in [[1.0, 1.0, 1.0, 0.0], [0.3, 0.3, 0.4, 0.0], [0.1, 0.2, 0.3, 0.4]] {
        assert_eq!(pack_weights(w).iter().map(|&b| u32::from(b)).sum::<u32>(), 255, "{w:?}");
    }
}

#[test]
fn the_nearest_point_is_found_through_the_grid() {
    let candidates: Vec<[f32; 3]> =
        (0..200).map(|i| [(i % 7) as f32, (i / 7 % 5) as f32 * 2.0, (i / 35) as f32]).collect();
    let points = [[0.2, 0.1, 0.0], [6.0, 8.0, 5.0], [3.4, 3.9, 2.2], [-4.0, 20.0, 9.0]];
    let got = nearest_points(&candidates, &points);
    for (p, g) in points.iter().zip(got) {
        let d = |c: &[f32; 3]| dot(sub(*c, *p), sub(*c, *p));
        let best = candidates.iter().map(d).fold(f32::MAX, f32::min);
        assert_eq!(d(&candidates[g]), best);
    }
}
