use super::super::tests::{template, template_with};
use super::super::*;

fn quad(shader: u16) -> NewMesh {
    NewMesh {
        shader,
        positions: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 3.0, 0.0], [0.0, 3.0, 0.0]],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

fn message(r: Result<Vec<u8>, ResourceError>) -> String {
    match r {
        Err(e) => e.to_string(),
        Ok(_) => panic!("expected an error"),
    }
}

fn mesh_error(edit: impl Fn(&mut NewMesh)) -> String {
    let mut m = quad(0);
    edit(&mut m);
    message(replace_meshes(&template(1), &[m]))
}

#[test]
fn a_part_needs_one_to_four_levels_that_each_have_meshes() {
    let t = template(1);
    let m = [quad(0)];
    let msg = "give one to four detail levels, each with meshes";
    assert_eq!(message(replace_lods(&t, &[], None, None)), msg);
    assert_eq!(message(replace_lods(&t, &[&m, &m, &m, &m, &m], None, None)), msg);
    assert_eq!(message(replace_lods(&t, &[&m, &[]], None, None)), msg);
    assert!(replace_lods(&t, &[&m, &m, &m, &m], None, None).is_ok());
}

#[test]
fn a_mesh_must_use_a_shader_the_template_has() {
    let msg = message(replace_meshes(&template(1), &[quad(3)]));
    assert_eq!(msg, "level 0, mesh 0 uses shader 3, the template only has [0]");
    let t = template(2);
    let msg = message(replace_lods(&t, &[&[quad(0)], &[quad(1), quad(2)]], None, None));
    assert_eq!(msg, "level 1, mesh 1 uses shader 2, the template only has [0, 1]");
}

#[test]
fn a_material_must_use_a_shader_the_template_has() {
    let t = template(2);
    let mats = [NewMaterial { shader: 0, texture: None }, NewMaterial { shader: 7, texture: None }];
    let msg = message(replace_with_materials(&t, &[quad(0)], &mats, None));
    assert_eq!(msg, "material 1 uses shader 7, the template only has [0, 1]");
}

#[test]
fn a_mesh_must_use_a_material_that_exists() {
    let t = template(1);
    let mats = [NewMaterial { shader: 0, texture: None }];
    let msg = message(replace_with_materials(&t, &[quad(2)], &mats, None));
    assert_eq!(msg, "level 0, mesh 0 uses material 2, which does not exist");
}

#[test]
fn a_mesh_needs_triangles() {
    assert_eq!(mesh_error(|m| m.indices.clear()), "level 0, mesh 0 has no triangles");
    assert_eq!(
        mesh_error(|m| {
            m.indices.pop();
        }),
        "level 0, mesh 0 has no triangles"
    );
    assert_eq!(mesh_error(|m| m.positions.clear()), "level 0, mesh 0 has no triangles");
}

#[test]
fn a_mesh_may_not_have_too_many_vertices() {
    let msg = mesh_error(|m| {
        m.positions = vec![[0.0; 3]; MAX_VERTICES + 1];
        m.uvs.clear();
    });
    assert_eq!(msg, "level 0, mesh 0 has 65536 vertices; split it (at most 65535 per mesh)");
}

#[test]
fn triangles_may_not_point_at_missing_vertices() {
    let msg = mesh_error(|m| m.indices[5] = 4);
    assert_eq!(msg, "level 0, mesh 0 has triangles pointing at missing vertices");
}

#[test]
fn per_vertex_lists_must_have_one_entry_per_vertex() {
    let wrong = "level 0, mesh 0 has per-vertex data of the wrong length";
    assert_eq!(mesh_error(|m| m.normals = vec![[0.0, 0.0, 1.0]; 3]), wrong);
    assert_eq!(
        mesh_error(|m| {
            m.uvs.pop();
        }),
        wrong
    );
    assert_eq!(mesh_error(|m| m.colors = vec![[1.0; 4]; 5]), wrong);
    assert_eq!(mesh_error(|m| m.bones = vec![0; 2]), wrong);
    assert_eq!(mesh_error(|m| m.blend = vec![Blend::default(); 1]), wrong);
    assert_eq!(mesh_error(|m| m.components = vec![(8, vec![[0.0; 4]; 3])]), wrong);
}

#[test]
fn positions_must_be_numbers() {
    let not_numbers = "level 0, mesh 0 has positions that are not numbers";
    assert_eq!(mesh_error(|m| m.positions[2][1] = f32::NAN), not_numbers);
    assert_eq!(mesh_error(|m| m.positions[0][0] = f32::INFINITY), not_numbers);
}

