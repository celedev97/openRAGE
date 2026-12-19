//! The commands that differ by game (`map`, `text --import`, `xml --set`, `audio`, `keys`) and the
//! game folder: a folder of two games is an error, and a flag of another game says so.
//!
//! The `dirs` crate ignores the environment on Windows, so these run on Unix only.
#![cfg(unix)]

mod common;

use common::Sandbox;

/// A sandbox whose game folder holds the programs of GTA IV and GTA V.
fn two_games() -> Sandbox {
    let s = Sandbox::with_game();
    std::fs::write(s.game.join("GTAIV.exe"), b"MZ").unwrap();
    std::fs::write(s.game.join("GTA5.exe"), b"MZ").unwrap();
    s
}

#[test]
fn a_folder_of_two_games_is_not_guessed_by_the_commands_that_differ_by_game() {
    let s = two_games();
    let wav = s.path("a.wav");
    std::fs::write(&wav, b"RIFF").unwrap();
    let wav = wav.to_str().unwrap();
    let args: [&[&str]; 6] = [
        &["map", "x.ymap"],
        &["text", "x.gxt2", "--import", wav],
        &["xml", "x.ymap", "--set", wav],
        &["audio", "x.awc"],
        &["audio", "x.awc", "--replace", wav],
        &["audio", "x.awc", "--replace-channel", &format!("0={wav}")],
    ];
    for a in args {
        let out = s.run(a).failure();
        assert!(out.stderr.contains("holds the programs of GTA IV and GTA V"), "{a:?}: {}", out.stderr);
    }
    let out = s.run(&["keys"]).failure();
    assert!(out.stderr.contains("holds the programs of GTA IV and GTA V"), "{}", out.stderr);
}

#[test]
fn a_flag_of_another_game_is_named() {
    let s = Sandbox::with_game();
    std::fs::write(s.game.join("GTA5.exe"), b"MZ").unwrap();
    let wav = s.path("a.wav");
    std::fs::write(&wav, b"RIFF").unwrap();
    let wav = wav.to_str().unwrap();
    let out = s.run(&["audio", "x.awc", "--replace", wav]).failure();
    assert_eq!(out.stderr, "error: --replace works for GTA IV's sounds\n");
    let out = s.run(&["xml", "x.ymap", "--set", wav]).failure();
    assert_eq!(out.stderr, "error: --set is for Red Dead Redemption 2 only so far\n");
}

#[test]
fn replacing_stream_channels_is_for_gta_v_only() {
    let s = Sandbox::with_game();
    std::fs::write(s.game.join("GTAIV.exe"), b"MZ").unwrap();
    let wav = s.path("a.wav");
    std::fs::write(&wav, b"RIFF").unwrap();
    let spec = format!("0={}", wav.to_str().unwrap());
    let out = s.run(&["audio", "x.awc", "--replace-channel", &spec]).failure();
    assert!(out.stderr.ends_with("error: --replace-channel works for GTA V's streams\n"), "{}", out.stderr);
    // --save needs one of the two replace options, and the two do not go together.
    let out = s.run(&["audio", "x.awc", "--save", "out.awc"]).failure();
    assert!(out.stderr.contains("--replace"), "{}", out.stderr);
    let out = s.run(&["audio", "x.awc", "--replace", wav.to_str().unwrap(), "--replace-channel", &spec]).failure();
    assert!(out.stderr.contains("cannot be used"), "{}", out.stderr);
}

#[test]
fn use_game_chooses_the_game_for_a_folder_of_two() {
    let s = two_games();
    let wav = s.path("a.wav");
    std::fs::write(&wav, b"RIFF").unwrap();
    let wav = wav.to_str().unwrap();
    // GTA V is chosen, so GTA IV's --replace is named as not working here.
    let out = s.run(&["--use-game", "gta5", "audio", "x.awc", "--replace", wav]).failure();
    assert_eq!(out.stderr, "error: --replace works for GTA IV's sounds\n");
    let out = s.run(&["--use-game", "gta5", "xml", "x.ymap", "--set", wav]).failure();
    assert_eq!(out.stderr, "error: --set is for Red Dead Redemption 2 only so far\n");
    // `keys` is no longer blocked: GTA V is chosen, and its folder has no real program to scan.
    let out = s.run(&["--use-game", "gta5", "keys"]).failure();
    assert!(!out.stderr.contains("not clear which game"), "{}", out.stderr);
}
