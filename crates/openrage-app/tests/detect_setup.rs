//! Telling the games apart by their files, listing archives, and the first steps of the key setup (those that stop
//! before anything is written to the user's settings).

mod common;

use std::path::PathBuf;

use common::Scratch;
use openrage_app::detect::{self, collect_archives, collect_rpfs};
use openrage_app::setup::{self, KeyBlobRequired};

/// Whether the folder holds the game of `key` (see [`detect::game_of`]).
fn is(dir: &std::path::Path, key: &str) -> bool {
    detect::game_of(dir, &[key]).is_some()
}

fn with(files: &[&str]) -> Scratch {
    let s = Scratch::new("games");
    for f in files {
        s.write(f, b"MZ");
    }
    s
}

fn relative(root: &Scratch, found: &[PathBuf]) -> Vec<String> {
    found.iter().map(|p| p.strip_prefix(root.path()).unwrap().to_string_lossy().replace('\\', "/")).collect()
}

#[test]
fn each_game_is_told_by_its_program() {
    let cases = [
        (&["GTA5.exe"][..], Some("GTA V")),
        (&["GTA5_Enhanced.exe"][..], Some("GTA V Enhanced")),
        (&["GTA5.exe", "GTA5_Enhanced.exe"][..], Some("GTA V Enhanced")),
        (&["GTAIV.exe"][..], Some("GTA IV")),
        (&["RDR2.exe"][..], Some("RDR2")),
        (&["RDR2.exe", "GTA5.exe"][..], Some("RDR2")),
        (&["game_scarlett_master.exe"][..], Some("GTA VI")),
        (&["readme.txt"][..], None),
        (&[][..], None),
    ];
    for (files, name) in cases {
        let s = with(files);
        assert_eq!(detect::game_name(s.path()), name, "{files:?}");
        assert_eq!(detect::is_game_dir(s.path()), name.is_some(), "{files:?}");
    }
}

#[test]
fn the_kinds_of_game_folder_exclude_each_other_where_they_must() {
    let v = with(&["GTA5.exe"]);
    assert!(is(v.path(), "gta5") && !is(v.path(), "rdr2") && !is(v.path(), "gta6"));
    let rdr = with(&["RDR2.exe"]);
    assert!(is(rdr.path(), "rdr2") && !is(rdr.path(), "gta5"));
    let four = with(&["GTAIV.exe", "game_scarlett_master.exe"]);
    assert!(!is(four.path(), "gta6"), "GTA IV wins over a stray program");
    assert!(!is(four.path(), "gta5"));
    assert!(!detect::is_game_dir(&four.join("missing")));
}

#[test]
fn a_program_without_an_icon_gives_no_game_icon() {
    for exe in ["GTA5.exe", "GTAIV.exe", "RDR2.exe", "game_scarlett_master.exe"] {
        let s = with(&[exe]);
        assert!(detect::game_icon(s.path()).is_none(), "{exe}");
    }
    assert!(detect::game_icon(with(&[]).path()).is_none());
}

#[test]
fn archives_are_collected_sorted_with_folders_in_place() {
    let s = with(&["b.rpf", "a.RPF", "notes.txt", "x64/z.rpf", "x64/a.rpf", "x64/sub/deep.rpf", "c/readme.md"]);
    s.write("update/.openrage/originals/kept.rpf", b"");
    s.write("update/mine.rpf", b"");
    let mut found = Vec::new();
    collect_rpfs(s.path(), &mut found);
    assert_eq!(
        relative(&s, &found),
        ["a.RPF", "b.rpf", "update/mine.rpf", "x64/a.rpf", "x64/sub/deep.rpf", "x64/z.rpf"]
    );
}

