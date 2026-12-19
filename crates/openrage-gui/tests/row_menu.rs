//! UI test with Slint's testing backend (no display needed): what the context menu of a row offers for
//! deleting, for a file on disk and for several entries marked in an archive, and for exporting textures.

use openrage_ui::{AppWindow, FileRow, ListLine};

use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, VecModel};

/// The main window listing `rows` (list view), in edit mode.
fn window(rows: Vec<FileRow>) -> AppWindow {
    thread_local! {
        static BACKEND_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !BACKEND_SET.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let ui = AppWindow::new().expect("the main window builds");
    slint::select_bundled_translation("en").expect("English source language");
    ui.window().set_size(slint::LogicalSize::new(1400.0, 900.0));
    let lines: Vec<ListLine> = (0..rows.len() as i32).map(|row| ListLine { header: -1, row }).collect();
    ui.set_files(ModelRc::new(VecModel::from(rows)));
    ui.set_list_lines(ModelRc::new(VecModel::from(lines)));
    ui.set_file_selected(0);
    ui.set_edit_mode(true);
    ui.show().expect("the window shows");
    ui
}

/// Whether something with this label is on show (menus exist only while open).
fn shows(ui: &AppWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).next().is_some()
}

/// Right-clicks the row of `name`, which opens its context menu.
fn right_click(ui: &AppWindow, name: &str) {
    let row = ElementHandle::find_by_element_type_name(ui, "FileItem")
        .find(|e| e.size().width > 400.0 && e.accessible_label().is_some_and(|l| l.starts_with(name)))
        .expect("the row");
    let pos = row.absolute_position();
    let position = LogicalPosition::new(pos.x + row.size().width / 2.0, pos.y + row.size().height / 2.0);
    let window = ui.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Right });
    window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Right });
}

fn row(name: &str, on_disk: bool, marked: bool) -> FileRow {
    FileRow { name: name.into(), on_disk, marked, ..Default::default() }
}

#[test]
fn a_file_on_disk_can_be_moved_to_the_trash() {
    let ui = window(vec![row("a.txt", true, false)]);
    assert!(!shows(&ui, "Move to trash"));
    right_click(&ui, "a.txt");
    assert!(shows(&ui, "Move to trash"));
    assert!(!shows(&ui, "Delete"), "deleting for good is only for archive entries");
}

#[test]
fn several_files_on_disk_go_to_the_trash_together() {
    let ui = window(vec![row("a.txt", true, true), row("b.txt", true, true)]);
    ui.set_marked_count(2);
    right_click(&ui, "a.txt");
    assert!(shows(&ui, "Move 2 items to the trash"));
}

#[test]
fn marked_archive_entries_are_deleted_together() {
    let rows = vec![row("a.txt", false, true), row("b.txt", false, true), row("data", false, true)];
    let ui = window(rows);
    ui.set_archive_mode(true);
    ui.set_marked_count(3);
    right_click(&ui, "b.txt");
    assert!(shows(&ui, "Delete 3 items"));
    assert!(!shows(&ui, "Move to trash") && !shows(&ui, "Move 3 items to the trash"), "entries are not on disk");
}

#[test]
fn one_archive_entry_is_simply_deleted() {
    let ui = window(vec![row("a.txt", false, false)]);
    ui.set_archive_mode(true);
    right_click(&ui, "a.txt");
    assert!(shows(&ui, "Delete"));
}

#[test]
fn textures_of_a_dictionary_export_to_png_and_dds_also_several_together() {
    let texture = |name: &str, marked: bool| FileRow {
        exports: ModelRc::new(VecModel::from(vec!["export:png".into(), "export:dds".into()])),
        ..row(name, false, marked)
    };
    for marked in [false, true] {
        let ui = window(vec![texture("alpha", marked), texture("beta", marked)]);
        ui.set_texture_mode(true);
        ui.set_marked_count(if marked { 2 } else { 0 });
        assert!(!shows(&ui, "Export to PNG…") && !shows(&ui, "Export to DDS…"));
        right_click(&ui, "alpha");
        assert!(shows(&ui, "Export to PNG…") && shows(&ui, "Export to DDS…"), "several: {marked}");
    }
}
