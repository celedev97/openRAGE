use rage_core::hash::joaat;
use rage_formats::drawable::Mesh;

use super::*;

const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

fn bone(name: &str, parent: i16, translation: [f32; 3], rotation: [f32; 4]) -> Bone {
    Bone { name: name.into(), tag: 0, parent, translation, rotation, scale: [1.0; 3] }
}

fn plain(name: &str, parent: i16, translation: [f32; 3]) -> Bone {
    bone(name, parent, translation, [0.0, 0.0, 0.0, 1.0])
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

#[test]
fn drawables_are_named_after_themselves_or_their_number() {
    let called = |n: &str| Drawable { name: n.into(), ..Default::default() };
    let list = named(vec![called("body"), called(""), called("hair")]);
    let names: Vec<&str> = list.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["body", "drawable 1", "hair"]);
    assert!(named(Vec::new()).is_empty());
}

#[test]
fn quaternions_multiply_like_rotations() {
    let identity = [0.0, 0.0, 0.0, 1.0];
    let (i, j) = ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]);
    assert_eq!(turned(identity, i), i);
    assert_eq!(turned(i, identity), i);
    assert_eq!(turned(i, j), [0.0, 0.0, 1.0, 0.0]);
    assert_eq!(turned(j, i), [0.0, 0.0, -1.0, 0.0]);
    assert_eq!(turned(i, i), [0.0, 0.0, 0.0, -1.0]);
}

#[test]
fn a_loose_bone_keeps_its_place_below_its_new_parent() {
    let skeleton = Skeleton {
        bones: vec![
            bone("SKEL_ROOT", -1, [0.0, 0.0, 1.0], [0.0, 0.0, HALF, HALF]),
            plain("SKEL_Head", 0, [0.0, 0.0, 0.5]),
        ],
    };
    let mut loose = plain("GM_Hair", -1, [1.0, 0.0, 1.0]);
    attach(&mut loose, &skeleton, 0);
    assert!(close(&loose.translation, &[0.0, -1.0, 0.0]), "{:?}", loose.translation);
    assert!(close(&loose.rotation, &[0.0, 0.0, -HALF, HALF]), "{:?}", loose.rotation);
}

#[test]
fn attaching_below_a_bone_with_a_parent_undoes_the_whole_chain() {
    let skeleton = Skeleton {
        bones: vec![bone("SKEL_ROOT", -1, [0.0; 3], [0.0, 0.0, HALF, HALF]), plain("SKEL_Head", 0, [0.0, 0.0, 2.0])],
    };
    let mut loose = plain("GM_Hair", -1, [0.0, 0.0, 3.0]);
    attach(&mut loose, &skeleton, 1);
    assert!(close(&loose.translation, &[0.0, 0.0, 1.0]), "{:?}", loose.translation);
    assert!(close(&loose.rotation, &[0.0, 0.0, -HALF, HALF]), "{:?}", loose.rotation);
}

fn base(names: &[(&str, &[&str])]) -> Vec<(String, Skeleton)> {
    names
        .iter()
        .map(|(file, bones)| {
            let bones = bones.iter().map(|b| plain(b, -1, [0.0; 3])).collect();
            (file.to_string(), Skeleton { bones })
        })
        .collect()
}

fn wanted(names: &[&str]) -> HashSet<u32> {
    names.iter().map(|n| joaat(n)).collect()
}

#[test]
fn the_skeleton_with_more_of_the_bones_wins() {
    let bases = base(&[("a.#ft", &["SKEL_Head"]), ("b.#ft", &["SKEL_Head", "SKEL_Neck"])]);
    let best = best_base(&bases, "x.#dd", &wanted(&["SKEL_Head", "SKEL_Neck"])).unwrap();
    assert!(std::ptr::eq(best, &bases[1].1));
}

