//! GTA IV support on a synthetic game folder: model and texture index, extraction, text files, maps.

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use common::{Scratch, write_img};
use openrage_app::gta4::{self, ModelSource, TextureIndex};
use rage_rpf::Gta4Archive;

const IDE: &str = "objs\nLamp, lamp_txd, 100, 0\nlod_lamp, lamp_txd, 100, 0\nend\ncars\ntaxi, taxi, car, TAXI\nend\n\
                   txdp\nlamp_txd, generic_txd\nend\n";

fn game(name: &str) -> Scratch {
    let s = Scratch::new(name);
    s.write("GTAIV.exe", b"");
    s.write("common/data/default.ide", IDE.as_bytes());
    s.write("common/data/carcols.dat", b"col\n255, 0, 0\n0, 255, 0\nend\n");
    s.write("TLAD/common/data/carcols.dat", b"col\n0, 0, 255\nend\n");
    write_img(&s, "pc/models/cdimages/vehicles.img", &[("taxi.wft", b"base taxi"), ("vehshare.wtd", b"x")]);
    write_img(&s, "TLAD/pc/models/cdimages/vehicles.img", &[("taxi.wft", b"episode taxi")]);
    write_img(
        &s,
        "pc/models/cdimages/props.img",
        &[("lamp.wdr", b"lamp"), ("lamp_txd.wtd", b"t"), ("LOD_lamp.wdr", b"l")],
    );
    s
}

fn no_progress(_: usize, _: usize) {}

#[test]
fn only_the_folder_with_the_executable_is_a_game_folder() {
    let g = game("detect");
    assert_eq!(gta4::game_folder(&g.join("GTAIV.exe")).as_deref(), Some(g.path()));
    assert_eq!(gta4::game_folder(&g.join("pc/models")).as_deref(), Some(g.path()));
    let archive = g.join("pc/models/cdimages/vehicles.img");
    assert_eq!(gta4::game_folder(&archive).as_deref(), Some(g.path()));
    assert_eq!(gta4::game_folder(g.path()), None, "the folder itself is not inside one");
}

#[test]
fn the_steam_outer_folder_is_normalized_to_the_inner_one() {
    let outer = Scratch::new("steam");
    outer.write("GTAIV/GTAIV.exe", b"");
    assert_eq!(gta4::normalize_dir(outer.path()), outer.join("GTAIV"));
    assert_eq!(gta4::normalize_dir(&outer.join("GTAIV")), outer.join("GTAIV"));
    let plain = Scratch::new("plain");
    assert_eq!(gta4::normalize_dir(plain.path()), plain.path());
}

#[test]
fn the_update_folder_needs_fusionfix() {
    let g = game("fusion");
    assert!(!gta4::update_folder_loaded(g.path()));
    let note = gta4::update_folder_note(g.path()).unwrap();
    assert!(note.starts_with("FusionFix is not installed"), "{note}");
    g.write("plugins/GTAIV.EFLC.FusionFix.ASI", b"");
    assert!(gta4::update_folder_loaded(g.path()));
    assert_eq!(gta4::update_folder_note(g.path()), None);
    let other = Scratch::new("not-a-game");
    assert_eq!(gta4::update_folder_note(other.path()), None, "only for a GTA IV folder");
}

#[test]
fn the_index_reads_ide_files_and_archive_tables() {
    let g = game("index");
    let index = TextureIndex::build(g.path());
    assert_eq!(index.dictionaries_for("lamp"), ["lamp_txd", "generic_txd"]);
    assert_eq!(index.model_name(rage_core::hash::joaat("lamp")).as_deref(), Some("Lamp"));
    let files: Vec<String> = index.model_files("TAXI").iter().map(|(_, e)| e.clone()).collect();
    assert_eq!(files, ["taxi.wft", "taxi.wft"]);
    assert_eq!(index.archives_of("vehshare", g.path()), [g.join("pc/models/cdimages/vehicles.img")]);
    assert_eq!(index.archives_of("lamp_txd", &g.join("TLAD")), [g.join("pc/models/cdimages/props.img")]);
    assert!(index.model_files("LOD_Lamp").len() == 1, "the entry's name keeps its case, the key does not");
}

