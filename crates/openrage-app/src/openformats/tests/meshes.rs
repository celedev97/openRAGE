use super::super::*;
use super::support::*;

/// Shaders 0 to 9, all fixed or all skinned, with every component.
fn layouts(skinned: bool) -> Vec<(u16, bool, Vec<usize>)> {
    (0..10).map(|s| (s, skinned, (0..36).collect())).collect()
}

fn ctx<'a>(
    layouts: &'a [(u16, bool, Vec<usize>)],
    world: &'a [math::Mat4],
    map: &'a [u16],
    bones: &'a dyn Fn(usize) -> Option<usize>,
) -> MeshCtx<'a> {
    MeshCtx { layouts, world, shader_map: map, bone_map: bones, skinned_bones: world.len() as u8 }
}

fn translated(x: f32) -> math::Mat4 {
    let mut m = math::IDENTITY;
    m[12] = x;
    m
}

#[test]
fn a_geometry_becomes_a_mesh_on_the_templates_shader() {
    let extra = vec![
        (component::NORMAL, vec![[0.0, 0.0, 1.0, 0.0]; 3]),
        (component::COLOUR0, vec![[255.0, 0.0, 51.0, 255.0]; 3]),
        (component::TEXCOORD0, vec![[0.25, 0.75, 0.0, 0.0]; 3]),
    ];
    let g = geometry(2, &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], extra);
    let bones = |i| Some(i);
    let mesh = geometry_mesh(&ctx(&layouts(false), &[], &[5, 6, 7], &bones), &g, false, 0, None).unwrap();
    assert_eq!(mesh.shader, 7);
    assert_eq!(mesh.positions, [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    assert_eq!(mesh.normals, [[0.0, 0.0, 1.0]; 3]);
    assert_eq!(mesh.uvs, [[0.25, 0.75]; 3]);
    assert_eq!(mesh.colors, [[1.0, 0.0, 51.0 / 255.0, 1.0]; 3]);
    assert_eq!(mesh.indices, [0, 1, 2]);
    assert!(mesh.bones.is_empty() && mesh.blend.is_empty());
}

#[test]
fn a_geometry_with_only_positions_gets_no_other_attributes() {
    let bones = |i| Some(i);
    let mesh = geometry_mesh(&ctx(&layouts(false), &[], &[0], &bones), &triangle(0), false, 0, None).unwrap();
    assert!(mesh.normals.is_empty() && mesh.uvs.is_empty() && mesh.colors.is_empty());
}

#[test]
fn a_geometry_of_a_shader_the_files_lack_is_an_error() {
    let bones = |i| Some(i);
    let err = geometry_mesh(&ctx(&layouts(false), &[], &[0], &bones), &triangle(3), false, 0, None).unwrap_err();
    assert_eq!(err.to_string(), "a geometry uses shader 3, which the files do not have");
}

#[test]
fn moving_a_mesh_turns_its_directions_but_does_not_shift_them() {
    let mut g = triangle(0);
    g.attributes.push((component::NORMAL, vec![[1.0, 0.0, 0.0, 0.0]; 3]));
    let bones = |i| Some(i);
    let mesh = geometry_mesh(&ctx(&layouts(true), &[], &[0], &bones), &g, true, 1, Some(&translated(10.0))).unwrap();
    assert_eq!(mesh.positions[1], [11.0, 0.0, 0.0]);
    assert_eq!(mesh.normals[0], [1.0, 0.0, 0.0]);
    assert_eq!(mesh.components, [(ydr_write::vertex_slot(component::NORMAL), vec![[1.0, 0.0, 0.0, 0.0]; 3])]);
}

#[test]
fn skinned_meshes_move_with_the_bone_of_their_strongest_weight() {
    let idx = vec![[1.0, 2.0, 0.0, 0.0], [1.0, 2.0, 0.0, 0.0]];
    let weights = vec![[0.25, 0.75, 0.0, 0.0], [0.6, 0.4, 0.0, 0.0]];
    let g = geometry(
        0,
        &[[0.0; 3], [1.0, 0.0, 0.0]],
        vec![(component::BLEND_INDICES, idx), (component::BLEND_WEIGHTS, weights)],
    );
    let to_game = |i: usize| Some(i + 10);
    let mut mesh = NewMesh { positions: vec![[0.0; 3]; 2], ..NewMesh::default() };
    skin_mesh(&to_game, &g, 0, &mut mesh).unwrap();
    assert_eq!(mesh.bones, [12, 11]);
    assert_eq!(mesh.blend.len(), 2);
    assert_eq!(mesh.blend[0].bones, [11, 12, 10, 10]);
    assert_eq!(mesh.blend[0].weights, [0.25, 0.75, 0.0, 0.0]);
}

#[test]
fn without_blend_attributes_every_vertex_moves_with_the_models_bone() {
    let mut mesh = NewMesh { positions: vec![[0.0; 3]; 3], ..NewMesh::default() };
    skin_mesh(&|i| Some(i), &triangle(0), 5, &mut mesh).unwrap();
    assert_eq!(mesh.bones, [5, 5, 5]);
    assert!(mesh.blend.is_empty());
}

#[test]
fn a_vertex_on_a_bone_the_game_file_lacks_is_an_error() {
    let g = geometry(
        0,
        &[[0.0; 3]],
        vec![
            (component::BLEND_INDICES, vec![[42.0, 0.0, 0.0, 0.0]]),
            (component::BLEND_WEIGHTS, vec![[1.0, 0.0, 0.0, 0.0]]),
        ],
    );
    let err = skin_mesh(&no_bones, &g, 0, &mut NewMesh::default()).unwrap_err();
    assert_eq!(err.to_string(), "a vertex moves with bone 42, which the game file's skeleton does not have");
}

#[test]
fn a_skinned_template_gets_its_geometries_skinned() {
    let g = geometry(
        0,
        &[[0.0; 3]],
        vec![
            (component::BLEND_INDICES, vec![[3.0, 0.0, 0.0, 0.0]]),
            (component::BLEND_WEIGHTS, vec![[1.0, 0.0, 0.0, 0.0]]),
        ],
    );
    let bones = |i| Some(i * 2);
    let mesh = geometry_mesh(&ctx(&layouts(true), &[], &[0], &bones), &g, true, 0, None).unwrap();
    assert_eq!(mesh.bones, [6]);
    assert_eq!(mesh.blend[0].bones[0], 6);
}

#[test]
fn blend_weights_are_normalised_unless_they_nearly_are() {
    let b = vertex_blend(&|i| Some(i + 1), &[2.0, 3.0, 9.0, 0.0], &[0.2, 0.2, 0.0, 0.0]).unwrap();
    assert_eq!(b.bones, [3, 4, 10, 1]);
    assert_eq!(b.weights, [0.5, 0.5, 0.0, 0.0]);
    let bytes = [100.0 / 255.0, 154.0 / 255.0, 0.0, 0.0];
    assert_eq!(vertex_blend(&|i| Some(i), &[0.0; 4], &bytes).unwrap().weights, bytes);
}

#[test]
fn a_weighted_bone_the_game_file_lacks_is_refused_and_all_zero_weights_stay_zero() {
    let err = vertex_blend(&no_bones, &[5.0, 6.0, 0.0, 0.0], &[1.0, 3.0, 0.0, 0.0]).unwrap_err();
    assert!(err.to_string().contains("bone 5"), "{err}");
    let unweighted = vertex_blend(&|i| (i < 4).then_some(i), &[1.0, 6.0, 0.0, 0.0], &[1.0, 0.0, 0.0, 0.0]).unwrap();
    assert_eq!((unweighted.bones, unweighted.weights), ([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
    let none = vertex_blend(&|i| Some(i), &[1.0; 4], &[0.0; 4]).unwrap();
    assert_eq!((none.bones, none.weights), ([1; 4], [0.0; 4]));
}

#[test]
fn a_levels_models_stay_models_with_their_shaders_mapped() {
    let mut level = lod(0, vec![triangle(0), triangle(1)]);
    level.models.push(lod(3, vec![triangle(1)]).models.remove(0));
    level.models[1].mask = 7;
    let bones = |i| Some(i + 1);
    let mut notes = Vec::new();
    let meshes =
        lod_meshes(&ctx(&layouts(false), &[], &[4, 2], &bones), &level, &of::OfLod::default(), &mut notes).unwrap();
    assert_eq!(meshes.iter().map(|m| m.shader).collect::<Vec<_>>(), [4, 2, 2]);
    let models: Vec<_> = meshes.iter().map(|m| m.model.unwrap()).collect();
    assert_eq!(models.iter().map(|m| (m.index, m.bone)).collect::<Vec<_>>(), [(0, 1), (0, 1), (1, 4)]);
    assert_eq!((models[2].render_mask, models[2].skinned), (Some(7), false));
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_model_on_a_bone_the_game_file_lacks_is_an_error() {
    let level = lod(9, vec![triangle(0)]);
    let err = lod_meshes(&ctx(&layouts(false), &[], &[0], &no_bones), &level, &of::OfLod::default(), &mut Vec::new())
        .unwrap_err();
    assert_eq!(err.to_string(), "model on bone 9, which the game file's skeleton does not have");
}

#[test]
fn a_fixed_model_becomes_skinned_where_its_shader_is_only_for_skinned_ones() {
    let world = [math::IDENTITY, translated(2.0)];
    let bones = |i| Some(i);
    let level = lod(1, vec![triangle(0)]);
    let fixed = lod_meshes(&ctx(&layouts(false), &world, &[0], &bones), &level, &of::OfLod::default(), &mut Vec::new())
        .unwrap();
    assert_eq!(fixed[0].positions[0], [0.0; 3], "it stays in the space of its bone");
    assert!(fixed[0].bones.is_empty());
    let skinned =
        lod_meshes(&ctx(&layouts(true), &world, &[0], &bones), &level, &of::OfLod::default(), &mut Vec::new()).unwrap();
    assert_eq!(skinned[0].positions[0], [2.0, 0.0, 0.0], "skinned meshes are in model space");
    assert_eq!(skinned[0].bones, [1; 3]);
    assert!(skinned[0].model.unwrap().skinned);
    assert_eq!(skinned[0].model.unwrap().bone_count, 2, "a skinned model counts the skeleton's bones");
}

#[test]
fn a_skinned_model_that_becomes_fixed_counts_no_bones() {
    let world = [math::IDENTITY, translated(2.0)];
    let bones = |i| Some(i);
    let mut level = lod(0, vec![triangle(0)]);
    level.models[0].skinned = true;
    level.models[0].bone_count = 2;
    let layouts = layouts(false);
    let ctx = ctx(&layouts, &world, &[0], &bones);
    let fixed = lod_meshes(&ctx, &level, &of::OfLod::default(), &mut Vec::new()).unwrap();
    assert_eq!(fixed[0].model.map(|m| (m.skinned, m.bone_count)), Some((false, 0)));
}

#[test]
fn the_skinned_models_of_the_template_give_the_bone_count() {
    let mut tpl = OfDrawable::default();
    assert_eq!(skinned_bone_count(&tpl, 5), 5, "without skinned models: the skeleton's");
    tpl.lods[0] = lod(0, vec![triangle(0)]);
    tpl.lods[0].models[0].skinned = true;
    tpl.lods[0].models[0].bone_count = 98;
    assert_eq!(skinned_bone_count(&tpl, 0), 98);
}

#[test]
fn what_the_template_cannot_take_is_noted() {
    let mut g = triangle(0);
    g.attributes.push((component::COLOUR1, vec![[0.0; 4]; 3]));
    g.attributes.push((component::TEXCOORD0 + 2, vec![[0.0; 4]; 3]));
    let mut level = lod(0, vec![g]);
    level.models[0].skinned = true;
    let bones = |i| Some(i);
    let only_positions = [(0, false, vec![0])];
    let mut notes = Vec::new();
    lod_meshes(&ctx(&only_positions, &[], &[0], &bones), &level, &of::OfLod::default(), &mut notes).unwrap();
    assert_eq!(
        notes,
        [
            "skinned models became fixed ones: the shaders they use are only there for fixed models",
            "colour 1 are left out: shader 0 takes none",
            "texture coordinates 2 are left out: shader 0 takes none",
        ]
    );
}