#[test]
fn of_equal_skeletons_the_one_named_like_the_file_wins() {
    let bases = base(&[("crm_cat.#ft", &["SKEL_Head"]), ("crm_dog.#ft", &["SKEL_Head"])]);
    let best = best_base(&bases, "dog_coat.#dd", &wanted(&["SKEL_Head"])).unwrap();
    assert!(std::ptr::eq(best, &bases[1].1));
    let first = best_base(&bases, "other.#dd", &wanted(&["SKEL_Head"])).unwrap();
    assert!(std::ptr::eq(first, &bases[0].1));
}

#[test]
fn the_sex_in_the_file_name_beats_a_name_alike_when_the_bones_tie() {
    let bases = base(&[("ambient_femalebody.#ft", &["SKEL_Head"]), ("ambient_malebody.#ft", &["SKEL_Head"])]);
    let male = best_base(&bases, "shirt_ma1_00.#dd", &wanted(&["SKEL_Head"])).unwrap();
    assert!(std::ptr::eq(male, &bases[1].1));
    let female = best_base(&bases, "shirt_fb2_00.#dd", &wanted(&["SKEL_Head"])).unwrap();
    assert!(std::ptr::eq(female, &bases[0].1));
}

#[test]
fn without_bases_or_matches_there_is_no_skeleton() {
    assert!(best_base(&[], "x.#dd", &wanted(&["SKEL_Head"])).is_none());
    let bases = base(&[("dog.#ft", &["SKEL_Tail"])]);
    assert!(best_base(&bases, "x.#dd", &wanted(&["SKEL_Head"])).is_none());
    assert!(best_base(&bases, "x.#dd", &HashSet::new()).is_none());
}

#[test]
fn drawables_that_bind_to_their_own_bones_need_no_other_skeleton() {
    let mesh = Mesh { bone_indices: vec![[0, 1, 0, 0]], ..Default::default() };
    let mut drawables = vec![("part".to_owned(), Drawable { meshes: vec![mesh], ..Default::default() })];
    let game = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-game");
    assert!(bind(&game, "shirt_mr1_000.#dd", &mut drawables).is_none());
    assert_eq!(drawables[0].1.meshes[0].bone_indices, [[0, 1, 0, 0]]);
}

#[test]
fn a_game_without_base_skeletons_leaves_the_meshes_unbound() {
    let mesh = Mesh { bone_hashes: vec![joaat("SKEL_Head")], bone_indices: vec![[0, 0, 0, 0]], ..Default::default() };
    let mut drawables = vec![("part".to_owned(), Drawable { meshes: vec![mesh], ..Default::default() })];
    let game = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-game");
    assert!(bind(&game, "shirt_mr1_000.#dd", &mut drawables).is_none());
    assert_eq!(drawables[0].1.meshes[0].bone_hashes, [joaat("SKEL_Head")]);
}

fn body() -> Skeleton {
    Skeleton {
        bones: vec![
            plain("SKEL_ROOT", -1, [0.0; 3]),
            plain("SKEL_Spine", 0, [0.0, 0.0, 1.0]),
            plain("SKEL_Head", 1, [0.0, 0.0, 0.5]),
        ],
    }
}

#[test]
fn a_drawables_own_bones_are_added_below_their_parents_and_its_meshes_follow() {
    let own = Skeleton { bones: vec![plain("SKEL_ROOT", -1, [0.0; 3]), plain("GM_Cape", 0, [0.0, 0.0, 1.2])] };
    let mesh = Mesh { bone_indices: vec![[1, 0, 9, 0]], ..Default::default() };
    let mut drawables =
        vec![("cape".to_owned(), Drawable { meshes: vec![mesh], skeleton: Some(own), ..Default::default() })];
    let mut skeleton = body();
    bind_to(&mut skeleton, &mut drawables);
    assert_eq!(skeleton.bones.len(), 4);
    assert_eq!((skeleton.bones[3].name.as_str(), skeleton.bones[3].parent), ("GM_Cape", 0));
    assert_eq!(drawables[0].1.meshes[0].bone_indices, [[3, 0, 9, 0]]);
}

