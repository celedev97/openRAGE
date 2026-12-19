use std::cell::Cell;

use slint::{Model, ModelRc, VecModel};

use super::super::*;
use super::support::*;

const PAINT: &str = "viewer_test_paint";
const CLOTH: &str = "viewer_test_cloth";

fn coloured_shaders() -> Vec<rage_formats::drawable::Shader> {
    rage_formats::shaders::register(rage_core::hash::joaat(PAINT), "Test paint", [1.0, 0.0, 0.2, 1.0]);
    vec![shader(PAINT, false), shader(CLOTH, true)]
}

fn shape(entries: &[(String, i32, PartEntry)]) -> Vec<(&str, i32, Vec<usize>)> {
    entries
        .iter()
        .map(|(name, level, entry)| {
            let parts = match entry {
                PartEntry::Part(p) => vec![*p],
                PartEntry::Group(ps) => ps.clone(),
            };
            (name.as_str(), *level, parts)
        })
        .collect()
}

#[test]
fn six_digit_colours_are_read_with_or_without_a_hash() {
    assert_eq!(parse_hex("#FF8000"), Some([1.0, 128.0 / 255.0, 0.0]));
    assert_eq!(parse_hex("00ff00"), Some([0.0, 1.0, 0.0]));
    assert_eq!(parse_hex("  #0000ff \n"), Some([0.0, 0.0, 1.0]));
}

#[test]
fn colours_of_the_wrong_length_or_with_other_characters_are_refused() {
    for text in ["", "#", "fff", "#12345", "#1234567", "gg0000", "#12 456", "12345é"] {
        assert_eq!(parse_hex(text), None, "{text:?}");
    }
}

#[test]
fn groups_of_several_parts_get_a_row_with_their_parts_below() {
    let parts = [("wheel_b", "Wheels"), ("wheel_a", "Wheels"), ("body", ""), ("mirror", "")];
    let entries = part_entries(&model(&parts, Vec::new(), None).loaded);
    assert_eq!(
        shape(&entries),
        [
            ("Wheels", 0, vec![1, 0]),
            ("wheel_a", 1, vec![1]),
            ("wheel_b", 1, vec![0]),
            ("body", 0, vec![2]),
            ("mirror", 0, vec![3]),
        ]
    );
}

#[test]
fn a_group_of_one_part_is_one_row_named_after_both() {
    let parts = [("glass", "Glass"), ("lamp", "lamp"), ("door", "")];
    let entries = part_entries(&model(&parts, Vec::new(), None).loaded);
    assert_eq!(shape(&entries), [("Glass · glass", 0, vec![0]), ("lamp", 0, vec![1]), ("door", 0, vec![2])]);
}

#[test]
fn a_model_without_parts_has_no_rows() {
    assert!(part_entries(&model(&[], Vec::new(), None).loaded).is_empty());
}

#[test]
fn a_changed_look_is_written_to_the_model() {
    let preview = model(&[("a", ""), ("b", "")], coloured_shaders(), None);
    let state = state(Content::Model(preview.clone()));
    change_look(&state.borrow(), |look| look.parts[1] = false);
    assert_eq!(preview.look.read().unwrap().parts, [true, false]);
}

#[test]
fn changing_the_look_of_an_image_does_nothing() {
    let state = state(Content::Image(slint::Image::default(), None));
    let called = Cell::new(false);
    change_look(&state.borrow(), |_| called.set(true));
    set_tint(&state.borrow(), 0, Some([1.0; 3]));
    assert!(!called.get());
}

#[test]
fn a_material_gets_the_colour_with_full_opacity_and_back_its_default() {
    let preview = model(&[("a", "")], coloured_shaders(), None);
    let state = state(Content::Model(preview.clone()));
    set_tint(&state.borrow(), 0, Some([0.1, 0.2, 0.3]));
    assert_eq!(preview.look.read().unwrap().materials[0].tint, [0.1, 0.2, 0.3, 1.0]);
    set_tint(&state.borrow(), 0, None);
    assert_eq!(preview.look.read().unwrap().materials[0].tint, [1.0, 0.0, 0.2, 1.0]);
}

