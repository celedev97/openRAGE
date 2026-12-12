use openrage_app::texttable::{self, Kind};
use rage_formats::gxt2;
use rage_formats::wpl::{Instance, Wpl};

use crate::editor::*;
use crate::test_env::{Scratch, main_window};
use crate::with_app;

#[test]
fn keeps_line_endings_and_bom() {
    let data = b"\xEF\xBB\xBF<a>\r\n  <b/>\t\r\n</a>\r\n";
    let doc = Document::from_bytes("x/test.xml".into(), data).unwrap();
    assert!(doc.crlf && doc.bom && doc.tab_mark && doc.locked_reason.is_empty());
    assert_eq!(doc.text, "<a>\n  <b/>\u{a0}\n</a>\n");
    assert_eq!(doc.encode(&show_tabs(&doc.text, true)), data);
    assert_eq!(doc.encode(&doc.text), data);
    assert!(Document::from_bytes("x/bin".into(), &[0, 1, 2, 0xFF, 0]).is_none());
}

#[test]
fn a_plain_file_is_named_after_the_last_path_part() {
    let doc = Document::from_bytes("a/b/notes.txt".into(), b"one\ntwo\n").unwrap();
    assert_eq!(
        (doc.name.as_str(), doc.vpath.as_str(), doc.text.as_str()),
        ("notes.txt", "a/b/notes.txt", "one\ntwo\n")
    );
    assert!(!doc.crlf && !doc.bom && !doc.tab_mark);
    assert!(doc.converted.is_none() && doc.table.is_none() && doc.text_form.is_none());
    assert_eq!(Document::from_bytes("bare".into(), b"x").unwrap().name, "bare");
}

#[test]
fn tabs_are_only_replaced_when_the_text_has_no_look_alike_characters() {
    let doc = Document::from_bytes("t".into(), b"a\tb").unwrap();
    assert!(doc.tab_mark);
    assert_eq!(doc.text, format!("a{TAB_HIDDEN}b"));
    let with_arrow = Document::from_bytes("t".into(), "a\t→".as_bytes()).unwrap();
    assert!(!with_arrow.tab_mark);
    assert_eq!(with_arrow.text, "a\t→");
    let with_blank = Document::from_bytes("t".into(), "a\t\u{a0}".as_bytes()).unwrap();
    assert!(!with_blank.tab_mark);
}

