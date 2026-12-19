//! The toolbar's edit actions on the testing backend: when they are offered, that a locked window asks to unlock
//! first, and what they do in folders on disk and in archives.

use std::fs;

use i_slint_backend_testing::ElementHandle;

use super::*;
use crate::util::test_support::*;

const NEW_FOLDER: &str = "New folder…";
const IMPORT: &str = "Import files…";
const REPLACE: &str = "Replace…";
const RENAME: &str = "Rename… (F2)";

/// A GTA V game folder open in a window at `vpath`, with the edit callbacks wired.
fn window_at(s: &Scratch, vpath: &str) -> AppWindow {
    install_app(Some(&game_path(s)));
    let ui = headless();
    crate::callbacks::wire_archive(&ui);
    navigate_now(&ui, vpath, true);
    ui
}

fn button(ui: &AppWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label).next().unwrap_or_else(|| panic!("no button {label:?}"))
}

/// Which of New folder, Import, Replace and Rename the toolbar offers.
fn offered(ui: &AppWindow) -> [bool; 4] {
    [NEW_FOLDER, IMPORT, REPLACE, RENAME].map(|l| button(ui, l).accessible_enabled() == Some(true))
}

fn press(ui: &AppWindow, label: &str) {
    button(ui, label).invoke_accessible_default_action();
}

/// Selects the row of the item called `name`, as a click does.
fn select(ui: &AppWindow, name: &str) {
    let idx = index_of(name);
    let row = with_app(|a| a.visible.iter().position(|&v| v == idx)).expect("the item is shown");
    select_row(ui, row);
}