#[test]
fn a_textured_material_goes_back_to_white() {
    let preview = model(&[("a", "")], coloured_shaders(), None);
    let state = state(Content::Model(preview.clone()));
    set_tint(&state.borrow(), 1, Some([0.5; 3]));
    set_tint(&state.borrow(), 1, None);
    assert_eq!(preview.look.read().unwrap().materials[1].tint, [1.0; 4]);
}

#[test]
fn a_colour_for_a_material_that_does_not_exist_changes_nothing() {
    let preview = model(&[("a", "")], coloured_shaders(), None);
    let before = preview.look.read().unwrap().clone();
    let state = state(Content::Model(preview.clone()));
    set_tint(&state.borrow(), 7, Some([0.0; 3]));
    set_tint(&state.borrow(), -1, Some([0.0; 3]));
    assert_eq!(*preview.look.read().unwrap(), before);
}

#[test]
fn rows_are_updated_in_place_when_their_number_stays() {
    let rows = std::rc::Rc::new(VecModel::from(vec![1, 2, 3]));
    let set_called = Cell::new(false);
    update_model(ModelRc::from(rows.clone()), vec![1, 5, 3], |_| set_called.set(true));
    assert!(!set_called.get());
    assert_eq!(rows.iter().collect::<Vec<_>>(), [1, 5, 3]);
}

#[test]
fn a_different_number_of_rows_replaces_the_model() {
    let rows = std::rc::Rc::new(VecModel::from(vec![1, 2, 3]));
    let replaced = std::cell::RefCell::new(None);
    update_model(ModelRc::from(rows.clone()), vec![4, 5], |m| *replaced.borrow_mut() = Some(m));
    assert_eq!(rows.iter().collect::<Vec<_>>(), [1, 2, 3]);
    let new = replaced.into_inner().expect("a new model");
    assert_eq!(new.iter().collect::<Vec<_>>(), [4, 5]);
}

#[test]
fn the_lists_of_a_window_show_the_parts_and_materials_of_the_model() {
    let h = image_harness();
    let parts = [("wheel_a", "Wheels"), ("wheel_b", "Wheels"), ("body", "")];
    let preview = model(&parts, coloured_shaders(), None);
    preview.look.write().unwrap().parts[1] = false;
    let entries = part_entries(&preview.loaded);
    refresh_lists(&h.win, &preview, &entries);
    let rows: Vec<(String, bool, i32, i32)> =
        h.win.get_parts().iter().map(|r| (r.name.to_string(), r.visible, r.level, r.count)).collect();
    assert_eq!(
        rows,
        [
            ("Wheels".to_owned(), true, 0, 2),
            ("wheel_a".to_owned(), true, 1, 0),
            ("wheel_b".to_owned(), false, 1, 0),
            ("body".to_owned(), true, 0, 0),
        ]
    );
    let materials: Vec<(String, bool, bool)> =
        h.win.get_materials().iter().map(|m| (m.label.to_string(), m.visible, m.textured)).collect();
    assert_eq!(
        materials,
        [("Test paint".to_owned(), true, false), (format!("Shader {:08x}", rage_core::hash::joaat(CLOTH)), true, true)]
    );
    assert_eq!(h.win.get_materials().row_data(0).unwrap().color, slint::Color::from_rgb_u8(255, 0, 51));
}

#[test]
fn a_group_is_shown_while_any_of_its_parts_is() {
    let h = image_harness();
    let preview = model(&[("a", "G"), ("b", "G")], Vec::new(), None);
    preview.look.write().unwrap().parts = vec![false, false];
    refresh_lists(&h.win, &preview, &part_entries(&preview.loaded));
    assert!(h.win.get_parts().iter().all(|r| !r.visible));
    preview.look.write().unwrap().parts[1] = true;
    refresh_lists(&h.win, &preview, &part_entries(&preview.loaded));
    assert_eq!(h.win.get_parts().iter().map(|r| r.visible).collect::<Vec<_>>(), [true, false, true]);
}

