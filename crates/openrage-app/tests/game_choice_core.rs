//! The app's core asks the game of a folder through `Game`: a folder with the programs of several
//! games keeps the order it had before (RDR2, then GTA IV, then GTA V), and GTA IV and GTA VI have
//! no animation links yet.

mod common;

use common::Scratch;
use openrage_app::model_anims::{ModelRef, lookup};

const NOTE: &str = "OpenRAGE does not read which animations this game links to its models yet.";

fn note_of(files: &[&str]) -> String {
    let s = Scratch::new("choice-core");
    for f in files {
        s.write(f, b"MZ");
    }
    lookup(s.path(), None, ModelRef { vpath: "x/y.ydr", ped: None }).note
}

#[test]
fn gta4_and_gta6_have_no_animation_links() {
    assert_eq!(note_of(&["GTAIV.exe"]), NOTE);
    assert_eq!(note_of(&["game_scarlett_master.exe"]), NOTE);
}

#[test]
fn gta4_next_to_gta5_is_read_as_gta4() {
    assert_eq!(note_of(&["GTAIV.exe", "GTA5.exe"]), NOTE);
}

#[test]
fn a_stray_gta6_program_does_not_hide_gta4_or_gta5() {
    assert_eq!(note_of(&["GTAIV.exe", "game_scarlett_master.exe"]), NOTE);
    assert_ne!(note_of(&["GTA5.exe", "game_scarlett_master.exe"]), NOTE);
}