#[test]
fn a_bone_with_a_known_name_is_not_added_twice() {
    let own = Skeleton { bones: vec![plain("SKEL_Head", -1, [0.0; 3])] };
    let mesh = Mesh { bone_indices: vec![[0, 0, 0, 0]], ..Default::default() };
    let mut drawables =
        vec![("hat".to_owned(), Drawable { meshes: vec![mesh], skeleton: Some(own), ..Default::default() })];
    let mut skeleton = body();
    bind_to(&mut skeleton, &mut drawables);
    assert_eq!(skeleton.bones.len(), 3);
    assert_eq!(drawables[0].1.meshes[0].bone_indices, [[2, 2, 2, 2]]);
}

#[test]
fn weights_on_known_bones_are_made_to_sum_to_one() {
    let mesh = Mesh {
        positions: vec![[0.0; 3]],
        bone_indices: vec![[0, 1, 2, 0]],
        bone_weights: vec![[0.4, 0.4, 0.2, 0.0]],
        bone_hashes: vec![joaat("SKEL_Head"), joaat("SKEL_Spine"), joaat("nobody")],
        ..Default::default()
    };
    let mut drawables = vec![("p".to_owned(), Drawable { meshes: vec![mesh], ..Default::default() })];
    let mut skeleton = body();
    bind_to(&mut skeleton, &mut drawables);
    let mesh = &drawables[0].1.meshes[0];
    assert_eq!(mesh.bone_indices[0][..2], [2, 1]);
    assert!(mesh.bone_hashes.is_empty());
    assert!(close(&mesh.bone_weights[0], &[0.5, 0.5, 0.0, 0.0]));
}

#[test]
fn a_vertex_with_little_weight_on_known_bones_follows_the_nearest_body_bone() {
    let mesh = Mesh {
        positions: vec![[0.0, 0.0, 1.45]],
        bone_indices: vec![[0, 1, 0, 0]],
        bone_weights: vec![[0.2, 0.7, 0.0, 0.0]],
        bone_hashes: vec![joaat("SKEL_Head"), joaat("nobody")],
        ..Default::default()
    };
    let mut drawables = vec![("p".to_owned(), Drawable { meshes: vec![mesh], ..Default::default() })];
    let mut skeleton = body();
    bind_to(&mut skeleton, &mut drawables);
    let mesh = &drawables[0].1.meshes[0];
    assert_eq!((mesh.bone_indices[0], mesh.bone_weights[0]), ([2, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]));
}

#[test]
fn base_skeletons_are_kept_once_read_but_a_failed_read_is_tried_again() {
    let cache: Cache = Mutex::new(None);
    let (game, other) = (Path::new("/game"), Path::new("/other"));
    let calls = std::cell::Cell::new(0);
    let failing = || {
        calls.set(calls.get() + 1);
        Err(anyhow::anyhow!("packs.rpf is not there yet"))
    };
    let found = || {
        calls.set(calls.get() + 1);
        Ok(vec![("ambient_femalebody.#ft".to_owned(), body())])
    };
    assert!(remembered(&cache, game, failing).is_empty());
    assert!(cache.lock().unwrap().is_none(), "a failure is not kept");
    assert_eq!(remembered(&cache, game, found).len(), 1);
    assert_eq!(remembered(&cache, game, failing).len(), 1, "now they are kept");
    assert_eq!(calls.get(), 2);
    // Another game folder is read anew; an archive without skeletons is a result too.
    assert!(remembered(&cache, other, || Ok(Vec::new())).is_empty());
    assert!(remembered(&cache, other, found).is_empty());
    assert_eq!(calls.get(), 2);
}