#[test]
fn a_model_is_taken_from_the_nearest_episode() {
    let g = game("near");
    let index = TextureIndex::build(g.path());
    let base = g.join("pc");
    let episode = g.join("TLAD").join("pc");
    assert_eq!(index.model_path("taxi", &base, g.path()).as_deref(), Some("pc/models/cdimages/vehicles.img/taxi.wft"));
    assert_eq!(
        index.model_path("taxi", &episode, g.path()).as_deref(),
        Some("TLAD/pc/models/cdimages/vehicles.img/taxi.wft")
    );
    assert_eq!(index.model_source("nothing", &base, g.path()), None);
    assert_eq!(
        index.model_source("lamp", &base, g.path()),
        Some(ModelSource::File("pc/models/cdimages/props.img/lamp.wdr".into()))
    );
}

#[test]
fn the_cached_index_is_rebuilt_after_it_was_forgotten() {
    let g = game("cache");
    let first = gta4::texture_index(g.path());
    assert!(Arc::ptr_eq(&first, &gta4::texture_index(g.path())));
    assert!(first.dictionaries_for("bench").is_empty());
    g.write("common/data/more.ide", b"objs\nBench, bench_txd, 1\nend\n");
    assert!(gta4::texture_index(g.path()).dictionaries_for("bench").is_empty(), "still the old index");
    gta4::forget_texture_index(g.path());
    assert_eq!(gta4::texture_index(g.path()).dictionaries_for("bench"), ["bench_txd"]);
}

#[test]
fn the_index_skips_openrages_own_folder() {
    let g = game("own");
    g.write("update/.openrage/originals/x.ide", b"objs\nGhost, ghost_txd, 1\nend\n");
    g.write("update/real.ide", b"objs\nReal, real_txd, 1\nend\n");
    let index = TextureIndex::build(g.path());
    assert!(index.dictionaries_for("ghost").is_empty());
    assert_eq!(index.dictionaries_for("real"), ["real_txd"]);
}

#[test]
fn an_entry_of_an_archive_is_extracted_with_its_bytes() {
    let g = game("extract-file");
    let out = Scratch::new("extract-out");
    let archive = Gta4Archive::open(&g.join("pc/models/cdimages/props.img"), None).unwrap();
    let id = archive.find_child(Gta4Archive::ROOT, "lamp.wdr").unwrap();
    let mut seen = Vec::new();
    let summary = gta4::extract(&archive, id, out.path(), &AtomicBool::new(false), &mut |s, name| {
        seen.push((s.files, name.to_owned()))
    })
    .unwrap();
    assert_eq!((summary.files, summary.bytes, summary.cancelled), (1, 4, false));
    assert_eq!(summary.target, out.join("lamp.wdr"));
    assert_eq!(std::fs::read(out.join("lamp.wdr")).unwrap(), b"lamp");
    assert_eq!(seen, [(1, "lamp.wdr".to_owned())]);
    assert_eq!(gta4::kind_label(&archive, id), "file");
    assert_eq!(gta4::kind_label(&archive, Gta4Archive::ROOT), "dir");
}

