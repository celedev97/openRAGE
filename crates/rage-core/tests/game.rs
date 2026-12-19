//! Telling the games apart by the files of a game folder.
#![allow(clippy::disallowed_methods)] // these tests are of `Game::programs` itself

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rage_core::game::{Detection, GTA4_EXE, GTA5_ENHANCED_EXE, GTA5_EXE, GTA6_EXE, Game, Gta5Edition, RDR2_EXE};

/// The first four bytes of an RPF9 archive.
const RPF9: &[u8; 4] = b"9FPR";

/// A folder of its own below Cargo's temporary directory for tests, with the given files, removed again when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(files: &[&str]) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rage-core-game-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for f in files {
            let path = dir.join(f);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"MZ").unwrap();
        }
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const LEGACY: Game = Game::Gta5(Gta5Edition::Legacy);
const ENHANCED: Game = Game::Gta5(Gta5Edition::Enhanced);

#[test]
fn one_program_tells_one_game() {
    let cases = [
        (&[GTA4_EXE][..], Game::Gta4),
        (&[GTA5_EXE][..], LEGACY),
        (&[GTA5_ENHANCED_EXE][..], ENHANCED),
        (&[RDR2_EXE][..], Game::Rdr2),
        (&[GTA6_EXE][..], Game::Gta6),
    ];
    for (files, game) in cases {
        let s = Scratch::new(files);
        assert_eq!(Game::detect(&s.0), Detection::Found(game), "{files:?}");
        assert_eq!(Game::detect(&s.0).game(), Some(game));
    }
}

#[test]
fn both_editions_of_gta5_are_the_enhanced_one() {
    let s = Scratch::new(&[GTA5_EXE, GTA5_ENHANCED_EXE]);
    assert_eq!(Game::detect(&s.0), Detection::Found(ENHANCED));
}

#[test]
fn programs_of_several_games_are_not_guessed() {
    let s = Scratch::new(&[GTA4_EXE, GTA5_EXE, RDR2_EXE, GTA6_EXE]);
    assert_eq!(Game::detect(&s.0), Detection::Ambiguous(vec![Game::Gta4, LEGACY, Game::Rdr2, Game::Gta6]));
    assert_eq!(Game::detect(&s.0).game(), None);
    let s = Scratch::new(&[RDR2_EXE, GTA5_ENHANCED_EXE, GTA5_EXE]);
    assert_eq!(Game::detect(&s.0), Detection::Ambiguous(vec![ENHANCED, Game::Rdr2]));
}

#[test]
fn gta6_is_also_told_by_rpf9_archives_when_no_program_is_there() {
    let s = Scratch::new(&[]);
    assert_eq!(Game::detect(&s.0), Detection::Unknown);
    fs::write(s.0.join("other.rpf"), b"RPF7").unwrap();
    assert_eq!(Game::detect(&s.0), Detection::Unknown);
    fs::write(s.0.join("dlc.RPF"), RPF9).unwrap();
    assert_eq!(Game::detect(&s.0), Detection::Found(Game::Gta6));
    let s = Scratch::new(&[]);
    fs::write(s.0.join("common.rpf"), RPF9).unwrap();
    assert_eq!(Game::detect(&s.0), Detection::Found(Game::Gta6));
    // A program of another game wins: the archives do not make it ambiguous.
    fs::write(s.0.join(GTA5_EXE), b"MZ").unwrap();
    assert_eq!(Game::detect(&s.0), Detection::Found(LEGACY));
}

#[test]
fn an_empty_or_missing_folder_holds_no_game() {
    let s = Scratch::new(&["readme.txt"]);
    assert_eq!(Game::detect(&s.0), Detection::Unknown);
    assert_eq!(Game::detect(&s.0.join("missing")), Detection::Unknown);
}

#[test]
fn the_outer_steam_folder_of_gta4_gives_its_inner_one() {
    let s = Scratch::new(&["GTAIV/GTAIV.exe"]);
    assert_eq!(Game::normalize_dir(&s.0), s.0.join("GTAIV"));
    assert_eq!(Game::detect(&s.0), Detection::Unknown);
    assert_eq!(Game::detect(&Game::normalize_dir(&s.0)), Detection::Found(Game::Gta4));
    let s = Scratch::new(&[GTA4_EXE, "GTAIV/GTAIV.exe"]);
    assert_eq!(Game::normalize_dir(&s.0), s.0);
    let s = Scratch::new(&[GTA5_EXE]);
    assert_eq!(Game::normalize_dir(&s.0), s.0);
}

#[test]
fn the_programs_alone_do_not_tell_gta6_by_its_archives() {
    let s = Scratch::new(&[]);
    fs::write(s.0.join("common.rpf"), RPF9).unwrap();
    assert_eq!(Game::programs(&s.0), []);
    assert_eq!(Game::detect(&s.0).candidates(), [Game::Gta6]);
    let s = Scratch::new(&[GTA4_EXE, RDR2_EXE]);
    assert_eq!(Game::programs(&s.0), [Game::Gta4, Game::Rdr2]);
    assert_eq!(Game::detect(&s.0).candidates(), [Game::Gta4, Game::Rdr2]);
}