#[test]
fn an_animals_parts_are_its_body_then_its_head_without_fur_and_finer_copies() {
    let hits = [
        ("crm_coyote_m_00_teeth_00.#dd", "c/teeth"),
        ("crm_coyote_m_00_head_00.#dd", "c/head"),
        ("crm_coyote_m_00_body_00+hi.#dd", "c/body+hi"),
        ("crm_coyote_m_00_fur_body_00.#dd", "c/fur"),
        ("CRM_Coyote_M_00_Body_00.#dd", "c/body"),
        ("crm_coyote_m_00.#ft", "f/skeleton"),
        ("crm_coyote_m_001_body_00.#dd", "c/other"),
    ];
    assert_eq!(part_query("crm_coyote_m_00.#ft"), ("crm_coyote_m_00_".to_owned(), MAX_ANIMAL_PARTS));
    assert_eq!(pick_parts(hits.into_iter(), "crm_coyote_m_00.#ft", 3), ["c/body", "c/head", "c/teeth"]);
    assert_eq!(pick_parts(hits.into_iter(), "crm_coyote_m_00.#ft", 1), ["c/body"]);
}

#[test]
fn a_persons_parts_are_whole_clothes_of_their_sex() {
    let hits = [
        ("fullbodyscuba_mr1_000_compression_ws00_cull_00.#dd", "f/cut"),
        ("fullbodyoveralls_mr1_001_regular_ws00_full.#dd", "f/overalls"),
        ("fullbodyoveralls_mr1_001_regular_ws00_full.#dd", "update/f/overalls"),
        ("fullbodyoveralls_mr1_001_regular_ws00_full+hi.#dd", "f/overalls+hi"),
        ("fullbodyromper_fr1_000_compression_ws00_full.#dd", "f/romper"),
        ("shirtcasual_mr1_000_regular_ws00_full.#dd", "s/shirt"),
        ("fullbodyboilersuit_mr1_000_regular_ws00_full.#dd", "f/boilersuit"),
    ];
    assert_eq!(part_query("ambient_malebody_upper.#ft").0, "fullbody");
    assert_eq!(pick_parts(hits.into_iter(), "ambient_malebody.#ft", 9), ["f/boilersuit", "f/overalls"]);
    assert_eq!(pick_parts(hits.into_iter(), "ambient_femalebody_upper.#ft", 9), ["f/romper"]);
}

#[test]
fn only_whole_people_and_animals_have_a_body_to_put_together() {
    for name in ["ambient_malebody.#ft", "Ambient_FemaleBody.#ft", "crm_coyote_m_00.#ft", "crb_eagle_bald_m_00.#ft"] {
        assert!(has_body(name), "{name}");
    }
    for name in ["ambient_malebody_upper.#ft", "ambient_kidbody.#ft", "ambient_femalexxl.#ft"] {
        assert!(!has_body(name), "{name}");
        assert!(body_parts(Path::new("/no/game"), name).is_empty());
    }
    assert!(assemble(Path::new("/no/game"), "packs.rpf/models/other.rpf/crm_coyote_m_00.#ft", None).unwrap().is_none());
    assert!(assemble(Path::new("/no/game"), &format!("{BASE_SKELETONS}/crm_coyote_m_00.#ft"), None).unwrap().is_none());
}

#[test]
fn a_persons_body_is_head_hands_feet_and_clothes_of_their_sex() {
    let parts = person_parts("fr1");
    assert!(parts.iter().all(|name| name.contains("_fr1_") && name.ends_with(".#dd")));
    assert_eq!(parts[0], "head_fr1_cau_000_m_full.#dd");
    assert_eq!(parts[3], "hand_fr1_000_nude_cull.#dd");
}

#[test]
fn an_animals_body_is_its_default_parts() {
    let stem = "crm_dog_maltese_m_00";
    for part in ["body_00", "head_00", "eye_00", "teeth_00", "upper_tail_00"] {
        assert!(is_default_animal_part(&format!("{stem}_{part}.#dd"), stem), "{part}");
    }
    let others = [
        "body_00+hi",
        "fur_body_long_00",
        "generic_harness_00",
        "collar_03_badgroom",
        "hat_00",
        "body_03_corpse_roadkill",
        "eye_10_css_mmghh_02",
    ];
    for part in others {
        assert!(!is_default_animal_part(&format!("{stem}_{part}.#dd"), stem), "{part}");
    }
    assert!(!is_default_animal_part("crm_dog_maltese_m_001_body_00.#dd", stem));
    assert!(!is_default_animal_part("crm_dog_maltese_m_00.#ft", stem));
}

