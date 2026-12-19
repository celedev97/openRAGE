use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::util::test_support::*;

fn show(vpath: &str, location: Location, items: Vec<Item>) {
    install_app(None);
    show_items(vpath, location, items);
}

fn disk() -> Location {
    Location::Disk(PathBuf::new())
}

#[test]
fn theme_names_and_modes_round_trip() {
    for (mode, name) in [(0, "system"), (1, "light"), (2, "dark")] {
        assert_eq!(theme_name(mode), name);
        assert_eq!(theme_mode(Some(name)), mode);
    }
    assert_eq!(theme_name(7), "system");
    assert_eq!(theme_mode(None), 0);
    assert_eq!(theme_mode(Some("purple")), 0);
}

#[test]
fn view_names_and_modes_round_trip() {
    for (mode, name) in [(0, "list"), (1, "icons"), (2, "large-icons")] {
        assert_eq!(view_name(mode), name);
        assert_eq!(view_mode(Some(name)), mode);
    }
    assert_eq!(view_name(9), "list");
    assert_eq!(view_mode(None), 0);
    assert_eq!(view_mode(Some("tiles")), 0);
}

#[test]
fn a_row_is_found_through_the_visible_order() {
    show("a", disk(), vec![item("first", ItemKind::File), item("second", ItemKind::Dir)]);
    with_app(|a| a.visible = vec![1, 0]);
    assert_eq!(with_row(0, |_, i| Some(i.name.clone())).as_deref(), Some("second"));
    assert_eq!(with_row(1, |l, i| Some(format!("{}:{}", l.vpath, i.name))).as_deref(), Some("a:first"));
    assert_eq!(with_row(2, |_, i| Some(i.name.clone())), None);
    assert_eq!(with_row(-1, |_, i| Some(i.name.clone())), None);
}

#[test]
fn a_row_without_a_listing_is_not_found() {
    install_app(None);
    assert_eq!(with_row(0, |_, _| Some(1)), None);
    assert!(!row_matches(0, |_| true));
    assert_eq!(row_vpath(0), None);
}

#[test]
fn row_matches_asks_the_predicate_about_the_item() {
    show("a", disk(), vec![item("x.txt", ItemKind::File), item("y", ItemKind::Dir)]);
    assert!(row_matches(0, |i| i.kind == ItemKind::File));
    assert!(!row_matches(1, |i| i.kind == ItemKind::File));
    assert!(!row_matches(5, |_| true));
}

#[test]
fn the_path_of_a_row_is_its_folder_joined_with_its_name_unless_it_is_a_hit() {
    show(
        "a/b",
        disk(),
        vec![
            item("x.txt", ItemKind::File),
            Item { vpath: Some("z/hit.txt".into()), ..item("hit.txt", ItemKind::File) },
        ],
    );
    assert_eq!(row_vpath(0).as_deref(), Some("a/b/x.txt"));
    assert_eq!(row_vpath(1).as_deref(), Some("z/hit.txt"));
    assert_eq!(row_vpath(2), None);
    assert_eq!(row_vpath_if(0, |i| i.name == "x.txt").as_deref(), Some("a/b/x.txt"));
    assert_eq!(row_vpath_if(0, |i| i.name == "other"), None);
    show("", disk(), vec![item("root.txt", ItemKind::File)]);
    assert_eq!(row_vpath(0).as_deref(), Some("root.txt"));
}

#[test]
fn a_row_that_opens_like_a_folder_leads_to_its_path() {
    show(
        "a",
        disk(),
        vec![
            item("dir", ItemKind::Dir),
            item("x.rpf", ItemKind::Archive),
            item("props.ytd", ItemKind::Resource),
            item("sounds.awc", ItemKind::File),
            item("plain.txt", ItemKind::File),
            item("props.ytd", ItemKind::File),
        ],
    );
    let targets: Vec<_> = (0..6).map(open_target).collect();
    assert_eq!(
        targets,
        [
            Some("a/dir".to_owned()),
            Some("a/x.rpf".to_owned()),
            Some("a/props.ytd".to_owned()),
            Some("a/sounds.awc".to_owned()),
            None,
            None
        ]
    );
    assert_eq!(open_target(9), None);
}

