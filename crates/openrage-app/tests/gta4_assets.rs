//! The asset explorer's catalogues of GTA IV on a synthetic game folder with one episode.

mod common;

use common::{Scratch, write_img};
use openrage_app::assets::{self, Asset, Category, Game};
use rage_core::hash::joaat;

const CARS: &str = "# comment\ncars\n# Model name, Txd name\n\
    taxi, \ttaxi,\tcar,\tTAXI,\tTAXICAB,\tVEH@STD,\tNULL,\t100,\t999,\t0.2,\t0.3,\t0.5\t5,\t1.0\t,1,\t-\n\
    truck, truck, car, TRUCK, NOTEXT, VEH@TRUCK, NULL, 10, 999, 0.2, 0.2, 0, 1, 1.5 ,1, big+noboot\nend\n\
    txdp\ntaxi, shared\nend\n";
const EPISODE_CARS: &str =
    "cars\ntaxi, taxi, car, TAXI, TAXICAB, VEH@STD, NULL, 1, 1, 0.2, 0.2, 0, 1, 1.0, 0\tsports\nend\n";
const WEAPONS: &str = r#"<weaponinfo><weapon type="UNARMED"><data/></weapon>
    <weapon type="PISTOL"><data group="PISTOL_SMALL" damagetype="BULLET" clipsize="17"/><assets model="w_glock"/></weapon>
    </weaponinfo>"#;
const EPISODE_WEAPONS: &str = r#"<weaponinfo><weapon type="EPISODIC_1"><data group="GRENADE"/><assets model="W_E1_glauncher"/></weapon></weaponinfo>"#;
const DEFAULT_IDE: &str = "objs\nvlo, generic, 2000, 0\nend\nweap\nw_glock, w_glock, gun@handgun, 1, 30, 0\n\
    AMB_CUP, AMB_CUP, AMB@HOLD\t1, 50, 0\nend\n";
const PEDS: &str = "peds\n\
    player, player_p, PLAYER1, a, b, c, d, e, 0, f, null, -1,-1, PED_TYPE_PLAYER, V, V\n\
    M_Y_Test_01\tM_Y_Test_p, CIVMALE, a, b, c, d, e, 0, f, null, 9,9, PED_TYPE_PLAYER, V, V\nend\n";
const BINS: &str = "objs\nCJ_Bin, bins_txd, 20, 1, 0, -1, -0.5, 0, 1, 0.5, 2, 0, 0, 1, 1.2, null\n\
    lod_bin, bins_txd, 300, 1, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 1, null\nend\n\
    anim\nCJ_Fan, bins_txd, fans, 40, 1, 0, 0, 0, 0, 3, 1, 1, 0, 0, 0, 1, null\nend\n2dfx\nCJ_Bin, 0, 1\nend\n";

fn game(name: &str) -> Scratch {
    let s = Scratch::new(name);
    s.write("GTAIV.exe", b"");
    s.write("common/data/vehicles.ide", CARS.as_bytes());
    s.write("common/data/handling.dat", b"TAXI 1700.0 6.0 85 0 0 0 0.0 5 0.17 1.0 140.0\n");
    s.write("common/data/carcols.dat", b"col\n255,0,0,-,red\n0,255,0,-,green\nend\ncar3\ntaxi, 0,1,1,\nend\n");
    s.write("common/data/WeaponInfo.xml", WEAPONS.as_bytes());
    s.write("common/data/default.ide", DEFAULT_IDE.as_bytes());
    s.write("common/data/peds.ide", PEDS.as_bytes());
    s.write("common/data/pedVariations.dat", b"M_Y_Test_01, 2\nuppr, 0, 0\nuppr, 1, 0\nend\n");
    let text = rage_formats::gxt::Table { name: "MAIN".into(), entries: vec![(joaat("TAXICAB"), "Taxi".into())] };
    s.write("common/text/american.gxt", &rage_formats::gxt::write(&[text]));
    s.write("pc/data/maps/props/roadside/bins.ide", BINS.as_bytes());
    s.write("pc/data/maps/manhat/town.ide", b"objs\nhouse, t, 300, 0\nend\n");
    s.write("pc/models/cdimages/playerped.rpf", b"");
    s.write("TLAD/common/data/vehicles.ide", EPISODE_CARS.as_bytes());
    s.write("TLAD/common/data/WeaponInfo.xml", EPISODE_WEAPONS.as_bytes());
    s.write("TLAD/common/data/carcols.dat", b"col\n0,0,255,-,blue\nend\ncar4\ntaxi, 2,2,2,2,\nend\n");
    write_img(&s, "pc/models/cdimages/vehicles.img", &[("taxi.wft", b"base"), ("truck.wft", b"t")]);
    write_img(&s, "TLAD/pc/models/cdimages/vehicles.img", &[("taxi.wft", b"episode")]);
    write_img(&s, "pc/models/cdimages/weapons.img", &[("w_glock.wdr", b"g"), ("amb_cup.wdr", b"c")]);
    write_img(&s, "TLAD/pc/models/cdimages/weapons_e1.img", &[("w_e1_glauncher.wdr", b"g")]);
    write_img(&s, "pc/models/cdimages/componentpeds.img", &[("M_Y_Test_01.wdd", b"d"), ("M_Y_Test_01.wft", b"s")]);
    write_img(&s, "pc/data/maps/props/roadside/bins.img", &[("CJ_Bin.wdr", b"b"), ("cj_fan.wft", b"f")]);
    write_img(&s, "update/pc/models/cdimages/vehicles.img", &[("truck.wft", b"changed")]);
    s
}

