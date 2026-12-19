use super::super::*;
use super::support::*;
use rage_formats::openformats::OfValue;

#[test]
fn values_read_from_text_are_close_when_they_agree_to_seven_digits() {
    assert!(close(1.0, 1.0));
    assert!(close(1234.5678, 1234.5679));
    assert!(close(0.0, 0.000_001));
    assert!(close(f32::NAN, f32::NAN));
    assert!(!close(1.0, 1.001));
    assert!(!close(0.0, 0.001));
    assert!(!close(f32::NAN, 1.0));
}

#[test]
fn a_shader_keeps_its_index_when_the_names_agree() {
    let tpl = drawable_with(vec![shader("normal", vec![]), shader("NORMAL", vec![])], None);
    assert_eq!(shader_index(&tpl, 1, &shader("normal", vec![])).unwrap(), 1);
}

#[test]
fn a_shader_is_found_by_name_when_the_index_differs() {
    let tpl = drawable_with(vec![shader("glass", vec![]), shader("Normal_Spec", vec![])], None);
    assert_eq!(shader_index(&tpl, 0, &shader("normal_spec", vec![])).unwrap(), 1);
    assert_eq!(shader_index(&tpl, 7, &shader("glass", vec![])).unwrap(), 0);
}

#[test]
fn an_unknown_shader_is_an_error_naming_it() {
    let tpl = drawable_with(vec![shader("glass", vec![])], None);
    let err = shader_index(&tpl, 2, &shader("decal", vec![])).unwrap_err();
    assert_eq!(
        err.to_string(),
        "shader 2 (decal.sps) is not one of the model's shaders; its shaders cannot be changed"
    );
}

#[test]
fn parameter_values_compare_by_kind_and_value() {
    let tex = |n: &str| OfValue::Texture(n.into());
    let floats = |v: &[f32]| OfValue::Floats(v.to_vec());
    assert!(same_param_value(&tex("Body"), &tex("body")));
    assert!(!same_param_value(&tex("body"), &tex("hood")));
    assert!(same_param_value(&floats(&[1.0, 2.0]), &floats(&[1.0, 2.000_000_5])));
    assert!(!same_param_value(&floats(&[1.0, 2.0]), &floats(&[1.0])));
    assert!(!same_param_value(&floats(&[1.0, 2.0]), &floats(&[1.0, 2.5])));
    assert!(!same_param_value(&tex("a"), &floats(&[1.0])));
}

#[test]
fn shader_parameters_differ_by_count_name_or_value() {
    let with = |params| shader("s", params);
    let base = with(vec![("DiffuseSampler", texture_value("a")), ("Spec", OfValue::Floats(vec![0.5]))]);
    let same = with(vec![("spec", OfValue::Floats(vec![0.5])), ("diffusesampler", texture_value("A"))]);
    assert!(!shader_params_differ(&base, &same));
    assert!(shader_params_differ(&base, &with(vec![("Spec", OfValue::Floats(vec![0.5]))])));
    let other_value = with(vec![("DiffuseSampler", texture_value("b")), ("Spec", OfValue::Floats(vec![0.5]))]);
    assert!(shader_params_differ(&base, &other_value));
    let other_name = with(vec![("DiffuseSampler", texture_value("a")), ("Bump", OfValue::Floats(vec![0.5]))]);
    assert!(shader_params_differ(&base, &other_name));
}

#[test]
fn mapping_shaders_notes_changed_parameters_and_keeps_the_games_index() {
    let tpl = drawable_with(
        vec![shader("a", vec![("T", texture_value("x"))]), shader("b", vec![("T", texture_value("y"))])],
        None,
    );
    let file = drawable_with(
        vec![shader("b", vec![("T", texture_value("y"))]), shader("a", vec![("T", texture_value("other"))])],
        None,
    );
    let mut notes = Vec::new();
    assert_eq!(map_shaders(&tpl, &file, &mut notes).unwrap(), vec![1, 0]);
    assert_eq!(notes, ["shader 1 (a): changed parameters are not imported, the model's stay"]);
}