#[test]
fn a_hit_leads_to_its_own_path_or_the_folder_of_a_removed_one() {
    show(
        "?x",
        Location::Search { query: "x".into(), summary: String::new() },
        vec![
            Item { vpath: Some("a.rpf/b/c.txt".into()), ..item("c.txt", ItemKind::File) },
            Item {
                vpath: Some("a.rpf/b/gone.txt".into()),
                mark: Some(Mark::Removed),
                ..item("gone.txt", ItemKind::File)
            },
        ],
    );
    assert_eq!(open_target(0).as_deref(), Some("a.rpf/b/c.txt"));
    assert_eq!(open_target(1).as_deref(), Some("a.rpf/b"));
}

#[test]
fn history_rows_lead_nowhere() {
    show(
        "!history",
        Location::History,
        vec![Item { vpath: Some("a.rpf".into()), ..item("Created a.rpf", ItemKind::Archive) }],
    );
    assert_eq!(open_target(0), None);
}

#[test]
fn rows_that_are_not_special_are_not_handled_by_the_open_chain() {
    show("a", disk(), vec![item("plain.bin", ItemKind::File), item("data", ItemKind::Dir)]);
    let ui = headless();
    for row in 0..2 {
        assert!(!open_sound_row(&ui, row));
        assert!(!open_scene_row(&ui, row));
        assert!(!open_document_row(&ui, row));
        assert!(!open_video_row(&ui, row));
        assert!(!open_audio_container_row(&ui, row));
        assert!(!open_clip_dictionary_row(&ui, row));
        assert!(!open_viewable_row(&ui, row));
    }
}

#[test]
fn a_container_is_not_opened_in_the_viewer() {
    show("a", disk(), vec![item("props.ytd", ItemKind::Resource), item("tex.dds", ItemKind::File)]);
    let ui = headless();
    assert!(!open_viewable_row(&ui, 0), "a texture dictionary opens like a folder");
    assert!(is_viewable(&with_row(1, |_, i| Some(i.clone())).unwrap()));
}

#[test]
fn a_clip_dictionary_without_suggestions_is_handled_and_selected() {
    show("a", disk(), vec![item("walk.ycd", ItemKind::Resource)]);
    let ui = headless();
    ui.set_file_selected(0);
    assert!(open_clip_dictionary_row(&ui, 0));
}

#[test]
fn an_audio_container_still_decoding_plays_when_ready() {
    show("a", disk(), vec![item("sounds.awc", ItemKind::File)]);
    let ui = headless();
    ui.set_file_selected(0);
    assert!(!open_audio_container_row(&ui, 0));
    assert!(!with_app(|a| a.play_when_ready));
    ui.set_preview_loading(true);
    assert!(open_audio_container_row(&ui, 0));
    assert!(with_app(|a| a.play_when_ready));
}

#[test]
fn a_hit_that_is_an_audio_container_is_not_played_in_place() {
    show("a", disk(), vec![Item { vpath: Some("x/s.awc".into()), ..item("s.awc", ItemKind::File) }]);
    let ui = headless();
    ui.set_file_selected(0);
    ui.set_preview_loading(true);
    assert!(!open_audio_container_row(&ui, 0));
}

#[test]
fn a_nameless_file_still_loading_may_turn_out_to_be_a_video() {
    show("a", disk(), vec![item("0001", ItemKind::File), item("named.bin", ItemKind::File)]);
    let ui = headless();
    ui.set_file_selected(0);
    assert!(!open_video_row(&ui, 0));
    ui.set_preview_loading(true);
    assert!(open_video_row(&ui, 0));
    assert!(with_app(|a| a.play_when_ready));
    with_app(|a| a.play_when_ready = false);
    ui.set_file_selected(1);
    assert!(!open_video_row(&ui, 1));
    assert!(!with_app(|a| a.play_when_ready));
}

type Calls = Rc<RefCell<Vec<String>>>;

fn wired(ui: &AppWindow) -> Calls {
    let calls: Calls = Rc::default();
    let log = |name: &'static str, calls: &Calls| {
        let calls = Rc::clone(calls);
        move || calls.borrow_mut().push(name.to_owned())
    };
    ui.on_extract_selected(log("extract", &calls));
    ui.on_archive_replace(log("replace", &calls));
    ui.on_archive_rename(log("rename", &calls));
    ui.on_archive_delete(log("delete", &calls));
    ui.on_trash_selected(log("trash", &calls));
    ui.on_texture_replace(log("texture-replace", &calls));
    ui.on_texture_remove(log("texture-remove", &calls));
    ui.on_uninstall_group(log("uninstall", &calls));
    let opened = Rc::clone(&calls);
    ui.on_file_open(move |row| opened.borrow_mut().push(format!("open {row}")));
    calls
}