#[test]
fn text_in_another_encoding_opens_read_only() {
    let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("hi".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
    let doc = Document::from_bytes("u.txt".into(), &utf16).unwrap();
    assert_eq!(doc.text, "hi");
    assert!(doc.locked_reason.starts_with("This file is not UTF-8 text"));
    assert!(!doc.crlf && !doc.bom && !doc.tab_mark);
}

#[test]
fn a_utf8_file_with_a_zero_byte_is_not_treated_as_utf8_text() {
    assert!(Document::from_bytes("z".into(), b"ab\0cd").is_none());
}

#[test]
fn encoding_turns_both_tab_marks_back_into_tabs() {
    let doc = Document::from_bytes("t".into(), b"\ta").unwrap();
    assert_eq!(doc.encode(&format!("{TAB_SHOWN}a{TAB_HIDDEN}")), b"\ta\t");
}

#[test]
fn encoding_writes_every_line_break_as_crlf_when_the_file_had_them() {
    let doc = Document::from_bytes("c".into(), b"a\r\nb\r\n").unwrap();
    assert_eq!(doc.encode("a\nb\r\nc\n"), b"a\r\nb\r\nc\r\n");
    let lf = Document::from_bytes("c".into(), b"a\nb\n").unwrap();
    assert_eq!(lf.encode("a\nb\n"), b"a\nb\n");
}

#[test]
fn an_empty_bom_file_is_still_a_bom_file() {
    let doc = Document::from_bytes("c".into(), b"\xEF\xBB\xBF").unwrap();
    assert!(doc.bom);
    assert_eq!(doc.encode(""), b"\xEF\xBB\xBF");
}

#[test]
fn switching_tab_marks_goes_both_ways() {
    assert_eq!(show_tabs("a\u{a0}b", true), "a→b");
    assert_eq!(show_tabs("a→b", false), "a\u{a0}b");
    assert_eq!(show_tabs("a→b", true), "a→b");
    assert_eq!(show_tabs("plain", false), "plain");
}

#[test]
fn a_converted_view_is_read_only_and_says_where_it_came_from() {
    let doc = Document::converted("m/scene.ymap".into(), "<a/>".into(), "PSO");
    assert_eq!(doc.name, "scene.ymap (XML)");
    assert_eq!(doc.converted.as_deref(), Some("PSO"));
    assert_eq!(
        doc.locked_reason,
        "Converted from PSO for viewing; it cannot be saved back yet. Use Export XML… to keep a copy."
    );
    assert_eq!(doc.encode("<a/>"), b"<a/>");
}

#[test]
fn a_script_view_is_read_only() {
    let doc = Document::script("s/main.ysc".into(), "ENTER".into());
    assert_eq!(doc.name, "main.ysc (disassembly)");
    assert!(doc.locked_reason.starts_with("Disassembled from the compiled script"));
    assert_eq!(doc.converted.as_deref(), Some("script"));
}

#[test]
fn an_rdr2_text_table_is_saved_back_in_its_own_format() {
    let dir = Scratch::new("editor-yldb");
    let file = texttable::from_text(Kind::Yldb, "\t0x00000001 = Hello\n").unwrap();
    dir.write("RDR2.exe", b"");
    dir.write("t/x.yldb", &file);
    let _ui = main_window();
    with_app(|a| a.game_dir = Some(dir.path().to_path_buf()));
    let doc = Document::rdr2_text_table("t/x.yldb").unwrap();
    assert_eq!((doc.name.as_str(), doc.table), ("x.yldb", Some(Kind::Yldb)));
    assert_eq!(doc.locked_reason, "");
    assert_eq!(doc.save_bytes(&doc.text).unwrap(), file);
    let saved = doc.save_bytes(&doc.text.replace("Hello", "Howdy")).unwrap();
    assert!(texttable::to_text(Kind::Yldb, &saved).unwrap().0.contains("0x00000001 = Howdy"));
}

#[test]
fn rdr2_metadata_is_checked_before_it_is_saved() {
    let doc = Document::rdr2_metadata("m/a.ymap".into(), "<a/>".into(), "PSO", b"damaged".to_vec());
    assert_eq!((doc.name.as_str(), doc.locked_reason.as_str()), ("a.ymap (XML)", ""));
    assert!(doc.save_bytes("<a/>").unwrap_err().starts_with("only PSO files and metadata resources"));
}

fn gxt2_bytes() -> Vec<u8> {
    gxt2::write(&[
        gxt2::Entry { hash: rage_core::hash::joaat("HELLO"), text: "Hello there".into() },
        gxt2::Entry { hash: rage_core::hash::joaat("BYE"), text: "Bye".into() },
    ])
}

#[test]
fn a_text_table_opens_as_text_and_is_saved_back_in_its_own_format() {
    let data = gxt2_bytes();
    let doc = Document::from_file("t/american.gxt2".into(), &data).unwrap();
    assert_eq!(doc.table, Some(Kind::Gxt2));
    assert!(doc.text.contains("Hello there") && doc.text.contains("Bye"));
    assert!(doc.locked_reason.is_empty());
    let saved = doc.save_bytes(&doc.text).unwrap();
    let entries = gxt2::parse(&saved).unwrap();
    let texts: Vec<&str> = entries.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(entries.len(), 2);
    assert!(texts.contains(&"Hello there") && texts.contains(&"Bye"));
}

#[test]
fn an_edited_text_table_is_saved_with_the_change() {
    let doc = Document::from_file("t/american.gxt2".into(), &gxt2_bytes()).unwrap();
    let saved = doc.save_bytes(&doc.text.replace("Hello there", "Howdy")).unwrap();
    let texts: Vec<String> = gxt2::parse(&saved).unwrap().into_iter().map(|e| e.text).collect();
    assert!(texts.contains(&"Howdy".to_owned()) && !texts.contains(&"Hello there".to_owned()));
}

#[test]
fn a_name_table_is_text_with_one_name_per_line() {
    let doc = Document::from_file("n.nametable".into(), b"alpha\0beta\0").unwrap();
    assert_eq!(doc.text, "alpha\nbeta\n");
    assert_eq!(doc.table, Some(Kind::NameTable));
    let saved = doc.save_bytes("alpha\nbeta\ngamma\n").unwrap();
    assert_eq!(saved, b"alpha\0beta\0gamma\0");
}

#[test]
fn a_damaged_text_table_does_not_open() {
    assert!(Document::from_file("t.gxt2".into(), b"garbage").is_err());
}

#[test]
fn a_binary_file_that_is_no_table_is_not_a_text_file() {
    assert_eq!(Document::from_file("x.bin".into(), &[0, 1, 2, 0]).err().as_deref(), Some("not a text file"));
    assert_eq!(Document::from_file("x.txt".into(), b"hi").unwrap().text, "hi");
}

#[test]
fn text_that_a_table_cannot_hold_is_refused_when_saving() {
    let doc = Document::from_file("t/american.gxt2".into(), &gxt2_bytes()).unwrap();
    assert!(doc.save_bytes("this is not the oxt form").is_err());
}

fn placement_bytes() -> Vec<u8> {
    let instance = Instance {
        position: [1.0, 2.0, 3.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
        model_hash: 0x1234_5678,
        flags: 0,
        lod: -1,
        extra: [0, 0],
    };
    rage_formats::wpl::write(&Wpl { version: 3, instances: vec![instance], other: Vec::new(), trailing: Vec::new() })
}

#[test]
fn a_placement_file_is_saved_back_from_its_text_with_unchanged_lines_keeping_their_bytes() {
    let original = placement_bytes();
    let (text, count) = openrage_app::gta4::wpl_to_text(None, &original).unwrap();
    assert_eq!(count, 1);
    let doc = Document::text_form("p/x.wpl".into(), text.clone(), original.clone());
    assert_eq!(doc.name, "x.wpl");
    assert_eq!(doc.save_bytes(&text).unwrap(), original);
}

#[test]
fn a_placement_text_that_cannot_be_read_is_refused_when_saving() {
    let doc = Document::text_form("p/x.wpl".into(), String::new(), placement_bytes());
    let error = doc.save_bytes("inst\nnot a record\nend\n").unwrap_err();
    assert!(!error.is_empty());
}

#[test]
fn path_nodes_are_saved_back_from_their_text() {
    // One node for vehicles, without links.
    let mut original = [1u32, 1, 0, 0].map(u32::to_le_bytes).concat();
    original.extend([0; 0x20]);
    original[0x20..0x22].copy_from_slice(&0x7FFEu16.to_le_bytes());
    let form = openrage_app::gta4::TextForm::of("nodes0.nod").unwrap();
    let (text, count) = form.to_text(None, &original).unwrap();
    assert_eq!(count, 1);
    let doc = Document::text_form("p/nodes0.nod".into(), text.clone(), original.clone());
    assert_eq!(doc.save_bytes(&text).unwrap(), original);
    let moved = doc.save_bytes(&text.replace("vehicle 0 0 0 0", "vehicle 0 1 0 0")).unwrap();
    assert_eq!((moved[0x24], moved.len()), (8, original.len()));
    assert!(doc.save_bytes("ped").is_err());
}

#[test]
fn a_particle_file_that_is_not_one_is_refused_with_a_reason() {
    let err = Document::from_file("x/scr_test.ypt".into(), b"not a resource").err().expect("an error");
    assert!(err.contains("particle"), "{err}");
}