#[test]
fn fps_is_the_rate_of_one_picture_and_then_smoothed() {
    let first = smooth_fps(0.0, Duration::from_millis(20));
    assert!((first - 50.0).abs() < 0.01);
    let next = smooth_fps(first, Duration::from_millis(10));
    assert!(next > 50.0 && next < 100.0);
    assert!(smooth_fps(0.0, Duration::ZERO).is_finite());
}

/// An ambulance whose livery layer shows the first of its two signs.
fn ambulance() -> Arc<ModelPreview> {
    let mut paint = shader(CLOTH, true);
    paint.samplers.push((rage_formats::drawable::param::DIFFUSE_TEX2, "ambulance_sign_1".into()));
    paint.textures.push("ambulance_sign_1".into());
    let body = rage_formats::drawable::Drawable { shaders: vec![paint], ..Default::default() };
    let mut loaded = openrage_app::models::LoadedModel::from_drawables(vec![("ambulance".into(), body)]);
    let pictures = [format!("{CLOTH}_tex"), "ambulance_sign_1".into(), "ambulance_sign_2".into()];
    loaded.set_shared(pictures.iter().map(|n| Arc::new(texture(n))).collect());
    loaded.liveries = openrage_app::models::Liveries {
        names: vec!["ambulance_sign_1".into(), "ambulance_sign_2".into()],
        current: 0,
    };
    Arc::new(crate::model_preview(loaded))
}

#[test]
fn the_livery_list_shows_only_a_choice() {
    let h = harness(Content::Model(ambulance()));
    show_liveries(&h.win, &h.state.borrow().model().unwrap().loaded);
    let names: Vec<String> = h.win.get_liveries().iter().map(|n| n.to_string()).collect();
    assert_eq!(names, ["ambulance_sign_1", "ambulance_sign_2"]);
    assert_eq!(h.win.get_livery_index(), 0);

    let mut one = ambulance().loaded.clone();
    one.liveries.names.truncate(1);
    show_liveries(&h.win, &one);
    assert_eq!(h.win.get_liveries().row_count(), 0);
}

#[test]
fn choosing_a_livery_swaps_its_picture_and_keeps_the_look() {
    let h = harness(Content::Model(ambulance()));
    change_look(&h.state.borrow(), |look| look.materials[0].tint = [0.5, 0.5, 0.5, 1.0]);
    let before = Arc::clone(h.state.borrow().model().unwrap());
    set_livery(&h.win.as_weak(), &h.state, 1);
    let st = h.state.borrow();
    let after = st.model().unwrap();
    assert!(!Arc::ptr_eq(&before, after), "the viewer shows the model with the other livery");
    assert_eq!(after.loaded.liveries.current, 1);
    assert_eq!(after.loaded.drawables[0].1.shaders[0].overlay_texture(), Some("ambulance_sign_2"));
    assert_eq!(after.look.read().unwrap().materials[0].tint, [0.5, 0.5, 0.5, 1.0]);
    // The base picture is not decoded again.
    let [old_base, ..] = before.materials.pictures(0, 0);
    let [new_base, new_livery, ..] = after.materials.pictures(0, 0);
    assert!(Arc::ptr_eq(old_base.unwrap(), new_base.unwrap()));
    assert!(new_livery.is_some());
    drop(st);
    // The livery shown already changes nothing.
    let shown = Arc::clone(h.state.borrow().model().unwrap());
    set_livery(&h.win.as_weak(), &h.state, 1);
    assert!(Arc::ptr_eq(&shown, h.state.borrow().model().unwrap()));
}
