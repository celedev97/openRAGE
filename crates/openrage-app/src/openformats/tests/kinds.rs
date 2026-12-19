use super::super::*;

#[test]
fn game_files_are_told_by_their_extension() {
    assert_eq!(Kind::of_game_file("car.ydr"), Some(Kind::Drawable));
    assert_eq!(Kind::of_game_file("car.YFT"), Some(Kind::Fragment));
    assert_eq!(Kind::of_game_file("peds.ydd"), Some(Kind::Dictionary));
    assert_eq!(Kind::of_game_file("a.b.ytd"), Some(Kind::Textures));
    assert_eq!(Kind::of_game_file("car.odr"), None);
    assert_eq!(Kind::of_game_file("ydr"), None);
}

#[test]
fn each_kind_has_its_openformats_extension() {
    let exts = [Kind::Drawable, Kind::Fragment, Kind::Dictionary, Kind::Textures].map(Kind::open_ext);
    assert_eq!(exts, ["odr", "oft", "odd", "otd"]);
}

#[test]
fn open_extensions_map_back_to_game_extensions() {
    assert_eq!(game_ext("odr"), Some("ydr"));
    assert_eq!(game_ext("OFT"), Some("yft"));
    assert_eq!(game_ext("odd"), Some("ydd"));
    assert_eq!(game_ext("otd"), Some("ytd"));
    assert_eq!(game_ext("ydr"), None);
}

#[test]
fn the_stem_drops_folders_and_the_last_extension() {
    assert_eq!(stem("car.ydr"), "car");
    assert_eq!(stem("dir/sub\\car.ydr"), "car");
    assert_eq!(stem("a.b.ydr"), "a.b");
    assert_eq!(stem("plain"), "plain");
}

#[test]
fn exporting_a_file_without_counterpart_is_an_error() {
    let res = Resource { version: 0, system: Vec::new(), graphics: Vec::new() };
    let err = export(&res, "readme.txt").unwrap_err();
    assert_eq!(err.to_string(), "readme.txt has no openFormats counterpart");
}

#[test]
fn a_resource_that_is_no_drawable_is_not_exported() {
    let res = Resource { version: 0, system: vec![0; 4], graphics: Vec::new() };
    assert!(export(&res, "car.ydr").is_err());
}
