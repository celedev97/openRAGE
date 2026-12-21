use i_slint_backend_testing::ElementHandle;
use slint::{ComponentHandle, Model};

use crate::editor::*;
use crate::test_env::{Scratch, main_window};
use crate::{AppWindow, EditorWindow, with_app};

fn open_text(ui: &AppWindow, vpath: &str, data: &[u8]) -> EditorWindow {
    open(ui, Document::from_bytes(vpath.into(), data).expect("text"));
    newest().expect("an editor window")
}

#[test]
fn opening_a_document_fills_the_window() {
    let ui = main_window();
    ui.set_edit_mode(true);
    let win = open_text(&ui, "dir/notes.txt", b"a\tb\n");
    assert_eq!(win.get_heading(), "notes.txt");
    assert_eq!(win.get_path(), "dir/notes.txt");
    assert_eq!(win.get_text(), "a\u{a0}b\n");
    assert!(win.get_editable());
    assert!(win.get_has_tabs());
    assert_eq!(win.get_locked_reason(), "");
    assert_eq!(win.get_status(), "UTF-8 · LF · contains tabs");
    assert_eq!(win.get_line_count(), 2);
    assert_eq!(win.get_mono_font(), ui.get_mono_font());
}

#[test]
fn opening_the_same_file_again_does_not_open_another_window() {
    let ui = main_window();
    let first = open_text(&ui, "dir/notes.txt", b"one");
    let second = open_text(&ui, "DIR/NOTES.txt", b"two");
    assert_eq!(second.get_text(), "one");
    assert_eq!(first.get_path(), second.get_path());
    let other = open_text(&ui, "dir/other.txt", b"three");
    assert_eq!(other.get_text(), "three");
}

#[test]
fn the_edit_mode_of_the_main_window_reaches_open_editors() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"x");
    assert!(!win.get_editable());
    set_editable(true);
    assert!(win.get_editable());
    set_editable(false);
    assert!(!win.get_editable());
    set_write_in_game(true);
    assert!(win.get_write_in_game());
    set_theme(2);
    assert_eq!(win.get_theme_mode(), 2);
}

#[test]
fn an_editor_asking_for_edit_mode_changes_the_main_window() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"x");
    win.invoke_set_edit_mode(true);
    assert!(ui.get_edit_mode());
    win.invoke_set_edit_mode(false);
    assert!(!ui.get_edit_mode());
}

#[test]
fn toggling_tabs_switches_the_marks_of_the_text() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"a\tb");
    win.invoke_toggle_tabs();
    assert!(win.get_tabs_shown());
    assert_eq!(win.get_text(), "a→b");
    win.invoke_toggle_tabs();
    assert!(!win.get_tabs_shown());
    assert_eq!(win.get_text(), "a\u{a0}b");
}

#[test]
fn toggling_tabs_does_nothing_for_a_file_without_tabs() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"ab");
    win.invoke_toggle_tabs();
    assert!(!win.get_tabs_shown());
    assert_eq!(win.get_text(), "ab");
}

#[test]
fn reloading_reads_the_file_again_and_clears_the_modified_flag() {
    let dir = Scratch::new("editor-reload");
    dir.write("notes.txt", b"first\n");
    let ui = main_window();
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    let win = open_text(&ui, "notes.txt", b"first\n");
    win.set_modified(true);
    win.set_text("typed but not saved".into());
    dir.write("notes.txt", b"second\nline\n");
    win.invoke_reload();
    assert_eq!(win.get_text(), "second\nline\n");
    assert!(!win.get_modified());
    assert_eq!(win.get_status(), "UTF-8 · LF");
    assert_eq!(win.get_line_count(), 3);
}

#[test]
fn reloading_a_file_that_is_gone_reports_it() {
    let dir = Scratch::new("editor-reload-gone");
    let ui = main_window();
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    let win = open_text(&ui, "gone.txt", b"first\n");
    win.invoke_reload();
    assert!(win.get_status().starts_with("Cannot read the file: "), "{}", win.get_status());
    assert_eq!(win.get_text(), "first\n");
}

#[test]
fn reloading_a_file_that_became_binary_says_it_is_no_longer_text() {
    let dir = Scratch::new("editor-reload-binary");
    dir.write("data.txt", &[0, 1, 2, 3, 0xFF, 0]);
    let ui = main_window();
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    let win = open_text(&ui, "data.txt", b"was text");
    win.invoke_reload();
    assert_eq!(win.get_status(), "The file is no longer text.");
    assert_eq!(win.get_text(), "was text");
}

#[test]
fn reloading_without_a_game_reports_the_missing_folder() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"x");
    win.invoke_reload();
    assert_eq!(win.get_status(), "Cannot read the file: no game folder");
}

#[test]
fn saving_text_a_table_cannot_hold_shows_the_reason_in_the_status() {
    let ui = main_window();
    let data = rage_formats::gxt2::write(&[rage_formats::gxt2::Entry { hash: 1, text: "x".into() }]);
    open(&ui, Document::from_file("t.gxt2".into(), &data).expect("table"));
    let win = newest().expect("window");
    win.set_text("not the oxt form".into());
    win.invoke_save();
    assert!(win.get_status().starts_with("Cannot save: "), "{}", win.get_status());
    assert!(!win.get_saving());
}

#[test]
fn closing_a_modified_editor_asks_first_and_an_unmodified_one_closes() {
    use slint::platform::WindowEvent;
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"x");
    win.set_modified(true);
    win.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(win.get_confirm_close());
    assert!(win.window().is_visible());
    win.invoke_discard_and_close();
    assert!(!win.window().is_visible());
}