#[test]
fn a_whole_archive_is_extracted_into_a_folder_named_after_it() {
    let g = game("extract-all");
    let out = Scratch::new("extract-all-out");
    let archive = Gta4Archive::open(&g.join("pc/models/cdimages/props.img"), None).unwrap();
    let summary =
        gta4::extract(&archive, Gta4Archive::ROOT, out.path(), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    assert_eq!((summary.files, summary.bytes), (3, 4 + 1 + 1));
    assert_eq!(summary.target, out.join(archive.display_name()));
    assert_eq!(std::fs::read(summary.target.join("lamp_txd.wtd")).unwrap(), b"t");
    assert!(summary.target.join("LOD_lamp.wdr").is_file());
}

#[test]
fn a_cancelled_extraction_writes_nothing() {
    let g = game("extract-cancel");
    let out = Scratch::new("extract-cancel-out");
    let archive = Gta4Archive::open(&g.join("pc/models/cdimages/props.img"), None).unwrap();
    let summary =
        gta4::extract(&archive, Gta4Archive::ROOT, out.path(), &AtomicBool::new(true), &mut |_, _| {}).unwrap();
    assert!(summary.cancelled);
    assert_eq!(summary.files, 0);
    assert!(!summary.target.exists());
}

#[test]
fn an_entry_with_an_unsafe_name_is_not_extracted() {
    let g = Scratch::new("extract-unsafe");
    let path = write_img(&g, "evil.img", &[("..", b"x")]);
    let out = Scratch::new("extract-unsafe-out");
    let archive = Gta4Archive::open(&path, None).unwrap();
    let id = archive.find_child(Gta4Archive::ROOT, "..").unwrap();
    let error = gta4::extract(&archive, id, out.path(), &AtomicBool::new(false), &mut |_, _| {}).unwrap_err();
    assert_eq!(error.to_string(), "unsafe path ..");
}

#[test]
fn an_episodes_vehicle_colours_are_numbered_after_the_base_games() {
    let g = game("colours");
    assert_eq!(gta4::car_colours(g.path(), ""), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]);
    assert_eq!(gta4::car_colours(g.path(), "TLAD/"), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(
        gta4::car_colours(g.path(), "TBoGT/"),
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        "without colours of its own: the base game's"
    );
    assert!(gta4::car_colours(&g.join("pc"), "").is_empty());
}

#[test]
fn audio_names_come_from_the_audio_configuration() {
    let g = game("audio");
    g.write("pc/audio/config/banks.dat", b"\0\0FOLDER\\BANK_ONE\0\0X\x01my-bank.v2");
    g.write("TLAD/pc/audio/config/more.dat", b"EPISODE\\BANK");
    g.write("update/pc/audio/config/patch.dat", b"patched_name");
    let names = gta4::audio_names(g.path());
    let name = |n: &str| names.get(&rage_core::hash::joaat(n)).map(String::as_str);
    assert_eq!(name("folder"), Some("folder"));
    assert_eq!(name("bank_one"), Some("bank_one"));
    assert_eq!(name("my-bank.v2"), Some("my-bank.v2"));
    assert_eq!(name("episode"), Some("episode"));
    assert_eq!(name("patched_name"), Some("patched_name"));
    assert_eq!(name("x"), None, "single characters are not names");
}

#[test]
fn names_of_audio_entries_the_user_created_are_remembered() {
    let g = game("audio-own");
    g.write("update/.openrage/audio-names.txt", b"\nExisting_Name\n  \n");
    gta4::remember_audio_names(g.path(), &["MyBank".into(), "0000ABCD".into(), "ENTRY_2".into()]).unwrap();
    gta4::remember_audio_names(g.path(), &["mybank".into(), "Entry_3".into()]).unwrap();
    gta4::remember_audio_names(g.path(), &["12345678".into()]).unwrap();
    let text = std::fs::read_to_string(g.join("update/.openrage/audio-names.txt")).unwrap();
    assert_eq!(text, "\nExisting_Name\n  \nmybank\nentry_2\nentry_3\n");
    let names = gta4::audio_names(g.path());
    assert_eq!(names.get(&rage_core::hash::joaat("existing_name")).map(String::as_str), Some("existing_name"));
    assert_eq!(names.get(&rage_core::hash::joaat("entry_3")).map(String::as_str), Some("entry_3"));
    assert!(!names.values().any(|n| n == "0000abcd"), "a name that is only a hash is not kept");
}

#[test]
fn without_an_update_folder_no_names_are_remembered() {
    let g = Scratch::new("audio-none");
    g.write("GTAIV.exe", b"");
    gta4::remember_audio_names(g.path(), &["Name_One".into()]).unwrap();
    assert!(!g.join("update").exists());
}

#[test]
fn a_game_folder_without_the_executable_gives_no_key() {
    let g = Scratch::new("key-none");
    let error = gta4::derive_key(g.path()).err().unwrap();
    assert!(error.to_string().ends_with("does not contain GTAIV.exe"), "{error}");
}

#[test]
fn an_executable_without_the_key_gives_no_key() {
    let g = Scratch::new("key-missing");
    g.write("GTAIV.exe", &[0u8; 4096]);
    let error = gta4::derive_key(g.path()).err().unwrap();
    assert!(error.to_string().starts_with("the archive key was not found in "), "{error}");
}

fn placement(text: &str) -> Vec<u8> {
    gta4::wpl_from_text(text, None).unwrap()
}

#[test]
fn a_placement_file_shows_the_model_names_of_the_ide_files() {
    let g = game("wpl-names");
    let bytes =
        placement("inst\n1, 2, 3, 0, 0, 0, 1, Lamp, 0, -1, 0, 0\n9, 8, 7, 0, 0, 0, 1, unknown, 0, -1, 0, 0\nend\n");
    let (text, records) = gta4::wpl_to_text(Some(g.path()), &bytes).unwrap();
    assert_eq!(records, 2);
    assert!(text.contains("1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0, Lamp, 0, -1, 0, 0\n"), "{text}");
    assert!(text.contains(&format!("0x{:08X}", rage_core::hash::joaat("unknown"))), "{text}");
}

#[test]
fn a_map_with_unknown_models_lists_them_as_missing() {
    let g = game("map-missing");
    g.write(
        "pc/data/maps/town.wpl",
        &placement("inst\n0, 0, 0, 0, 0, 0, 1, Ghost, 0, -1, 0, 0\n1, 0, 0, 0, 0, 0, 1, Ghost, 0, -1, 0, 0\n2, 0, 0, 0, 0, 0, 1, Phantom, 0, -1, 0, 0\nend\n"),
    );
    let scene = gta4::load_map(g.path(), "pc/data/maps/town.wpl", &no_progress).unwrap();
    assert!(scene.models.is_empty());
    assert_eq!(scene.objects, 3);
    assert_eq!(scene.missing.len(), 2);
    assert_eq!(scene.missing[0].1, 2, "the most frequent first");
}

#[test]
fn a_map_without_objects_or_a_placement_file_is_an_error() {
    let g = game("map-error");
    g.write("pc/data/maps/empty.wpl", &placement("inst\nend\n"));
    let empty = gta4::load_map(g.path(), "pc/data/maps/empty.wpl", &no_progress).err().unwrap();
    assert_eq!(empty.to_string(), "pc/data/maps/empty.wpl places no objects");
    assert!(gta4::load_map(g.path(), "pc/data/maps/nothing.wpl", &no_progress).is_err());
    let folder = gta4::load_map(g.path(), "pc/data", &no_progress).err().unwrap();
    assert!(folder.to_string().contains("neither a placement file nor a map archive"), "{folder}");
}

#[test]
fn objects_near_a_point_come_from_the_maps_of_the_episode() {
    let g = game("near-objects");
    g.write(
        "pc/data/maps/town.wpl",
        &placement("inst\n10, 0, 0, 0, 0, 0, 1, Lamp, 0, -1, 0, 0\n500, 0, 0, 0, 0, 0, 1, Lamp, 0, -1, 0, 0\nend\n"),
    );
    let scene = gta4::load_objects_near(g.path(), "", &[[0.0, 0.0, 0.0]], 50.0, &[], &no_progress).unwrap();
    assert_eq!(scene.objects, 1);
    assert!(scene.models.is_empty(), "the model file is not a drawable");
    assert_eq!(scene.missing, [("Lamp".to_owned(), 1)]);
    let removed = [([10.0, 0.5, 0.0], "LAMP".to_owned())];
    let error = gta4::load_objects_near(g.path(), "", &[[0.0; 3]], 50.0, &removed, &no_progress).err().unwrap();
    assert_eq!(error.to_string(), "no map objects within 50 m", "the cutscene's own copy replaces it");
    let far = gta4::load_objects_near(g.path(), "", &[[5000.0, 0.0, 0.0]], 50.0, &[], &no_progress).err().unwrap();
    assert_eq!(far.to_string(), "no map objects within 50 m");
}

#[test]
fn a_flight_over_an_episode_starts_amid_its_objects_and_finds_those_near() {
    use openrage_app::world::NearField;
    let g = game("flight");
    g.write(
        "pc/data/maps/town.wpl",
        &placement("inst\n10, 0, 2, 0, 0, 0, 1, Lamp, 0, -1, 0, 0\n20, 0, 4, 0, 0, 0, 1, Lamp, 0, -1, 0, 0\n900, 0, 0, 0, 0, 0, 1, Lamp, 0, -1, 0, 0\nend\n"),
    );
    // The episode has no map of its own: the base game's.
    let mut field = gta4::Field::new(g.path(), "TLAD/");
    assert_eq!(field.objects(), 3);
    assert_eq!(field.start(), Some([200.0, 200.0, 4.0]));
    let near = field.objects_near([0.0, 0.0, 0.0], 50.0);
    assert_eq!(near.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Lamp", "Lamp"]);
    assert!(field.load(&["Lamp".to_owned()]).is_empty(), "the model file is not a drawable");
}

#[test]
fn no_animation_models_are_offered_without_animation_bones() {
    let g = game("anim-models");
    assert!(gta4::animation_models(g.path(), &std::collections::HashSet::new()).is_empty());
    assert!(gta4::animation_models(g.path(), &std::collections::HashSet::from([5u16, 6])).is_empty());
    assert!(
        gta4::animation_models(g.path(), &std::collections::HashSet::from([0u16])).is_empty(),
        "the root is not counted"
    );
}

#[test]
fn model_textures_skip_dictionaries_that_cannot_be_read() {
    let g = game("model-textures");
    let archive = Gta4Archive::open(&g.join("pc/models/cdimages/vehicles.img"), None).unwrap();
    assert!(gta4::model_textures(&archive, "taxi", &[], true).is_empty());
    assert!(gta4::model_textures(&archive, "lamp", &["body".to_owned()], false).is_empty());
}
