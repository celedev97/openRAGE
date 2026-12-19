//! Pins down how the ways of telling a game folder apart behave today, next to
//! `rage_core::game::Game::detect`, which is to replace them.
//!
//! Each row is one folder (the files in it) and what every way makes of it:
//! `batch::game_of`, `detect::game_name`, `plugins::game_id`,
//! `rage_mods::overlay::folder_name`, `assets::game_of` and the new detection.
//! The rows where the old ways disagree are the point of the table: they are
//! the folders with the programs of two games, and the one with only GTA VI
//! archives or no game at all. Moving a caller to `Game::detect` must not
//! change a row without this table saying so.

mod common;

use common::Scratch;
use openrage_app::{assets, batch, detect, plugins};
use rage_core::game::{Detection, Game};

/// What every way says of a folder, as text.
fn row(files: &[&str]) -> [String; 6] {
    let s = Scratch::new("detection");
    for f in files {
        s.write(f, b"MZ");
    }
    let dir = s.path();
    [
        batch::game_of(dir).key().to_owned(),
        format!("{:?}", detect::game_name(dir)),
        format!("{:?}", plugins::game_id(dir)),
        rage_mods::overlay::folder_name(dir).to_owned(),
        format!("{:?}", assets::game_of(dir)),
        match Game::detect(dir) {
            Detection::Unknown => "Unknown".to_owned(),
            Detection::Found(g) => format!("Found({})", g.name()),
            Detection::Ambiguous(c) => {
                format!("Ambiguous({})", c.iter().map(|g| g.name()).collect::<Vec<_>>().join(", "))
            }
        },
    ]
}