fn selected_name() -> Option<String> {
    with_app(|a| Some(a.listing.as_ref()?.items.get(a.selected?)?.name.clone()))
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn in_a_game_folder_on_disk_new_folder_and_import_are_offered_while_still_locked() {
    let s = game_folder();
    let ui = window_at(&s, "");
    assert!(!ui.get_edit_mode());
    assert_eq!(offered(&ui), [true, true, false, false]);
}

#[test]
fn a_selected_file_on_disk_can_be_replaced_and_renamed() {
    let s = game_folder();
    let ui = window_at(&s, "");
    select(&ui, "readme.txt");
    assert_eq!(offered(&ui), [true, true, true, true]);
}

#[test]
fn a_folder_or_a_game_archive_on_disk_can_be_renamed_but_not_replaced() {
    let s = game_folder();
    let ui = window_at(&s, "");
    select(&ui, "common.rpf");
    assert_eq!(offered(&ui), [true, true, false, true]);
    fs::create_dir_all(game_path(&s).join("x64")).unwrap();
    navigate_now(&ui, "", false);
    select(&ui, "x64");
    assert_eq!(offered(&ui), [true, true, false, true]);
}

#[test]
fn inside_an_archive_the_selected_entry_can_be_replaced_and_renamed() {
    let s = game_folder();
    let ui = window_at(&s, "common.rpf/data");
    assert_eq!(offered(&ui), [true, true, false, false]);
    select(&ui, "hello.txt");
    assert_eq!(offered(&ui), [true, true, true, true]);
}

#[test]
fn nothing_is_offered_while_the_window_is_busy() {
    let s = game_folder();
    let ui = window_at(&s, "");
    select(&ui, "readme.txt");
    ui.set_busy(true);
    assert_eq!(offered(&ui), [false; 4]);
}

#[test]
fn a_locked_window_asks_to_unlock_editing_instead_of_acting() {
    let s = game_folder();
    let ui = window_at(&s, "");
    select(&ui, "readme.txt");
    for label in [NEW_FOLDER, RENAME] {
        ui.set_unlock_visible(false);
        press(&ui, label);
        assert!(ui.get_unlock_visible(), "{label} asks to unlock");
        assert!(!ui.get_prompt_visible(), "{label} does not act yet");
    }
}

#[test]
fn new_folder_creates_the_folder_on_disk_and_selects_it() {
    let s = game_folder();
    let ui = window_at(&s, "");
    ui.set_edit_mode(true);
    press(&ui, NEW_FOLDER);
    assert!(ui.get_prompt_visible());
    assert_eq!(ui.get_prompt_value(), "new_folder");
    ui.invoke_prompt_accepted("fresh".into());
    assert!(game_path(&s).join("fresh").is_dir());
    assert_eq!(selected_name().as_deref(), Some("fresh"));
    assert_eq!(ui.get_status(), "Created folder fresh");
}

#[test]
fn a_new_folder_does_not_take_the_name_of_one_that_is_there() {
    let s = game_folder();
    let ui = window_at(&s, "");
    ui.set_edit_mode(true);
    press(&ui, NEW_FOLDER);
    ui.invoke_prompt_accepted("MODS".into());
    // One folder of that name, whatever the file system does with the case.
    let named_mods = fs::read_dir(game_path(&s))
        .unwrap()
        .filter(|e| e.as_ref().is_ok_and(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case("mods")))
        .count();
    assert_eq!(named_mods, 1);
    assert!(ui.get_status().contains("is there already"), "{}", ui.get_status());
}

#[test]
fn rename_renames_the_file_on_disk_and_selects_it() {
    let s = game_folder();
    let ui = window_at(&s, "");
    ui.set_edit_mode(true);
    select(&ui, "readme.txt");
    press(&ui, RENAME);
    assert_eq!(ui.get_prompt_value(), "readme.txt");
    ui.invoke_prompt_accepted("notes.txt".into());
    assert!(!game_path(&s).join("readme.txt").exists());
    assert_eq!(fs::read_to_string(game_path(&s).join("notes.txt")).unwrap(), "loose");
    assert_eq!(selected_name().as_deref(), Some("notes.txt"));
}

#[test]
fn rename_never_replaces_another_file() {
    let s = game_folder();
    let ui = window_at(&s, "");
    ui.set_edit_mode(true);
    select(&ui, "readme.txt");
    press(&ui, RENAME);
    ui.invoke_prompt_accepted("COMMON.RPF".into());
    assert_eq!(fs::read_to_string(game_path(&s).join("readme.txt")).unwrap(), "loose");
    assert!(ui.get_status().contains("is there already"), "{}", ui.get_status());
}

#[test]
fn a_rename_may_change_only_the_case() {
    let s = game_folder();
    let path = s.write("game/case.txt", b"x");
    rename_path(&path, "CASE.txt").expect("renamed");
    assert!(game_path(&s).join("CASE.txt").is_file());
}

#[test]
fn replace_writes_the_file_in_place_and_undo_brings_the_old_one_back() {
    let s = game_folder();
    let ui = window_at(&s, "");
    ui.set_edit_mode(true);
    select(&ui, "readme.txt");
    let item = with_app(|a| selected_path(a)).expect("selected").0;
    replace_with(&ui, &item, s.write("outside/new.txt", b"replaced"));
    let readme = game_path(&s).join("readme.txt");
    wait_until("the replaced file", || fs::read_to_string(&readme).is_ok_and(|t| t == "replaced"));
    let journal = openrage_app::journal::Journal::new(&game_path(&s).join("mods"));
    wait_until("the journal", || {
        journal.entries().is_ok_and(|e| e.first().is_some_and(|e| e.description == "Replaced readme.txt"))
    });
    ui.invoke_undo();
    wait_until("undo", || fs::read_to_string(&readme).is_ok_and(|t| t == "loose"));
}

#[test]
fn a_loose_audio_container_is_not_overwritten_with_an_oac() {
    let s = game_folder();
    s.write("game/loose.awc", b"awc");
    let ui = window_at(&s, "");
    ui.set_edit_mode(true);
    select(&ui, "loose.awc");
    let item = with_app(|a| selected_path(a)).expect("selected").0;
    replace_with(&ui, &item, s.write("outside/loose.oac", b"Version 1 11"));
    assert!(!ui.get_busy());
    assert!(ui.get_status_error().contains("inside an archive"), "{}", ui.get_status_error());
    assert_eq!(fs::read(game_path(&s).join("loose.awc")).unwrap(), b"awc");
}

#[test]
fn replacing_a_mods_file_writes_into_the_overlay_folder() {
    let mut listing = listing("x64", Location::Disk(PathBuf::from("game/x64")), Vec::new());
    let mut item = item("a.meta", ItemKind::File);
    let job = replace_job(&listing, &item, PathBuf::from("new"), "mods").expect("a folder on disk");
    assert_eq!((job.root, job.rel.as_str()), (LooseRoot::Game, "x64"));
    item.mark = Some(Mark::Replaced);
    assert_eq!(replace_job(&listing, &item, PathBuf::from("new"), "mods").unwrap().root, LooseRoot::Overlay);
    listing.vpath = "mods/x64".into();
    item.mark = None;
    let job = replace_job(&listing, &item, PathBuf::from("new"), "mods").unwrap();
    assert_eq!((job.root, job.rel.as_str()), (LooseRoot::Overlay, "x64"));
}

#[test]
fn rename_inside_an_archive_still_asks_for_the_entry_name() {
    let s = game_folder();
    let ui = window_at(&s, "common.rpf/data");
    ui.set_edit_mode(true);
    select(&ui, "hello.txt");
    press(&ui, RENAME);
    assert_eq!(ui.get_prompt_value(), "hello.txt");
    assert!(
        matches!(with_app(|a| a.prompt.clone()), Some(archive_ops::Prompt::Rename { vpath }) if vpath == "common.rpf/data/hello.txt")
    );
}