fn list(game: &Scratch, category: Category) -> Vec<Asset> {
    assets::catalogue(category, game.path(), None)
}

fn field<'a>(fields: &'a [(String, String)], name: &str) -> &'a str {
    fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap_or_default()
}

#[test]
fn the_folder_is_recognised_as_gta_iv() {
    let g = game("assets4-detect");
    assert_eq!(assets::game_of(g.path()), Some(Game::Gta4));
    assert!(!assets::source(Game::Gta4).unwrap().picture_pack(), "no pack is offered: none is published");
}

#[test]
fn vehicles_of_the_base_game_and_an_episode_stand_side_by_side() {
    let g = game("assets4-cars");
    let cars = list(&g, Category::Vehicles);
    let names: Vec<(&str, Option<&str>)> = cars.iter().map(|c| (c.name.as_str(), c.dlc())).collect();
    assert_eq!(names, [("taxi", None), ("taxi", Some("TLAD")), ("truck", None)]);
    let (base, episode, truck) = (&cars[0], &cars[1], &cars[2]);
    assert!(cars.iter().all(|c| c.game == Game::Gta4 && c.category == Category::Vehicles));
    assert_eq!((base.title.as_str(), base.class.as_str()), ("Taxi", "car"));
    assert_eq!((field(&base.fields, "Swankness"), field(&base.fields, "Flags")), ("5", "-"));
    assert_eq!(base.model_path.as_deref(), Some("pc/models/cdimages/vehicles.img/taxi.wft"));
    assert_eq!(base.stats[0], ("speed", "140".to_owned(), "km/h"));
    assert_eq!(base.paint.unwrap().secondary, [0, 255, 0]);
    // The episode: its own model first, texts and handling of the base game, its own colours.
    assert_eq!(episode.model_path.as_deref(), Some("TLAD/pc/models/cdimages/vehicles.img/taxi.wft"));
    assert_eq!(episode.older_models, ["pc/models/cdimages/vehicles.img/taxi.wft"]);
    assert_eq!((episode.title.as_str(), episode.class.as_str()), ("Taxi", "sports"));
    assert_eq!(field(&episode.extra, "fMass"), "1700.0");
    assert_eq!(episode.paint.unwrap().primary, [0, 0, 255]);
    // Without a text the game's name, and never the update folder's file.
    assert_eq!((truck.title.as_str(), truck.class.as_str()), ("Notext", "truck"));
    assert_eq!(truck.model_path.as_deref(), Some("pc/models/cdimages/vehicles.img/truck.wft"));
    assert!(truck.older_models.is_empty());
}

#[test]
fn pictures_of_the_same_name_do_not_meet() {
    let g = game("assets4-pictures");
    let names: Vec<String> =
        list(&g, Category::Vehicles).iter().map(|c| assets::source(Game::Gta4).unwrap().picture_name(c)).collect();
    assert_eq!(names, ["taxi", "TLAD_taxi", "truck"]);
}

#[test]
fn weapons_with_a_model_are_listed() {
    let g = game("assets4-weapons");
    let guns = list(&g, Category::Weapons);
    assert_eq!(guns.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["EPISODIC_1", "PISTOL"]);
    assert_eq!(guns[0].title, "Grenade Launcher");
    assert_eq!(guns[0].model_path.as_deref(), Some("TLAD/pc/models/cdimages/weapons_e1.img/w_e1_glauncher.wdr"));
    assert_eq!((guns[1].class.as_str(), guns[1].info.as_str()), ("pistol small", "bullet"));
    assert_eq!(field(&guns[1].extra, "AnimGroup"), "gun@handgun");
}

#[test]
fn peds_use_the_dictionary_and_the_player_an_archive_of_its_own() {
    let g = game("assets4-peds");
    let peds = list(&g, Category::Peds);
    assert_eq!(peds.len(), 2);
    let (ped, player) = (&peds[0], &peds[1]);
    assert_eq!((ped.title.as_str(), ped.class.as_str(), ped.info.as_str()), ("Test 01", "ambient", "civmale"));
    assert_eq!(ped.model_path.as_deref(), Some("pc/models/cdimages/componentpeds.img/M_Y_Test_01.wdd"));
    assert_eq!(field(&ped.fields, "lastvoice"), "V");
    assert_eq!(field(&ped.extra, "uppr"), "2");
    assert_eq!(player.model_path.as_deref(), Some("pc/models/cdimages/playerped.rpf/player.wft"));
}

#[test]
fn props_come_from_the_prop_folders_and_the_hands_of_peds() {
    let g = game("assets4-props");
    let props = list(&g, Category::Props);
    assert_eq!(props.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["AMB_CUP", "CJ_Bin", "CJ_Fan"]);
    assert_eq!((props[0].class.as_str(), props[0].stats[0].1.as_str()), ("hand held", "50"));
    let (bin, fan) = (&props[1], &props[2]);
    assert_eq!((bin.title.as_str(), bin.class.as_str(), bin.info.as_str()), ("bins", "roadside", "drawable"));
    assert_eq!(bin.stats, [("size", "2.0 × 1.0 × 2.0".to_owned(), "m"), ("lod", "20".to_owned(), "m")]);
    assert_eq!((fan.info.as_str(), field(&fan.fields, "Anim")), ("fragment", "fans"));
    assert_eq!(fan.stats[0].1, "3.0 × 1.0 × 1.0");
}

#[test]
fn a_game_without_the_files_gives_empty_lists() {
    let s = Scratch::new("assets4-empty");
    s.write("GTAIV.exe", b"");
    for category in Category::ALL {
        assert!(assets::catalogue(category, s.path(), None).is_empty());
    }
}
