use rage_core::hash::joaat;

use super::support::{close, dictionary, drawable, shader, texture, triangle};
use crate::models::{
    LoadedModel, component_diffuse_prefix, component_variants, default_visibility, dictionary_names, dress_component,
    is_head_prop, is_model, is_ped_dictionary, material_color, ped_group, vehicle_shared_names,
};

#[test]
fn head_props_are_told_apart_from_clothing() {
    for stem in ["p_head_000", "mp_m_freemode_01_p^P_Eyes_012", "p_ears_001", "p_mouth_000"] {
        assert!(is_head_prop(stem), "{stem}");
    }
    for stem in ["jbib_000_u", "p_lwrist_000", "mp_m^hat_000", "p_head", ""] {
        assert!(!is_head_prop(stem), "{stem}");
    }
}

#[test]
fn a_head_prop_stands_with_its_bones_x_axis_up_and_keeps_the_files_axes() {
    let model = |name: &str| {
        LoadedModel::from_drawables(vec![(name.into(), drawable(vec![shader(1, &["x"])], vec![triangle(0)]))])
    };
    let mut hat = model("p_head_000#0000002a");
    assert_eq!(rage_formats::math::transform_point(&hat.standing(), [1.0, 2.0, 3.0]), [-3.0, 2.0, 1.0]);
    assert_eq!(hat.parts[0].transform, rage_formats::math::IDENTITY);
    hat.skeleton = Some(Default::default());
    assert_eq!(hat.standing(), rage_formats::math::IDENTITY);
    assert_eq!(model("jbib_000_u").standing(), rage_formats::math::IDENTITY);
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn model_files_are_recognised_by_extension_in_any_case() {
    for name in ["a.ydr", "A.YFT", "x.ydd", "p.ypt", "c.ybn", "a.wdr", "a.wbd", "a.#dr", "a.#nv", "n.ynd", "n.YNV"] {
        assert!(is_model(name), "{name}");
    }
    for name in ["a.ytd", "a.txt", "ydr", "a.ydr.bak", ""] {
        assert!(!is_model(name), "{name}");
    }
}

#[test]
fn dictionary_drawables_are_named_by_component_hash_or_file() {
    let head = joaat("head_000_r");
    let names = dictionary_names("mp_m", &[head, 0x00ab_cdef, 0]);
    assert_eq!(names, ["head_000_r", "mp_m#00abcdef", "mp_m#2"]);
}

#[test]
fn a_dictionary_of_two_ped_components_is_a_ped() {
    assert!(is_ped_dictionary(&strings(&["head_000_r", "uppr_000_u"])));
    assert!(!is_ped_dictionary(&strings(&["head_000_r", "rock#1"])));
    assert!(!is_ped_dictionary(&[]));
}

#[test]
fn a_ped_shows_the_first_variant_of_every_component() {
    let names = strings(&["uppr_001_u", "head_001_r", "head_000_r", "uppr_000_u", "lowr_000_r"]);
    assert_eq!(default_visibility(&names), [false, false, true, true, true]);
}

#[test]
fn other_dictionaries_show_everything_up_to_a_limit() {
    let names: Vec<String> = (0..70).map(|i| format!("prop#{i}")).collect();
    let shown = default_visibility(&names);
    assert_eq!(shown.iter().filter(|v| **v).count(), 64);
    assert!(shown[63] && !shown[64]);
    assert!(default_visibility(&[]).is_empty());
}

#[test]
fn ped_components_have_readable_groups() {
    assert_eq!(ped_group("uppr_001_u"), "Upper body");
    assert_eq!(ped_group("head_000_r"), "Head");
    assert_eq!(ped_group("jbib_099_m"), "Jacket");
    assert_eq!(ped_group("suse_000_u"), "suse");
    assert_eq!(ped_group("uppr_100_u"), "");
    assert_eq!(ped_group("wheel_lf"), "");
}

#[test]
fn collision_materials_are_coloured_by_what_they_are_made_of() {
    let rgb = |r: f32, g: f32, b: f32| [r / 255.0, g / 255.0, b / 255.0, 1.0];
    assert_eq!(material_color("Grass_short", 0), rgb(110.0, 170.0, 80.0));
    assert_eq!(material_color("WATER", 3), rgb(80.0, 150.0, 220.0));
    assert_eq!(material_color("plywood", 3), rgb(170.0, 120.0, 75.0));
    assert_eq!(material_color("CAR_METAL", 3), rgb(120.0, 140.0, 170.0));
    assert_eq!(material_color("GLASS_BULLETPROOF", 3), rgb(150.0, 210.0, 230.0));
    assert_eq!(material_color("GRAVEL", 3), rgb(190.0, 160.0, 110.0));
    assert_eq!(material_color("BRICK", 3), rgb(175.0, 175.0, 180.0));
    assert_eq!(material_color("LEATHER", 3), rgb(200.0, 130.0, 160.0));
}

#[test]
fn an_unknown_material_gets_a_stable_soft_colour_per_index() {
    let first = material_color("UNKNOWN", 0);
    assert!(first.iter().zip([0.85, 0.45, 0.45, 1.0]).all(|(a, b)| close(*a, b)));
    assert_eq!(material_color("OTHER", 0), first);
    assert_ne!(material_color("UNKNOWN", 1), first);
    for index in 0..=255u8 {
        let c = material_color("?", index);
        assert!(c[..3].iter().all(|v| (0.45..=0.85 + 1e-4).contains(v)) && c[3] == 1.0);
    }
}

fn hands() -> LoadedModel {
    let shaders = |diffuse: &str| vec![shader(1, &[diffuse])];
    let mut model = LoadedModel::from_drawables(vec![
        ("hand_000_r".into(), drawable(shaders("hand_diff_000_a_whi"), vec![triangle(0)])),
        ("hand_001_r".into(), drawable(shaders("hand_diff_001_a_whi"), vec![triangle(0)])),
        ("head_000_r".into(), drawable(shaders("head_diff_000_a_whi"), vec![triangle(0)])),
    ]);
    model.add_textures(
        "hand.ytd".into(),
        dictionary(vec![texture("hand_diff_001_b_whi", 1, 1, &[0; 4]), texture("hand_diff_001_c_whi", 1, 1, &[0; 4])]),
    );
    model
}

#[test]
fn choosing_a_gta4_component_shows_only_that_drawable_of_it() {
    let mut model = hands();
    model.choose_gta4_components(&[("hand", 1, 0)]);
    assert_eq!(model.default_visibility(), [false, true, true]);
}

#[test]
fn choosing_a_texture_variant_renames_the_drawables_diffuse_texture() {
    let mut model = hands();
    model.choose_gta4_components(&[("hand", 1, 1)]);
    let s = &model.drawables[1].1.shaders[0];
    assert_eq!(s.textures, ["hand_diff_001_b_whi"]);
    assert_eq!(s.samplers[0].1, "hand_diff_001_b_whi");
    assert_eq!(model.drawables[0].1.shaders[0].textures, ["hand_diff_000_a_whi"]);
    assert!(model.texture(&model.drawables[1].1, &model.drawables[1].1.shaders[0].textures[0]).is_some());
}

#[test]
fn a_missing_texture_variant_or_component_changes_nothing() {
    let mut model = hands();
    model.choose_gta4_components(&[("hand", 1, 5), ("feet", 0, 0), ("hand", 7, 0)]);
    assert_eq!(model.default_visibility(), [false, true, true]);
    assert_eq!(model.drawables[1].1.shaders[0].textures, ["hand_diff_001_a_whi"]);
    let mut model = hands();
    model.choose_gta4_components(&[("hand", 0, 30)]);
    assert_eq!(model.default_visibility(), [true, false, true]);
}

#[test]
fn vehicles_always_ask_for_vehshare_and_interiors_for_their_own_dictionary() {
    let interior = drawable(vec![shader(1, &["SuperGT_Interior"]), shader(2, &["body"])], Vec::new());
    let drawables = vec![("car".to_owned(), interior)];
    assert_eq!(vehicle_shared_names(&drawables, &[]), ["vehshare.ytd", "vehicles_supergt_interior.ytd"]);
    let external = vec![("vehshare.ytd".to_owned(), dictionary(Vec::new()))];
    assert_eq!(vehicle_shared_names(&drawables, &external), ["vehicles_supergt_interior.ytd"]);
    assert!(vehicle_shared_names(&[], &external).is_empty());
}

#[test]
fn an_interior_dictionary_is_asked_for_once() {
    let a = drawable(vec![shader(1, &["x_interior"])], Vec::new());
    let b = drawable(vec![shader(1, &["X_INTERIOR"])], Vec::new());
    let names = vehicle_shared_names(&[("a".into(), a), ("b".into(), b)], &[]);
    assert_eq!(names, ["vehshare.ytd", "vehicles_x_interior.ytd"]);
}

#[test]
fn a_clothing_file_names_its_diffuse_textures() {
    let prefix = component_diffuse_prefix;
    assert_eq!(prefix("mp_m^P_head_013").as_deref(), Some("mp_m^p_head_diff_013_"));
    assert_eq!(prefix("mp_m^jbib_000_u").as_deref(), Some("mp_m^jbib_diff_000_"));
    assert_eq!(prefix("uppr_002_r").as_deref(), Some("uppr_diff_002_"));
    for stem in ["a_m_y_hipster_01", "player_zero", "013", ""] {
        assert_eq!(prefix(stem), None, "{stem}");
    }
}

#[test]
fn clothing_wears_its_diffuse_texture_whatever_the_model_calls_it() {
    let mut own = drawable(vec![shader(1, &["placeholder"]), shader(2, &["Hat"])], vec![triangle(0)]);
    own.shaders[0].samplers.push((7, "hat_normal".into()));
    own.textures = Some(dictionary(vec![texture("hat", 1, 1, &[1; 4]), texture("hat_normal", 1, 1, &[2; 4])]));
    let mut drawables = vec![("hat_000".to_owned(), own)];
    let worn = dictionary(vec![texture("hat", 1, 1, &[9; 4])]);
    dress_component(&mut drawables, &worn);
    let mut model = LoadedModel::from_drawables(drawables);
    model.add_textures("hat_diff_000_a.ytd".into(), worn);
    let d = &model.drawables[0].1;
    for s in &d.shaders {
        assert_eq!(model.texture(d, s.base_texture().unwrap()).unwrap().data, [9; 4]);
    }
    assert_eq!(d.shaders[0].samplers[1].1, "hat_normal");
    assert!(model.texture(d, "hat_normal").is_some());
}

/// The base textures of clothing whose materials ask for `bases` and that holds `inside`, wearing `variants` in turn.
fn worn_bases(bases: &[&str], inside: &[&str], variants: &[&[&str]]) -> Vec<String> {
    let pictures = |names: &[&str]| dictionary(names.iter().map(|n| texture(n, 1, 1, &[1; 4])).collect());
    let mut d = drawable(bases.iter().map(|b| shader(1, &[*b])).collect(), vec![triangle(0)]);
    d.textures = Some(pictures(inside));
    let mut drawables = vec![("lowr_004_u".to_owned(), d)];
    for names in variants {
        dress_component(&mut drawables, &pictures(names));
    }
    drawables[0].1.shaders.iter().map(|s| s.base_texture().unwrap().to_owned()).collect()
}

#[test]
fn a_variant_leaves_the_pictures_inside_the_model_alone() {
    let strip = ["reflective"];
    assert_eq!(worn_bases(&["lowr_a", "reflective"], &strip, &[&["lowr_a"], &["lowr_b"]]), ["lowr_b", "reflective"]);
    assert_eq!(worn_bases(&["missing", "reflective"], &strip, &[&["lowr_a"]]), ["lowr_a", "reflective"]);
    // Nothing else could show the variant: the first material does.
    assert_eq!(worn_bases(&["jacket"], &["jacket"], &[&["ambulance"], &["police"]]), ["police"]);
    assert_eq!(worn_bases(&["jacket", "logo"], &["jacket", "logo"], &[&["a"], &["b"]]), ["b", "logo"]);
}

#[test]
fn a_variant_of_several_textures_is_matched_by_name_then_by_its_colour_picture() {
    let variant: &[&str] = &["hair_n", "hair", "hair_s", "band"];
    assert_eq!(worn_bases(&["band", "other"], &[], &[variant]), ["band", "hair"]);
}

#[test]
fn the_texture_variants_of_clothing_are_listed_by_letter() {
    let files = ["m^hat_diff_000_b.ytd", "m^hat_000.ydd", "M^Hat_Diff_000_a.YTD", "m^hat_diff_001_a.ytd"];
    let found = component_variants("m^hat_000", strings(&files));
    assert_eq!(
        found,
        [("a".to_owned(), "M^Hat_Diff_000_a.YTD".to_owned()), ("b".to_owned(), "m^hat_diff_000_b.ytd".to_owned())]
    );
    assert!(component_variants("a_m_y_hipster_01", strings(&files)).is_empty());
}

#[test]
fn another_texture_variant_takes_the_place_of_the_worn_one() {
    let mut model =
        LoadedModel::from_drawables(vec![("hat_000".into(), drawable(vec![shader(1, &["x"])], vec![triangle(0)]))]);
    model.variants = ["a", "b"].map(|l| (l.to_owned(), format!("hat_diff_000_{l}.ytd"))).to_vec();
    let worn = |m: &LoadedModel| {
        let d = &m.drawables[0].1;
        m.texture(d, d.shaders[0].base_texture().unwrap()).unwrap().data[0]
    };
    // Variants may call their textures the same or differently.
    for (index, name, shade) in [(0, "hat", 1), (1, "hat", 2), (0, "other", 3)] {
        model.wear(index, dictionary(vec![texture(name, 1, 1, &[shade; 4])]));
        assert_eq!((model.variant, worn(&model), model.external.len()), (index, shade, 1));
        assert!(model.materials[0].textured);
    }
}