#[test]
fn mapping_shaders_fails_on_the_first_unknown_one() {
    let tpl = drawable_with(vec![shader("a", vec![])], None);
    let file = drawable_with(vec![shader("a", vec![]), shader("zz", vec![])], None);
    let err = map_shaders(&tpl, &file, &mut Vec::new()).unwrap_err();
    assert!(err.to_string().starts_with("shader 1 (zz.sps)"), "{err}");
}

#[test]
fn bones_map_by_tag_then_name_and_without_skeletons_stay_put() {
    let file = of_skeleton(vec![bone("root", 0), bone("wheel", 7), bone("door", 9), bone("ghost", 99)]);
    let tpl = of_skeleton(vec![bone("door", 9), bone("Wheel", 7), bone("root", 0), bone("ghost", 5), bone("x", 20)]);
    let map = |i| map_bone(Some(&file), Some(&tpl), i);
    assert_eq!(map(0), Some(2));
    assert_eq!(map(1), Some(1));
    assert_eq!(map(2), Some(0));
    assert_eq!(map(3), Some(3), "no such tag: the name decides");
    assert_eq!(map(4), None, "past the files' skeleton");
    assert_eq!(map_bone(None, Some(&tpl), 4), Some(4));
    assert_eq!(map_bone(None, Some(&tpl), 12), None, "past the game file's skeleton");
    assert_eq!(map_bone(Some(&file), None, 12), Some(12));
}

#[test]
fn a_bone_with_the_tag_but_another_name_still_maps_by_tag() {
    let file = of_skeleton(vec![bone("old_name", 4)]);
    let tpl = of_skeleton(vec![bone("other", 1), bone("new_name", 4)]);
    assert_eq!(map_bone(Some(&file), Some(&tpl), 0), Some(1));
}

#[test]
fn a_bone_nobody_has_does_not_map() {
    let file = of_skeleton(vec![bone("lonely", 77)]);
    let tpl = of_skeleton(vec![bone("root", 0)]);
    assert_eq!(map_bone(Some(&file), Some(&tpl), 0), None);
}

#[test]
fn only_a_different_skeleton_is_noted() {
    let a = of_skeleton(vec![bone("root", 0), bone("door", 3)]);
    let same = of_skeleton(vec![bone("root", 0), bone("door", 3)]);
    let renamed = of_skeleton(vec![bone("root", 0), bone("Door", 3)]);
    let shorter = of_skeleton(vec![bone("root", 0)]);
    let mut notes = Vec::new();
    note_skeleton_kept(Some(&a), Some(&same), &mut notes);
    note_skeleton_kept(None, Some(&a), &mut notes);
    note_skeleton_kept(Some(&a), None, &mut notes);
    assert!(notes.is_empty());
    note_skeleton_kept(Some(&a), Some(&renamed), &mut notes);
    note_skeleton_kept(Some(&a), Some(&shorter), &mut notes);
    assert_eq!(
        notes,
        ["the skeleton is kept from the game file (2 bones)", "the skeleton is kept from the game file (1 bones)"]
    );
}

#[test]
fn the_files_skeleton_becomes_a_game_skeleton() {
    let mut b = bone("arm", 12);
    b.parent = 0;
    b.translation = [1.0, 2.0, 3.0];
    b.rotation = [0.0, 0.0, 1.0, 0.0];
    b.scale = [2.0, 2.0, 2.0];
    let converted = skeleton(&of_skeleton(vec![bone("root", 1), b]));
    assert_eq!(converted.bones.len(), 2);
    let arm = &converted.bones[1];
    assert_eq!((arm.name.as_str(), arm.tag, arm.parent), ("arm", 12, 0));
    assert_eq!((arm.translation, arm.rotation, arm.scale), ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0, 0.0], [2.0; 3]));
}

