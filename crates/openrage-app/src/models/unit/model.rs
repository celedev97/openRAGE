use std::sync::Arc;

use rage_core::hash::joaat;
use rage_formats::drawable::{MaskDecal, Shader};
use rage_formats::shaders;

use super::support::{dictionary, drawable, shader, texture, triangle};
use crate::models::{LoadedModel, MaterialLook, PLAIN};

fn painted() -> LoadedModel {
    let paint = joaat("vehicle_paint1");
    let glass = joaat("glass");
    let a = drawable(vec![shader(paint, &[]), shader(glass, &["lens"])], vec![triangle(0), triangle(1)]);
    let b = drawable(vec![shader(paint, &[])], vec![triangle(0)]);
    LoadedModel::from_drawables(vec![("a".into(), a), ("b".into(), b)])
}

#[test]
fn from_drawables_shows_every_drawable_once_in_place() {
    let model = painted();
    let names: Vec<&str> = model.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(model.parts[1].drawable, 1);
    assert!(model.parts.iter().all(|p| p.visible && p.bone.is_none() && p.group.is_empty()));
    assert_eq!(model.default_visibility(), [true, true]);
}

#[test]
fn materials_group_shaders_by_name_across_drawables() {
    let model = painted();
    assert_eq!(model.materials.len(), 2);
    assert_eq!(model.materials[0].label, "Primary paint");
    assert!(model.materials[0].paint);
    assert!(!model.materials[1].paint);
    assert_eq!(model.material_index(0, 0), Some(0));
    assert_eq!(model.material_index(0, 1), Some(1));
    assert_eq!(model.material_index(1, 0), Some(0));
    assert_eq!(model.material_index(1, 1), None);
    assert_eq!(model.material_index(2, 0), None);
}

#[test]
fn a_material_is_textured_once_any_of_its_shaders_finds_its_texture() {
    let glass = joaat("glass");
    let plain = drawable(vec![shader(glass, &["lens"])], vec![triangle(0)]);
    let mut with = drawable(vec![shader(glass, &["lens"])], vec![triangle(0)]);
    with.textures = Some(dictionary(vec![texture("LENS", 1, 1, &[1, 2, 3, 4])]));
    let mut model = LoadedModel::from_drawables(vec![("plain".into(), plain)]);
    assert!(!model.materials[0].textured);
    model.drawables.push(("with".into(), with));
    model.add_textures("extra".into(), dictionary(Vec::new()));
    assert!(model.materials[0].textured);
    assert_eq!(model.materials.len(), 1);
}

#[test]
fn textures_are_found_embedded_first_then_next_to_the_model_then_shared() {
    let mut d = drawable(Vec::new(), Vec::new());
    d.textures = Some(dictionary(vec![texture("Own", 1, 1, &[1, 1, 1, 1])]));
    let mut model = LoadedModel::from_drawables(vec![("m".into(), d)]);
    model.add_textures(
        "ext".into(),
        dictionary(vec![texture("own", 1, 1, &[2, 2, 2, 2]), texture("ext", 1, 1, &[3; 4])]),
    );
    model.set_shared(vec![Arc::new(texture("shared", 1, 1, &[4; 4])), Arc::new(texture("ext", 1, 1, &[5; 4]))]);
    let d = &model.drawables[0].1;
    assert_eq!(model.texture(d, "OWN").unwrap().data, [1, 1, 1, 1]);
    assert_eq!(model.texture(d, "ext").unwrap().data, [3; 4]);
    assert_eq!(model.texture(d, "Shared").unwrap().data, [4; 4]);
    assert!(model.texture(d, "nothing").is_none());
    model.forget_shared();
    assert!(model.texture(&model.drawables[0].1, "shared").is_none());
    assert!(model.shared_texture("ext").is_none());
}

#[test]
fn shared_textures_make_a_material_textured() {
    let mut model = LoadedModel::from_drawables(vec![(
        "m".into(),
        drawable(vec![shader(joaat("glass"), &["lens"])], vec![triangle(0)]),
    )]);
    assert!(!model.materials[0].textured);
    model.set_shared(vec![Arc::new(texture("lens", 1, 1, &[0; 4]))]);
    assert!(model.materials[0].textured);
}

