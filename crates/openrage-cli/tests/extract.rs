//! `extract` with several paths and `--as`. The `dirs` crate ignores the environment on Windows, so
//! the config and cache folders cannot be redirected there; these tests run where they can.
#![cfg(unix)]

mod common;

use common::{CONFIG_XML, HELLO, Sandbox, path_str, read_dir_names};

#[test]
fn extract_takes_several_paths_into_one_folder() {
    let s = Sandbox::with_game();
    let out_dir = s.path("out");
    let out =
        s.run(&["extract", "common.rpf/data/hello.txt", "common.rpf/textures", "-o", &path_str(&out_dir)]).success();
    assert!(out.stdout.starts_with("Extracted 2 files ("), "{}", out.stdout);
    assert_eq!(read_dir_names(&out_dir), ["hello.txt", "textures"]);
    assert_eq!(std::fs::read(out_dir.join("hello.txt")).unwrap(), HELLO);
    assert_eq!(read_dir_names(&out_dir.join("textures")), ["test.ytd"]);
}

#[test]
fn extract_as_converts_textures_and_metadata_and_keeps_the_rest() {
    let s = Sandbox::with_game();
    let out_dir = s.path("out");
    let out = s
        .run(&["extract", "common.rpf/data", "common.rpf/textures", "--as", "all", "-o", &path_str(&out_dir)])
        .success();
    assert!(out.stdout.contains(" — 2 converted, 2 extracted as they are"), "{}", out.stdout);
    assert_eq!(read_dir_names(&out_dir.join("data")), ["config.xml", "hello.txt", "peds.pso.xml"]);
    assert_eq!(std::fs::read(out_dir.join("data/config.xml")).unwrap(), CONFIG_XML);
    assert_eq!(read_dir_names(&out_dir.join("textures/test")), ["alpha.png", "beta.png"]);
}

#[test]
fn extract_as_works_on_a_single_file() {
    let s = Sandbox::with_game();
    let out_dir = s.path("out");
    s.run(&["extract", "common.rpf/textures/test.ytd", "--as", "dds", "-o", &path_str(&out_dir)]).success();
    assert_eq!(read_dir_names(&out_dir.join("test")), ["alpha.dds", "beta.dds"]);
}

#[test]
fn extract_goes_on_past_a_missing_path_and_then_fails() {
    let s = Sandbox::with_game();
    let out_dir = s.path("out");
    let out =
        s.run(&["extract", "common.rpf/nope.txt", "common.rpf/data/hello.txt", "-o", &path_str(&out_dir)]).failure();
    assert!(out.stderr.contains("warning: common.rpf/nope.txt: "), "{}", out.stderr);
    assert_eq!(read_dir_names(&out_dir), ["hello.txt"]);
}

#[test]
fn extract_refuses_an_unknown_format_and_expanding_a_batch() {
    let s = Sandbox::with_game();
    let out = s.run(&["extract", "common.rpf/data", "--as", "jpeg"]).failure();
    assert!(
        out.stderr.contains("unknown format \"jpeg\" (one of: raw, png, dds, xml, glb, wav, openformats, all)"),
        "{}",
        out.stderr
    );
    let out = s.run(&["extract", "common.rpf/data", "--as", "xml", "--expand-archives"]).failure();
    assert!(out.stderr.contains("--expand-archives works with one path and without --as"), "{}", out.stderr);
}
