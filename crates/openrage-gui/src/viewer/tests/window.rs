use slint::Model;

use super::super::*;
use super::support::*;
use crate::util::test_support::{game_folder, game_path, install_app, open_listing};

const SPLASH: &str = "viewer_window_paint";

fn wired_model() -> (Harness, std::sync::Arc<ModelPreview>) {
    rage_formats::shaders::register(rage_core::hash::joaat(SPLASH), "Window paint", [0.5, 0.5, 0.5, 1.0]);
    let preview = model(&[("a", ""), ("b", "")], vec![shader(SPLASH, false)], None);
    let h = harness(Content::Model(preview.clone()));
    refresh_lists(&h.win, &preview, &h.state.borrow().entries);
    wire_parts(&h.main, &h.win, &h.state);
    wire_materials(&h.main, &h.win, &h.state);
    (h, preview)
}

fn view(h: &Harness) -> View {
    h.state.borrow().view
}

#[test]
fn the_window_shows_the_labels_it_was_given() {
    let h = image_harness();
    let labels = Labels {
        heading: "Heading".into(),
        path: "a/b/c.ydr".into(),
        icon: "model".into(),
        tint: slint::Color::from_rgb_u8(1, 2, 3),
        rows: ModelRc::default(),
    };
    fill_window(&h.main, &h.win, labels, &Content::Image(slint::Image::default(), None));
    assert_eq!((h.win.get_heading().as_str(), h.win.get_path().as_str()), ("Heading", "a/b/c.ydr"));
    assert_eq!(h.win.get_icon_name().as_str(), "model");
    assert_eq!(h.win.get_tint(), slint::Color::from_rgb_u8(1, 2, 3));
    assert!(!h.win.get_model_mode());
}

#[test]
fn a_model_window_is_in_model_mode() {
    let h = image_harness();
    let labels = Labels {
        heading: String::new(),
        path: String::new(),
        icon: String::new(),
        tint: slint::Color::default(),
        rows: ModelRc::default(),
    };
    fill_window(&h.main, &h.win, labels, &Content::Model(model(&[], Vec::new(), None)));
    assert!(h.win.get_model_mode());
}

#[test]
fn an_image_window_shows_the_image() {
    let h = image_harness();
    let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(3, 2);
    let labels = Labels {
        heading: String::new(),
        path: String::new(),
        icon: String::new(),
        tint: slint::Color::default(),
        rows: ModelRc::default(),
    };
    fill_window(&h.main, &h.win, labels, &Content::Image(slint::Image::from_rgba8(buffer), None));
    let size = h.win.get_image().size();
    assert_eq!((size.width, size.height), (3, 2));
}

#[test]
fn dragging_turns_the_view_and_stops_short_of_the_poles() {
    let h = image_harness();
    wire_orbit(&h.win, &h.state);
    let before = view(&h);
    h.win.invoke_orbit(10.0, 20.0);
    let after = view(&h);
    assert!((after.yaw - (before.yaw - 0.1)).abs() < 1e-6);
    assert!((after.pitch - (before.pitch + 0.2)).abs() < 1e-6);
    h.win.invoke_orbit(0.0, 1e6);
    assert_eq!(view(&h).pitch, MAX_PITCH);
    h.win.invoke_orbit(0.0, -1e6);
    assert_eq!(view(&h).pitch, -MAX_PITCH);
}

#[test]
fn the_wheel_zooms_within_limits() {
    let h = image_harness();
    wire_zoom(&h.win, &h.state);
    let before = view(&h).zoom;
    h.win.invoke_zoom(120.0);
    assert!((view(&h).zoom - before * ZOOM_PER_NOTCH).abs() < 1e-5);
    h.win.invoke_zoom(1e5);
    assert_eq!(view(&h).zoom, 20.0);
    h.win.invoke_zoom(-1e5);
    assert_eq!(view(&h).zoom, 0.2);
}

#[test]
fn looking_along_an_axis_sets_the_angles_and_leaves_fly_mode() {
    let h = image_harness();
    wire_fly(&h.win, &h.state);
    h.win.set_fly_mode(true);
    h.win.invoke_look_along(1);
    assert!(!h.win.get_fly_mode());
    assert_eq!((view(&h).yaw, view(&h).pitch), (std::f32::consts::FRAC_PI_2, 0.0));
    h.win.invoke_look_along(2);
    assert_eq!(view(&h).pitch, 1.5);
}

#[test]
fn the_view_is_reset_by_the_button_and_by_the_r_key() {
    let h = image_harness();
    wire_orbit(&h.win, &h.state);
    wire_fly(&h.win, &h.state);
    wire_reset_view(&h.win, &h.state);
    let default = View::default();
    for reset in [|w: &ViewerWindow| w.invoke_reset_view(), |w: &ViewerWindow| w.invoke_key_down("R".into(), false)] {
        h.win.invoke_orbit(50.0, 50.0);
        assert_ne!(view(&h).yaw, default.yaw);
        reset(&h.win);
        assert_eq!((view(&h).yaw, view(&h).pitch, view(&h).zoom), (default.yaw, default.pitch, default.zoom));
        assert!(!h.win.get_fly_mode());
    }
}

