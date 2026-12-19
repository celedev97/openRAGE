use crate::docs::*;
use crate::test_env::{Scratch, main_window};
use crate::{AppWindow, with_app};

const XML: &[u8] = b"<?xml version=\"1.0\"?>\n<root><Item>1</Item></root>\n";

fn open_game_dir(dir: &Scratch) -> AppWindow {
    let ui = main_window();
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    ui
}

#[test]
fn a_text_file_opens_in_the_editor_and_clears_the_status() {
    let ui = main_window();
    ui.set_status("busy".into());
    open_text_data(&ui, "docs/readme.txt".into(), b"hello\nworld\n");
    let editor = crate::editor::newest().expect("an editor");
    assert_eq!(editor.get_heading(), "readme.txt");
    assert_eq!(editor.get_text(), "hello\nworld\n");
    assert_eq!(ui.get_status(), "");
}

#[test]
fn a_file_that_is_neither_text_nor_a_string_table_is_refused_with_a_hint() {
    let ui = main_window();
    open_text_data(&ui, "a.bin".into(), &[0, 1, 2, 0xFF, 0, 0x80]);
    assert_eq!(ui.get_status(), "Cannot open a.bin as text (not a text file); use Extract… instead.");
    assert_eq!(ui.get_status_error(), ui.get_status());
    assert!(crate::editor::newest().is_none());
}

#[test]
fn a_string_table_opens_one_string_per_line_and_read_only() {
    let ui = main_window();
    open_text_data(&ui, "t/strings.dat".into(), b"first\0second\0");
    let editor = crate::editor::newest().expect("an editor");
    assert_eq!(editor.get_text(), "first\nsecond");
    assert_eq!(editor.get_locked_reason(), "A table of strings, shown one per line for reading.");
}

#[test]
fn a_text_table_opens_as_text() {
    let ui = main_window();
    open_text_data(&ui, "t/names.nametable".into(), b"a\0b\0");
    assert_eq!(crate::editor::newest().expect("an editor").get_text(), "a\nb\n");
}

#[test]
fn the_editor_opens_a_loose_text_file_of_the_game() {
    let dir = Scratch::new("docs-open-editor");
    dir.write("notes.txt", b"note\n");
    let ui = open_game_dir(&dir);
    open_editor(&ui, "notes.txt".into());
    assert_eq!(crate::editor::newest().expect("an editor").get_text(), "note\n");
    assert_eq!(ui.get_status(), "");
}

#[test]
fn the_editor_reports_a_file_that_cannot_be_read() {
    let dir = Scratch::new("docs-open-editor-missing");
    let ui = open_game_dir(&dir);
    open_editor(&ui, "gone.txt".into());
    assert!(ui.get_status().starts_with("Cannot open gone.txt: "), "{}", ui.get_status());
    assert!(crate::editor::newest().is_none());
}

#[test]
fn the_editor_reports_a_script_that_cannot_be_disassembled() {
    let dir = Scratch::new("docs-open-script");
    dir.write("main.ysc", b"garbage");
    let ui = open_game_dir(&dir);
    open_editor(&ui, "main.ysc".into());
    assert!(ui.get_status().starts_with("Cannot disassemble main.ysc: "), "{}", ui.get_status());
}

#[test]
fn the_editor_reports_a_damaged_rdr2_text_table() {
    let dir = Scratch::new("docs-open-yldb");
    dir.write("a.yldb", b"x");
    let ui = open_game_dir(&dir);
    open_editor(&ui, "a.yldb".into());
    assert_eq!(ui.get_status(), "Cannot read a.yldb: not an RSC8 resource");
}

#[test]
fn a_damaged_placement_file_is_reported() {
    let dir = Scratch::new("docs-open-wpl");
    dir.write("x.wpl", b"\x01\x02");
    let ui = open_game_dir(&dir);
    open_editor(&ui, "x.wpl".into());
    assert!(ui.get_status().starts_with("Cannot open x.wpl: "), "{}", ui.get_status());
}

#[test]
fn a_placement_file_opens_as_text_with_its_original_bytes_kept() {
    let dir = Scratch::new("docs-open-wpl-ok");
    let wpl = rage_formats::wpl::Wpl { version: 3, instances: Vec::new(), other: Vec::new(), trailing: Vec::new() };
    let bytes = rage_formats::wpl::write(&wpl);
    dir.write("x.wpl", &bytes);
    let ui = open_game_dir(&dir);
    open_editor(&ui, "x.wpl".into());
    let editor = crate::editor::newest().expect("an editor");
    assert!(editor.get_text().starts_with("# GTA IV placement file, version 3\n"));
    assert_eq!(ui.get_status(), "");
}