fn act(ui: &AppWindow, row: usize, action: &str) {
    ui.set_file_selected(row as i32);
    row_action(ui, row, action);
}

#[test]
fn context_menu_actions_reach_the_matching_callbacks() {
    show("a", disk(), vec![item("x.txt", ItemKind::File), item("y.txt", ItemKind::File)]);
    let ui = headless();
    let calls = wired(&ui);
    for (action, row) in [("open", 1), ("extract", 0), ("replace", 0), ("rename", 0), ("delete", 0), ("uninstall", 0)] {
        act(&ui, row, action);
    }
    assert_eq!(*calls.borrow(), ["open 1", "extract", "replace", "rename", "delete", "uninstall"]);
}

#[test]
fn replace_and_delete_mean_textures_when_a_dictionary_is_open() {
    show("a", disk(), vec![item("alpha", ItemKind::Texture)]);
    let ui = headless();
    let calls = wired(&ui);
    ui.set_texture_mode(true);
    act(&ui, 0, "replace");
    act(&ui, 0, "delete");
    assert_eq!(*calls.borrow(), ["texture-replace", "texture-remove"]);
}

#[test]
fn deleting_or_trashing_a_marked_row_works_on_all_rows_selected_together() {
    show("a", disk(), vec![item("x.txt", ItemKind::File), item("y.txt", ItemKind::File), item("z", ItemKind::Dir)]);
    let ui = headless();
    let calls = wired(&ui);
    marks::mark_all(&ui);
    row_action(&ui, 1, "trash");
    assert_eq!(ui.get_marked_count(), 3);
    row_action(&ui, 1, "delete");
    assert_eq!(ui.get_marked_count(), 3);
    ui.set_texture_mode(true);
    row_action(&ui, 1, "delete");
    assert_eq!(ui.get_marked_count(), 0, "a texture is removed alone");
    assert_eq!(*calls.borrow(), ["trash", "delete", "texture-remove"]);
}

#[test]
fn an_unknown_action_does_nothing() {
    show("a", disk(), vec![item("x.txt", ItemKind::File)]);
    let ui = headless();
    let calls = wired(&ui);
    act(&ui, 0, "frobnicate");
    act(&ui, 0, "plugin:x");
    assert!(calls.borrow().is_empty());
    assert_eq!(ui.get_status(), "");
}

#[test]
fn exporting_a_ped_that_is_still_loading_says_so() {
    show("a", disk(), vec![item("player_zero", ItemKind::Ped)]);
    let ui = headless();
    act(&ui, 0, "export:gltf");
    assert_eq!(ui.get_status(), "The model is still loading.");
}

#[test]
fn a_model_not_in_the_viewer_is_converted_like_a_batch() {
    show("a", disk(), vec![item("adder.ydr", ItemKind::Resource)]);
    let ui = headless();
    act(&ui, 0, "export:gltf");
    assert_eq!(ui.get_status(), "Open a game folder first.", "the batch export asks for the game first");
}

#[test]
fn a_plugin_action_that_is_gone_says_so() {
    show("a", disk(), vec![item("x.txt", ItemKind::File)]);
    let ui = headless();
    act(&ui, 0, "plugin:3");
    assert_eq!(ui.get_status(), "This plugin action is no longer available.");
}

#[test]
fn plugin_actions_do_not_apply_to_textures_or_missing_rows() {
    show("a", disk(), vec![item("alpha", ItemKind::Texture)]);
    let ui = headless();
    act(&ui, 0, "plugin:0");
    ui.set_file_selected(7);
    row_action(&ui, 7, "plugin:0");
    assert_eq!(ui.get_status(), "");
}

#[test]
fn actions_on_a_missing_row_do_nothing() {
    show("a", disk(), Vec::new());
    let ui = headless();
    ui.set_file_selected(3);
    for action in [
        "edit",
        "system",
        "swf",
        "text-export",
        "xml",
        "xml-view",
        "openformats-export",
        "copy-name",
        "copy-path",
        "copy-hash",
        "show-in-folder",
    ] {
        row_action(&ui, 3, action);
    }
    assert_eq!(ui.get_status(), "");
    assert!(!ui.get_busy());
}

#[test]
fn both_texture_exports_work_on_all_textures_selected_in_a_dictionary() {
    let ui = headless();
    for export in ["export:png", "export:dds"] {
        ui.set_texture_mode(true);
        assert!(on_selection(&ui, export), "{export}");
        ui.set_texture_mode(false);
        assert!(!on_selection(&ui, export), "{export}");
    }
}