/// A body with a left calf below the spine.
fn body_with_calf() -> Skeleton {
    let mut skeleton = body();
    skeleton.bones.push(plain("SKEL_L_Calf", 1, [0.2, 0.0, -1.5]));
    skeleton
}

#[test]
fn a_garments_bones_hang_from_the_bodys_bone_they_are_named_after() {
    let skeleton = body_with_calf();
    let places = garment_bones(&skeleton);
    let at = |name: &str| places.get(&rage_core::hash::joaat(name)).copied();
    assert_eq!(at("GM_L01_L_Calf02_CB"), Some(3));
    assert_eq!(at("GM_CULL_L_Knee"), Some(3));
    assert_eq!(at("GM_U02_L_Calf01_O"), Some(3));
    // No such bone in this body, and names outside the scheme.
    assert_eq!(at("GM_L01_R_Calf02_CB"), None);
    assert_eq!(at("GM_L01_C_Pelvis_CF"), None);
    assert_eq!(at("GM_Cape"), None);
}

#[test]
fn a_garments_loose_bone_keeps_its_place_below_the_bone_it_is_named_after() {
    // The file gives it no parent, and its place from the calf.
    let own = Skeleton { bones: vec![plain("GM_L01_L_Calf02_CB", -1, [0.4, 0.0, 0.0])] };
    let mesh = Mesh { bone_indices: vec![[0, 0, 0, 0]], ..Default::default() };
    let mut drawables =
        vec![("suit".to_owned(), Drawable { meshes: vec![mesh], skeleton: Some(own), ..Default::default() })];
    let mut skeleton = body_with_calf();
    bind_to(&mut skeleton, &mut drawables);
    let bone = &skeleton.bones[4];
    assert_eq!((bone.name.as_str(), bone.parent, bone.translation), ("GM_L01_L_Calf02_CB", 3, [0.4, 0.0, 0.0]));
    assert_eq!(drawables[0].1.meshes[0].bone_indices, [[4; 4]]);
}

#[test]
fn a_garments_bone_that_no_file_has_moves_with_the_bodys_bone() {
    let mesh = Mesh {
        positions: vec![[0.0, 0.0, 1.0]],
        bone_hashes: vec![rage_core::hash::joaat("GM_SRFL_L_Calf01_I")],
        bone_indices: vec![[0, 0, 0, 0]],
        bone_weights: vec![[1.0, 0.0, 0.0, 0.0]],
        ..Default::default()
    };
    let mut drawables = vec![("suit".to_owned(), Drawable { meshes: vec![mesh], ..Default::default() })];
    let mut skeleton = body_with_calf();
    bind_to(&mut skeleton, &mut drawables);
    // Not the spine, which is nearest to the vertex.
    assert_eq!(drawables[0].1.meshes[0].bone_indices, [[3; 4]]);
}

#[test]
fn skin_and_cloth_without_a_stored_colour_get_a_plain_one() {
    use rage_formats::drawable::Shader;
    let shader = |textures: &[&str]| Shader {
        name_hash: 1,
        textures: textures.iter().map(|t| (*t).to_owned()).collect(),
        samplers: textures.iter().map(|t| (DIFFUSE_TEX, (*t).to_owned())).chain([(7, "normal".to_owned())]).collect(),
        ..Default::default()
    };
    let part = |name: &str, textures: &[&str]| {
        (name.to_owned(), Drawable { shaders: vec![shader(textures)], ..Default::default() })
    };
    let mut drawables = vec![
        part("hand_mr1_000_nude_cull 0", &["00000000000000aa"]),
        part("head_mr1_cau_000_m_eyes_full 0", &["00000000000000bb"]),
        part("fullbodysport_mr1_000_slim_ws00_full 0", &[]),
    ];
    // Only the eyes' texture is stored.
    let stand_ins = colour_in(&mut drawables, &|name| name == "00000000000000bb", &|_| None);
    let names: Vec<&str> = stand_ins.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["skin (stand-in)", "cloth (stand-in)"]);
    assert_eq!(stand_ins[0].to_rgba().map(|p| p[..4].to_vec()), Some(vec![196, 152, 124, 255]));
    let shaders: Vec<&Shader> = drawables.iter().map(|(_, d)| &d.shaders[0]).collect();
    assert_eq!(shaders[0].textures, ["skin (stand-in)"]);
    assert_eq!(shaders[0].samplers, [(DIFFUSE_TEX, "skin (stand-in)".to_owned()), (7, "normal".to_owned())]);
    assert_eq!(shaders[1].textures, ["00000000000000bb"]);
    assert_eq!(shaders[2].textures, ["cloth (stand-in)"]);
    // Nothing to stand in for: no textures.
    assert!(colour_in(&mut drawables[1..2], &|_| true, &|_| None).is_empty());
}

