use super::super::*;

fn mesh(vertices: usize) -> NewMesh {
    NewMesh {
        shader: 3,
        positions: (0..vertices).map(|i| [i as f32, 0.0, 0.0]).collect(),
        normals: (0..vertices).map(|i| [0.0, i as f32, 0.0]).collect(),
        uvs: (0..vertices).map(|i| [0.0, 0.0 + i as f32]).collect(),
        colors: vec![[1.0; 4]; vertices],
        indices: (0..vertices as u32 / 3 * 3).collect(),
        bones: (0..vertices).map(|i| i as u16).collect(),
        blend: vec![Blend::default(); vertices],
        ..Default::default()
    }
}

#[test]
fn a_mesh_within_the_limit_stays_whole() {
    let pieces = split(mesh(MAX_VERTICES / 3 * 3));
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces[0].positions.len(), MAX_VERTICES / 3 * 3);
}

#[test]
fn a_bigger_mesh_is_cut_into_pieces_that_keep_every_attribute_in_step() {
    let big = mesh(70_002);
    let pieces = split(big);
    assert_eq!(pieces.iter().map(|p| p.positions.len()).collect::<Vec<_>>(), [65_535, 4_467]);
    for p in &pieces {
        assert_eq!(p.shader, 3);
        let n = p.positions.len();
        assert_eq!((p.normals.len(), p.uvs.len(), p.colors.len(), p.bones.len(), p.blend.len()), (n, n, n, n, n));
        assert!(p.indices.iter().all(|&i| (i as usize) < n));
    }
    let second = &pieces[1];
    assert_eq!(second.positions[0], [65_535.0, 0.0, 0.0]);
    assert_eq!(second.normals[0], [0.0, 65_535.0, 0.0]);
    assert_eq!(second.uvs[1], [0.0, 65_536.0]);
    assert_eq!(second.bones[2], 1, "vertex 65 537 as a 16-bit bone");
    assert_eq!(pieces.iter().map(|p| p.indices.len()).sum::<usize>(), 70_002);
}

#[test]
fn vertices_shared_by_triangles_are_not_duplicated_inside_a_piece() {
    let n = MAX_VERTICES + 10;
    let mut m = mesh(n);
    // Every triangle reuses vertex 0 and two neighbours.
    m.indices = (1..n as u32 - 1).flat_map(|i| [0, i, i + 1]).collect();
    let pieces = split(m);
    assert!(pieces.len() >= 2);
    assert!(pieces.iter().all(|p| p.positions.len() <= MAX_VERTICES));
    assert!(pieces.iter().all(|p| p.positions[0][0] == 0.0), "each piece starts with the shared vertex 0");
    assert_eq!(pieces.iter().map(|p| p.indices.len() / 3).sum::<usize>(), n - 2);
}

#[test]
fn a_mesh_that_is_too_big_but_has_no_triangles_gives_no_pieces() {
    let mut m = mesh(MAX_VERTICES + 3);
    m.indices.clear();
    assert!(split(m).is_empty());
}

#[test]
fn unused_attributes_stay_empty() {
    let mut m = mesh(MAX_VERTICES + 3);
    (m.normals, m.uvs, m.colors, m.bones, m.blend) = Default::default();
    let pieces = split(m);
    assert!(
        pieces.iter().all(|p| p.normals.is_empty() && p.uvs.is_empty() && p.colors.is_empty() && p.bones.is_empty())
    );
}

#[test]
fn dropping_a_part_keeps_the_other_triangles_renumbered() {
    let m = ObjMesh {
        material: "m".into(),
        positions: vec![[0.0; 3], [1.0; 3], [2.0; 3], [3.0; 3], [4.0; 3], [5.0; 3]],
        normals: vec![[0.0, 0.0, 1.0]; 6],
        uvs: vec![[0.5, 0.5]; 6],
        indices: vec![0, 1, 2, 3, 4, 5],
        part_names: vec!["a".into(), "b".into()],
        parts: vec![0, 0, 0, 1, 1, 1],
    };
    let kept = without_triangles(m.clone(), |part| part == 0);
    assert_eq!(kept.indices, [0, 1, 2]);
    assert_eq!(kept.positions, [[3.0; 3], [4.0; 3], [5.0; 3]]);
    assert_eq!(kept.parts, [1, 1, 1]);
    assert_eq!((kept.normals.len(), kept.uvs.len()), (3, 3));
    assert_eq!(kept.part_names, ["a", "b"]);
    assert!(without_triangles(m, |_| true).indices.is_empty());
}