/// (files, batch, game_name, plugin, overlay, assets, new)
type Case = (&'static [&'static str], [&'static str; 6]);

#[rustfmt::skip]
const SINGLE: &[Case] = &[
    (&["GTA5.exe"],          ["gta5", "Some(\"GTA V\")",          "Gta5", "mods",        "Some(Gta5(Legacy))", "Found(GTA V)"]),
    (&["GTA5_Enhanced.exe"], ["gta5", "Some(\"GTA V Enhanced\")", "Gta5", "mods",        "Some(Gta5(Legacy))", "Found(GTA V Enhanced)"]),
    (&["GTAIV.exe"],         ["gta4", "Some(\"GTA IV\")",         "Gta4", "update",      "Some(Gta4)", "Found(GTA IV)"]),
    (&["RDR2.exe"],          ["rdr2", "Some(\"RDR2\")",           "Rdr2", "lml/replace", "None",       "Found(RDR2)"]),
    // GTA VI: the plugin way has no GTA VI and says GTA V.
    (&["game_scarlett_master.exe"], ["gta6", "Some(\"GTA VI\")",  "Gta5", "mods",        "Some(Gta6)", "Found(GTA VI)"]),
    // No game: `batch` and `plugins` fall back to GTA V.
    (&["readme.txt"],        ["gta5", "None",                     "Gta5", "mods",        "None",       "Unknown"]),
];

#[rustfmt::skip]
const SEVERAL: &[Case] = &[
    // Both programs of GTA V: one game, the Enhanced edition wins everywhere.
    (&["GTA5.exe", "GTA5_Enhanced.exe"], ["gta5", "Some(\"GTA V Enhanced\")", "Gta5", "mods", "Some(Gta5(Legacy))", "Found(GTA V Enhanced)"]),
    // GTA IV and GTA V: all ways say GTA IV except `game_name`, which says GTA V (it asks GTA V first).
    (&["GTAIV.exe", "GTA5.exe"],   ["gta4", "Some(\"GTA V\")", "Gta4", "update",      "Some(Gta4)", "Ambiguous(GTA IV, GTA V)"]),
    // RDR2 and GTA V: all old ways say RDR2 (`assets` has no RDR2 and leaves GTA V out too).
    (&["RDR2.exe", "GTA5.exe"],    ["rdr2", "Some(\"RDR2\")",  "Rdr2", "lml/replace", "None",       "Ambiguous(GTA V, RDR2)"]),
    // GTA IV and RDR2: `overlay` and `assets` say GTA IV, the others RDR2 (they ask RDR2 first).
    (&["GTAIV.exe", "RDR2.exe"],   ["rdr2", "Some(\"RDR2\")",  "Rdr2", "update",      "Some(Gta4)", "Ambiguous(GTA IV, RDR2)"]),
    // A stray GTA VI program next to GTA IV or GTA V: the old ways keep the other game.
    (&["GTAIV.exe", "game_scarlett_master.exe"], ["gta4", "Some(\"GTA IV\")", "Gta4", "update", "Some(Gta4)", "Ambiguous(GTA IV, GTA VI)"]),
    (&["GTA5.exe", "game_scarlett_master.exe"],  ["gta5", "Some(\"GTA V\")",  "Gta5", "mods",   "Some(Gta5(Legacy))", "Ambiguous(GTA V, GTA VI)"]),
    (&["RDR2.exe", "game_scarlett_master.exe"],  ["rdr2", "Some(\"RDR2\")",   "Rdr2", "lml/replace", "None", "Ambiguous(RDR2, GTA VI)"]),
];

#[test]
fn a_folder_with_one_game_is_told_the_same_by_the_old_ways() {
    for (files, expected) in SINGLE {
        assert_eq!(&row(files), expected, "{files:?}");
    }
}

#[test]
fn a_folder_with_programs_of_several_games_is_where_the_old_ways_differ() {
    for (files, expected) in SEVERAL {
        assert_eq!(&row(files), expected, "{files:?}");
    }
}

#[test]
fn rpf9_archives_alone_tell_gta6_the_same_as_its_program() {
    let magic = 0x5250_4639_u32.to_le_bytes();
    for file in ["common.rpf", "x.rpf"] {
        let s = Scratch::new("detection-rpf9");
        let path = s.write(file, &magic);
        assert!(rage_rpf::Rpf9::file_is_rpf9(&path), "the magic in rage_core is the one of rage_rpf");
        let dir = s.path();
        assert_eq!(batch::game_of(dir).key(), "gta6");
        assert_eq!(detect::game_name(dir), Some("GTA VI"));
        assert_eq!(format!("{:?}", plugins::game_id(dir)), "Gta5");
        assert_eq!(rage_mods::overlay::folder_name(dir), "mods");
        assert_eq!(assets::game_of(dir), Some(Game::Gta6));
        assert_eq!(Game::detect(dir), Detection::Found(Game::Gta6));
    }
}

#[test]
fn rpf9_archives_next_to_a_program_leave_that_game() {
    let magic = 0x5250_4639_u32.to_le_bytes();
    let s = Scratch::new("detection-rpf9-exe");
    s.write("common.rpf", &magic);
    s.write("GTA5.exe", b"MZ");
    assert_eq!(batch::game_of(s.path()).key(), "gta5");
    assert_eq!(detect::game_name(s.path()), Some("GTA V"));
    assert_eq!(Game::detect(s.path()), Detection::Found(Game::Gta5(rage_core::game::Gta5Edition::Legacy)));
}

#[test]
fn the_outer_steam_folder_of_gta4_is_told_by_nobody_and_normalised_the_same() {
    let s = Scratch::new("detection-steam");
    s.write("GTAIV/GTAIV.exe", b"MZ");
    assert_eq!(openrage_app::gta4::normalize_dir(s.path()), Game::normalize_dir(s.path()));
    assert_eq!(Game::detect(s.path()), Detection::Unknown);
    assert_eq!(openrage_app::detect::game_of(s.path(), &["gta4"]), None);
}

#[test]
fn the_names_and_programs_of_the_types_are_the_ones_the_old_ways_use() {
    for game in Game::ALL {
        for exe in game.executables() {
            let s = Scratch::new("detection-exe");
            s.write(exe, b"MZ");
            assert_eq!(Game::detect(s.path()).game().map(Game::key), Some(game.key()), "{exe}");
            assert_eq!(
                rage_mods::overlay::folder_name(s.path()),
                Game::detect(s.path()).game().unwrap().overlay_folder()
            );
        }
    }
}