#[test]
fn the_default_look_tints_textured_materials_white_and_others_by_registry_or_plain() {
    let known = 0x7e57_0001;
    shaders::register(known, "Test colour", [0.1, 0.2, 0.3, 1.0]);
    let mut d = drawable(
        vec![shader(joaat("glass"), &["lens"]), shader(known, &[]), shader(0x7e57_0002, &[])],
        vec![triangle(0)],
    );
    d.textures = Some(dictionary(vec![texture("lens", 1, 1, &[0; 4])]));
    let model = LoadedModel::from_drawables(vec![("m".into(), d)]);
    let look = model.default_look();
    assert_eq!(look.parts, [true]);
    let tints: Vec<[f32; 4]> = look.materials.iter().map(|m| m.tint).collect();
    assert_eq!(tints, [[1.0; 4], [0.1, 0.2, 0.3, 1.0], PLAIN]);
    assert!(look.materials.iter().all(|m| m.visible));
    assert_eq!(model.materials[1].label, "Test colour");
}

#[test]
fn what_only_bends_normals_or_reflects_is_not_drawn_over_what_it_lies_on() {
    let names = ["normal_spec", "decal_normal_only", "mirror_decal", "glass_displacement"];
    let mut shaders = names.map(|n| shader(joaat(n), &["tiles_n"])).to_vec();
    // As GTA V's panes are read.
    shaders[3].samplers.push((rage_formats::drawable::param::DISPLACEMENT, "tiles_n".into()));
    let mut d = drawable(shaders, (0..4).map(triangle).collect());
    d.textures = Some(dictionary(vec![texture("tiles_n", 1, 1, &[128, 128, 255, 255])]));
    let model = LoadedModel::from_drawables(vec![("m".into(), d)]);
    let look = model.default_look();
    let tints: Vec<_> = (0..4).map(|s| model.tint(&look, 0, s)).collect();
    // The pane stays, in the plain colour instead of its normal map.
    assert_eq!(tints, [Some([1.0; 4]), None, None, Some(PLAIN)]);
    let materials = crate::render::Materials::new(&model);
    let coloured: Vec<bool> = (0..4).map(|s| materials.pictures(0, s)[0].is_some()).collect();
    assert_eq!(coloured, [true, false, false, false]);
}

#[test]
fn a_shaders_tint_follows_its_material_in_the_look() {
    let model = painted();
    let mut look = model.default_look();
    look.materials[0] = MaterialLook { visible: true, tint: [0.5, 0.25, 0.0, 1.0] };
    look.materials[1].visible = false;
    assert_eq!(model.tint(&look, 0, 0), Some([0.5, 0.25, 0.0, 1.0]));
    assert_eq!(model.tint(&look, 1, 0), Some([0.5, 0.25, 0.0, 1.0]));
    assert_eq!(model.tint(&look, 0, 1), None);
    assert_eq!(model.tint(&look, 0, 9), Some([1.0; 4]));
    assert_eq!(model.tint(&look, 7, 0), Some([1.0; 4]));
}

#[test]
fn counts_and_shown_parts_follow_the_visibility_flags() {
    let model = painted();
    assert_eq!(model.triangle_count(&[true, true]), 3);
    assert_eq!(model.vertex_count(&[true, true]), 9);
    assert_eq!(model.triangle_count(&[false, true]), 1);
    assert_eq!(model.vertex_count(&[true]), 6);
    assert_eq!(model.triangle_count(&[]), 0);
    let shown: Vec<&str> = model.shown(&[false, true]).map(|(p, _)| p.name.as_str()).collect();
    assert_eq!(shown, ["b"]);
}

#[test]
fn a_part_pointing_past_the_drawables_is_not_shown() {
    let mut model = painted();
    model.parts[0].drawable = 5;
    assert_eq!(model.shown(&[true, true]).count(), 1);
}

#[test]
fn a_decal_that_only_shines_is_off_and_dirt_is_shown() {
    let decals = [Some(MaskDecal::Gloss), Some(MaskDecal::Dirt([1.0, 0.0, 0.0])), None];
    let names = ["decal_spec_only", "decal_dirt", "decal_glue"];
    let shaders = names.iter().zip(decals).map(|(n, decal)| Shader { decal, ..shader(joaat(n), &["stain"]) }).collect();
    let mut d = drawable(shaders, (0..3).map(triangle).collect());
    d.textures = Some(dictionary(vec![texture("stain", 1, 1, &[255, 0, 0, 255])]));
    let model = LoadedModel::from_drawables(vec![("m".into(), d)]);
    let look = model.default_look();
    let tints: Vec<_> = (0..3).map(|s| model.tint(&look, 0, s)).collect();
    assert_eq!(tints, [None, Some([1.0; 4]), Some([1.0; 4])]);
}