#[test]
fn flying_needs_a_model() {
    let h = image_harness();
    wire_fly(&h.win, &h.state);
    h.win.invoke_toggle_fly();
    h.win.invoke_key_down("f".into(), false);
    h.win.invoke_key_down("w".into(), false);
    assert!(h.state.borrow().fly.is_none() && !h.state.borrow().timer.running());
    assert!(!h.win.get_fly_mode());
}

#[test]
fn losing_the_focus_stops_the_fly_timer() {
    let h = image_harness();
    wire_fly(&h.win, &h.state);
    h.win.invoke_focus_lost();
    h.win.invoke_key_up("w".into(), false);
    assert!(!h.state.borrow().timer.running());
}

#[test]
fn hiding_a_part_hides_it_in_the_model_and_in_the_list() {
    let (h, preview) = wired_model();
    h.win.invoke_part_toggled(1, false);
    assert_eq!(preview.look.read().unwrap().parts, [true, false]);
    assert!(!h.win.get_parts().row_data(1).unwrap().visible);
    h.win.invoke_part_toggled(9, false);
    assert_eq!(preview.look.read().unwrap().parts, [true, false]);
}

#[test]
fn all_parts_are_shown_or_hidden_at_once() {
    let (h, preview) = wired_model();
    h.win.invoke_all_parts(false);
    assert_eq!(preview.look.read().unwrap().parts, [false, false]);
    assert!(h.win.get_parts().iter().all(|r| !r.visible));
    h.win.invoke_all_parts(true);
    assert_eq!(preview.look.read().unwrap().parts, [true, true]);
}

#[test]
fn a_material_is_hidden_and_coloured_from_the_list() {
    let (h, preview) = wired_model();
    h.win.invoke_material_visible(0, false);
    assert!(!preview.look.read().unwrap().materials[0].visible);
    assert!(!h.win.get_materials().row_data(0).unwrap().visible);
    h.win.invoke_material_color(0, slint::Color::from_rgb_u8(255, 0, 51));
    assert_eq!(preview.look.read().unwrap().materials[0].tint, [1.0, 0.0, 0.2, 1.0]);
    assert_eq!(h.win.get_materials().row_data(0).unwrap().color, slint::Color::from_rgb_u8(255, 0, 51));
}

#[test]
fn a_colour_typed_as_hex_is_applied_and_a_bad_one_is_ignored() {
    let (h, preview) = wired_model();
    h.win.invoke_material_hex(0, "#00FF00".into());
    assert_eq!(preview.look.read().unwrap().materials[0].tint, [0.0, 1.0, 0.0, 1.0]);
    h.win.invoke_material_hex(0, "#nothex".into());
    assert_eq!(preview.look.read().unwrap().materials[0].tint, [0.0, 1.0, 0.0, 1.0]);
}

#[test]
fn a_material_colour_is_reset_to_its_default() {
    let (h, preview) = wired_model();
    h.win.invoke_material_hex(0, "#00FF00".into());
    h.win.invoke_material_reset(0);
    assert_eq!(preview.look.read().unwrap().materials[0].tint, [0.5, 0.5, 0.5, 1.0]);
    assert_eq!(h.win.get_materials().row_data(0).unwrap().color, slint::Color::from_rgb_u8(128, 128, 128));
}

#[test]
fn the_textures_tab_lists_what_the_model_uses() {
    let preview = model(&[("a", "")], vec![shader("tab_textured", true), shader("tab_plain", false)], None);
    let h = harness(Content::Model(preview.clone()));
    h.win.set_path("x64e.rpf/props/a.ydr".into());
    texture_list::show(&h.win, &preview);
    let rows: Vec<(String, i32, bool)> =
        h.win.get_texture_rows().iter().map(|r| (r.name.to_string(), r.kind, r.located)).collect();
    // The test model shares its texture: shown as shared, with no file to go to.
    assert_eq!(rows, [("tab_textured_tex".to_owned(), 3, false)]);
    assert_eq!(h.win.get_textures_missing(), 0);
    texture_list::wire(&h.main, &h.win, &h.state);
    h.win.invoke_open_texture(7);
    h.win.invoke_reveal_texture(-1);
    assert_eq!(h.win.get_texture_rows().row_count(), 1);
}

#[test]
fn tabs_with_nothing_to_show_are_left_out() {
    let preview = model(&[("a", "")], vec![shader("tabs_textured", true)], None);
    let h = harness(Content::Model(preview.clone()));
    h.win.set_rows(ModelRc::new(VecModel::from(vec![crate::InfoRow::default()])));
    // No textures listed yet and no skeleton: the Textures and Animation tabs fall back to Details.
    h.win.set_panel_tab(3);
    assert_eq!(h.win.get_shown_tab(), 0);
    h.win.set_panel_tab(ANIMATION_TAB);
    assert_eq!(h.win.get_shown_tab(), 0);
    texture_list::show(&h.win, &preview);
    h.win.set_panel_tab(3);
    assert_eq!(h.win.get_shown_tab(), 3);
    h.win.set_has_skeleton(true);
    h.win.set_panel_tab(ANIMATION_TAB);
    assert_eq!(h.win.get_shown_tab(), ANIMATION_TAB);
}

