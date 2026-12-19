use std::path::Path;

use rage_formats::ysc::Script;
use rage_rpf::ArchiveWriter;

use crate::docs::*;
use crate::test_env::{Scratch, main_window};
use crate::with_app;

fn game(dir: &Scratch) {
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
}

#[test]
fn a_string_table_ending_in_zero_bytes_becomes_one_string_per_line() {
    assert_eq!(zero_ended_strings(b"one\0two\0three\0"), Some(b"one\ntwo\nthree".to_vec()));
    assert_eq!(zero_ended_strings(b"a\nb\0c\0"), Some(b"a\\nb\nc".to_vec()));
}

#[test]
fn zero_ended_strings_refuses_text_without_zero_bytes_and_binary_data() {
    assert_eq!(zero_ended_strings(b"plain text\n"), None);
    assert_eq!(zero_ended_strings(&[0xFF, 0xFE, 0]), None);
    assert_eq!(zero_ended_strings(b"a\x01b\0"), None);
    assert_eq!(zero_ended_strings(b""), None);
}

#[test]
fn zero_ended_strings_keeps_tabs_and_empty_strings() {
    assert_eq!(zero_ended_strings(b"a\tb\0\0c\0"), Some(b"a\tb\n\nc".to_vec()));
}

#[test]
fn a_loose_file_is_read_from_the_game_folder() {
    let dir = Scratch::new("docs-read-plain");
    dir.write("sub/a.txt", b"loose");
    assert_eq!(read_vpath(dir.path(), "sub/a.txt", None).unwrap(), b"loose");
}

#[test]
fn a_file_inside_an_archive_is_read_through_it() {
    let dir = Scratch::new("docs-read-archive");
    let mut writer = ArchiveWriter::new();
    writer.add_file("data/x.txt", b"inside".to_vec()).unwrap();
    dir.write("common.rpf", &writer.build().unwrap());
    assert_eq!(read_vpath(dir.path(), "common.rpf/data/x.txt", None).unwrap(), b"inside");
}

#[test]
fn a_folder_is_not_a_file() {
    let dir = Scratch::new("docs-read-folder");
    dir.write("sub/a.txt", b"x");
    let error = read_vpath(dir.path(), "sub", None).unwrap_err();
    assert_eq!(error.to_string(), "sub is not a file");
}

#[test]
fn a_missing_file_is_an_error() {
    let dir = Scratch::new("docs-read-missing");
    assert!(read_vpath(dir.path(), "nope.txt", None).is_err());
}

#[test]
fn reading_needs_an_open_game() {
    let ui = main_window();
    assert_eq!(read_file(&ui, "a.txt").unwrap_err().to_string(), "no game folder");
    assert_eq!(read_rdr2_file("a.yldb").unwrap_err().to_string(), "no game folder");
}

#[test]
fn reading_through_the_open_game_finds_loose_files() {
    let dir = Scratch::new("docs-read-open");
    dir.write("a.txt", b"hello");
    let ui = main_window();
    game(&dir);
    assert_eq!(read_file(&ui, "a.txt").unwrap(), b"hello");
}

#[test]
fn rdr2_files_are_read_as_they_are_outside_an_archive() {
    let dir = Scratch::new("docs-read-rdr2");
    dir.write("a.yldb", b"x");
    main_window();
    game(&dir);
    assert_eq!(read_rdr2_file("a.yldb").unwrap(), b"x");
    assert!(read_rdr2_file("b.yldb").is_err());
}

#[test]
fn bytes_that_are_no_resource_are_refused() {
    assert!(rage_resource_from(b"not a resource at all").is_err());
}

#[test]
fn a_script_listing_of_a_file_that_is_no_script_is_an_error() {
    let dir = Scratch::new("docs-script");
    dir.write("a.ysc", b"garbage bytes");
    dir.write("a.sco", b"garbage bytes");
    let ui = main_window();
    game(&dir);
    assert!(read_script_listing(&ui, "a.ysc").is_err());
    assert!(read_script_listing(&ui, "a.sco").is_err());
    assert!(!read_script_listing(&ui, "missing.ysc").unwrap_err().to_string().is_empty());
}

#[test]
fn the_script_header_names_the_script_and_counts_its_parts() {
    let script = Script {
        name: "main".into(),
        name_hash: 0,
        code: vec![0; 2048],
        parameters: 0,
        statics: vec![1, 2, 3],
        natives: vec![7, 8],
        strings: b"one\0two\0".to_vec(),
        table: None,
    };
    let header = script_header(&script);
    assert_eq!(header.lines().next(), Some("// main: 2.0K of code, 2 natives, 3 statics, 2 strings"));
    assert_eq!(header.lines().count(), 2);
    assert!(header.lines().nth(1).is_some_and(|l| l.starts_with("// Native calls show the native's")));
}

#[test]
fn xml_is_read_as_the_game_files_are() {
    let dir = Scratch::new("docs-read-xml");
    dir.write("a.xml", b"<?xml version=\"1.0\"?>\n<root/>\n");
    dir.write("b.xml", b"nothing like xml");
    let ui = main_window();
    game(&dir);
    let xml = read_xml(&ui, "a.xml").unwrap();
    assert_eq!(xml.encoding, openrage_app::metadata::Encoding::Text);
    assert!(xml.text.contains("<root/>"));
    assert_eq!(read_xml(&ui, "b.xml").unwrap_err().to_string(), "unknown metadata encoding");
}

#[test]
fn saving_without_an_open_game_does_nothing_and_never_calls_back() {
    let ui = main_window();
    let (sender, receiver) = std::sync::mpsc::channel();
    save_file(&ui, "a.txt".into(), b"x".to_vec(), "test".into(), move |r| {
        let _ = sender.send(r);
    });
    assert!(receiver.try_recv().is_err());
    assert!(!Path::new("a.txt").exists());
}
