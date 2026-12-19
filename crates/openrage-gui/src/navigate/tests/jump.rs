//! Jumping to a file (a search hit, a favourite): its row is on show, whatever the list showed before.

use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};

use super::super::*;
use crate::callbacks::jump_to_file;
use crate::util::test_support::*;

const FILES: usize = 300;

fn game() -> Scratch {
    let s = Scratch::new("jump");
    let mut w = rage_rpf::ArchiveWriter::new();
    for i in 0..FILES {
        let ext = ["txt", "xml", "dat"][i % 3];
        w.add_file(&format!("long/f{i:04}.{ext}"), b"x".to_vec()).expect("file");
    }
    s.write("a.rpf", &w.build().expect("archive"));
    for i in 0..FILES {
        s.write(&format!("disk/d{i:04}.txt"), b"x");
    }
    s.write("GTA5.exe", b"");
    s
}

/// Lets change handlers, layout and timers run as they do between two frames.
fn settle(ui: &AppWindow) {
    for _ in 0..24 {
        mock_elapsed_time(std::time::Duration::from_millis(16));
        let _ = ElementHandle::find_by_element_type_name(ui, "FileItem").count();
    }
}

/// Top and bottom of the selected row relative to the list, and the list's height.
fn selected(ui: &AppWindow, name: &str) -> Option<(f32, f32, f32)> {
    let list = if ui.get_view_mode() == 0 { "AppWindow::list" } else { "AppWindow::grid" };
    let list = ElementHandle::find_by_element_id(ui, list).next().expect("the list");
    let row = ElementHandle::find_by_element_type_name(ui, "FileItem")
        .find(|r| r.accessible_label().is_some_and(|l| l.starts_with(name)))?;
    let top = row.absolute_position().y - list.absolute_position().y;
    Some((top, top + row.size().height, list.size().height))
}

/// The window with `from` open and scrolled down, and with the file list as asked for.
fn window(s: &Scratch, from: &str, (view, group, scale): (i32, i32, f32)) -> AppWindow {
    install_app(Some(s.path()));
    let ui = headless();
    crate::callbacks::wire_callbacks(&ui);
    ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
    ui.global::<crate::Theme>().set_text_scale(scale);
    let _ = ui.show();
    with_app(|a| a.group_by = groups::GroupBy::from_index(group));
    ui.invoke_set_view(view);
    rebuild_tree(&ui);
    navigate_now(&ui, from, true);
    settle(&ui);
    if !from.is_empty() {
        ui.invoke_select_row(120);
        settle(&ui);
    }
    ui
}

#[track_caller]
fn assert_shown(ui: &AppWindow, name: &str, middle: bool, case: &str) {
    let (top, bottom, height) = selected(ui, name).unwrap_or_else(|| panic!("{case}: {name} is not on show"));
    assert!(top > -0.6 && bottom < height + 0.6, "{case}: {name} is cut off: {top} to {bottom} of {height}");
    if middle {
        let off = (top + bottom - height) / 2.0;
        assert!(off.abs() < 2.0, "{case}: {name} is {off} off the middle");
    }
}

/// A folder in an archive has a bar above the list that one on disk has not: the list gets lower with the jump.
#[test]
fn a_jump_brings_the_row_to_the_middle_whatever_the_list_showed_before() {
    let s = game();
    for look in [(0, 0, 1.0), (0, 1, 1.15), (1, 0, 1.0), (2, 1, 1.15)] {
        for from in ["disk", "a.rpf/long"] {
            for (folder, file, middle) in
                [("a.rpf/long", "f0151.xml", true), ("a.rpf/long", "f0299.dat", false), ("disk", "d0150.txt", true)]
            {
                let ui = window(&s, from, look);
                navigate_now(&ui, folder, true);
                jump_to_file(&ui, file);
                settle(&ui);
                assert_shown(&ui, file, middle, &format!("{look:?} from {from:?}"));
                assert_eq!(with_app(|a| a.listing.as_ref().unwrap().items[a.selected.unwrap()].name.clone()), file);
            }
        }
    }
}

#[test]
fn a_jump_unfolds_the_group_the_file_is_in() {
    let s = game();
    let ui = window(&s, "a.rpf/long", (0, 1, 1.0));
    groups::fold_all(&ui, true);
    settle(&ui);
    jump_to_file(&ui, "f0151.xml");
    settle(&ui);
    assert_shown(&ui, "f0151.xml", true, "folded");
    assert_eq!(with_app(|a| a.groups.iter().filter(|g| g.folded()).count()), 2, "the others stay folded");
}

#[test]
fn a_row_already_on_show_does_not_move_when_it_is_selected() {
    let s = game();
    for look in [(0, 1, 1.0), (1, 1, 1.0)] {
        let ui = window(&s, "a.rpf/long", look);
        jump_to_file(&ui, "f0151.xml");
        settle(&ui);
        let before = selected(&ui, "f0151.xml");
        let row = ui.get_file_selected();
        ui.invoke_select_row(row + 1);
        settle(&ui);
        assert_eq!(selected(&ui, "f0151.xml"), before, "{look:?}");
    }
}
