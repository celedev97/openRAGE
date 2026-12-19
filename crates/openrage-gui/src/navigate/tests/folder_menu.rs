//! The context menu on the empty part of the file list.

use super::super::file_list::{FolderMenu, folder_menu};
use super::super::*;
use crate::util::test_support::*;

fn started(scratch: &Scratch) -> AppWindow {
    install_app(Some(&game_path(scratch)));
    let ui = headless();
    rebuild_tree(&ui);
    ui
}

#[test]
fn without_a_listing_the_menu_offers_nothing_of_its_own() {
    assert_eq!(folder_menu(None), FolderMenu::default());
}

#[test]
fn folders_on_disk_and_inside_files_on_disk_are_shown_in_the_file_manager() {
    let disk = listing("x64", Location::Disk(PathBuf::from("/games/x64")), Vec::new());
    assert_eq!(folder_menu(Some(&disk)), FolderMenu { refresh: true, on_disk: true, reveal: true });
    let pool = listing("x64/textures.ttpf", Location::Disk(PathBuf::from("/games/x64/textures.ttpf")), Vec::new());
    let in_pool = FolderMenu { refresh: true, on_disk: false, reveal: true };
    assert_eq!(folder_menu(Some(&pool)), in_pool, "a texture pool is a file: it is shown, not opened");
    let search = listing("", Location::Search { query: "a".into(), summary: String::new() }, Vec::new());
    assert_eq!(folder_menu(Some(&search)), FolderMenu { refresh: true, on_disk: false, reveal: false });
    let history = listing("", Location::History, Vec::new());
    assert_eq!(folder_menu(Some(&history)), FolderMenu { refresh: true, on_disk: false, reveal: false });
}

#[test]
fn the_window_learns_what_the_menu_offers_with_the_list() {
    let s = game_folder();
    let ui = started(&s);
    navigate_now(&ui, "", true);
    assert!(ui.get_folder_can_refresh() && ui.get_folder_on_disk() && ui.get_folder_can_reveal());
    navigate_now(&ui, "common.rpf", true);
    assert!(ui.get_folder_can_refresh() && !ui.get_folder_on_disk(), "an archive is not a folder on disk");
    assert!(ui.get_folder_can_reveal(), "the archive itself is on disk");
    assert!(ui.get_archive_mode(), "new folder and import follow the archive mode, like the toolbar");
}

#[test]
fn a_right_click_on_the_empty_part_drops_the_selection() {
    let s = game_folder();
    let ui = started(&s);
    navigate_now(&ui, "common.rpf/data", true);
    with_app(|a| a.selected = Some(0));
    ui.set_file_selected(0);
    ui.set_entry_selected(true);
    ui.set_info_title("config.xml".into());
    marks::mark_all(&ui);
    assert_eq!(ui.get_marked_count(), 2);

    folder_action(&ui, "deselect");
    assert_eq!(ui.get_file_selected(), -1);
    assert_eq!(ui.get_marked_count(), 0);
    assert_eq!(with_app(|a| a.selected), None);
    assert!(!ui.get_entry_selected(), "nothing to rename or delete any more");
    assert_eq!(ui.get_info_title(), "data", "the panel shows the folder again");
    assert!(ui.get_can_extract(), "the whole archive folder can still be extracted");
}

#[test]
fn dropping_no_selection_leaves_the_panel_alone() {
    let s = game_folder();
    let ui = started(&s);
    navigate_now(&ui, "common.rpf/data", true);
    ui.set_info_title("kept".into());
    folder_action(&ui, "deselect");
    assert_eq!(ui.get_info_title(), "kept");
}

#[test]
fn a_folder_that_is_gone_cannot_be_shown_in_the_file_manager() {
    install_app(None);
    let ui = headless();
    let missing = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("no-such-folder-here");
    show_items("x", Location::Disk(missing), Vec::new());
    folder_action(&ui, "reveal");
    assert!(ui.get_status().contains("is not a folder"), "{}", ui.get_status());
}

#[test]
fn only_a_folder_on_disk_is_revealed() {
    install_app(None);
    let ui = headless();
    show_items("", Location::History, Vec::new());
    folder_action(&ui, "reveal");
    assert_eq!(ui.get_status(), "");
}
