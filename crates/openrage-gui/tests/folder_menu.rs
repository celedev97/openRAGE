//! UI test with Slint's testing backend (no display needed): a right click on the empty part of the file list
//! drops the selection and opens the folder's own menu; a right click on a row keeps the row's menu and
//! selects that row first.

use std::cell::RefCell;
use std::rc::Rc;

use openrage_ui::{AppWindow, FileRow, ListLine, TileLine};

use i_slint_backend_testing::ElementHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, VecModel};

/// The main window with a.txt and b.txt in the list, shown in `view_mode`, and the folder and row actions
/// it asks for (row actions as `"<row>:<action>"`).
fn window(view_mode: i32) -> (AppWindow, Rc<RefCell<Vec<String>>>) {
    thread_local! {
        static BACKEND_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if !BACKEND_SET.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let ui = AppWindow::new().expect("the main window builds");
    slint::select_bundled_translation("en").expect("English source language");
    ui.window().set_size(slint::LogicalSize::new(1400.0, 900.0));
    ui.set_view_mode(view_mode);
    ui.set_files(ModelRc::new(VecModel::from(vec![
        FileRow { name: "a.txt".into(), ..Default::default() },
        FileRow { name: "b.txt".into(), ..Default::default() },
    ])));
    ui.set_list_lines(ModelRc::new(VecModel::from(vec![
        ListLine { header: -1, row: 0 },
        ListLine { header: -1, row: 1 },
    ])));
    ui.set_tile_lines(ModelRc::new(VecModel::from(vec![TileLine { header: -1, start: 0, count: 2 }])));
    ui.set_file_selected(0);
    let actions = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&actions);
    ui.on_folder_action(move |a| seen.borrow_mut().push(a.to_string()));
    let seen = Rc::clone(&actions);
    ui.on_row_action(move |i, a| seen.borrow_mut().push(format!("{i}:{a}")));
    ui.show().expect("the window shows");
    (ui, actions)
}

fn right_click(ui: &AppWindow, position: LogicalPosition) {
    let window = ui.window();
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Right });
    window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Right });
}

/// A point inside the element, `dx`/`dy` from its top-left corner.
fn inside(e: &ElementHandle, dx: f32, dy: f32) -> LogicalPosition {
    let pos = e.absolute_position();
    LogicalPosition::new(pos.x + dx, pos.y + dy)
}

fn list_box(ui: &AppWindow) -> ElementHandle {
    ElementHandle::find_by_element_id(ui, "AppWindow::list-box").next().expect("the file list")
}

/// The row of `name` in the list view, or its tile in the icon view (both exist; one is hidden).
fn row(ui: &AppWindow, view_mode: i32, name: &str) -> ElementHandle {
    ElementHandle::find_by_element_type_name(ui, "FileItem")
        .find(|e| {
            let width = e.size().width;
            e.accessible_label().is_some_and(|l| l.starts_with(name))
                && if view_mode == 0 { width > 400.0 } else { width > 0.0 && width < 400.0 }
        })
        .expect("the row")
}

#[test]
fn the_empty_part_of_the_list_has_the_folder_menu_in_both_views() {
    for view_mode in [0, 1] {
        let (ui, actions) = window(view_mode);
        let list = list_box(&ui);
        // Well below the only row or tile.
        right_click(&ui, inside(&list, list.size().width / 2.0, list.size().height - 20.0));
        assert_eq!(*actions.borrow(), ["deselect"], "view {view_mode}");
    }
}

#[test]
fn a_row_keeps_its_own_menu() {
    for view_mode in [0, 1] {
        let (ui, actions) = window(view_mode);
        let row = row(&ui, view_mode, "a.txt");
        right_click(&ui, inside(&row, row.size().width / 2.0, row.size().height / 2.0));
        assert!(actions.borrow().is_empty(), "view {view_mode}: {:?}", actions.borrow());
    }
}

#[test]
fn a_right_click_selects_the_row_under_the_pointer() {
    for view_mode in [0, 1] {
        let (ui, actions) = window(view_mode);
        let row = row(&ui, view_mode, "b.txt");
        right_click(&ui, inside(&row, row.size().width / 2.0, row.size().height / 2.0));
        assert_eq!(*actions.borrow(), ["1:focus"], "view {view_mode}");
    }
}

#[test]
fn a_right_click_on_a_marked_row_keeps_the_marks() {
    for view_mode in [0, 1] {
        let (ui, actions) = window(view_mode);
        ui.set_files(ModelRc::new(VecModel::from(vec![
            FileRow { name: "a.txt".into(), marked: true, ..Default::default() },
            FileRow { name: "b.txt".into(), marked: true, ..Default::default() },
        ])));
        ui.set_marked_count(2);
        let row = row(&ui, view_mode, "b.txt");
        right_click(&ui, inside(&row, row.size().width / 2.0, row.size().height / 2.0));
        assert!(actions.borrow().is_empty(), "view {view_mode}: {:?}", actions.borrow());
    }
}