#[test]
fn the_template_must_be_a_gta_v_drawable() {
    let mut t = template(1);
    t.version = 13;
    let msg = message(replace_meshes(&t, &[quad(0)]));
    assert!(msg.starts_with("the template is version 13; only GTA V drawables and fragments "), "{msg}");
    assert!(usable_shaders(&t).is_err());
    assert!(shader_infos(&t).is_err());
    assert!(skinned_bones(&t).is_err());
    assert!(read_at(&t, Place::Main).is_err());
    assert!(replace_embedded_textures(&t, &[]).is_err());
}

#[test]
fn nothing_to_write_and_places_given_twice_are_refused() {
    let t = template(1);
    assert_eq!(message(replace_parts(&t, &[], None)), "nothing to write");
    let m: &[NewMesh] = &[quad(0)];
    let lods: &[&[NewMesh]] = &[m];
    let part = Part { place: Place::Main, lods, materials: None, distances: None };
    assert_eq!(message(replace_parts(&t, &[part, part], None)), "Main is given twice");
}

#[test]
fn places_the_template_lacks_are_named() {
    let t = template(1);
    let m: &[NewMesh] = &[quad(0)];
    let lods: &[&[NewMesh]] = &[m];
    let part = |place| Part { place, lods, materials: None, distances: None };
    assert_eq!(message(replace_parts(&t, &[part(Place::Child(0))], None)), "the fragment has no child model 0");
    assert_eq!(message(replace_parts(&t, &[part(Place::Entry(1))], None)), "not a drawable dictionary");
    assert_eq!(message(replace_parts(&t, &[part(Place::Entry(0))], None)), "not a drawable dictionary");
}

#[test]
fn complaints_about_other_places_name_the_place() {
    assert_eq!(at_place(Place::Main, "x".into()), "x");
    assert_eq!(at_place(Place::Child(2), "x".into()), "child model 2: x");
    assert_eq!(at_place(Place::Entry(5), "x".into()), "drawable 5: x");
}

#[test]
fn materials_need_a_shader_group() {
    let mut t = template(1);
    t.system[0x10..0x18].copy_from_slice(&0u64.to_le_bytes());
    let mats = [NewMaterial { shader: 0, texture: None }];
    let msg = message(replace_with_materials(&t, &[quad(0)], &mats, None));
    assert_eq!(msg, "the template has no shader group");
}

#[test]
fn a_texture_needs_a_donor_when_the_template_has_no_dictionary() {
    let t = template_with(1, false);
    let tex = texture_from_rgba("x", 4, 4, &[255u8; 64]).unwrap();
    let mats = [NewMaterial { shader: 0, texture: Some(tex) }];
    assert!(replace_with_materials(&t, &[quad(0)], &mats, None).is_err());
}

#[test]
fn embedded_textures_can_be_replaced_and_added() {
    let t = template_with(1, true);
    let old = texture_from_rgba("old_tex", 4, 4, &[200u8; 64]).unwrap();
    let new = texture_from_rgba("new_tex", 4, 4, &[100u8; 64]).unwrap();
    let file = replace_embedded_textures(&t, &[old.clone(), new.clone()]).unwrap();
    let d = read_back(&file).unwrap();
    let dict = d.textures.unwrap();
    let find = |n: &str| dict.textures.iter().find(|t| t.name == n).unwrap();
    assert_eq!(dict.textures.len(), 2);
    assert_eq!((find("old_tex").width, find("old_tex").data.clone()), (4, old.data));
    assert_eq!(find("new_tex").data, new.data);
}

#[test]
fn a_model_without_a_shader_group_cannot_take_embedded_textures() {
    let mut t = template(1);
    t.system[0x10..0x18].copy_from_slice(&0u64.to_le_bytes());
    let tex = texture_from_rgba("x", 4, 4, &[255u8; 64]).unwrap();
    assert_eq!(message(replace_embedded_textures(&t, &[tex])), "the model has no shader group");
}

#[test]
fn only_resources_with_a_texture_structure_can_donate() {
    assert!(can_donate_textures(&template_with(1, true)));
    assert!(!can_donate_textures(&template_with(1, false)));
    let other = Resource { version: 13, system: vec![0; 64], graphics: Vec::new() };
    assert!(!can_donate_textures(&other));
}
