//! `openrage verify` and the game folder: which game it checks is not guessed.
//!
//! The `dirs` crate ignores the environment on Windows, so these run on Unix only.
#![cfg(unix)]

mod common;

use common::Sandbox;

#[test]
fn a_folder_with_the_programs_of_two_games_is_an_error_not_a_guess() {
    let s = Sandbox::with_game();
    std::fs::write(s.game.join("GTAIV.exe"), b"MZ").unwrap();
    std::fs::write(s.game.join("GTA5.exe"), b"MZ").unwrap();
    let out = s.run(&["verify"]).failure();
    assert!(out.stderr.contains("holds the programs of GTA IV and GTA V"), "{}", out.stderr);
    assert!(out.stderr.contains("--use-game <gta4|gta5>"), "{}", out.stderr);
}

/// A sandbox whose game folder holds the programs of GTA IV and GTA V.
fn two_games() -> Sandbox {
    let s = Sandbox::with_game();
    std::fs::write(s.game.join("GTAIV.exe"), b"MZ").unwrap();
    std::fs::write(s.game.join("GTA5.exe"), b"MZ").unwrap();
    s
}

#[test]
fn use_game_picks_one_of_the_games_the_folder_holds() {
    let s = two_games();
    s.run(&["--use-game", "gta5", "verify"]).success();
}

#[test]
fn use_game_names_a_game_the_folder_does_not_hold_is_an_error() {
    let s = two_games();
    let out = s.run(&["--use-game", "rdr2", "verify"]).failure();
    assert!(
        out.stderr.contains("--use-game rdr2:") && out.stderr.contains("holds GTA IV and GTA V, not that game"),
        "{}",
        out.stderr
    );
    let s = Sandbox::with_game();
    let out = s.run(&["--use-game", "gta5", "verify"]).failure();
    assert!(out.stderr.contains("holds no known game"), "{}", out.stderr);
    let out = s.run(&["--use-game", "quake", "verify"]).failure();
    assert!(out.stderr.contains("invalid value"), "{}", out.stderr);
}

#[test]
fn a_folder_of_one_game_or_none_is_checked() {
    let s = Sandbox::with_game();
    s.run(&["verify"]).success();
    std::fs::write(s.game.join("GTA5_Enhanced.exe"), b"MZ").unwrap();
    s.run(&["verify"]).success();
}

#[test]
fn gta6_takes_no_format_flag() {
    let s = Sandbox::with_game();
    std::fs::write(s.game.join("game_scarlett_master.exe"), b"MZ").unwrap();
    let out = s.run(&["verify", "--textures"]).failure();
    assert!(out.stderr.contains("GTA VI verification checks archive data"), "{}", out.stderr);
}

#[test]
fn cutscenes_belong_to_gta4_only() {
    let s = Sandbox::with_game();
    let out = s.run(&["verify", "--cutscenes"]).failure();
    assert!(out.stderr.contains("--cutscenes checks GTA IV cutscenes; this is not GTA IV"), "{}", out.stderr);
}
