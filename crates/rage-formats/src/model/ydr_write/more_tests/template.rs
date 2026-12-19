use super::super::tests::{template, template_with};
use super::super::*;

#[test]
fn a_drawable_template_has_no_children_dictionary_or_skinning() {
    let t = template(2);
    assert_eq!(entry_hashes(&t).err().map(|e| e.to_string()).as_deref(), Some("not a drawable dictionary"));
    assert!(child_models(&t).is_empty());
    assert!(bones_with_own_models(&t).is_empty());
    assert_eq!(skinned_bones(&t).unwrap(), None);
    assert!(!is_skinned_at(&t, Place::Main).unwrap());
    assert!(is_skinned_at(&t, Place::Child(0)).is_err());
}

#[test]
fn usable_shaders_are_those_with_a_template_geometry() {
    assert_eq!(usable_shaders(&template(2)).unwrap(), [0, 1]);
    assert_eq!(usable_shaders_at(&template(1), Place::Main).unwrap(), [0]);
}

#[test]
fn shader_infos_name_the_colour_texture_and_whether_a_copy_can_take_another() {
    let infos = shader_infos(&template(2)).unwrap();
    assert_eq!(
        infos,
        [
            ShaderInfo { index: 0, texture: Some("orig_tex".into()), takes_texture: true },
            ShaderInfo { index: 1, texture: Some("orig_tex".into()), takes_texture: true },
        ]
    );
}

#[test]
fn a_drawable_is_read_at_its_place() {
    let d = read_at(&template_with(2, true), Place::Main).unwrap();
    assert_eq!(d.meshes.len(), 2);
    assert_eq!(d.shaders.len(), 2);
    assert!(read_at(&template(1), Place::Entry(0)).is_err());
}

#[test]
fn a_written_file_is_read_back_as_the_game_would() {
    let t = template(1);
    let quad = NewMesh {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        indices: vec![0, 1, 2],
        ..Default::default()
    };
    let file = replace_meshes(&t, &[quad]).unwrap();
    let d = read_back(&file).unwrap();
    assert_eq!(d.meshes.len(), 1);
    assert_eq!(d.meshes[0].indices, [0, 1, 2]);
    assert!(read_back(&file[..8]).is_err());
}

#[test]
fn levels_without_template_distances_double_from_fifty_metres() {
    let levels = Levels { list: vec![(Vec::new(), 0.0); 4], template_levels: 0, far: 9998.0 };
    assert_eq!(levels.distances(1), [9998.0; 4]);
    assert_eq!(levels.distances(3), [50.0, 100.0, 9998.0, 9998.0]);
    assert_eq!(levels.distances(4), [50.0, 100.0, 200.0, 9998.0]);
}

#[test]
fn levels_keep_the_templates_distances_except_for_its_last_level() {
    let list = vec![(vec![1], 40.0), (vec![2], 120.0), (Vec::new(), 0.0), (Vec::new(), 0.0)];
    let levels = Levels { list, template_levels: 2, far: 120.0 };
    assert_eq!(levels.distances(2), [40.0, 120.0, 120.0, 120.0]);
    assert_eq!(levels.distances(3), [40.0, 100.0, 120.0, 120.0]);
}

#[test]
fn the_furthest_distance_defaults_when_the_template_has_none() {
    let t = template(1);
    let levels = Levels::read(&t, SYS).unwrap();
    assert_eq!(levels.template_levels, 2);
    assert_eq!(levels.far, 300.0);
    assert_eq!(levels.list[0].1, 50.0);
}