#[test]
fn closing_an_unmodified_editor_hides_it() {
    use slint::platform::WindowEvent;
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"x");
    assert!(win.window().is_visible());
    win.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!win.window().is_visible());
    assert!(!win.get_confirm_close());
}

#[test]
fn the_lines_are_counted_as_the_text_field_shows_them() {
    assert_eq!(line_count(""), 1);
    assert_eq!(line_count("one"), 1);
    assert_eq!(line_count("one\ntwo"), 2);
    // The empty line after the last line break is one the cursor can stand in.
    assert_eq!(line_count("one\ntwo\n"), 3);
    assert_eq!(line_count("\n\n"), 3);
}

#[test]
fn typing_counts_the_lines_again() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"one");
    assert_eq!(win.get_line_count(), 1);
    win.invoke_text_edited("one\ntwo\nthree".into());
    assert_eq!(win.get_line_count(), 3);
    win.invoke_text_edited("".into());
    assert_eq!(win.get_line_count(), 1);
}

/// The line numbers shown beside the text, top to bottom.
fn line_numbers(win: &EditorWindow) -> Vec<String> {
    ElementHandle::find_by_element_id(win, "EditorWindow::line-number")
        .filter_map(|e| e.accessible_label().map(|l| l.to_string()))
        .collect()
}

#[test]
fn every_line_has_its_number_beside_the_text() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"one\ntwo\nthree");
    assert_eq!(line_numbers(&win), ["1", "2", "3"]);
    win.invoke_text_edited("one\ntwo\nthree\nfour".into());
    assert_eq!(line_numbers(&win), ["1", "2", "3", "4"]);
}

#[test]
fn wrapped_lines_are_not_numbered() {
    let ui = main_window();
    let win = open_text(&ui, "a.txt", b"one\ntwo");
    win.set_wrap(true);
    assert!(line_numbers(&win).is_empty());
    win.set_wrap(false);
    assert_eq!(line_numbers(&win), ["1", "2"]);
}

#[test]
fn the_line_numbers_take_no_room_from_the_rest_of_the_window() {
    let ui = main_window();
    let text = "line\n".repeat(500);
    let win = open_text(&ui, "long.txt", text.as_bytes());
    win.window().set_size(slint::LogicalSize::new(980.0, 760.0));
    slint::platform::update_timers_and_animations();
    let part = |id: &str| ElementHandle::find_by_element_id(&win, id).next().unwrap_or_else(|| panic!("no {id}"));
    let total = part("EditorWindow::line-total");
    assert_eq!(total.accessible_label().as_deref(), Some("Lines: 501"));
    let bottom = total.absolute_position().y + total.size().height;
    assert!(bottom <= 760.0, "the footer ends at {bottom}, below the window");
}

fn status_of(doc: Document) -> String {
    let ui = main_window();
    open(&ui, doc);
    newest().expect("window").get_status().to_string()
}

#[test]
fn the_status_line_names_encoding_endings_and_tabs() {
    assert_eq!(
        status_of(Document::from_bytes("a".into(), b"\xEF\xBB\xBFa\r\nb\r\n").unwrap()),
        "UTF-8 with BOM · CRLF"
    );
    let utf16: Vec<u8> = [0xFF, 0xFE, b'h', 0].to_vec();
    assert_eq!(status_of(Document::from_bytes("b".into(), &utf16).unwrap()), "other encoding · LF");
}

#[test]
fn the_status_line_of_converted_documents_names_their_origin() {
    assert_eq!(status_of(Document::converted("a.ymap".into(), "<a/>\n<b/>".into(), "PSO")), "XML converted from PSO");
    assert_eq!(status_of(Document::script("a.ysc".into(), "x\n".into())), "script disassembly");
    assert_eq!(
        status_of(Document::rdr2_metadata("b.ymap".into(), "<a/>\n<b/>".into(), "PSO", Vec::new())),
        "XML of a PSO file, saved back in its own format"
    );
}

#[test]
fn the_status_line_of_a_text_table_names_its_kind() {
    let doc = Document::from_file("n.nametable".into(), b"a\0b\0").unwrap();
    assert_eq!(status_of(doc), "name table, saved back in its own format");
}

#[test]
fn a_plugin_view_switches_to_the_original_and_back() {
    let ui = main_window();
    let doc = Document::plugin_view("s/a.#script".into(), "void f() {}\n".into(), "dec", Some("Format: x\n".into()));
    open(&ui, doc);
    let win = newest().expect("an editor window");
    assert_eq!(win.get_views().row_count(), 2);
    assert_eq!((win.get_view(), win.get_text().as_str()), (0, "void f() {}\n"));
    assert_eq!(win.get_line_count(), 2);
    win.invoke_pick_view(1);
    assert_eq!((win.get_view(), win.get_text().as_str()), (1, "Format: x\n"));
    win.invoke_pick_view(0);
    assert_eq!(win.get_text(), "void f() {}\n");
    assert_eq!(win.get_status(), "read-only");
}

#[test]
fn a_plugin_view_without_an_original_offers_no_choice() {
    let ui = main_window();
    open(&ui, Document::plugin_view("s/b.#script".into(), "x\n".into(), "dec", None));
    let win = newest().expect("an editor window");
    assert_eq!(win.get_views().row_count(), 0);
    assert_eq!(win.get_text(), "x\n");
}
