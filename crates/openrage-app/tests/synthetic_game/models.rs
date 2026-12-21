use openrage_app::models::{self, is_model};

use crate::support::{Game, archive_with_resource, ytd_file};

fn error_of(game: &Game, vpath: &str) -> String {
    match models::load(&game.root, None, vpath) {
        Ok(_) => panic!("{vpath} loaded"),
        Err(e) => e.to_string(),
    }
}

fn game() -> Game {
    let game = Game::new();
    game.archive(
        "common.rpf",
        &[
            ("models/plain.ydr", b"not a resource"),
            ("models/notes.txt", b"text"),
            ("models/path.ynd", b"not a resource"),
        ],
    );
    game.put("models.rpf", &archive_with_resource("textures.ytd"));
    game.put("wrong.rpf", &archive_with_resource("fake.ydr"));
    game.put("loose/model.ydr", b"loose");
    game
}

#[test]
fn a_model_that_is_not_there_does_not_load() {
    let game = game();
    assert_eq!(error_of(&game, "common.rpf/models/missing.ydr"), "path not found: common.rpf/models/missing.ydr");
    assert_eq!(error_of(&game, "nowhere.rpf/models/a.ydr"), "path not found: nowhere.rpf/models/a.ydr");
}

#[test]
fn a_loose_file_is_not_a_model_inside_an_archive() {
    let game = game();
    assert_eq!(error_of(&game, "loose/model.ydr"), "loose/model.ydr is not a file inside an archive");
}

#[test]
fn a_file_that_is_not_a_resource_does_not_load() {
    let game = game();
    assert_eq!(error_of(&game, "common.rpf/models/plain.ydr"), "path not found: models/plain.ydr is not a resource");
    assert_eq!(error_of(&game, "common.rpf/models/path.ynd"), "path not found: models/path.ynd is not a resource");
}

#[test]
fn a_resource_of_another_kind_is_named_as_not_a_model() {
    let game = game();
    let e = error_of(&game, "models.rpf/textures.ytd");
    assert_eq!(e, "textures.ytd is not a model (.ydr, .yft, .ydd, .ypt, .ybn, .ynd, .yvr, .ywr)");
}

#[test]
fn a_resource_that_is_not_the_drawable_its_name_says_does_not_load() {
    let game = game();
    assert_eq!(error_of(&game, "wrong.rpf/fake.ydr"), "unsupported drawable resource version 13");
}

#[test]
fn only_known_model_extensions_are_models() {
    assert!(is_model("models.rpf/a.YDR"));
    assert!(!is_model("models.rpf/a.ytd"));
}

#[test]
fn a_loose_resource_is_read_like_one_in_an_archive() {
    let game = game();
    game.put("loose/fake.ydr", &ytd_file());
    game.put("loose/textures.ytd", &ytd_file());
    assert_eq!(error_of(&game, "loose/fake.ydr"), "unsupported drawable resource version 13");
    let e = error_of(&game, "loose/textures.ytd");
    assert_eq!(e, "textures.ytd is not a model (.ydr, .yft, .ydd, .ypt, .ybn, .ynd, .yvr, .ywr)");
}

#[test]
fn a_loose_texture_dictionary_is_read() {
    let game = game();
    game.put("loose/textures.ytd", &ytd_file());
    let dict = openrage_app::textures::loose_dictionary(&game.root.join("loose/textures.ytd")).unwrap();
    assert_eq!(dict.textures[0].name, "t");
    assert!(openrage_app::textures::loose_dictionary(&game.root.join("loose/model.ydr")).is_err());
}

#[test]
fn a_texture_variant_is_read_from_next_to_the_model() {
    let game = game();
    game.put("loose/hat_diff_000_b.ytd", &ytd_file());
    for model in ["loose/hat_000.ydd", "models.rpf/hat_000.ydd"] {
        let file = if model.starts_with("loose") { "hat_diff_000_b.ytd" } else { "textures.ytd" };
        assert_eq!(models::load_variant(&game.root, None, model, file).unwrap().textures[0].name, "t");
        assert!(models::load_variant(&game.root, None, model, "missing.ytd").is_err());
    }
}

#[test]
fn only_a_regular_file_is_read_as_a_loose_resource() {
    let game = game();
    game.put("loose/folder.ytd/a.txt", b"");
    let folder = game.root.join("loose/folder.ytd");
    assert!(!openrage_app::textures::is_loose_resource(&folder));
    let e = openrage_app::textures::loose_dictionary(&folder).unwrap_err().to_string();
    assert!(e.ends_with("folder.ytd is not a file"), "{e}");
    // A device that never ends.
    #[cfg(unix)]
    {
        let zero = game.root.join("loose/zero.ytd");
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        assert!(!openrage_app::textures::is_loose_resource(&zero));
        assert!(openrage_app::textures::loose_dictionary(&zero).is_err());
    }
}
