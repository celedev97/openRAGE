//! Every kind of OpenIV package command on a fake GTA V folder: plans, warnings, blockers and uninstalling.

mod common;

use std::io::{Cursor, Write};
use std::path::Path;

use common::Scratch;
use openrage_app::oiv::Package;
use openrage_app::oiv::install::{Report, group_name, install, preview, uninstall};
use rage_rpf::ArchiveWriter;
use rage_rpf::vfs::Node;

const SETTINGS: &[u8] = b"a=1\nb=2\n";

fn fake_game(name: &str) -> Scratch {
    let game = Scratch::new(name);
    let mut w = ArchiveWriter::new();
    w.add_file("common/data/settings.txt", SETTINGS.to_vec()).unwrap();
    w.add_file("common/data/list.xml", b"<A>\n  <B>1</B>\n</A>\n".to_vec()).unwrap();
    w.add_file("data/old.dat", b"old".to_vec()).unwrap();
    w.add_file("plain.bin", vec![1, 2, 3]).unwrap();
    game.write("update/update.rpf", &w.build().unwrap());
    game.write("GTA5.exe", b"");
    game.write("readme.txt", b"one\ntwo\n");
    game
}

fn package(content: &str, files: &[(&str, &[u8])]) -> Package {
    let assembly = format!(
        "<?xml version=\"1.0\"?><package version=\"2.2\" id=\"{{1}}\" target=\"Five\"><metadata><name>Mod</name>\
         <version><major>1</major><minor>0</minor></version></metadata><content>{content}</content></package>"
    );
    let mut buf = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut buf);
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("assembly.xml", options).unwrap();
    zip.write_all(assembly.as_bytes()).unwrap();
    for (name, data) in files {
        zip.start_file(format!("content/{name}"), options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    buf.set_position(0);
    Package::read(buf).unwrap()
}

fn read(game: &Path, vpath: &str) -> Option<Vec<u8>> {
    match rage_mods::resolve(game, vpath, None).ok()?.0 {
        Node::ArchiveFile(rpf, id) => rpf.read(id).ok(),
        Node::PlainFile(p) => std::fs::read(p).ok(),
        _ => None,
    }
}

fn plan(game: &Scratch, content: &str, files: &[(&str, &[u8])]) -> Report {
    preview(game.path(), None, &package(content, files)).unwrap()
}

fn actions(report: &Report) -> Vec<String> {
    report.steps.iter().map(|s| format!("{} {}", s.action, s.target)).collect()
}

const UPDATE: &str = r#"<archive path="update\update.rpf" createIfNotExist="False" type="RPF7">"#;

#[test]
fn a_file_next_to_the_game_is_edited_in_place_and_put_back_on_uninstall() {
    let game = fake_game("loose-edit");
    let pkg = package(
        r#"<text path="readme.txt" createIfNotExist="False"><replace line="two" condition="Equal">2</replace></text>"#,
        &[],
    );
    let report = install(game.path(), None, &pkg).unwrap();
    // A loose edit is listed twice: what the commands do, then where the result goes.
    assert_eq!(actions(&report), ["Edit readme.txt", "Edit readme.txt"]);
    assert_eq!(report.steps[0].detail, "1 text command(s)");
    assert_eq!(report.steps[1].detail, "in the game folder (uninstalling puts the original back)");
    // Not part of the game's data: loaders read such files from the game folder only.
    assert_eq!(std::fs::read(game.join("readme.txt")).unwrap(), b"one\n2\n");
    assert!(!game.join("mods/readme.txt").exists());
    assert_eq!(group_name(&pkg), "Mod 1.0");
    uninstall(game.path(), "Mod 1.0").unwrap();
    assert_eq!(std::fs::read(game.join("readme.txt")).unwrap(), b"one\ntwo\n", "the original is back");
}

#[test]
fn a_new_loose_text_file_goes_to_the_game_folder() {
    let game = fake_game("loose-new");
    let content = r#"<text path="config\new.ini" createIfNotExist="True"><add>x=1</add><add>y=2</add></text>"#;
    let report = install(game.path(), None, &package(content, &[])).unwrap();
    assert_eq!(report.steps[0].detail, "2 text command(s)");
    assert_eq!(report.steps[1].detail, "new file in the game folder");
    assert_eq!(std::fs::read(game.join("config/new.ini")).unwrap(), b"x=1\ny=2\n");
    uninstall(game.path(), "Mod 1.0").unwrap();
    assert!(!game.join("config/new.ini").exists());
}

#[test]
fn a_text_file_that_is_missing_blocks_the_installation() {
    let game = fake_game("text-missing");
    let content = r#"<text path="nothing.txt" createIfNotExist="False"><add>x</add></text>"#;
    let report = plan(&game, content, &[]);
    assert_eq!(report.blockers, ["text file nothing.txt does not exist"]);
    let error = install(game.path(), None, &package(content, &[])).unwrap_err().to_string();
    assert_eq!(error, "the package cannot be installed:\n  text file nothing.txt does not exist");
    assert!(!game.join("mods").exists());
}

#[test]
fn the_encoding_of_a_text_file_survives_an_edit() {
    let game = fake_game("encodings");
    let utf16: Vec<u8> =
        [0xFF, 0xFE].into_iter().chain("one\ntwo\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    game.write("x64/wide.txt", &utf16);
    game.write("x64/bom.txt", b"\xef\xbb\xbfone\n");
    let content = r#"<text path="x64\wide.txt"><add>three</add></text><text path="x64\bom.txt"><add>two</add></text>"#;
    install(game.path(), None, &package(content, &[])).unwrap();
    let wide = std::fs::read(game.join("mods/x64/wide.txt")).unwrap();
    let want: Vec<u8> =
        [0xFF, 0xFE].into_iter().chain("one\ntwo\nthree\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    assert_eq!(wide, want);
    assert_eq!(std::fs::read(game.join("mods/x64/bom.txt")).unwrap(), b"\xef\xbb\xbfone\ntwo\n");
}

#[test]
fn text_commands_that_match_nothing_are_warnings() {
    let game = fake_game("text-notes");
    let content = format!(
        r#"{UPDATE}<text path="common\data\settings.txt"><replace line="zzz" condition="Equal">x</replace></text></archive>"#
    );
    let report = plan(&game, &content, &[]);
    assert_eq!(report.warnings, ["update/update.rpf/common/data/settings.txt: replace: no line matches \"zzz\""]);
    assert!(report.blockers.is_empty());
}

#[test]
fn two_edits_of_one_file_build_on_each_other() {
    let game = fake_game("text-twice");
    let content = format!(
        r#"{UPDATE}<text path="common\data\settings.txt"><add>c=3</add></text>
           <text path="common\data\settings.txt"><replace line="c=3" condition="Equal">c=4</replace></text></archive>"#
    );
    install(game.path(), None, &package(&content, &[])).unwrap();
    assert_eq!(read(game.path(), "update/update.rpf/common/data/settings.txt").unwrap(), b"a=1\nb=2\nc=4\n");
}

#[test]
fn an_added_file_replaces_or_adds_and_a_delete_removes() {
    let game = fake_game("add-delete");
    let content = format!(
        r#"{UPDATE}<add source="new.bin">plain.bin</add><add source="new.bin">fresh.bin</add><delete>data\old.dat</delete>
           <delete>data\never.dat</delete></archive>"#
    );
    let report = plan(&game, &content, &[("new.bin", b"12345")]);
    assert_eq!(
        actions(&report),
        [
            "Replace update/update.rpf/plain.bin",
            "Add update/update.rpf/fresh.bin",
            "Delete update/update.rpf/data/old.dat"
        ]
    );
    assert_eq!(report.steps[0].detail, "5 bytes");
    assert_eq!(report.warnings, ["update/update.rpf/data/never.dat does not exist; nothing to delete"]);
    install(game.path(), None, &package(&content, &[("new.bin", b"12345")])).unwrap();
    assert_eq!(read(game.path(), "update/update.rpf/plain.bin").unwrap(), b"12345");
    assert_eq!(read(game.path(), "update/update.rpf/fresh.bin").unwrap(), b"12345");
    assert!(read(game.path(), "update/update.rpf/data/old.dat").is_none());
}

#[test]
fn a_file_added_by_the_package_counts_as_existing_for_later_commands() {
    let game = fake_game("staged");
    let content =
        format!(r#"{UPDATE}<add source="n">x.bin</add><add source="n">x.bin</add><delete>x.bin</delete></archive>"#);
    let report = plan(&game, &content, &[("n", b"1")]);
    assert_eq!(
        actions(&report),
        ["Add update/update.rpf/x.bin", "Replace update/update.rpf/x.bin", "Delete update/update.rpf/x.bin"]
    );
}

#[test]
fn game_files_are_never_deleted_but_files_in_the_mods_folder_are() {
    let game = fake_game("loose-delete");
    let content = r#"<delete>readme.txt</delete><delete>missing.txt</delete>"#;
    let report = plan(&game, content, &[]);
    assert_eq!(
        report.warnings,
        ["readme.txt: game files are never deleted; skipped", "missing.txt does not exist; nothing to delete"]
    );
    assert!(report.steps.is_empty());
    game.write("mods/extra.txt", b"keep me");
    install(game.path(), None, &package(r#"<delete>extra.txt</delete>"#, &[])).unwrap();
    assert!(!game.join("mods/extra.txt").exists());
    uninstall(game.path(), "Mod 1.0").unwrap();
    assert_eq!(std::fs::read(game.join("mods/extra.txt")).unwrap(), b"keep me");
}

#[test]
fn archives_that_cannot_be_used_block_the_installation() {
    let game = fake_game("archive-blockers");
    let content = r#"<archive path="x.rpf" createIfNotExist="True" type="RPF8"/><archive path="update\gone.rpf" createIfNotExist="False" type="RPF7"/>"#;
    let report = plan(&game, content, &[]);
    assert_eq!(
        report.blockers,
        ["archive type RPF8 is not supported for GTA V", "archive update/gone.rpf does not exist"]
    );
}

#[test]
fn new_archives_are_created_in_the_mods_folder_and_nested_ones_inside() {
    let game = fake_game("archive-create");
    let content = r#"<archive path="x64\pack.rpf" createIfNotExist="True" type="RPF7"><archive path="inner.rpf" createIfNotExist="True" type="RPF7"><add source="n">f.txt</add></archive></archive>"#;
    let report = plan(&game, content, &[("n", b"deep")]);
    assert_eq!(
        actions(&report),
        ["Create x64/pack.rpf", "Create x64/pack.rpf/inner.rpf", "Add x64/pack.rpf/inner.rpf/f.txt"]
    );
    assert!(!game.join("mods").exists(), "the dry run creates nothing");
    install(game.path(), None, &package(content, &[("n", b"deep")])).unwrap();
    assert_eq!(read(game.path(), "x64/pack.rpf/inner.rpf/f.txt").unwrap(), b"deep");
    uninstall(game.path(), "Mod 1.0").unwrap();
    assert!(!game.join("mods/x64/pack.rpf").exists());
}

#[test]
fn defragmentation_is_skipped_with_a_note() {
    let game = fake_game("defrag");
    let report = plan(&game, r#"<defragmentation archive="update\update.rpf"/>"#, &[]);
    assert_eq!(report.warnings, ["defragmentation of update\\update.rpf skipped (only saves disk space)"]);
}

#[test]
fn xml_edits_apply_in_order_and_a_failing_one_blocks() {
    let game = fake_game("xml-edits");
    let ok = format!(
        r#"{UPDATE}<xml path="common\data\list.xml"><add xpath="/A" append="Last"><B>2</B></add><replace xpath="/A/B[1]"><B>one</B></replace></xml></archive>"#
    );
    install(game.path(), None, &package(&ok, &[])).unwrap();
    let text = String::from_utf8(read(game.path(), "update/update.rpf/common/data/list.xml").unwrap()).unwrap();
    assert_eq!(text, "<A>\n  <B>one</B>\n  <B>2</B>\n</A>\n");
    let bad = format!(
        r#"{UPDATE}<xml path="common\data\list.xml"><add xpath="/A/Nothing" append="Last"><B/></add></xml></archive>"#
    );
    let report = plan(&game, &bad, &[]);
    assert_eq!(report.blockers, ["update/update.rpf/common/data/list.xml: XPath /A/Nothing selects nothing"]);
}

/// Forests of San Andreas removes the list entries of its older versions, in every spelling, before it adds its own.
#[test]
fn removing_or_replacing_an_xml_entry_that_is_not_there_is_only_a_warning() {
    let game = fake_game("xml-remove-nothing");
    let content = format!(
        r#"{UPDATE}<xml path="common\data\list.xml"><remove xpath="/A/Item[text()='old']"/><remove xpath="/A/Nothing"/><replace xpath="/A/Gone"><G/></replace><add xpath="/A" append="Last"><C>new</C></add></xml></archive>"#
    );
    let report = install(game.path(), None, &package(&content, &[])).unwrap();
    let list = "update/update.rpf/common/data/list.xml";
    assert_eq!(
        report.warnings,
        [
            format!("{list}: nothing to replace at /A/Gone; skipped"),
            format!("{list}: 2 entries to remove not there; nothing to do"),
        ]
    );
    let text = String::from_utf8(read(game.path(), "update/update.rpf/common/data/list.xml").unwrap()).unwrap();
    assert!(text.contains("<C>new</C>"), "{text}");
    let broken = format!(r#"{UPDATE}<xml path="common\data\list.xml"><remove xpath="/A["/></xml></archive>"#);
    assert_eq!(plan(&game, &broken, &[]).blockers.len(), 1);
}

#[test]
fn xml_and_pso_files_that_are_missing_block_the_installation() {
    let game = fake_game("xml-missing");
    let content = format!(
        r#"{UPDATE}<xml path="nothing.xml"><remove xpath="/A"/></xml><pso path="nothing.ymt"><remove xpath="/A"/></pso></archive>"#
    );
    let report = plan(&game, &content, &[]);
    assert_eq!(
        report.blockers,
        [
            "XML file update/update.rpf/nothing.xml does not exist",
            "PSO file update/update.rpf/nothing.ymt does not exist"
        ]
    );
}

#[test]
fn a_file_that_is_not_a_pso_cannot_take_pso_edits() {
    let game = fake_game("pso-wrong");
    let content = format!(r#"{UPDATE}<pso path="plain.bin"><remove xpath="/A"/></pso></archive>"#);
    let report = plan(&game, &content, &[]);
    assert_eq!(report.blockers.len(), 1);
    assert!(report.blockers[0].starts_with("update/update.rpf/plain.bin: not a PSO file"), "{:?}", report.blockers);
}

#[test]
fn a_package_is_uninstalled_by_name_and_only_once() {
    let game = fake_game("uninstall");
    let content = format!(r#"{UPDATE}<add source="n">x.bin</add></archive>"#);
    install(game.path(), None, &package(&content, &[("n", b"1")])).unwrap();
    assert_eq!(uninstall(game.path(), "Nothing 1").unwrap_err().to_string(), "nothing recorded for \"Nothing 1\"");
    let undone = uninstall(game.path(), "Mod 1.0").unwrap();
    assert!(!undone.is_empty());
    assert_eq!(uninstall(game.path(), "Mod 1.0").unwrap_err().to_string(), "nothing recorded for \"Mod 1.0\"");
    let bare = Scratch::new("uninstall-bare");
    assert_eq!(uninstall(bare.path(), "Mod 1.0").unwrap_err().to_string(), "no mods folder");
}

#[test]
fn a_package_cannot_be_uninstalled_after_a_later_change_to_the_same_archive() {
    let game = fake_game("uninstall-later");
    let content = format!(r#"{UPDATE}<add source="n">x.bin</add></archive>"#);
    install(game.path(), None, &package(&content, &[("n", b"1")])).unwrap();
    openrage_app::install::apply(
        game.path(),
        None,
        "update/update.rpf",
        &[("y.bin".to_owned(), openrage_app::install::Op::Set(b"2".to_vec()))],
        "later change",
    )
    .unwrap();
    let error = uninstall(game.path(), "Mod 1.0").unwrap_err().to_string();
    assert!(error.starts_with("\"later change\" changed update/update.rpf later; undo that first"), "{error}");
    assert!(read(game.path(), "update/update.rpf/x.bin").is_some());
}

#[test]
fn an_unreadable_package_file_is_named_in_the_error() {
    let scratch = Scratch::new("package-open");
    let error = Package::open(&scratch.join("missing.oiv")).err().unwrap().to_string();
    assert!(error.starts_with("opening ") && error.ends_with("missing.oiv"), "{error}");
    let path = scratch.write("broken.oiv", b"not a zip");
    assert_eq!(Package::open(&path).err().unwrap().to_string(), "not a valid .oiv (ZIP) package");
}