#[test]
fn skin_wears_what_the_kits_have_for_its_part() {
    use rage_formats::drawable::Shader;
    let part = |name: &str| {
        let shader = Shader {
            name_hash: 1,
            textures: vec!["placeholder".to_owned()],
            samplers: Vec::new(),
            ..Default::default()
        };
        (name.to_owned(), Drawable { shaders: vec![shader], ..Default::default() })
    };
    let mut drawables = vec![
        part("head_mr1_cau_000_m_full 0"),
        part("hand_mr1_000_nude_cull 0"),
        part("feet_mr1_000_nude_cull 0"),
        part("fullbodysport_mr1_000_slim_ws00_full 0"),
    ];
    let skin = |part: &str| match part {
        "head_mr1_cau_000_m_full" => Some(Skin::Texture(0xAB)),
        "hand_mr1_000_nude_cull" => Some(Skin::Colour(0xCD, [1, 2, 3])),
        // A kit's picture for clothes is not used.
        "fullbodysport_mr1_000_slim_ws00_full" => Some(Skin::Texture(0xEF)),
        _ => None,
    };
    let plain = colour_in(&mut drawables, &|_| false, &skin);
    let worn: Vec<&str> = drawables.iter().map(|(_, d)| d.shaders[0].textures[0].as_str()).collect();
    let hand = "00000000000000cd (average colour)";
    assert_eq!(worn, ["00000000000000ab", hand, "skin (stand-in)", "cloth (stand-in)"]);
    assert_eq!(drawables[0].1.shaders[0].samplers, [(DIFFUSE_TEX, "00000000000000ab".to_owned())]);
    // The pools' texture is not among the plain ones.
    let names: Vec<&str> = plain.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, [hand, "skin (stand-in)", "cloth (stand-in)"]);
    assert_eq!(plain[0].to_rgba().map(|p| p[..4].to_vec()), Some(vec![1, 2, 3, 255]));
}

#[test]
fn a_gun_seen_from_far_gives_the_colour_of_its_largest_mesh() {
    use rage_formats::drawable::Shader;
    let shader = |name_hash, texture: &str| Shader {
        name_hash,
        textures: vec![texture.to_owned()],
        samplers: vec![(DIFFUSE_TEX, texture.to_owned())],
        ..Shader::default()
    };
    let mesh = |shader, triangles: usize| Mesh { shader, indices: vec![0; 3 * triangles], ..Mesh::default() };
    let drawable =
        |shaders| Drawable { shaders, meshes: vec![mesh(0, 4), mesh(1, 9), mesh(2, 99)], ..Drawable::default() };
    let copy = drawable(vec![shader(FAR_COPY, "red"), shader(FAR_COPY, "dark"), shader(1, "glass")]);
    assert_eq!(far_colour(&[("w".to_owned(), copy)]).as_deref(), Some("dark"));
    let knife = drawable(vec![shader(1, "a"), shader(1, "b"), shader(1, "c")]);
    assert_eq!(far_colour(&[("w".to_owned(), knife)]), None);
}