#[test]
fn xml_opens_in_the_xml_window() {
    let dir = Scratch::new("docs-open-xml");
    dir.write("data.xml", XML);
    let ui = open_game_dir(&dir);
    open_text_file(&ui, "data.xml".into());
    let win = crate::xmlview::newest().expect("an XML window");
    assert_eq!(win.get_heading(), "data.xml");
    assert_eq!(ui.get_status(), "");
    assert!(crate::editor::newest().is_none());
}

#[test]
fn text_that_is_not_xml_opens_in_the_editor() {
    let dir = Scratch::new("docs-open-text");
    dir.write("a.txt", b"just text\n");
    dir.write("broken.xml", b"<a><b></a>");
    let ui = open_game_dir(&dir);
    open_text_file(&ui, "a.txt".into());
    assert_eq!(crate::editor::newest().expect("an editor").get_text(), "just text\n");
    open_text_file(&ui, "broken.xml".into());
    assert!(crate::xmlview::newest().is_none());
}

#[test]
fn a_text_file_that_is_missing_is_reported() {
    let dir = Scratch::new("docs-open-text-missing");
    let ui = open_game_dir(&dir);
    open_text_file(&ui, "gone.txt".into());
    assert!(ui.get_status().starts_with("Cannot open gone.txt: "), "{}", ui.get_status());
}

#[test]
fn a_script_goes_to_the_script_view_and_an_rdr2_table_to_the_editor_path() {
    let dir = Scratch::new("docs-open-routes");
    let ui = open_game_dir(&dir);
    open_text_file(&ui, "main.ysc".into());
    assert!(ui.get_status().starts_with("Cannot disassemble main.ysc: "), "{}", ui.get_status());
    open_text_file(&ui, "a.yldb".into());
    assert!(ui.get_status().starts_with("Cannot read a.yldb: "), "{}", ui.get_status());
}

#[test]
fn metadata_opens_as_xml_or_reports_what_failed() {
    let dir = Scratch::new("docs-open-meta");
    dir.write("m.ymap", XML);
    dir.write("bad.ymap", b"garbage");
    let ui = open_game_dir(&dir);
    open_xml_view(&ui, "m.ymap".into());
    assert_eq!(crate::xmlview::newest().expect("an XML window").get_heading(), "m.ymap");
    assert_eq!(ui.get_status(), "");
    open_xml_view(&ui, "bad.ymap".into());
    assert_eq!(ui.get_status(), "Cannot convert bad.ymap: unknown metadata encoding");
}

#[test]
fn exports_report_a_source_that_cannot_be_converted_before_asking_for_a_file() {
    let dir = Scratch::new("docs-export-errors");
    dir.write("bad.ymap", b"garbage");
    dir.write("bad.gfx", b"garbage");
    dir.write("bad.gxt2", b"garbage");
    let ui = open_game_dir(&dir);
    export_xml(&ui, "bad.ymap".into());
    assert_eq!(ui.get_status(), "Cannot convert bad.ymap: unknown metadata encoding");
    export_swf(&ui, "bad.gfx".into());
    assert!(ui.get_status().starts_with("Cannot convert bad.gfx: "), "{}", ui.get_status());
    export_text_table(&ui, "bad.gxt2".into());
    assert!(ui.get_status().starts_with("Cannot convert bad.gxt2: "), "{}", ui.get_status());
}

#[test]
fn exporting_a_file_that_is_no_text_table_does_nothing() {
    let ui = main_window();
    export_text_table(&ui, "a.txt".into());
    assert_eq!(ui.get_status(), "");
}

#[test]
fn a_program_is_not_opened_with_the_system() {
    let dir = Scratch::new("docs-open-system");
    dir.write("tool.exe", b"MZ");
    let ui = open_game_dir(&dir);
    open_with_system(&ui, "tool.exe".into());
    assert_eq!(ui.get_status(), "tool.exe could run as a program; export it instead to look at it");
}

#[test]
fn opening_a_missing_file_with_the_system_is_reported() {
    let dir = Scratch::new("docs-open-system-missing");
    let ui = open_game_dir(&dir);
    open_with_system(&ui, "gone.txt".into());
    assert!(ui.get_status().starts_with("Cannot open gone.txt: "), "{}", ui.get_status());
}
