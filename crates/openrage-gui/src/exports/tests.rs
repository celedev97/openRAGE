use super::*;
use crate::util::test_support::*;

fn disk() -> Listing {
    listing("x64", Location::Disk(PathBuf::from("/game/x64")), Vec::new())
}

fn exports(name: &str, kind: ItemKind) -> Vec<Export> {
    of(&disk(), &item(name, kind))
}

#[test]
fn texture_dictionaries_export_to_pictures_and_gta_v_ones_to_openformats() {
    assert_eq!(exports("props.ytd", ItemKind::Resource), [Export::Png, Export::Dds, Export::OpenFormats]);
    assert_eq!(exports("props.wtd", ItemKind::Resource), [Export::Png, Export::Dds]);
}

#[test]
fn models_export_to_gltf_and_gta_v_ones_to_openformats() {
    for name in ["adder.ydr", "adder.yft", "peds.ydd"] {
        assert_eq!(exports(name, ItemKind::Resource), [Export::Gltf, Export::OpenFormats], "{name}");
    }
    assert_eq!(exports("car.wdr", ItemKind::Resource), [Export::Gltf]);
    assert_eq!(exports("player_zero", ItemKind::Ped), [Export::Gltf]);
}

#[test]
fn metadata_text_tables_and_movies_have_their_format() {
    assert_eq!(exports("map.ymap", ItemKind::Resource), [Export::Xml]);
    assert_eq!(exports("global.gxt2", ItemKind::File), [Export::Text]);
    assert_eq!(exports("hud.gfx", ItemKind::File), [Export::Swf]);
    assert_eq!(exports("readme.txt", ItemKind::File), []);
}

#[test]
fn audio_containers_export_to_openformats_and_wav() {
    assert_eq!(exports("boar_near.awc", ItemKind::File), [Export::OpenFormats, Export::Wav]);
    assert_eq!(Export::Wav.batch(), Some("wav"));
}

#[test]
fn folders_removed_files_and_container_entries_have_none() {
    assert_eq!(exports("levels", ItemKind::Dir), []);
    assert_eq!(exports("dlc.rpf", ItemKind::Archive), []);
    let removed = Item { mark: Some(Mark::Removed), ..item("adder.ydr", ItemKind::Resource) };
    assert_eq!(of(&disk(), &removed), []);
    let history = listing("", Location::History, Vec::new());
    assert_eq!(of(&history, &item("map.ymap", ItemKind::Resource)), []);
}

#[test]
fn every_export_has_its_own_action() {
    for e in ALL {
        assert_eq!(Export::of_action(e.action()), Some(e));
    }
    assert_eq!(Export::of_action("extract"), None);
}

#[test]
fn every_kind_of_texture_exports_to_png_and_dds() {
    for (name, kind) in [
        ("props.wtd", ItemKind::Resource),
        ("props.#td", ItemKind::Resource),
        ("core.ypt", ItemKind::Resource),
        ("logo.dds", ItemKind::File),
    ] {
        let exports = exports(name, kind);
        assert!(exports.starts_with(&[Export::Png, Export::Dds]), "{name}: {exports:?}");
    }
    assert_eq!(exports("photo.png", ItemKind::File), [], "a picture is not a texture of the game");
}

#[test]
fn a_texture_of_an_opened_dictionary_exports_to_png_and_dds() {
    let s = game_folder();
    install_app(Some(&game_path(&s)));
    open_listing(&game_path(&s), "common.rpf/textures/test.ytd");
    with_app(|a| {
        let listing = a.listing.as_ref().expect("the dictionary");
        assert!(matches!(listing.location, Location::Textures { .. }));
        for item in &listing.items {
            assert_eq!(of(listing, item), [Export::Png, Export::Dds], "{}", item.name);
        }
    });
}