#[test]
fn embedded_textures_are_compared_by_name_and_pixels() {
    let mut tpl = drawable_with(Vec::new(), None);
    tpl.textures = vec![of_texture("Kept", 1), of_texture("Same", 2), of_texture("Changed", 3)];
    let mut file = drawable_with(Vec::new(), None);
    file.textures = vec![of_texture("same", 2), of_texture("changed", 9), of_texture("fresh", 4)];
    let mut notes = Vec::new();
    let changed = changed_textures(&tpl, &file, &mut notes);
    let names: Vec<_> = changed.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Changed", "fresh"], "a changed texture is renamed to the game file's spelling");
    assert_eq!(changed[0].data, vec![9; changed[0].data.len()]);
    assert_eq!(
        notes,
        [
            "embedded texture fresh added (no shader of the model uses it yet)",
            "embedded texture Kept is kept (shaders use textures by name)"
        ]
    );
}

#[test]
fn identical_textures_change_nothing() {
    let mut tpl = drawable_with(Vec::new(), None);
    tpl.textures = vec![of_texture("a", 1)];
    let file = tpl.clone();
    let mut notes = Vec::new();
    assert!(changed_textures(&tpl, &file, &mut notes).is_empty());
    assert!(notes.is_empty());
}

#[test]
fn textures_of_another_size_or_format_are_not_the_same() {
    let a = texture("t", 1);
    assert!(same_texture(&a, &a.clone()));
    let mut wider = a.clone();
    wider.width = 8;
    assert!(!same_texture(&a, &wider));
    let mut other_format = a.clone();
    other_format.format = rage_formats::texture::Format::R8G8B8A8_UNORM;
    assert!(!same_texture(&a, &other_format));
    assert!(!same_texture(&a, &texture("t", 2)));
}

#[test]
fn geometries_agree_within_the_text_precision() {
    let a = geometry(0, &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], Vec::new());
    let mut b = a.clone();
    b.attributes[0].1[1][0] = 1.000_000_5;
    assert!(same_geometry(&a, &b));
    b.attributes[0].1[1][0] = 1.01;
    assert!(!same_geometry(&a, &b));
    let mut other_shader = a.clone();
    other_shader.shader = 1;
    assert!(!same_geometry(&a, &other_shader));
    let mut other_indices = a.clone();
    other_indices.indices = vec![2, 1, 0];
    assert!(!same_geometry(&a, &other_indices));
    let mut fewer = a.clone();
    fewer.attributes[0].1.pop();
    assert!(!same_geometry(&a, &fewer));
    let mut more = a.clone();
    more.attributes.push((component::NORMAL, vec![[0.0; 4]; 3]));
    assert!(!same_geometry(&a, &more));
}

#[test]
fn meshes_are_the_same_when_every_level_model_and_geometry_is() {
    let mut a = drawable_with(Vec::new(), None);
    a.lods[0] = lod(0, vec![triangle(0)]);
    let mut b = a.clone();
    assert!(same_meshes(&a, &b));
    b.lods[0].models[0].bone = 3;
    assert!(!same_meshes(&a, &b));
    let mut c = a.clone();
    c.lods[0].models[0].geometries.push(triangle(0));
    assert!(!same_meshes(&a, &c));
    let mut d = a.clone();
    d.lods[0].models.push(d.lods[0].models[0].clone());
    assert!(!same_meshes(&a, &d));
    let mut e = a.clone();
    e.lods[0].models[0].geometries[0].shader = 4;
    assert!(!same_meshes(&a, &e));
    let mut f = a.clone();
    f.lods[1].distance = 20.0;
    assert!(same_meshes(&a, &f) && !same_levels(&a, &f), "distances count as a change of the levels");
}

#[test]
fn drawables_of_a_dictionary_go_by_their_names() {
    let named = |n: &str| OfDrawable { name: n.into(), ..OfDrawable::default() };
    let game = [named("uppr_000_u"), named("0x1234ABCD"), named("lowr_000_u")];
    let places = |files: &[OfDrawable]| dictionary::match_drawables(&game, files);
    assert_eq!(places(&[named("LOWR_000_U"), named("uppr_000_u")]).unwrap(), [2, 0]);
    let err = places(&[named("feet_000_u")]).unwrap_err().to_string();
    assert!(err.starts_with("feet_000_u is not a drawable of the game file"), "{err}");
    assert!(places(&[named("uppr_000_u"), named("uppr_000_u")]).unwrap_err().to_string().contains("twice"));
    assert!(places(&[]).is_err());
}