/// Clicks the middle of the element with one of these accessible labels (the
/// English text or its translation, whichever language the tests run in).
fn click_label(win: &ViewerWindow, labels: &[&str]) {
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{PointerEventButton, WindowEvent};
    // Instantiates what the last property changes made appear.
    win.window().dispatch_event(WindowEvent::PointerMoved { position: slint::LogicalPosition::new(1.0, 1.0) });
    // The card, not its title (both carry the label).
    let e = labels
        .iter()
        .flat_map(|label| ElementHandle::find_by_accessible_label(win, label))
        .max_by(|a, b| a.size().width.total_cmp(&b.size().width))
        .unwrap_or_else(|| {
            let near: Vec<String> = i_slint_backend_testing::ElementQuery::from_root(win)
                .find_all()
                .into_iter()
                .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
                .filter(|l| !l.is_empty())
                .collect();
            panic!("no {labels:?} in {near:?}")
        });
    let (p, s) = (e.absolute_position(), e.size());
    let position = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
    let button = PointerEventButton::Left;
    win.window().dispatch_event(WindowEvent::PointerMoved { position });
    win.window().dispatch_event(WindowEvent::PointerPressed { position, button });
    win.window().dispatch_event(WindowEvent::PointerReleased { position, button });
}

#[test]
fn a_dropdown_of_the_viewer_opens_on_a_click_and_is_chosen_with_the_keyboard() {
    let (h, _) = wired_model();
    h.win.window().set_size(slint::LogicalSize::new(1200.0, 800.0));
    h.win.show().unwrap();
    let names: Vec<slint::SharedString> = ["one", "two", "three"].map(Into::into).into();
    h.win.set_liveries(ModelRc::new(VecModel::from(names)));
    h.win.set_livery_index(0);
    h.win.set_model_mode(true);
    h.win.set_show_info(true);
    h.win.set_panel_tab(2);
    let chosen = Rc::new(Cell::new(-1));
    let c = chosen.clone();
    h.win.on_livery_selected(move |i| c.set(i));
    let key = |k: slint::platform::Key| {
        h.win.window().dispatch_event(slint::platform::WindowEvent::KeyPressed { text: k.into() });
        h.win.window().dispatch_event(slint::platform::WindowEvent::KeyReleased { text: k.into() });
    };
    click_label(&h.win, &["Livery", "Lackierung"]);
    key(slint::platform::Key::DownArrow);
    key(slint::platform::Key::DownArrow);
    key(slint::platform::Key::Return);
    assert_eq!((h.win.get_livery_index(), chosen.get()), (2, 2), "chosen in the open list");
    // Closed again, the field still has the keyboard.
    key(slint::platform::Key::UpArrow);
    assert_eq!((h.win.get_livery_index(), chosen.get()), (1, 1), "chosen in the closed field");
    h.win.hide().unwrap();
}

#[test]
fn one_click_chooses_what_to_export() {
    let (h, _) = wired_model();
    h.win.window().set_size(slint::LogicalSize::new(1200.0, 800.0));
    h.win.show().unwrap();
    h.win.set_export_open(true);
    click_label(&h.win, &["Picture of the view", "Bild der Ansicht"]);
    assert_eq!(h.win.get_export_kind(), 1, "the picture after one click");
    click_label(&h.win, &["3D model", "3D-Modell"]);
    assert_eq!(h.win.get_export_kind(), 0, "the model after one click");
    h.win.hide().unwrap();
}

#[test]
fn only_a_texture_offers_the_export_to_dds() {
    let h = image_harness();
    let labels = || Labels {
        heading: String::new(),
        path: String::new(),
        icon: String::new(),
        tint: slint::Color::default(),
        rows: ModelRc::default(),
    };
    fill_window(&h.main, &h.win, labels(), &Content::Image(slint::Image::default(), None));
    assert!(!h.win.get_can_export_dds());
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "common.rpf/textures/test.ytd");
    crate::with_app(|a| a.selected = Some(0));
    let texture = crate::with_app(|a| TextureFile::selected(a));
    assert!(texture.is_some());
    fill_window(&h.main, &h.win, labels(), &Content::Image(slint::Image::default(), texture));
    assert!(h.win.get_can_export_dds());
}

#[test]
fn a_variant_that_cannot_be_read_leaves_the_worn_one_chosen() {
    let mut preview = model(&[("hat_000", "")], Vec::new(), None);
    let loaded = &mut std::sync::Arc::get_mut(&mut preview).unwrap().loaded;
    loaded.variants = ["a", "b"].map(|l| (l.to_owned(), format!("hat_diff_000_{l}.ytd"))).to_vec();
    let h = harness(Content::Model(preview));
    wire_options(&h.win, &h.state);
    assert_eq!(h.win.get_texture_variants().iter().collect::<Vec<_>>(), ["a", "b"]);
    h.win.set_texture_variant_index(1);
    h.win.invoke_texture_variant_selected(1);
    assert_eq!(h.win.get_texture_variant_index(), 0);
    assert!(!h.win.get_texture_status().is_empty());
}