#[test]
fn archives_of_other_kinds_are_collected_by_extension() {
    let s = with(&["pc/a.img", "pc/b.IMG", "pc/c.rpf", "d.wpl"]);
    let mut found = Vec::new();
    collect_archives(s.path(), &["img", "wpl"], &mut found);
    assert_eq!(relative(&s, &found), ["d.wpl", "pc/a.img", "pc/b.IMG"]);
    let mut none = Vec::new();
    collect_archives(&s.join("missing"), &["img"], &mut none);
    assert!(none.is_empty());
}

#[test]
fn the_enhanced_executable_is_preferred() {
    let s = with(&["GTA5.exe"]);
    assert_eq!(setup::find_exe(s.path()), Some(s.join("GTA5.exe")));
    s.write("GTA5_Enhanced.exe", b"MZ");
    assert_eq!(setup::find_exe(s.path()), Some(s.join("GTA5_Enhanced.exe")));
    assert_eq!(setup::find_exe(&s.join("missing")), None);
}

#[test]
fn the_key_setup_needs_an_executable() {
    let s = with(&["readme.txt"]);
    let mut lines = Vec::new();
    let error = setup::derive_keys(s.path(), None, None, &mut |l| lines.push(l.to_owned())).err().unwrap();
    assert_eq!(error.to_string(), "no GTA5_Enhanced.exe or GTA5.exe in the game directory");
    assert!(lines.is_empty());
}

#[test]
fn an_executable_that_is_not_gta_gives_no_keys() {
    let s = Scratch::new("setup-junk");
    let exe = s.write("GTA5.exe", &[0u8; 4096]);
    let mut lines = Vec::new();
    let error = setup::derive_keys(s.path(), None, None, &mut |l| lines.push(l.to_owned())).err().unwrap();
    assert_eq!(error.to_string(), "AES key not found — is this a GTA V executable?");
    assert_eq!(lines, [format!("Scanning {} …", exe.display())]);
}

#[test]
fn an_executable_that_cannot_be_read_is_named() {
    let s = Scratch::new("setup-missing");
    let exe = s.join("nothing.exe");
    let error = setup::derive_keys(s.path(), Some(&exe), None, &mut |_| {}).err().unwrap();
    assert_eq!(error.to_string(), format!("reading {}", exe.display()));
}

#[test]
fn the_key_blob_message_is_an_error_of_its_own() {
    let error: Box<dyn std::error::Error> = Box::new(KeyBlobRequired { exe: PathBuf::from("GTA5_Enhanced.exe") });
    assert!(error.to_string().contains("a CodeWalker key blob (magic.dat) is required"));
    assert!(setup::CODEWALKER_MAGIC_PAGE.starts_with("https://github.com/"));
}

#[test]
fn asi_status_reads_the_edition_from_the_programs() {
    use openrage_app::mods::asi;
    let s = Scratch::new("asi-edition");
    s.write("GTA5.exe", b"MZ");
    assert!(!asi::status(s.path()).unwrap().enhanced);
    // Enhanced next to Legacy is Enhanced; a BattleEye launcher is not a program of its own.
    s.write("GTA5_Enhanced.exe", b"MZ");
    s.write("GTA5_Enhanced_BE.exe", b"MZ");
    let status = asi::status(s.path()).unwrap();
    assert!(status.enhanced && status.battleye);
    let other = Scratch::new("asi-other");
    other.write("GTAIV.exe", b"MZ");
    assert!(asi::status(other.path()).unwrap_err().to_string().contains("not a GTA V folder"));
}

#[test]
fn a_stray_gta6_program_is_not_the_game_that_is_open() {
    let four = with(&["GTAIV.exe", "game_scarlett_master.exe"]);
    assert_eq!(detect::game_of(four.path(), &["gta6"]), None, "GTA IV is open, not GTA VI");
    assert_eq!(detect::game_of(four.path(), &["gta6", "gta4"]), Some(rage_core::game::Game::Gta4));
    let alone = with(&["game_scarlett_master.exe"]);
    assert_eq!(detect::game_of(alone.path(), &["gta6"]), Some(rage_core::game::Game::Gta6));
}
